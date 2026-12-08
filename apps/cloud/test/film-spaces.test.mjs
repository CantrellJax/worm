import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { convertV4MiniflareOptions, Miniflare } from "miniflare";
import {
	allComments,
	createSpace,
	filmFile,
	publishSpace,
	publishSpaceFilm,
} from "../scripts/questions.mjs";

let runtime;
const owner = "synthetic-owner-token-with-at-least-32-bytes";
const ownerHeaders = { Authorization: `Bearer ${owner}` };
const ORIGIN = "https://sharing.test";
const encoder = new TextEncoder();
const BINDING = {
	workItem: "zm-film1",
	project: "zm",
	contact: "Synthetic Reviewer",
};
let nextIp = 1;
const freshIp = () => `198.51.100.${nextIp++}`;
let nextSlug = 1;
const freshSlug = () => `synthetic-film-${nextSlug++}`;

before(async () => {
	runtime = new Miniflare(
		convertV4MiniflareOptions({
			name: "film-spaces-test",
			modules: true,
			scriptPath: fileURLToPath(new URL("../dist/index.js", import.meta.url)),
			compatibilityDate: "2026-10-25",
			r2Buckets: ["MEDIA"],
			assets: {
				routerConfig: { has_user_worker: true },
				assetConfig: { html_handling: "none" },
				directory: fileURLToPath(new URL("../public", import.meta.url)),
				binding: "ASSETS",
				run_worker_first: true,
			},
			ratelimits: {
				SPACE_LIMIT: { namespace_id: "5", simple: { limit: 40, period: 60 } },
			},
			bindings: { UPLOAD_TOKEN: owner },
		}),
	);
});
after(async () => runtime?.dispose());

const request = (path, init = {}) =>
	runtime.dispatchFetch(`${ORIGIN}${path}`, { redirect: "manual", ...init });

const api = async (path, init = {}) => {
	const response = await request(path, {
		...init,
		headers: {
			...ownerHeaders,
			...(typeof init.body === "string"
				? { "Content-Type": "application/json" }
				: {}),
			...init.headers,
		},
	});
	const body = response.status === 204 ? {} : await response.json();
	if (!response.ok) {
		const error = new Error(`${response.status} ${body.error}`);
		error.status = response.status;
		throw error;
	}
	return body;
};

const answerToken = (key) =>
	createHash("sha256").update(`share-answer/1:${key}`).digest("hex");

const film = (label, size = 3000) => {
	const bytes = new Uint8Array(size);
	for (let i = 0; i < size; i += 1) bytes[i] = (i * 7 + label.length) % 251;
	bytes.set(encoder.encode(label), 0);
	return bytes;
};

async function newSpace(extra = {}) {
	const slug = freshSlug();
	const created = await createSpace(api, {
		slug,
		title: "Synthetic film",
		comments: BINDING,
		...extra,
	});
	return { slug, key: created.url.split("#")[1], created };
}

async function publishFilm(slug, bytes, extra = {}) {
	const created = await api("/api/v1/shares", {
		method: "POST",
		body: JSON.stringify({
			title: "Synthetic film",
			contentType: "video/mp4",
			size: bytes.length,
			expiresInDays: 1,
			space: slug,
			...extra,
		}),
	});
	const part = await api(`/api/v1/shares/${created.id}/parts/1`, {
		method: "PUT",
		body: bytes,
		headers: { "Content-Type": "application/octet-stream" },
	});
	const completed = await api(`/api/v1/shares/${created.id}/complete`, {
		method: "POST",
		body: JSON.stringify({ parts: [{ partNumber: 1, etag: part.etag }] }),
	});
	return { ...completed, id: created.id };
}

async function multipart(form) {
	const encoded = new Request("https://encode.test/", {
		method: "POST",
		body: form,
	});
	return {
		body: Buffer.from(await encoded.arrayBuffer()),
		type: encoded.headers.get("Content-Type"),
	};
}

