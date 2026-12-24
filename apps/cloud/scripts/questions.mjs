#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import {
	closeSync,
	fstatSync,
	mkdirSync,
	openSync,
	readFileSync,
	readSync,
	realpathSync,
	rmSync,
	statSync,
	writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { BRAND_IDS, checkBrand, DEFAULT_BRAND, pageBrand } from "./brands.mjs";
import {
	parseNotify,
	relayComments,
	relayFeedback,
	relayReplies,
} from "./notes-relay.mjs";
import { binding, render } from "./questions-page.mjs";
import { relay, specFromAsks, zmCli } from "./relay.mjs";

const USAGE = `Usage: questions.mjs <command> [options]
  share <spec.json> [--days 1-30] [--title text] [--brand id]   build the page and share it;
      prints the link
  ask-page <ask id>... [--title text] [--intro text] [--html-file f] [--days 1-30] [--brand id]
      [--out spec.json]
      build the page from open zm asks held for a contact and share it (--out: write the spec only)
  share-page <page.html> [--spec questions.json] [--work-item ID --contact name [--project slug]]
      [--days 1-30] [--title text] [--description text] [--card preview.png] [--brand id]
      share a page you built; questions bind its zm asks, a work item takes its comments
  space-create <slug> --title text [--description text] [--preview card.png] [--work-item ID
      --contact name [--project slug]] [--days 1-30, default 30] [--brand id]
      make a review space; prints its link with the key; its brand cannot be changed later
  space-publish <slug> <page.html> [--title text] [--description text] [--preview card.png]
      [--spec questions.json] [--work-item ID --contact name [--project slug]]
      publish the page as the space's new version
  space-publish <slug> <film.mp4> [--captions film.vtt] [--title text] [--preview card.png]
      [--work-item ID --contact name [--project slug]]
      publish the film as the space's new version (a space holds pages or films, not both)
      (a space's title, description and preview PNG are its link preview, public to anyone with
      the link's path; they stay across versions until replaced)
  space-reader <slug> --name text   a link of the reader's own; their comments carry their name
  space-reader-revoke <slug> <reader id>   end one reader's link
  space-show <slug>   the space, its versions and readers (JSON)
  space-revoke <slug>   end the space and every link to it
  reply <slug> <comment id> <text>   answer a relayed space comment directly, without zm
  relay [--share ID] [--dry-run] [--reply-from machine,...] [--notify-item ID --notify human:NAME,...]
      record each pending answer in zm as the contact's, then each
      pending comment on its work item and, without --share, each pending feedback report on
      its site's work item or mailbox (voice transcribed), marking each recorded; then post
      each REPLY [space comment SLUG/ID]: zm comment back to its space comment as Addressed
      (only from this machine's zm sessions, or the machines --reply-from names);
      --notify also sends each new comment bound to the work item --notify-item names to those
      people as a zm report in plain words. Only one relay runs at a time.
  comments [--share ID | --space SLUG] [--state pending|recorded|addressed|all]
      comments in that state, every page (JSON; default pending: waiting to be relayed)
  pending [--share ID] [--state pending|recorded|all]   answers waiting to be recorded (JSON)
  recorded <share id> <ask id> <revision>   mark one answer recorded
  revoke <share id>   end the link (answers already given stay readable to the owner)
Brands: --brand is one of ${BRAND_IDS.join(", ")}. Without it, share, ask-page, share-page and
space-create use the brand of the zm project the asks or work item belong to, or --project names,
and stop when that gives no single brand. A page with none of these wears ${BRAND_IDS[0]}.
Options: --host https://server (default: the sharing config). The owner credential
comes from CAP_UX_UPLOAD_TOKEN or the macOS keychain entry the app saves.`;

const FLAGS = new Set(["--dry-run"]);
// Every option the usage names. An unknown one would swallow the word after it,
// such as an ask id, and share a page without it.
const OPTIONS = new Set(USAGE.match(/--[a-z][a-z-]*/g));

