import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { after, before, test } from "node:test";
import { convertV4MiniflareOptions, Miniflare } from "miniflare";
import { createSpace, publishSpace } from "../scripts/questions.mjs";
import { relay } from "../scripts/relay.mjs";

const owner = "synthetic-owner-token-with-at-least-32-bytes";
const publisher = "synthetic-publish-token-with-at-least-32-bytes";
const program = "synthetic-program-token-with-at-least-32-bytes";
const unknown = "synthetic-unknown-token-with-at-least-32-bytes";
const ORIGIN = "https://sharing.test";
const ASK_ONE = "01SYNTHETICASK00000000000A";
const ASK_TWO = "01SYNTHETICASK00000000000B";
const ASK_OLD = "01SYNTHETICASK00000000000C";
const PERSON = { name: "Synthetic Chief", ref: "user_synthetic-1" };
const RECORDED =
	"This answer has already been recorded and can no longer change.";
const DIFFERENT =
	"We already received a different answer to this question, so this one was not saved. Reload the page to see it.";
const encoder = new TextEncoder();
const runtimes = [];
let nextSlug = 1;
let nextIp = 1;
const freshIp = () => `203.0.113.${nextIp++}`;

// Passes straight through, unless a test asks for a later clock or slow storage.
const WRAPPER = `import worker from "./worker.js";
const now = Date.now;
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
export default {
	fetch(request, env, ctx) {
		const asked = request.headers.get("X-Test");
		const { later = 0, get = 0, put = 0 } = asked ? JSON.parse(asked) : {};
		Date.now = () => now() + later;
		if (!get && !put) return worker.fetch(request, env, ctx);
		const MEDIA = {
			head: (...args) => env.MEDIA.head(...args),
			async get(...args) {
				const object = await env.MEDIA.get(...args);
				await wait(get);
				return object;
			},
			async put(...args) {
				await wait(put);
				return env.MEDIA.put(...args);
			},
		};
		return worker.fetch(request, { ...env, MEDIA }, ctx);
	},
};`;

function worker(bindings, ratelimits = {}) {
	const runtime = new Miniflare(
		convertV4MiniflareOptions({
			name: `program-door-test-${runtimes.length}`,
			modules: [
				{ type: "ESModule", path: "wrapper.js", contents: WRAPPER },
				{
					type: "ESModule",
					path: "worker.js",
					contents: readFileSync(
						new URL("../dist/index.js", import.meta.url),
						"utf8",
					),
				},
			],
			compatibilityDate: "2026-10-25",
			r2Buckets: ["MEDIA"],
			ratelimits,
			bindings,
		}),
	);
	runtimes.push(runtime);
	return runtime;
}

let runtime;
before(() => {
	runtime = worker({
		UPLOAD_TOKEN: owner,
		PUBLISH_TOKEN: publisher,
		PROGRAM_TOKEN: program,
	});
});
after(async () => {
	for (const each of runtimes) await each.dispose();
});

const call = (path, token, init = {}, on = runtime) =>
	on.dispatchFetch(`${ORIGIN}${path}`, {
		redirect: "manual",
		...init,
		headers: {
			...(token ? { Authorization: `Bearer ${token}` } : {}),
			"CF-Connecting-IP": freshIp(),
			...init.headers,
		},
	});

const api = async (path, init = {}) => {
	const response = await call(path, owner, init);
	const body = response.status === 204 ? {} : await response.json();
	if (!response.ok) throw new Error(`${response.status} ${body.error}`);
	return body;
};

const answerToken = (key) =>
	createHash("sha256").update(`share-answer/1:${key}`).digest("hex");

const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const page = (text) =>
	encoder.encode(`<!doctype html><title>x</title><p>${text}</p>`);

const question = (askId, extra = {}) => ({
	askId,
	question: "Which made-up schedule should the test team use?",
	choices: [
		{ key: "a", label: "Schedule one" },
		{ key: "b", label: "Schedule two" },
	],
	recommended: "b",
	allowText: true,
	...extra,
});
const DECIDED = {
	askId: ASK_OLD,
	question: "Should the synthetic report go out weekly?",
	answer: "Yes",
	note: "Synthetic note",
	by: "our team",
	at: "2026-12-20T10:00:00.000Z",
};
const WAITING = {
	askId: "01SYNTHETICASK00000000000D",
	question: "Which synthetic clinic closes first?",
	note: "Synthetic reason",
	at: "2026-12-21T10:00:00.000Z",
};
const setOf = (programRefs, extra = {}) => ({
	questions: [question(ASK_ONE), question(ASK_TWO, { allowText: false })],
	decided: [DECIDED],
	programRefs,
	...extra,
});

const put = (slug, body, token = owner) =>
	call(`/api/v1/spaces/${slug}/questions`, token, {
		method: "PUT",
		body: JSON.stringify(body),
	});