async function note(slug, key, fields, origin = ORIGIN) {
	const form = new FormData();
	for (const [name, value] of Object.entries(fields)) form.set(name, value);
	const { body, type } = await multipart(form);
	return request(`/api/v1/spaces/${slug}/comments`, {
		method: "POST",
		headers: {
			Origin: origin,
			"CF-Connecting-IP": freshIp(),
			Authorization: `Bearer ${answerToken(key)}`,
			"Content-Type": type,
		},
		body,
	});
}

async function readNotes(slug, key, headers = { Origin: ORIGIN }) {
	const response = await request(`/api/v1/spaces/${slug}/comments`, {
		headers: {
			...headers,
			"CF-Connecting-IP": freshIp(),
			Authorization: `Bearer ${answerToken(key)}`,
		},
	});
	return { status: response.status, body: await response.json() };
}

const keyed = (slug, key, action, init = {}) =>
	request(`/api/v1/spaces/${slug}/${action}`, {
		...init,
		headers: {
			"CF-Connecting-IP": freshIp(),
			...(key ? { Authorization: `Bearer ${key}` } : {}),
			...init.headers,
		},
	});

test("film spaces: v1 and v2 videos publish to one space and the link stays the same", async () => {
	const { slug, key, created } = await newSpace();
	const v1 = await publishFilm(slug, film("one"));
	const v2 = await publishFilm(slug, film("two"));
	assert.equal(v1.version, 1);
	assert.equal(v2.version, 2);
	assert.equal(v1.link, `${ORIGIN}/${slug}`);
	assert.equal(v2.link, v1.link);
	assert.equal(created.url, `${v1.link}#${key}`);
	const meta = await (await keyed(slug, key, "metadata")).json();
	assert.equal(meta.contentType, "video/mp4");
	assert.equal(meta.version, 2);
	assert.equal(meta.comments, true);
	assert.equal(meta.captions, false);
	const view = await api(`/api/v1/spaces/${slug}`);
	assert.deepEqual(
		view.versions.map((each) => each.n),
		[1, 2],
	);
});

test("film spaces: a reader's pinned note reaches the owner with its anchor and version", async () => {
	const { slug, key } = await newSpace();
	await publishFilm(slug, film("one"));
	const sent = await note(slug, key, {
		anchor: "v:1 t:12.40 x:0.312 y:0.550",
		text: "The cursor covers the button here.",
	});
	assert.equal(sent.status, 201);
	const posted = await sent.json();
	assert.equal(posted.anchor, "v:1 t:12.40 x:0.312 y:0.550");
	assert.equal(posted.version, 1);
	for (const anchor of ["general", "v:1 t:0.00", "v:1 t:3.25 x:1.000 y:0.000"])
		assert.equal(
			(await note(slug, key, { anchor, text: "ok" })).status,
			201,
			anchor,
		);
	const space = await api(`/api/v1/spaces/${slug}`);
	const listed = await api(`/api/v1/comments?share=${space.id}&state=all`);
	const pinned = listed.comments.find(
		(each) => each.anchor === "v:1 t:12.40 x:0.312 y:0.550",
	);
	assert.ok(pinned);
	assert.equal(pinned.text, "The cursor covers the button here.");
	assert.equal(pinned.space, slug);
	assert.equal(pinned.version, 1);
	assert.equal(pinned.contact, BINDING.contact);
	assert.equal(listed.comments.length, 4);
});