export function options(args) {
	const positional = [];
	const named = {};
	for (let i = 0; i < args.length; i += 1) {
		if (FLAGS.has(args[i])) named[args[i].slice(2)] = true;
		else if (args[i].startsWith("--")) {
			if (!OPTIONS.has(args[i]))
				throw new Error(
					`There is no option ${args[i]}. Write an option and its value as two words; questions.mjs with no command lists them.`,
				);
			const value = args[i + 1];
			if (!value || value.startsWith("--"))
				throw new Error(`${args[i]} needs a value.`);
			named[args[i].slice(2)] = value;
			i += 1;
		} else positional.push(args[i]);
	}
	return { positional, named };
}

export function host(named = {}) {
	const configured =
		named.host ??
		process.env.WORM_SHARE_HOST ??
		JSON.parse(
			readFileSync(
				process.env.CAP_UX_SHARING_CONFIG ??
					join(homedir(), ".config/cap-ux/sharing.json"),
				"utf8",
			),
		).endpoint;
	const url = new URL(configured);
	if (
		url.protocol !== "https:" &&
		!["localhost", "127.0.0.1"].includes(url.hostname)
	)
		throw new Error("The sharing server must use HTTPS.");
	return url.origin;
}

function credential(origin) {
	if (process.env.CAP_UX_UPLOAD_TOKEN) return process.env.CAP_UX_UPLOAD_TOKEN;
	return execFileSync(
		"security",
		[
			"find-generic-password",
			"-s",
			"com.cantrell.cap-ux.sharing",
			"-a",
			origin,
			"-w",
		],
		{ encoding: "utf8" },
	).trim();
}

export function client(origin) {
	const token = credential(origin);
	return async (path, init = {}) => {
		const response = await fetch(`${origin}${path}`, {
			...init,
			redirect: "error",
			headers: {
				Authorization: `Bearer ${token}`,
				...(init.body && typeof init.body === "string"
					? { "Content-Type": "application/json" }
					: {}),
				...init.headers,
			},
		});
		if (init.raw && response.ok) return response.arrayBuffer();
		const body = response.status === 204 ? {} : await response.json();
		if (!response.ok) {
			const error = new Error(
				`${init.method ?? "GET"} ${path}: ${response.status} ${body.error ?? ""}`.trim(),
			);
			error.status = response.status;
			error.body = body;
			throw error;
		}
		return body;
	};
}

export function sharePage(api, origin, spec, { days = 1, title, brand } = {}) {
	return shareHtml(api, origin, new TextEncoder().encode(render(spec)), {
		days,
		title: title ?? "Questions",
		questions: binding(spec),
		brand,
	});
}

export async function shareHtml(
	api,
	origin,
	html,
	{
		days = 1,
		title = "Page",
		description,
		questions,
		comments,
		card,
		space,
		brand,
	} = {},
) {
	const created = await api("/api/v1/shares", {
		method: "POST",
		body: JSON.stringify({
			title,
			contentType: "text/html",
			size: html.length,
			expiresInDays: Number(days),
			...(description ? { description } : {}),
			...(questions?.length ? { questions } : {}),
			...(comments ? { comments } : {}),
			...(space ? { space } : {}),
			...(brand ? { brand } : {}),
		}),
	});
	let completed;
	try {
		if (card)
			await api(`/api/v1/shares/${created.id}/card`, {
				method: "PUT",
				body: card,
				headers: { "Content-Type": "image/png" },
			});
		const part = await api(`/api/v1/shares/${created.id}/parts/1`, {
			method: "PUT",
			body: html,
			headers: { "Content-Type": "application/octet-stream" },
		});
		completed = await api(`/api/v1/shares/${created.id}/complete`, {
			method: "POST",
			body: JSON.stringify({ parts: [part] }),
		});
	} catch (error) {
		await api(`/api/v1/shares/${created.id}`, { method: "DELETE" }).catch(
			() => {},
		);
		throw error;
	}
	return {
		id: created.id,
		expiresAt: new Date(
			completed?.expiresAt ?? created.expiresAt,
		).toISOString(),
		link:
			completed?.link ?? created.shareUrl ?? `${origin}${created.sharePath}`,
		...(completed?.version ? { version: completed.version } : {}),
	};
}