async function newSpace(set) {
	const slug = `door-space-${nextSlug++}`;
	const created = await createSpace(api, { slug, title: "Synthetic review" });
	if (set) {
		const response = await put(slug, set);
		assert.equal(response.status, 200, await response.clone().text());
	}
	return { slug, id: created.id, key: created.url.split("#")[1] };
}

const publish = (slug, text, questions) =>
	publishSpace(api, ORIGIN, slug, page(text), {
		title: "Synthetic review",
		...(questions ? { questions } : {}),
	});

const door = (id, token = program, on = runtime) =>
	call(`/api/v1/programs/${id}/answers`, token, {}, on);
const say = (id, body, token = program, on = runtime) =>
	call(
		`/api/v1/programs/${id}/answers`,
		token,
		{
			method: "POST",
			body: typeof body === "string" ? body : JSON.stringify(body),
		},
		on,
	);
const answered = (extra = {}) => ({
	askId: ASK_ONE,
	key: "a",
	by: PERSON,
	revision: 0,
	...extra,
});

const web = (slug, key, body, { ip = freshIp(), agent = "One", ...how } = {}) =>
	call(`/api/v1/spaces/${slug}/answers`, answerToken(key), {
		...(body ? { method: "POST", body: JSON.stringify(body) } : {}),
		headers: {
			Origin: "null",
			"CF-Connecting-IP": ip,
			"User-Agent": agent,
			"X-Test": JSON.stringify(how),
		},
	});

const read = async (response, status = 200) => {
	assert.equal(response.status, status, await response.clone().text());
	return response.json();
};
const raw = async (response) => ({
	status: response.status,
	text: await response.text(),
});
const record = (space, askId, revision) =>
	api(`/api/v1/answers/${space.id}/${askId}/recorded`, {
		method: "POST",
		body: JSON.stringify({ revision }),
	});

async function editSpace(slug, change) {
	const media = await runtime.getR2Bucket("MEDIA");
	const key = `spaces/${slug}.json`;
	const space = await (await media.get(key)).json();
	await media.put(key, JSON.stringify({ ...space, ...change }));
}

test("program door: only the program token opens it", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	await publish(space.slug, "v1");
	await read(await door(id));
	const reader = await api(`/api/v1/spaces/${space.slug}/readers`, {
		method: "POST",
		body: JSON.stringify({ name: "Synthetic reader" }),
	});
	const readerKey = reader.url.split("#")[1];
	const expected = await raw(await door(id, unknown));
	assert.equal(expected.status, 401);
	for (const token of [
		"",
		owner,
		publisher,
		space.key,
		answerToken(space.key),
		readerKey,
		answerToken(readerKey),
		`${program}x`,
	]) {
		assert.deepEqual(await raw(await door(id, token)), expected);
		assert.deepEqual(await raw(await say(id, answered(), token)), expected);
		assert.deepEqual(await raw(await door(randomUUID(), token)), expected);
	}
	assert.deepEqual((await read(await door(id))).answers, []);
});

test("program door: the program token opens no other route", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	const { id: shareId } = await publish(space.slug, "v1");
	await read(await say(id, answered()));
	const at = `/api/v1/spaces/${space.slug}`;
	const json = (method, body) => ({ method, body: JSON.stringify(body) });
	for (const [path, init] of [
		["/api/v1/spaces", json("POST", { slug: "door-made", title: "x" })],
		[at],
		[at, { method: "DELETE" }],
		[`${at}/questions`, json("PUT", setOf([]))],
		[`${at}/questions`],
		[`${at}/card`, { method: "PUT", body: "x" }],
		[`${at}/readers`, json("POST", { name: "x" })],
		[`${at}/versions/1`],
		[`${at}/metadata`],
		[`${at}/page`],
		[`${at}/access`, { method: "POST" }],
		[`${at}/answers`, { headers: { Origin: "null" } }],
		[`${at}/comments`, { headers: { Origin: "null" } }],
		[
			"/api/v1/shares",
			json("POST", {
				title: "x",
				contentType: "text/html",
				size: 10,
				space: space.slug,
			}),
		],
		[`/api/v1/shares/${shareId}`, { method: "DELETE" }],
		[`/api/v1/shares/${shareId}/page`],
		[`/api/v1/shares/${shareId}/metadata`],
		[`/api/v1/shares/${shareId}/answers`, { headers: { Origin: "null" } }],
		["/api/v1/answers"],
		[
			`/api/v1/answers/${space.id}/${ASK_ONE}/recorded`,
			json("POST", { revision: 1 }),
		],
		["/api/v1/comments"],
		["/api/v1/feedback"],
		["/api/v1/recovery"],
	]) {
		const mine = await raw(await call(path, program, init));
		const label = `${init?.method ?? "GET"} ${path}`;
		assert.deepEqual(mine, await raw(await call(path, unknown, init)), label);
		assert.ok([401, 404].includes(mine.status), `${label} ${mine.status}`);
	}
	assert.equal((await read(await door(id))).answers.length, 1);
});