test("film spaces: a malformed film anchor is refused with 400", async () => {
	const { slug, key } = await newSpace();
	await publishFilm(slug, film("one"));
	await publishFilm(slug, film("two"));
	for (const anchor of [
		"rule:Rotations#7",
		"General",
		"general ",
		"t:12.40",
		"v:1 t:12.4",
		"v:1 t:12.400",
		"v:1 t:-1.00",
		"v:1 t:12.40 x:0.31 y:0.55",
		"v:1 t:12.40 x:0.312",
		"v:1 t:12.40 y:0.550 x:0.312",
		"v:1 t:12.40 x:1.200 y:0.500",
		"v:1 t:12.40 x:1.001 y:0.500",
		"v:1  t:12.40",
		"v:0 t:1.00",
		"v:01 t:1.00",
		"v:3 t:1.00",
		"",
	]) {
		const response = await note(slug, key, { anchor, text: "x" });
		assert.equal(response.status, 400, JSON.stringify(anchor));
	}
	const html = await newSpace();
	await publishSpace(
		api,
		ORIGIN,
		html.slug,
		encoder.encode("<!doctype html><p>page</p>"),
	);
	assert.equal(
		(await note(html.slug, html.key, { anchor: "rule:Rotations#7", text: "x" }))
			.status,
		201,
		"a page's own anchors are unchanged",
	);
});

test("film spaces: an unanswered v1 note is still shown on v2, and a tab left on v2 keeps v2", async () => {
	const { slug, key } = await newSpace();
	await publishFilm(slug, film("one"));
	assert.equal(
		(await note(slug, key, { anchor: "v:1 t:4.00", text: "Too fast" })).status,
		201,
	);
	await publishFilm(slug, film("two"));
	const shown = await readNotes(slug, key);
	assert.equal(shown.status, 200);
	assert.equal(shown.body.comments.length, 1);
	assert.equal(shown.body.comments[0].anchor, "v:1 t:4.00");
	assert.equal(shown.body.comments[0].version, 1);
	assert.equal(shown.body.comments[0].state, "received");
	await publishFilm(slug, film("three"));
	const stale = await keyed(slug, key, "media/2");
	assert.equal(stale.status, 200);
	assert.equal(
		Buffer.from(await stale.arrayBuffer())
			.subarray(0, 3)
			.toString(),
		"two",
	);
	const late = await note(slug, key, {
		anchor: "v:2 t:9.10 x:0.500 y:0.500",
		text: "Written while v2 was open",
	});
	assert.equal(late.status, 201);
	const body = await late.json();
	assert.equal(body.anchor, "v:2 t:9.10 x:0.500 y:0.500");
	assert.equal(body.version, 3);
});

test("film spaces: media answers ranges with 206, by version, only to a space key", async () => {
	const { slug, key } = await newSpace();
	const bytes = film("one", 5000);
	await publishFilm(slug, bytes);
	const whole = await keyed(slug, key, "media/1");
	assert.equal(whole.status, 200);
	assert.equal(whole.headers.get("Content-Type"), "video/mp4");
	assert.equal(whole.headers.get("Accept-Ranges"), "bytes");
	assert.equal(whole.headers.get("Access-Control-Allow-Origin"), null);
	assert.deepEqual(new Uint8Array(await whole.arrayBuffer()), bytes);
	const part = await keyed(slug, key, "media/1", {
		headers: { Range: "bytes=100-199" },
	});
	assert.equal(part.status, 206);
	assert.equal(part.headers.get("Content-Range"), "bytes 100-199/5000");
	assert.equal(part.headers.get("Content-Length"), "100");
	assert.deepEqual(
		new Uint8Array(await part.arrayBuffer()),
		bytes.subarray(100, 200),
	);
	const tail = await keyed(slug, key, "media/1", {
		headers: { Range: "bytes=-10" },
	});
	assert.equal(tail.status, 206);
	assert.equal(tail.headers.get("Content-Range"), "bytes 4990-4999/5000");
	const head = await keyed(slug, key, "media/1", { method: "HEAD" });
	assert.equal(head.status, 200);
	assert.equal(head.headers.get("Content-Length"), "5000");
	const access = await keyed(slug, key, "access", { method: "POST" });
	const cookie = access.headers.get("Set-Cookie").split(";")[0];
	const viaCookie = await keyed(slug, "", "media/1", {
		headers: { Cookie: cookie, Range: "bytes=0-9" },
	});
	assert.equal(viaCookie.status, 206);

	const refused = [
		await keyed(slug, "", "media/1"),
		await keyed(slug, "A".repeat(22), "media/1"),
		await keyed(slug, answerToken(key), "media/1"),
		await keyed(slug, owner, "media/1"),
		await keyed("no-such-film", key, "media/1"),
		await keyed(slug, key, "media/2"),
		await keyed(slug, key, "media/0"),
		await keyed(slug, key, "media/1", { method: "DELETE" }),
	];
	for (const response of refused.slice(0, 7)) {
		assert.equal(response.status, 404);
		assert.deepEqual(await response.json(), { error: "Space unavailable." });
	}
	assert.equal(refused[7].status, 405);
	const unlisted = await request(`/api/v1/spaces/${slug}/media`, {
		headers: { Authorization: `Bearer ${key}` },
	});
	assert.equal(unlisted.status, 404);

	const other = await newSpace();
	await publishFilm(other.slug, film("other"));
	assert.equal((await keyed(slug, other.key, "media/1")).status, 404);

	const html = await newSpace();
	await publishSpace(
		api,
		ORIGIN,
		html.slug,
		encoder.encode("<!doctype html><p>page</p>"),
	);
	assert.equal((await keyed(html.slug, html.key, "media/1")).status, 404);
	assert.equal((await keyed(html.slug, html.key, "captions/1")).status, 404);
});