const spacePath = (slug) => `/api/v1/spaces/${encodeURIComponent(slug)}`;

const PNG_SIGNATURE = Buffer.from("89504e470d0a1a0a", "hex");

function checkPreview(png) {
	if (png.length > 1024 * 1024 || !PNG_SIGNATURE.equals(png.subarray(0, 8)))
		throw new Error("A preview image must be a PNG of at most 1 MiB.");
}

const putSpacePreview = (api, slug, png) =>
	api(`${spacePath(slug)}/card`, {
		method: "PUT",
		body: png,
		headers: { "Content-Type": "image/png" },
	});

export async function createSpace(
	api,
	{ slug, title, description, days, comments, preview, brand },
) {
	if (preview) checkPreview(preview);
	const space = await api("/api/v1/spaces", {
		method: "POST",
		body: JSON.stringify({
			slug,
			title,
			...(description ? { description } : {}),
			...(days ? { expiresInDays: Number(days) } : {}),
			...(comments ? { comments } : {}),
			...(brand ? { brand } : {}),
		}),
	});
	if (!preview) return space;
	// The key is shown only once, so a failed image upload must not lose it.
	try {
		await putSpacePreview(api, slug, preview);
	} catch (error) {
		return { ...space, previewError: error.message };
	}
	return space;
}

export async function publishSpace(api, origin, slug, html, options = {}) {
	const { preview, ...rest } = options;
	if (preview) checkPreview(preview);
	const space = await api(spacePath(slug));
	const shared = await shareHtml(api, origin, html, {
		...rest,
		title: rest.title ?? space.title,
		description: rest.description ?? space.description ?? undefined,
		days: space.days,
		card: undefined,
		space: slug,
	});
	// The image is public at once, so it changes only after its page is live.
	if (!preview) return shared;
	try {
		await putSpacePreview(api, slug, preview);
	} catch (error) {
		return { ...shared, previewError: error.message };
	}
	return shared;
}

const FILM_PART = 8 * 1024 * 1024;
const TRIES = 3;
const RETRY = new Set([408, 429]);

const retryable = (error) =>
	!error.status || error.status >= 500 || RETRY.has(error.status);

async function retried(call, wait = 1000) {
	for (let attempt = 1; ; attempt += 1) {
		try {
			return await call();
		} catch (error) {
			if (attempt >= TRIES || !retryable(error)) throw error;
			await new Promise((done) => setTimeout(done, wait * attempt));
		}
	}
}

// A film is read one part at a time, so its size is bounded by the server
// (20 GiB), not by memory or Node's 2 GiB Buffer limit.
export function filmFile(path) {
	const fd = openSync(path, "r");
	return {
		size: fstatSync(fd).size,
		read(offset, length) {
			const bytes = Buffer.alloc(length);
			let done = 0;
			while (done < length) {
				const got = readSync(fd, bytes, done, length - done, offset + done);
				if (!got) throw new Error("The film changed while it was read.");
				done += got;
			}
			return bytes;
		},
		close: () => closeSync(fd),
	};
}

const bytesFilm = (bytes) => ({
	size: bytes.length,
	read: (offset, length) => bytes.subarray(offset, offset + length),
});