test("program door: a wrong, unlisted, expired or revoked program is one 404", async () => {
	const expected = await raw(await door(randomUUID()));
	assert.equal(expected.status, 404);
	const shut = async (id) => {
		assert.deepEqual(await raw(await door(id)), expected);
		assert.deepEqual(await raw(await say(id, answered())), expected);
		assert.deepEqual(await raw(await say(id, "{not json")), expected);
	};
	await shut("not-a-program");
	await shut("00000000-0000-0000-0000-00000000000g");

	const dropped = randomUUID();
	const kept = randomUUID();
	const space = await newSpace(setOf([dropped, kept]));
	await read(await say(dropped, answered()));
	await read(await put(space.slug, setOf([kept])));
	await shut(dropped);
	assert.equal((await read(await door(kept))).answers.length, 1);
	await read(await put(space.slug, setOf([])));
	await shut(kept);

	const expired = randomUUID();
	const old = await newSpace(setOf([expired]));
	await read(await door(expired));
	await editSpace(old.slug, { expiresAt: Date.now() - 1 });
	await shut(expired);

	const revoked = randomUUID();
	const gone = await newSpace(setOf([revoked]));
	await read(await door(revoked));
	await api(`/api/v1/spaces/${gone.slug}`, { method: "DELETE" });
	await shut(revoked);
});

test("program door: off unless its own token of 32 characters is set", async () => {
	for (const PROGRAM_TOKEN of [undefined, "", "short", owner, publisher]) {
		const other = worker({
			UPLOAD_TOKEN: owner,
			PUBLISH_TOKEN: publisher,
			...(PROGRAM_TOKEN === undefined ? {} : { PROGRAM_TOKEN }),
		});
		for (const token of new Set(["", PROGRAM_TOKEN ?? "", unknown]))
			assert.equal((await door(randomUUID(), token, other)).status, 401);
	}
});

test("program door: only the owner sets questions, and they are checked", async () => {
	const id = randomUUID();
	const space = await newSpace();
	const made = await api("/api/v1/spaces", {
		method: "POST",
		body: JSON.stringify({ slug: "door-other-owner", title: "x" }),
	});
	for (const token of [
		"",
		publisher,
		program,
		unknown,
		space.key,
		answerToken(space.key),
	])
		assert.equal((await put(space.slug, setOf([id]), token)).status, 401);
	assert.equal((await put("door-no-such-space", setOf([id]))).status, 404);
	const long = (length) => "x".repeat(length);
	for (const bad of [
		{},
		{ ...setOf([id]), decided: undefined },
		{ ...setOf([id]), programRefs: undefined },
		setOf(["nope"]),
		setOf([7]),
		setOf(Array.from({ length: 21 }, () => randomUUID())),
		setOf([id], { questions: [question(ASK_ONE), question(ASK_ONE)] }),
		setOf([id], { questions: [question("../etc")] }),
		setOf([id], { questions: [question(ASK_ONE, { question: long(2001) })] }),
		setOf([id], { questions: [question(ASK_ONE, { question: " " })] }),
		setOf([id], { questions: [question(ASK_ONE, { question: "a\u202eb" })] }),
		setOf([id], { questions: [question(ASK_ONE, { recommended: "c" })] }),
		setOf([id], { questions: [question(ASK_ONE, { choices: ["a", "b"] })] }),
		setOf([id], { questions: [null] }),
		setOf([id], { questions: "x" }),
		setOf([id], { questions: [question(ASK_ONE, { allowText: undefined })] }),
		setOf([id], {
			questions: [
				question(ASK_ONE, {
					choices: [
						{ key: "a", label: long(401) },
						{ key: "b", label: "x" },
					],
				}),
			],
		}),
		setOf([id], {
			questions: Array.from({ length: 21 }, (_, i) => question(`ASK${i}`)),
		}),
		setOf([id], {
			decided: Array.from({ length: 41 }, (_, i) => ({
				...DECIDED,
				askId: `ASK${i}`,
			})),
		}),
		setOf([id], { decided: [{ ...DECIDED, askId: ASK_ONE }] }),
		setOf([id], { decided: [{ ...DECIDED, by: "Synthetic Person" }] }),
		setOf([id], { decided: [{ ...DECIDED, at: "yesterday-ish" }] }),
		setOf([id], { decided: [{ ...DECIDED, answer: "" }] }),
		setOf([id], { decided: [{ ...DECIDED, answer: long(401) }] }),
		setOf([id], { decided: [{ ...DECIDED, note: long(4001) }] }),
		...[
			null,
			"x",
			{},
			[null],
			Array.from({ length: 21 }, (_, i) => ({ ...WAITING, askId: `ASK${i}` })),
			[WAITING, WAITING],
			[{ ...WAITING, askId: ASK_ONE }],
			[{ ...WAITING, askId: ASK_OLD }],
			[{ ...WAITING, askId: "../etc" }],
			[{ ...WAITING, askId: 7 }],
			[{ ...WAITING, question: undefined }],
			[{ ...WAITING, question: " " }],
			[{ ...WAITING, question: long(2001) }],
			[{ ...WAITING, question: "a\u202eb" }],
			[{ ...WAITING, note: "" }],
			[{ ...WAITING, note: null }],
			[{ ...WAITING, note: long(4001) }],
			[{ ...WAITING, at: "yesterday-ish" }],
			[{ ...WAITING, at: "2026-12-21" }],
			[{ ...WAITING, at: 1766311200000 }],
		].map((waiting) => setOf([id], { waiting })),
	])
		assert.equal(
			(await put(space.slug, bad)).status,
			400,
			JSON.stringify(bad).slice(0, 200),
		);
	assert.equal((await door(id)).status, 404);

	assert.equal(
		(
			await call(`/api/v1/spaces/${space.slug}/questions`, owner, {
				method: "PUT",
				body: " ".repeat(1024 * 1024 + 1),
			})
		).status,
		413,
	);

	const full = setOf([id.toUpperCase(), id], {
		questions: Array.from({ length: 20 }, (_, i) =>
			question(`ASK${i}`, { question: "é".repeat(2000), why: "private" }),
		),
	});
	const stored = await read(await put(space.slug, full));
	assert.deepEqual(stored.programRefs, [id]);
	const shown = await read(await door(id));
	assert.equal(shown.questions.length, 20);
	assert.equal(shown.questions[0].question.length, 2000);
	assert.equal("why" in shown.questions[0], false);

	const taken = await put(made.slug, setOf([randomUUID(), id]));
	assert.equal(taken.status, 409);
	await read(await put(space.slug, setOf([])));
	await read(await put(made.slug, setOf([id])));
	assert.equal((await put(space.slug, setOf([id]))).status, 409);
	await editSpace(made.slug, { expiresAt: Date.now() - 1 });
	await read(await put(space.slug, setOf([id])));
	await read(await door(id));
	assert.deepEqual((await api(`/api/v1/spaces/${space.slug}`)).programRefs, [
		id,
	]);
});