test("film spaces: a reader key opens the film; a revoked one does not", async () => {
	const { slug } = await newSpace();
	await publishFilm(slug, film("one"));
	const reader = await api(`/api/v1/spaces/${slug}/readers`, {
		method: "POST",
		body: JSON.stringify({ name: "Reader Delta" }),
	});
	const readerKey = reader.url.split("#")[1];
	assert.equal((await keyed(slug, readerKey, "media/1")).status, 200);
	await api(`/api/v1/spaces/${slug}/readers/${reader.id}`, {
		method: "DELETE",
	});
	assert.equal((await keyed(slug, readerKey, "media/1")).status, 404);
});

test("film spaces: failed keys on media are rate limited, good ones never are", async () => {
	const { slug, key } = await newSpace();
	await publishFilm(slug, film("one"));
	const ip = "192.0.2.91";
	for (let i = 0; i < 60; i += 1) {
		const response = await request(`/api/v1/spaces/${slug}/media/1`, {
			headers: {
				"CF-Connecting-IP": ip,
				Authorization: `Bearer ${key}`,
				Range: `bytes=${i}-${i + 9}`,
			},
		});
		assert.equal(response.status, 206, `request ${i}`);
	}
	let limited = 0;
	for (let i = 0; i < 45; i += 1) {
		const response = await request(`/api/v1/spaces/${slug}/media/1`, {
			headers: {
				"CF-Connecting-IP": ip,
				Authorization: `Bearer ${"B".repeat(22)}`,
			},
		});
		if (response.status === 429) limited += 1;
	}
	assert.ok(limited > 0);
});

test("film spaces: captions are set on the version share by the owner and read through the space", async () => {
	const { slug, key } = await newSpace();
	const v1 = await publishFilm(slug, film("one"));
	const vtt = "WEBVTT\n\n00:00.000 --> 00:01.000\nHello\n";
	const put = await request(`/api/v1/shares/${v1.id}/captions`, {
		method: "PUT",
		headers: { ...ownerHeaders, "Content-Type": "text/vtt" },
		body: vtt,
	});
	assert.equal(put.status, 204);
	const meta = await (await keyed(slug, key, "metadata")).json();
	assert.equal(meta.captions, true);
	const read = await keyed(slug, key, "captions/1");
	assert.equal(read.status, 200);
	assert.equal(read.headers.get("Content-Type"), "text/vtt; charset=utf-8");
	assert.equal(await read.text(), vtt);
	assert.equal((await keyed(slug, "", "captions/1")).status, 404);
	assert.equal(
		(await request(`/api/v1/shares/${v1.id}/captions`)).status,
		404,
		"the version share's own key is thrown away",
	);
	await api(`/api/v1/spaces/${slug}`, { method: "DELETE" });
	assert.equal((await keyed(slug, key, "captions/1")).status, 404);
});