// Captions and the preview image are set after the version is live; a failure
// there is reported and leaves the film published.
export async function publishSpaceFilm(api, slug, input, options = {}) {
	const { captions, preview, title, comments, wait } = options;
	const film =
		Buffer.isBuffer(input) || input instanceof Uint8Array
			? bytesFilm(input)
			: input;
	if (!film.size) throw new Error("The film file is empty.");
	if (preview) checkPreview(preview);
	if (captions && !/^\uFEFF?WEBVTT(?:[ \t\r\n]|$)/.test(captions))
		throw new Error("Captions must be a WebVTT file.");
	const space = await api(spacePath(slug));
	const created = await api("/api/v1/shares", {
		method: "POST",
		body: JSON.stringify({
			title: title ?? space.title,
			contentType: "video/mp4",
			size: film.size,
			expiresInDays: space.days,
			space: slug,
			...(comments ? { comments } : {}),
		}),
	});
	const size = created.partSize ?? FILM_PART;
	const parts = [];
	try {
		for (let offset = 0, number = 1; offset < film.size; number += 1) {
			const bytes = film.read(offset, Math.min(size, film.size - offset));
			const { etag } = await retried(
				() =>
					api(`/api/v1/shares/${created.id}/parts/${number}`, {
						method: "PUT",
						body: bytes,
						headers: { "Content-Type": "application/octet-stream" },
					}),
				wait,
			);
			parts.push({ partNumber: number, etag });
			offset += bytes.length;
		}
	} catch (error) {
		await api(`/api/v1/shares/${created.id}`, { method: "DELETE" }).catch(
			() => {},
		);
		throw error;
	}
	// complete is safe to repeat. A lost reply may mean the version is already
	// live, so only a definite refusal removes the share.
	let completed;
	try {
		completed = await retried(
			() =>
				api(`/api/v1/shares/${created.id}/complete`, {
					method: "POST",
					body: JSON.stringify({ parts }),
				}),
			wait,
		);
	} catch (error) {
		if (retryable(error)) {
			error.message = `${error.message}. The upload may have been published anyway; check with space-show ${slug} before publishing again (share ${created.id}).`;
			throw error;
		}
		await api(`/api/v1/shares/${created.id}`, { method: "DELETE" }).catch(
			() => {},
		);
		throw error;
	}
	const result = {
		id: created.id,
		version: completed.version,
		link: completed.link,
		expiresAt: new Date(completed.expiresAt).toISOString(),
	};
	if (captions)
		try {
			await api(`/api/v1/shares/${created.id}/captions`, {
				method: "PUT",
				body: captions,
				headers: { "Content-Type": "text/vtt; charset=utf-8" },
			});
		} catch (error) {
			result.captionsError = error.message;
		}
	if (preview)
		try {
			await putSpacePreview(api, slug, preview);
		} catch (error) {
			result.previewError = error.message;
		}
	return result;
}

export async function allComments(api, { share, space, state = "pending" }) {
	if (share && space) throw new Error("Give --share or --space, not both.");
	const shareId = space ? (await api(spacePath(space))).id : share;
	const comments = [];
	let after;
	for (;;) {
		const query = new URLSearchParams({ state });
		if (shareId) query.set("share", shareId);
		if (after) query.set("after", after);
		const page = await api(`/api/v1/comments?${query}`);
		comments.push(...page.comments);
		if (!page.more || !page.next) return { comments, more: false, next: null };
		after = page.next;
	}
}

export const spaceReader = (api, slug, name) =>
	api(`${spacePath(slug)}/readers`, {
		method: "POST",
		body: JSON.stringify({ name }),
	});

export async function replyTo(api, slug, commentId, text) {
	const space = await api(spacePath(slug));
	return api(
		`/api/v1/comments/${encodeURIComponent(space.id)}/${encodeURIComponent(commentId)}/reply`,
		{ method: "POST", body: JSON.stringify({ text }) },
	);
}

// Replies count only from these zm machines: --reply-from a,b, or by default
// the machine this relay runs on.
export function replyMachines(zm, list) {
	if (list)
		return new Set(
			list
				.split(",")
				.map((name) => name.trim())
				.filter(Boolean),
		);
	// --json names the machine both inside a zm session and in a background
	// job, where plain whoami prints the person (human:NAME), not a machine.
	const result = zm(["whoami", "--json"]);
	let machine = "";
	try {
		machine = result.ok ? String(JSON.parse(result.output).machine ?? "") : "";
	} catch {}
	if (!machine || /\s/.test(machine))
		throw new Error("zm whoami named no machine; pass --reply-from");
	return new Set([machine]);
}