test("program door: reads its own program's set and answers only", async () => {
	const [one, two] = [randomUUID(), randomUUID()];
	await newSpace(setOf([one]));
	await newSpace(setOf([two], { questions: [question(ASK_ONE)] }));
	const saved = await read(await say(one, answered({ text: " Both\r\nok " })));
	assert.deepEqual(saved, {
		askId: ASK_ONE,
		key: "a",
		text: "Both\nok",
		revision: 1,
		answeredAt: saved.answeredAt,
		recorded: false,
		by: PERSON,
	});
	const response = await door(one);
	assert.match(response.headers.get("Cache-Control"), /no-store/);
	assert.deepEqual(await read(response), {
		questions: setOf([]).questions,
		decided: [DECIDED],
		waiting: [],
		answers: [saved],
	});
	const other = await read(await door(two.toUpperCase()));
	assert.equal(other.questions.length, 1);
	assert.deepEqual(other.answers, []);
});

test("program door: a bad answer is 400 and stores nothing", async () => {
	const id = randomUUID();
	await newSpace(setOf([id]));
	for (const bad of [
		"{not json",
		"[]",
		answered({ key: "c" }),
		answered({ key: 1 }),
		answered({ key: null }),
		answered({ text: "é".repeat(1001) }),
		answered({ text: "x".repeat(20000) }),
		answered({ text: "a\u202eb" }),
		answered({ askId: ASK_TWO, text: "no text here" }),
		answered({ askId: undefined }),
		answered({ revision: undefined }),
		answered({ revision: -1 }),
		answered({ revision: "0" }),
		answered({ by: undefined }),
		answered({ by: { name: "Synthetic Chief" } }),
		answered({ by: { ...PERSON, name: "x".repeat(81) } }),
		answered({ by: { ...PERSON, name: "two\nlines" } }),
		...["\u200b", "\u3164\u2800", " \ud800 ", "\u0301"].map((name) =>
			answered({ by: { ...PERSON, name } }),
		),
		answered({ by: { ...PERSON, ref: "x".repeat(65) } }),
		answered({ by: { ...PERSON, ref: "a b" } }),
	])
		assert.equal(
			(await say(id, bad)).status,
			400,
			JSON.stringify(bad).slice(0, 200),
		);
	assert.deepEqual((await read(await door(id))).answers, []);
	assert.equal(
		(
			await call(`/api/v1/programs/${id}/answers`, program, {
				method: "DELETE",
			})
		).status,
		405,
	);
	for (const [revision, name] of ["李", "नेहा", "Zoë \u200d", "🙂"].entries()) {
		const by = { ...PERSON, name };
		const body = { askId: ASK_TWO, key: "needs_context", text: "?" };
		const saved = await read(
			await say(id, answered({ ...body, by, revision })),
		);
		assert.deepEqual(saved.by, { ...by, name: name.trim() });
	}
});