test("film spaces: a space keeps one kind, and comments on a video need a space", async () => {
	const videos = await newSpace();
	await publishFilm(videos.slug, film("one"));
	await assert.rejects(
		publishSpace(
			api,
			ORIGIN,
			videos.slug,
			encoder.encode("<!doctype html><p>x</p>"),
		),
		(error) => error.status === 409,
	);
	const pages = await newSpace();
	await publishSpace(
		api,
		ORIGIN,
		pages.slug,
		encoder.encode("<!doctype html><p>x</p>"),
	);
	await assert.rejects(
		publishFilm(pages.slug, film("one")),
		(error) => error.status === 409,
	);
	const loose = await request("/api/v1/shares", {
		method: "POST",
		headers: ownerHeaders,
		body: JSON.stringify({
			title: "x",
			contentType: "video/mp4",
			size: 10,
			expiresInDays: 1,
			comments: BINDING,
		}),
	});
	assert.equal(loose.status, 400);
	const bare = await newSpace({ comments: undefined });
	const bound = await publishFilm(bare.slug, film("one"), {
		comments: BINDING,
	});
	assert.equal(bound.version, 1);
	assert.equal(
		(await note(bare.slug, bare.key, { anchor: "general", text: "ok" })).status,
		201,
	);
});

test("film spaces: the viewer reads notes from its own origin without an Origin header", async () => {
	const { slug, key } = await newSpace();
	await publishFilm(slug, film("one"));
	await note(slug, key, { anchor: "general", text: "Nice" });
	const same = await readNotes(slug, key, { "Sec-Fetch-Site": "same-origin" });
	assert.equal(same.status, 200);
	assert.equal(same.body.comments.length, 1);
	for (const headers of [
		{},
		{ "Sec-Fetch-Site": "cross-site" },
		{ "Sec-Fetch-Site": "same-site" },
		{ Origin: "https://elsewhere.test", "Sec-Fetch-Site": "same-origin" },
	])
		assert.equal(
			(await readNotes(slug, key, headers)).status,
			403,
			JSON.stringify(headers),
		);
	const form = new FormData();
	form.set("anchor", "general");
	form.set("text", "x");
	const { body, type } = await multipart(form);
	const posted = await request(`/api/v1/spaces/${slug}/comments`, {
		method: "POST",
		headers: {
			"Sec-Fetch-Site": "same-origin",
			"CF-Connecting-IP": freshIp(),
			Authorization: `Bearer ${answerToken(key)}`,
			"Content-Type": type,
		},
		body,
	});
	assert.equal(posted.status, 403, "a POST still needs its Origin");
});

test("space-publish: a film of several 8 MiB parts publishes with captions, and the link stays", async () => {
	const { slug, key } = await newSpace();
	const big = film("big", 8 * 1024 * 1024 + 4321);
	const vtt = "WEBVTT\n\n00:00.000 --> 00:01.000\nHi\n";
	const v1 = await publishSpaceFilm(api, slug, big, { captions: vtt });
	assert.equal(v1.version, 1);
	assert.equal(v1.link, `${ORIGIN}/${slug}`);
	assert.equal(v1.captionsError, undefined);
	const across = await keyed(slug, key, "media/1", {
		headers: { Range: `bytes=${8 * 1024 * 1024 - 5}-${8 * 1024 * 1024 + 4}` },
	});
	assert.equal(across.status, 206);
	assert.deepEqual(
		new Uint8Array(await across.arrayBuffer()),
		big.subarray(8 * 1024 * 1024 - 5, 8 * 1024 * 1024 + 5),
	);
	assert.equal(await (await keyed(slug, key, "captions/1")).text(), vtt);
	const v2 = await publishSpaceFilm(api, slug, film("two"));
	assert.equal(v2.version, 2);
	assert.equal(v2.link, v1.link);
	await assert.rejects(
		publishSpaceFilm(api, slug, film("x"), { captions: "not vtt" }),
		/WebVTT/,
	);
	assert.equal((await api(`/api/v1/spaces/${slug}`)).current, 2);
});

