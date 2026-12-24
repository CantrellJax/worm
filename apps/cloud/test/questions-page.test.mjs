import assert from "node:assert/strict";
import { test } from "node:test";
import { JSDOM } from "jsdom";
import { render } from "../scripts/questions-page.mjs";

const TOKEN = "a".repeat(64);
const ask = (askId, extra = {}) => ({
	askId,
	question: `Made-up question ${askId}?`,
	choices: [
		{ key: "a", label: "Yes" },
		{ key: "b", label: "No" },
	],
	allowText: true,
	...extra,
});
const closed = (askId, extra = {}) => ({
	askId,
	question: `Made-up question ${askId}?`,
	answer: "Yes",
	by: "our team",
	at: "2026-12-20T10:00:00.000Z",
	...extra,
});
const saved = (askId, extra = {}) => ({
	askId,
	key: "b",
	text: null,
	revision: 1,
	answeredAt: Date.parse("2026-12-21T10:00:00Z"),
	recorded: false,
	...extra,
});

// The page as a browser runs it, against a server that answers what `server.read` holds.
async function open(t, questions, read) {
	const server = { read, posts: [], post: undefined };
	const reply = (status, body) => ({
		ok: status < 400,
		status,
		json: async () => body,
	});
	const dom = new JSDOM(render({ title: "Synthetic", questions }), {
		url: `https://sharing.test/api/v1/spaces/x/page#answer=${TOKEN}`,
		runScripts: "dangerously",
		pretendToBeVisual: true,
		beforeParse(window) {
			window.TextEncoder = TextEncoder;
			window.fetch = async (_url, { method, body }) => {
				if (method === "GET")
					return server.read
						? reply(200, structuredClone(server.read))
						: reply(503, { error: "Synthetic outage" });
				server.posts.push(JSON.parse(body));
				return reply(...server.post(JSON.parse(body)));
			};
		},
	});
	t.after(() => dom.window.close());
	const { document, Event } = dom.window;
	const settle = () => new Promise((resolve) => setTimeout(resolve, 5));
	await settle();
	const all = (selector, root = document) => [
		...root.querySelectorAll(selector),
	];
	return {
		document,
		server,
		settle,
		card: (askId) => document.querySelector(`#questions [data-ask="${askId}"]`),
		asked: () => all("#questions section").map((s) => s.dataset.ask),
		answered: () =>
			all("#decided section").map((s) => s.textContent.replace(/\s+/g, " ")),
		type(askId, words) {
			const box = this.card(askId).querySelector("textarea");
			box.value = words;
			box.dispatchEvent(new Event("input", { bubbles: true }));
			return box;
		},
		async back() {
			document.dispatchEvent(new Event("visibilitychange"));
			await settle();
		},
	};
}

test("questions page: a live set replaces the built list; a closed question moves to Decided and a new one appears", async (t) => {
	const page = await open(t, [ask("ONE"), ask("TWO")], {
		answers: [saved("TWO")],
		questions: [ask("TWO"), ask("NEW", { question: "<b>New</b>?" })],
		decided: [closed("ONE")],
	});
	assert.deepEqual(page.asked(), ["TWO", "NEW"]);
	assert.match(page.card("NEW").textContent, /2\. <b>New<\/b>\?/);
	assert.equal(page.card("TWO").querySelector("input:checked").value, "b");
	assert.equal(page.answered().length, 1);
	assert.match(page.answered()[0], /question ONE\?.*Yes.*Our team answered/);
	page.server.post = ({ askId, key }) => [200, saved(askId, { key })];
	page.card("NEW").querySelector("input").click();
	await page.settle();
	assert.deepEqual(page.server.posts, [{ askId: "NEW", key: "a" }]);
	assert.match(page.card("NEW").textContent, /Saved/);
});