test("one slot: the door and the page show and replace each other's answer until it is recorded", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	await publish(space.slug, "v1");
	const first = await read(await say(id, answered()));
	const onPage = await read(await web(space.slug, space.key));
	assert.deepEqual(onPage.answers, [{ ...first, by: { name: PERSON.name } }]);
	assert.deepEqual(onPage.questions, setOf([]).questions);
	assert.deepEqual(onPage.decided, [DECIDED]);
	assert.equal(JSON.stringify(onPage).includes(PERSON.ref), false);
	assert.equal("programRefs" in onPage, false);

	const pick = { askId: ASK_ONE, key: "b" };
	await read(await web(space.slug, space.key, pick), 412);
	const second = await read(
		await web(space.slug, space.key, pick, { later: 5000 }),
	);
	assert.equal(second.revision, 2);
	assert.equal("by" in second, false);
	const seen = await read(await door(id));
	assert.deepEqual(seen.answers, [{ ...second, by: null }]);

	const stale = await read(await say(id, answered({ revision: 1 })), 409);
	assert.equal(stale.code, "changed");
	assert.deepEqual(stale.answer, seen.answers[0]);
	const third = await read(await say(id, answered({ revision: 2 })));
	assert.equal(third.revision, 3);

	const listed = await api(`/api/v1/answers?share=${space.id}`);
	assert.deepEqual(listed.answers[0].by, PERSON);
	await record(space, ASK_ONE, 3);
	const late = await read(await say(id, answered({ revision: 3 })), 409);
	assert.equal(late.code, "recorded");
	assert.deepEqual(late.answer, { ...third, recorded: true });
	assert.deepEqual(
		await read(
			await web(space.slug, space.key, { askId: ASK_ONE, key: "b" }),
			409,
		),
		{ error: DIFFERENT },
	);
	const reader = await api(`/api/v1/spaces/${space.slug}/readers`, {
		method: "POST",
		body: JSON.stringify({ name: "Synthetic reader" }),
	});
	const refused = await raw(await web(space.slug, reader.url.split("#")[1]));
	assert.equal(refused.status, 403);
	assert.equal(refused.text.includes(PERSON.ref), false);
});

test("one slot: of simultaneous saves one wins and the rest are told it changed", async () => {
	const id = randomUUID();
	await newSpace(setOf([id]));
	const results = await Promise.all(
		["a", "b", "a", "b"].map((key) => say(id, answered({ key }))),
	);
	assert.deepEqual(
		results.map((each) => each.status).sort(),
		[200, 409, 409, 409],
	);
	const { answers } = await read(await door(id));
	for (const each of results.filter(({ status }) => status === 409)) {
		const body = await each.json();
		assert.equal(body.code, "changed");
		assert.deepEqual(body.answer, answers[0]);
	}
});

test("a closed question takes no answer from either place", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	const bound = [ASK_ONE, ASK_TWO].map((askId) => ({
		askId,
		choices: ["a", "b"],
		allowText: true,
	}));
	await publish(space.slug, "v1", bound);
	await read(await say(id, answered()));
	await read(
		await put(space.slug, setOf([id], { questions: [question(ASK_TWO)] })),
	);
	const closed = await read(await say(id, answered({ revision: 1 })), 409);
	assert.equal(closed.code, "closed");
	assert.deepEqual((await read(await door(id))).answers, []);
	const refused = await read(
		await web(space.slug, space.key, { askId: ASK_ONE, key: "b" }),
		409,
	);
	assert.doesNotMatch(refused.error, /recorded/);
	const old = await read(await web(space.slug, space.key));
	assert.deepEqual(
		old.answers.map((each) => [each.askId, each.key]),
		[[ASK_ONE, "a"]],
	);

	await record(space, ASK_ONE, 1);
	for (const [key, error] of [
		["a", RECORDED],
		["b", DIFFERENT],
	])
		assert.deepEqual(
			await read(
				await web(space.slug, space.key, { askId: ASK_ONE, key }),
				409,
			),
			{ error },
		);
});