test("space-publish: a failed part removes the half-made version", async () => {
	const { slug } = await newSpace();
	let seen;
	const failing = async (path, init) => {
		if (path.endsWith("/parts/2")) {
			seen = path.split("/")[4];
			const error = new Error("400 Incorrect part size.");
			error.status = 400;
			throw error;
		}
		return api(path, init);
	};
	await assert.rejects(
		publishSpaceFilm(failing, slug, film("big", 8 * 1024 * 1024 + 10)),
		/Incorrect part size/,
	);
	assert.ok(seen);
	const view = await api(`/api/v1/spaces/${slug}`);
	assert.equal(view.current, null);
	assert.equal(
		(
			await request(`/api/v1/shares/${seen}/complete`, {
				method: "POST",
				headers: ownerHeaders,
				body: "{}",
			})
		).status,
		404,
	);
});

test("comments --space: every page of a space's notes, in any state", async () => {
	const { slug, key } = await newSpace();
	await publishFilm(slug, film("one"));
	for (let i = 0; i < 45; i += 1)
		assert.equal(
			(
				await note(slug, key, {
					anchor: `v:1 t:${i}.00`,
					text: `note ${i}`,
				})
			).status,
			201,
		);
	const other = await newSpace();
	await publishFilm(other.slug, film("other"));
	await note(other.slug, other.key, { anchor: "general", text: "elsewhere" });
	const all = await allComments(api, { space: slug, state: "all" });
	assert.equal(all.comments.length, 45);
	assert.equal(new Set(all.comments.map((each) => each.id)).size, 45);
	assert.ok(all.comments.every((each) => each.space === slug));
	const pending = await allComments(api, { space: slug });
	assert.equal(pending.comments.length, 45);
	await assert.rejects(
		allComments(api, { space: slug, share: "x" }),
		/not both/,
	);
});

test("space-publish: a film read from disk part by part; a lost complete reply is retried, never deleted", async () => {
	const { slug, key } = await newSpace();
	const dir = mkdtempSync(join(tmpdir(), "film-test-"));
	try {
		const bytes = film("disk", 2 * 8 * 1024 * 1024);
		const path = join(dir, "cut.mp4");
		writeFileSync(path, bytes);
		const source = filmFile(path);
		let completes = 0;
		let throttled = 0;
		const flaky = async (path, init) => {
			if (path.endsWith("/parts/2") && throttled === 0) {
				throttled += 1;
				const error = new Error("429 Too many requests.");
				error.status = 429;
				throw error;
			}
			if (path.endsWith("/complete")) {
				completes += 1;
				const body = await api(path, init);
				if (completes === 1) throw new Error("fetch failed");
				return body;
			}
			return api(path, init);
		};
		const v1 = await publishSpaceFilm(flaky, slug, source, { wait: 1 });
		source.close();
		assert.equal(completes, 2);
		assert.equal(throttled, 1);
		assert.equal(v1.version, 1);
		const whole = await keyed(slug, key, "media/1");
		assert.deepEqual(new Uint8Array(await whole.arrayBuffer()), bytes);

		const down = async (path, init) => {
			if (path.endsWith("/complete")) {
				await api(path, init);
				const error = new Error("503 Unavailable");
				error.status = 503;
				throw error;
			}
			return api(path, init);
		};
		await assert.rejects(
			publishSpaceFilm(down, slug, film("two"), { wait: 1 }),
			/may have been published anyway/,
		);
		assert.equal(
			(await api(`/api/v1/spaces/${slug}`)).current,
			2,
			"the version that went live is kept",
		);
		assert.equal((await keyed(slug, key, "media/2")).status, 200);
		await assert.rejects(
			publishSpaceFilm(api, slug, new Uint8Array(0)),
			/empty/,
		);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
});