export function notifyOption(named) {
	if (!!named["notify-item"] !== !!named.notify)
		throw new Error("--notify-item and --notify go together.");
	return named.notify
		? parseNotify(named["notify-item"], named.notify)
		: undefined;
}

function running(pid) {
	try {
		process.kill(pid, 0);
		return true;
	} catch {
		return false;
	}
}

const LOCK_STALE_MS = 60 * 60 * 1000;

// Two relays at once can both post the same comment, and a scheduled run can
// meet one started by hand. The lock holds the running relay's process id. A
// run that died leaves its lock behind, and after a restart its process id can
// belong to something else, so a lock is honoured only while that process can
// be signalled and the lock is under an hour old.
export function takeLock(
	path = join(homedir(), ".config/cap-ux/relay.lock"),
	{ alive = running, now = Date.now } = {},
) {
	mkdirSync(dirname(path), { recursive: true });
	for (let attempt = 0; attempt < 2; attempt += 1) {
		try {
			writeFileSync(path, `${process.pid}\n`, { flag: "wx" });
			return () => rmSync(path, { force: true });
		} catch (error) {
			if (error.code !== "EEXIST") throw error;
			const holder = Number(readFileSync(path, "utf8").trim());
			const fresh = now() - statSync(path).mtimeMs < LOCK_STALE_MS;
			if (fresh && Number.isSafeInteger(holder) && holder > 0 && alive(holder))
				return undefined;
			rmSync(path, { force: true });
		}
	}
	return undefined;
}

function commentBinding(named) {
	if (!!named["work-item"] !== !!named.contact)
		throw new Error("--work-item and --contact go together.");
	return named["work-item"]
		? {
				workItem: named["work-item"],
				contact: named.contact,
				...(named.project ? { project: named.project } : {}),
			}
		: undefined;
}

const brandFor = (named, spec) =>
	pageBrand(zmCli(), {
		brand: named.brand,
		project: named.project,
		workItem: named["work-item"],
		asks: spec ? binding(spec).map(({ askId }) => askId) : [],
	});

export async function pending(api, { share, state = "pending" } = {}) {
	const query = new URLSearchParams({ state });
	if (share) query.set("share", share);
	return api(`/api/v1/answers?${query}`);
}

export function recorded(api, shareId, askId, revision) {
	return api(
		`/api/v1/answers/${encodeURIComponent(shareId)}/${encodeURIComponent(askId)}/recorded`,
		{ method: "POST", body: JSON.stringify({ revision: Number(revision) }) },
	);
}

export function revoke(api, shareId) {
	return api(`/api/v1/shares/${encodeURIComponent(shareId)}`, {
		method: "DELETE",
	});
}