test("one slot: a page never replaces another person's answer before showing it", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	await publish(space.slug, "v1");
	const given = await read(await say(id, answered({ text: "Synthetic note" })));
	const media = await runtime.getR2Bucket("MEDIA");
	const slot = `answers/${space.id}/${ASK_ONE}.json`;
	const before = await media.head(slot);
	const pick = { askId: ASK_ONE, key: "b", text: null };
	const save = (how) => web(space.slug, space.key, pick, how);
	const count = async () =>
		(await media.list({ prefix: `shown/${space.id}/` })).objects.length;

	// Not 409: published pages repeat a 409 by themselves, or lock on one.
	assert.deepEqual(await read(await save(), 412), {
		error:
			"Synthetic Chief already answered this: “Schedule one: Synthetic note”. Yours was not saved. To use yours instead, press Save note.",
	});
	// A save that was already on its way is not somebody choosing again.
	for (let again = 0; again < 3; again += 1)
		assert.equal((await save()).status, 412);
	assert.deepEqual((await read(await door(id))).answers, [given]);
	assert.equal((await media.head(slot)).etag, before.etag);
	assert.equal(await count(), 1);

	// Another browser is shown it too, and that costs the first one nothing.
	assert.equal((await save({ agent: "Two", later: 5000 })).status, 412);
	const mine = await read(await save({ later: 5000 }));
	assert.deepEqual([mine.key, mine.revision], ["b", 2]);
	assert.equal((await read(await door(id))).answers[0].by, null);
	await read(await save({ agent: "Three" }));

	// A newer answer from the app has to be shown again.
	await read(await say(id, answered({ revision: 3 })));
	assert.equal((await save({ later: 5000 })).status, 412);
	await read(await say(id, answered({ key: "b", revision: 4 })));
	assert.equal(await count(), 3);
});

test("one slot: once shown the answer, a page's next save goes in, from any address and at any time", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	await publish(space.slug, "v1");
	const day = 24 * 60 * 60 * 1000;
	for (const [turn, later] of [3000, 60 * 1000, 20 * day].entries()) {
		const revision = turn * 2;
		await read(await say(id, answered({ revision })));
		const pick = { askId: ASK_ONE, key: "b" };
		const save = (how) => web(space.slug, space.key, pick, how);
		assert.equal((await save()).status, 412);
		// Quick taps can all arrive before the message is drawn.
		assert.equal((await save({ later: 2000 })).status, 412);
		assert.equal((await read(await save({ later }))).revision, revision + 2);
	}
});

test("one slot: a refusal says what works on a published page", async () => {
	const id = randomUUID();
	const space = await newSpace(
		setOf([id], { questions: [question(ASK_ONE, { allowText: false })] }),
	);
	await publish(space.slug, "v1");
	await read(await say(id, answered()));
	const pick = { askId: ASK_ONE, key: "b" };
	assert.deepEqual(await read(await web(space.slug, space.key, pick), 412), {
		error:
			"Synthetic Chief already answered this: “Schedule one”. Yours was not saved. To use yours instead, pick another choice, then yours again.",
	});
});

test("two quick saves from one page meet only while one is being written", async () => {
	const space = await newSpace();
	await publish(space.slug, "v1", [
		{ askId: ASK_ONE, choices: ["a", "b"], allowText: true },
	]);
	const save = (key) =>
		web(space.slug, space.key, { askId: ASK_ONE, key }, { get: 400, put: 200 });
	const first = save("a");
	await wait(800);
	const second = save("b");
	assert.equal((await read(await first)).revision, 1);
	assert.equal((await read(await second)).revision, 2);
});

test("a page hears that its answer was recorded only when it was", async () => {
	const space = await newSpace();
	await publish(space.slug, "v1", [
		{ askId: ASK_ONE, choices: ["a", "b"], allowText: true },
	]);
	const save = (body) =>
		web(space.slug, space.key, { askId: ASK_ONE, ...body });
	await read(await save({ key: "a", text: "Synthetic note" }));
	await record(space, ASK_ONE, 1);
	for (const [body, error] of [
		[{ key: "a", text: " Synthetic note " }, RECORDED],
		[{ key: "b", text: "Synthetic note" }, DIFFERENT],
		[{ key: "a", text: null }, DIFFERENT],
		[{ key: null, text: "Synthetic note" }, DIFFERENT],
	])
		assert.deepEqual(await read(await save(body), 409), { error });
	assert.doesNotMatch(DIFFERENT, /recorded/);
});