test("questions page: no live set, or a read that fails, keeps the built list", async (t) => {
	for (const read of [undefined, { answers: [] }]) {
		const page = await open(t, [ask("ONE"), ask("TWO")], read);
		assert.deepEqual(page.asked(), ["ONE", "TWO"]);
		assert.deepEqual(page.answered(), []);
	}
});

test("questions page: a list that changes takes no typed words with it", async (t) => {
	const page = await open(t, [ask("ONE"), ask("TWO")], {
		answers: [],
		questions: [ask("ONE"), ask("TWO")],
		decided: [],
	});
	const one = page.type("ONE", "half a note");
	const two = page.type("TWO", "another");
	page.server.read = {
		answers: [],
		questions: [ask("NEW"), ask("TWO")],
		decided: [closed("ONE")],
	};
	await page.back();
	assert.deepEqual(page.asked(), ["ONE", "NEW", "TWO"]);
	assert.equal(page.card("ONE").querySelector("textarea"), one);
	assert.equal(one.value, "half a note");
	assert.match(page.card("ONE").textContent, /already answered\. Not saved\./);
	assert.equal(two.value, "another");
	assert.equal(two.disabled || two.readOnly, false);
	page.server.read = undefined;
	await page.back();
	assert.deepEqual(page.asked(), ["ONE", "NEW", "TWO"]);
});

test("questions page: new words under the same ask id come with their own choices", async (t) => {
	const swapped = ask("ONE", {
		question: "The other way round?",
		choices: [
			{ key: "a", label: "No" },
			{ key: "b", label: "Yes" },
		],
	});
	const live = { answers: [], questions: [swapped], decided: [] };
	const page = await open(t, [ask("ONE")], live);
	assert.deepEqual(page.asked(), ["ONE"]);
	assert.match(
		page.card("ONE").textContent,
		/1\. The other way round\?a\) Nob\) Yes/,
	);
	const typed = page.type("ONE", "words for this one");
	page.server.read = {
		...live,
		answers: [saved("ONE")],
		questions: [ask("ONE")],
	};
	await page.back();
	assert.deepEqual(page.asked(), ["ONE", "ONE"]);
	const [old, now] = page.document.querySelectorAll("#questions section");
	assert.equal(old.querySelector("textarea"), typed);
	assert.equal(typed.value, "words for this one");
	assert.equal(typed.readOnly, true);
	assert.match(
		old.textContent,
		/The other way round\?.*We changed this question\. Not saved\./s,
	);
	assert.match(now.textContent, /2\. Made-up question ONE\?.*Saved/s);
	assert.equal(now.querySelector("textarea").value, "");
	assert.equal(now.querySelector("input:checked").value, "b");
	assert.equal(old.querySelector("input:checked"), null);
});

test("questions page: an answer we closed first is said, and one they could not give waits on us", async (t) => {
	const page = await open(t, [ask("ONE")], {
		answers: [
			saved("ONE", { text: "my note" }),
			saved("GONE", { question: "Withdrawn?", choice: "No" }),
			saved("CANT", {
				key: "needs_context",
				text: "ask the director",
				recorded: true,
				question: "Hard one?",
			}),
			saved("OURS", { recorded: true, question: "Received?", choice: "No" }),
			saved("WROTE", { key: null, text: "in my words" }),
		],
		questions: [],
		decided: [
			closed("ONE"),
			closed("WROTE", {
				answer: "Answered in writing",
				note: "in my words",
				by: "you",
			}),
		],
	});
	const [waiting, one, wrote, gone, ...rest] = page.answered();
	assert.doesNotMatch(wrote, /We closed this/);
	assert.match(
		waiting,
		/Hard one\?.*I can't answer this.*ask the director.*Waiting on us/,
	);
	assert.match(
		one,
		/Our team answered.*We closed this before we received your answer: “No: my note”/,
	);
	assert.match(
		gone,
		/Withdrawn\?.*This question is closed.*before we received your answer: “No”/,
	);
	assert.deepEqual(rest, []);
});