async function main() {
	const [command, ...rest] = process.argv.slice(2);
	const { positional, named } = options(rest);
	if (!command || command === "--help" || command === "-h") {
		console.log(USAGE);
		return;
	}
	if (named.brand !== undefined) {
		if (command === "space-publish")
			throw new Error("A space wears the brand it was made with.");
		checkBrand(named.brand);
	}
	if (command === "ask-page" && named.out) {
		const spec = specFromAsks(zmCli(), positional, {
			...named,
			html: named["html-file"] && readFileSync(named["html-file"], "utf8"),
		});
		writeFileSync(named.out, `${JSON.stringify(spec, null, 2)}\n`);
		console.log(
			`wrote ${named.out}; share it with: questions.mjs share ${named.out}${named.brand ? ` --brand ${named.brand}` : ""}`,
		);
		return;
	}
	const origin = host(named);
	const api = client(origin);
	if (command === "ask-page" && positional.length > 0) {
		const spec = specFromAsks(zmCli(), positional, {
			...named,
			html: named["html-file"] && readFileSync(named["html-file"], "utf8"),
		});
		const brand = brandFor(named, spec);
		const shared = await sharePage(api, origin, spec, { ...named, brand });
		console.log(
			`id: ${shared.id}\nbrand: ${brand}\nexpires: ${shared.expiresAt}\nlink: ${shared.link}`,
		);
	} else if (command === "relay" && positional.length === 0) {
		const zm = zmCli();
		const scope = { share: named.share, dryRun: !!named["dry-run"] };
		const notify = notifyOption(named);
		const release = scope.dryRun ? () => {} : takeLock();
		if (!release) {
			console.log("Another relay is running, so this one did nothing.");
			return;
		}
		let answers;
		let comments;
		let replies;
		let reports;
		try {
			answers = await relay(api, zm, scope);
			comments = await relayComments(api, zm, { ...scope, notify });
			replies = await relayReplies(api, zm, {
				...scope,
				machines: replyMachines(zm, named["reply-from"]),
			});
			reports = named.share
				? undefined
				: await relayFeedback(api, zm, { dryRun: scope.dryRun });
		} finally {
			release();
		}
		console.log(
			`answers: recorded ${answers.recorded}, waiting for a note ${answers.waiting}, skipped ${answers.skipped}, failed ${answers.failed}${answers.more ? "; more are waiting, run it again" : ""}`,
		);
		console.log(
			`comments: recorded ${comments.recorded}, failed ${comments.failed}${comments.more ? "; more are waiting, run it again" : ""}`,
		);
		console.log(
			`replies: addressed ${replies.addressed}, waiting ${replies.waiting}, failed ${replies.failed}${replies.more ? "; more are waiting, run it again" : ""}`,
		);
		if (reports)
			console.log(
				`feedback reports: recorded ${reports.recorded}, failed ${reports.failed}${reports.more ? "; more are waiting, run it again" : ""}`,
			);
		if (answers.failed || comments.failed || replies.failed || reports?.failed)
			process.exitCode = 1;
	} else if (command === "space-create" && positional.length === 1) {
		const comments = commentBinding(named);
		const brand = brandFor(named);
		const space = await createSpace(api, {
			slug: positional[0],
			title: named.title,
			description: named.description,
			days: named.days,
			comments,
			preview: named.preview && readFileSync(named.preview),
			brand,
		});
		if (space.previewError) {
			console.error(
				`The space was made but its preview image was not stored (${space.previewError}). Set it with space-publish --preview.`,
			);
			process.exitCode = 1;
		}
		console.log(
			`space: ${space.slug}\nbrand: ${brand}\nexpires: ${new Date(space.expiresAt).toISOString()}\nlink: ${space.url}\nThe key after # is shown only now; keep the link private.`,
		);
	} else if (
		command === "space-publish" &&
		positional.length === 2 &&
		/\.mp4$/i.test(positional[1])
	) {
		if (named.spec || named.description)
			throw new Error("A film takes no --spec or --description.");
		const film = filmFile(positional[1]);
		let shared;
		try {
			shared = await publishSpaceFilm(api, positional[0], film, {
				title: named.title,
				captions: named.captions && readFileSync(named.captions, "utf8"),
				preview: named.preview && readFileSync(named.preview),
				comments: commentBinding(named),
			});
		} finally {
			film.close();
		}
		for (const [what, error] of [
			["captions", shared.captionsError],
			["preview image", shared.previewError],
		])
			if (error) {
				console.error(
					`The film is live but storing its ${what} failed (${error}).`,
				);
				process.exitCode = 1;
			}
		console.log(
			`version: ${shared.version}\nshare: ${shared.id}\nexpires: ${shared.expiresAt}\nlink: ${shared.link} (open it with the key you were given)`,
		);
	} else if (command === "space-publish" && positional.length === 2) {
		if (named.captions) throw new Error("--captions is for a film (.mp4).");
		const spec = named.spec && JSON.parse(readFileSync(named.spec, "utf8"));
		const comments = commentBinding(named);
		const wears = (await api(spacePath(positional[0]))).brand ?? DEFAULT_BRAND;
		const shared = await publishSpace(
			api,
			origin,
			positional[0],
			readFileSync(positional[1]),
			{
				title: named.title,
				description: named.description,
				preview: named.preview && readFileSync(named.preview),
				...(spec ? { questions: binding(spec) } : {}),
				...(comments ? { comments } : {}),
			},
		);
		if (shared.previewError) {
			console.error(
				`The version is live but its preview image was not stored (${shared.previewError}).`,
			);
			process.exitCode = 1;
		}
		console.log(
			`version: ${shared.version}\nbrand: ${wears}\nexpires: ${shared.expiresAt}\nlink: ${shared.link} (open it with the key you were given)`,
		);
		if (wears === DEFAULT_BRAND && (spec || comments))
			console.error(
				`Readers of this space see the ${wears} name, and a space's brand cannot change. For another product's, make a new space with --brand.`,
			);
	} else if (command === "space-reader" && positional.length === 1) {
		if (!named.name) throw new Error("--name is required.");
		const reader = await spaceReader(api, positional[0], named.name);
		console.log(`reader: ${reader.id}\nlink: ${reader.url}`);
	} else if (command === "space-reader-revoke" && positional.length === 2) {
		await api(
			`${spacePath(positional[0])}/readers/${encodeURIComponent(positional[1])}`,
			{ method: "DELETE" },
		);
		console.log("revoked");
	} else if (command === "space-show" && positional.length === 1)
		console.log(JSON.stringify(await api(spacePath(positional[0])), null, 2));
	else if (command === "space-revoke" && positional.length === 1) {
		await api(spacePath(positional[0]), { method: "DELETE" });
		console.log("revoked");
	} else if (command === "reply" && positional.length === 3) {
		const comment = await replyTo(api, ...positional);
		console.log(`addressed: ${comment.id}`);
	} else if (command === "share-page" && positional.length === 1) {
		const spec = named.spec && JSON.parse(readFileSync(named.spec, "utf8"));
		commentBinding(named);
		const brand = brandFor(named, spec);
		const shared = await shareHtml(api, origin, readFileSync(positional[0]), {
			days: named.days ?? 1,
			title: named.title,
			description: named.description,
			card: named.card && readFileSync(named.card),
			brand,
			...(spec ? { questions: binding(spec) } : {}),
			...(named["work-item"]
				? {
						comments: {
							workItem: named["work-item"],
							contact: named.contact,
							...(named.project ? { project: named.project } : {}),
						},
					}
				: {}),
		});
		console.log(
			`id: ${shared.id}\nbrand: ${brand}\nexpires: ${shared.expiresAt}\nlink: ${shared.link}`,
		);
	} else if (command === "comments" && positional.length === 0) {
		console.log(
			JSON.stringify(
				await allComments(api, {
					share: named.share,
					space: named.space,
					state: named.state ?? "pending",
				}),
				null,
				2,
			),
		);
	} else if (command === "share" && positional.length === 1) {
		const spec = JSON.parse(readFileSync(positional[0], "utf8"));
		const brand = brandFor(named, spec);
		const shared = await sharePage(api, origin, spec, { ...named, brand });
		console.log(
			`id: ${shared.id}\nbrand: ${brand}\nexpires: ${shared.expiresAt}\nlink: ${shared.link}`,
		);
	} else if (command === "pending" && positional.length === 0)
		console.log(JSON.stringify(await pending(api, named), null, 2));
	else if (command === "recorded" && positional.length === 3)
		console.log(JSON.stringify(await recorded(api, ...positional), null, 2));
	else if (command === "revoke" && positional.length === 1) {
		await revoke(api, positional[0]);
		console.log("revoked");
	} else {
		console.error(USAGE);
		process.exit(2);
	}
}

if (fileURLToPath(import.meta.url) === realpathSync(process.argv[1] ?? ""))
	main().catch((error) => {
		console.error(error.message);
		process.exit(1);
	});