test("a question joining the set renews its saved answer, and only then", async () => {
	const space = await newSpace();
	await publish(space.slug, "v1", [
		{ askId: ASK_ONE, choices: ["a", "b"], allowText: true },
	]);
	await read(await web(space.slug, space.key, { askId: ASK_ONE, key: "a" }));
	const media = await runtime.getR2Bucket("MEDIA");
	const slot = `answers/${space.id}/${ASK_ONE}.json`;
	const body = await (await media.get(slot)).text();
	const renews = async (set) => {
		const { uploaded } = await media.head(slot);
		await wait(20);
		await read(await put(space.slug, set));
		assert.equal(await (await media.get(slot)).text(), body);
		return (await media.head(slot)).uploaded > uploaded;
	};
	const without = setOf([], { questions: [question(ASK_TWO)] });
	assert.equal(await renews(setOf([])), true);
	assert.equal(await renews(setOf([])), false);
	assert.equal(await renews(without), false);
	assert.equal(await renews(setOf([])), true);
});

test("the page and the door both show the questions waiting on us", async () => {
	const id = randomUUID();
	const space = await newSpace();
	await publish(space.slug, "v1");
	const shown = async () => {
		const onPage = await read(await web(space.slug, space.key));
		const { waiting } = await read(await door(id));
		assert.deepEqual(onPage.waiting, waiting);
		return waiting;
	};
	const { askId, question: asked } = WAITING;
	const bare = { askId: "ASKBARE", question: asked };
	const set = setOf([id], { waiting: [{ ...WAITING, why: "private" }, bare] });
	assert.deepEqual((await read(await put(space.slug, set))).waiting, [
		WAITING,
		bare,
	]);
	assert.deepEqual(await shown(), [WAITING, bare]);
	await publish(space.slug, "v2");
	assert.deepEqual(await shown(), [WAITING, bare]);

	// It takes no answer until it is asked again.
	const pick = { askId, key: "a" };
	assert.equal((await web(space.slug, space.key, pick)).status, 409);
	assert.equal((await say(id, answered({ askId }))).status, 409);

	const full = Array.from({ length: 20 }, (_, i) => ({
		askId: `ASK${i}`,
		question: "é".repeat(2000),
		note: "é".repeat(4000),
	}));
	await read(await put(space.slug, setOf([id], { waiting: full })));
	assert.deepEqual(await shown(), full);

	// A set sent without the list has none waiting.
	await read(await put(space.slug, setOf([id])));
	assert.deepEqual(await shown(), []);
});

test("a set saved before it could say what waits on us still reads and takes answers", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	await publish(space.slug, "v1");
	await editSpace(space.slug, { live: setOf([id]) });
	const saved = await read(await say(id, answered()));
	const set = {
		questions: setOf([]).questions,
		decided: [DECIDED],
		waiting: [],
	};
	assert.deepEqual(await read(await door(id)), { ...set, answers: [saved] });
	assert.deepEqual(await read(await web(space.slug, space.key)), {
		...set,
		answers: [{ ...saved, by: { name: PERSON.name } }],
	});
});

test("publishing keeps the live set and the saved answers", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	await publish(space.slug, "v1");
	await read(await say(id, answered()));
	const before = await read(await door(id));
	const media = await runtime.getR2Bucket("MEDIA");
	const kept = [`programs/${id}.json`, `answers/${space.id}/${ASK_ONE}.json`];
	const uploaded = async (key) => (await media.head(key)).uploaded.getTime();
	const written = await Promise.all(kept.map(uploaded));
	await wait(20);
	assert.equal((await publish(space.slug, "v2")).version, 2);
	assert.deepEqual(await read(await door(id)), before);
	assert.equal(
		(await read(await web(space.slug, space.key))).answers.length,
		1,
	);
	for (const [index, key] of kept.entries())
		assert.ok((await uploaded(key)) > written[index], key);
	assert.equal(
		(await api(`/api/v1/answers?share=${space.id}`)).answers.length,
		1,
	);
	const meta = await read(
		await call(`/api/v1/spaces/${space.slug}/metadata`, space.key),
	);
	assert.equal(meta.questions, true);
});

test("an answer whose question left the set reads back on the page with the words it answered", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	await publish(space.slug, "v1");
	await read(
		await web(space.slug, space.key, { askId: ASK_ONE, key: "b", text: "why" }),
	);
	await read(
		await web(space.slug, space.key, { askId: ASK_TWO, key: "needs_context" }),
	);
	const shown = async () =>
		Object.fromEntries(
			(await read(await web(space.slug, space.key))).answers.map(
				({ askId, answeredAt, ...answer }) => [askId, answer],
			),
		);
	const open = await shown();
	assert.deepEqual(open[ASK_ONE], {
		key: "b",
		text: "why",
		revision: 1,
		recorded: false,
	});
	await record(space, ASK_TWO, 1);
	await read(await put(space.slug, setOf([id], { questions: [] })));
	const { question: asked } = question(ASK_ONE);
	assert.deepEqual(await shown(), {
		[ASK_ONE]: { ...open[ASK_ONE], question: asked, choice: "Schedule two" },
		[ASK_TWO]: { ...open[ASK_TWO], recorded: true, question: asked },
	});
	assert.deepEqual((await read(await door(id))).answers, []);
	const listed = await api(`/api/v1/answers?share=${space.id}`);
	assert.equal("question" in listed.answers[0], false);
});

test("a question keeps its words for as long as it has its ask id", async () => {
	const space = await newSpace(setOf([]));
	await publish(space.slug, "v1");
	await read(await web(space.slug, space.key, { askId: ASK_ONE, key: "a" }));
	const swapped = question(ASK_ONE, {
		choices: [
			{ key: "a", label: "Schedule two" },
			{ key: "b", label: "Schedule one" },
		],
	});
	const reworded = question(ASK_ONE, { question: "Which should it not use?" });
	const others = [question(ASK_TWO, { allowText: false })];
	const refuses = async () => {
		for (const changed of [swapped, reworded]) {
			const set = setOf([], { questions: [changed, ...others] });
			const { error } = await read(await put(space.slug, set), 409);
			assert.match(error, new RegExp(`${ASK_ONE}.*new ask id`));
		}
	};
	await refuses();
	// Gone from the set, its saved answer still goes with the old words.
	await read(await put(space.slug, setOf([], { questions: others })));
	await refuses();
	const same = question(ASK_ONE, { recommended: "a", allowText: false });
	await read(
		await put(space.slug, setOf([], { questions: [same, ...others] })),
	);
});

test("a page read holds an open question's answer however many others the space holds", async () => {
	const space = await newSpace(setOf([]));
	await publish(space.slug, "v1");
	const last = "zzzz-synthetic-ask";
	const set = setOf([], { questions: [question(last)] });
	await read(await put(space.slug, set));
	await read(await web(space.slug, space.key, { askId: last, key: "a" }));
	const media = await runtime.getR2Bucket("MEDIA");
	const { objects } = await media.list({ prefix: `answers/${space.id}/` });
	const body = await (await media.get(objects[0].key)).text();
	for (let at = 0; at < 1000; at += 100)
		await Promise.all(
			Array.from({ length: 100 }, (_, i) =>
				media.put(
					`answers/${space.id}/a${at + i}.json`,
					JSON.stringify({ ...JSON.parse(body), askId: `a${at + i}` }),
				),
			),
		);
	const { answers } = await read(await web(space.slug, space.key));
	assert.ok(answers.some(({ askId }) => askId === last));
});

test("a space with no live set reads and answers exactly as before", async () => {
	const space = await newSpace();
	await publish(space.slug, "v1", [
		{ askId: ASK_ONE, choices: ["a", "b"], allowText: true },
	]);
	assert.equal(
		await (await web(space.slug, space.key)).text(),
		'{"answers":[]}',
	);
	const saved = await (
		await web(space.slug, space.key, { askId: ASK_ONE, key: "a" })
	).text();
	const { answeredAt } = JSON.parse(saved);
	const expected = `{"askId":"${ASK_ONE}","key":"a","text":null,"revision":1,"answeredAt":${answeredAt},"recorded":false}`;
	assert.equal(saved, expected);
	assert.equal(
		await (await web(space.slug, space.key)).text(),
		`{"answers":[${expected}]}`,
	);
	assert.deepEqual(
		await read(
			await web(space.slug, space.key, { askId: ASK_TWO, key: "a" }),
			400,
		),
		{ error: "That question is not part of this page." },
	);
	assert.equal(
		"programRefs" in (await api(`/api/v1/spaces/${space.slug}`)),
		false,
	);
});

test("the relay records an answer given through the door", async () => {
	const id = randomUUID();
	const space = await newSpace(setOf([id]));
	await read(await say(id, answered()));
	const zm = (args) =>
		args[1] === "show"
			? {
					ok: true,
					output: JSON.stringify({ id: args.at(-1), status: "open" }),
				}
			: { ok: true, output: "{}" };
	const summary = await relay(api, zm, {
		share: space.id,
		settleMs: 0,
		log: () => {},
	});
	assert.equal(summary.recorded, 1);
	const { answers } = await read(await door(id));
	assert.equal(answers[0].recorded, true);
	assert.deepEqual(answers[0].by, PERSON);
});

test("program door: too many requests for one program are refused", async () => {
	const limited = worker(
		{ UPLOAD_TOKEN: owner, PROGRAM_TOKEN: program },
		{ PROGRAM_LIMIT: { namespace_id: "7", simple: { limit: 2, period: 60 } } },
	);
	const id = randomUUID();
	const statuses = [];
	for (let i = 0; i < 3; i += 1)
		statuses.push((await door(id, program, limited)).status);
	assert.deepEqual(statuses, [404, 404, 429]);
	assert.equal((await door(randomUUID(), program, limited)).status, 404);
});
