import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { convertV4MiniflareOptions, Miniflare } from "miniflare";
import fork from "../../../crates/fork-brand/brand.json" with { type: "json" };
import { BRAND_IDS } from "../scripts/brands.mjs";

const owner = "synthetic-owner-token-with-at-least-32-bytes";
const APP = fork.display_name;
const SCRIPT = fileURLToPath(
	new URL("../scripts/questions.mjs", import.meta.url),
);

const PROJECTS = {
	"01PROJECTONCALL": "oncall",
	"01PROJECTSENGI": "sengi",
	"01PROJECTZM": "zm",
	"01PROJECTHOME": "home",
};
const ask = (id, project, more) => ({
	id,
	project,
	...more,
	status: "open",
	for: { group: "Synthetic Clinic", contact: "Test contact" },
	card: {
		question: `Made-up sengi and potluck question ${id}?`,
		recommend: "a",
		choices: [
			{ key: "a", label: "Made-up first" },
			{ key: "b", label: "Made-up second" },
		],
	},
});
const ASKS = {
	ONCALL1: ask("ONCALL1", "01PROJECTONCALL"),
	ONCALL2: ask("ONCALL2", "01PROJECTONCALL"),
	SENGI1: ask("SENGI1", "01PROJECTSENGI"),
	ZM1: ask("ZM1", "01PROJECTZM"),
	POTLUCK1: ask("POTLUCK1", "01PROJECTZM", { area: "potluck" }),
	POTLUCK2: ask("POTLUCK2", "01PROJECTZM", {
		subject: { work: "zm-pot1" },
	}),
	HOME1: ask("HOME1", "01PROJECTHOME"),
};
const WORK = {
	"oncall-abc1": { id: "bd:oncall-abc1", project: "01PROJECTONCALL" },
	"zm-pot1": { id: "bd:zm-pot1", project: "01PROJECTZM", area: "potluck" },
	"home-abc1": { id: "bd:home-abc1", project: "01PROJECTHOME" },
};

let runtime;
let origin;
let dir;

before(async () => {
	dir = mkdtempSync(join(tmpdir(), "page-brand-"));
	const zm = `#!${process.execPath}
const { ASKS, WORK, PROJECTS } = ${JSON.stringify({ ASKS, WORK, PROJECTS })};
const args = process.argv.slice(2);
const id = args.at(-1);
const found = {
	"ask show": ASKS[id],
	"work show": WORK[id],
	"project show": PROJECTS[id] && { id, slug: PROJECTS[id] },
}[args.slice(0, 2).join(" ")];
if (!found) {
	console.error("not_found");
	process.exit(1);
}
console.log(JSON.stringify(found));
`;
	writeFileSync(join(dir, "zm.cjs"), zm, { mode: 0o755 });
	writeFileSync(join(dir, "page.html"), "<!doctype html><p>Made-up page</p>");
	runtime = new Miniflare(
		convertV4MiniflareOptions({
			name: "page-brand-test",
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
			bindings: { UPLOAD_TOKEN: owner },
		}),
	);
	origin = (await runtime.ready).origin;
});
after(async () => {
	await runtime?.dispose();
	rmSync(dir, { recursive: true, force: true });
});

const run = (...args) =>
	new Promise((done) => {
		execFile(
			process.execPath,
			[SCRIPT, ...args],
			{
				cwd: dir,
				env: {
					PATH: process.env.PATH,
					HOME: dir,
					ZM_BIN: join(dir, "zm.cjs"),
					WORM_SHARE_HOST: origin,
					CAP_UX_UPLOAD_TOKEN: owner,
				},
			},
			(error, stdout, stderr) =>
				done({ code: error ? error.code : 0, stdout, stderr }),
		);
	});

const stored = async () => {
	const bucket = await runtime.getR2Bucket("MEDIA");
	return (await bucket.list()).objects.length;
};

async function shared(...args) {
	const result = await run(...args);
	assert.equal(result.code, 0, result.stderr);
	const link = /^link: (\S+)$/m.exec(result.stdout)[1];
	return {
		brand: /^brand: (\S+)$/m.exec(result.stdout)?.[1],
		path: new URL(link).pathname,
		html: await (await runtime.dispatchFetch(link.split("#")[0])).text(),
	};
}

async function refused(pattern, ...args) {
	const before = await stored();
	const result = await run(...args);
	assert.equal(result.code, 1, result.stdout);
	assert.match(result.stderr, pattern);
	assert.equal(await stored(), before);
}

const wearsJacks = ({ brand, html }) => {
	assert.equal(brand, "jacks");
	assert.match(html, /<body data-brand="jacks">/);
	assert.match(html, /<link rel="icon" href="\/brands\/jacks\/icon\.svg"/);
	assert.match(
		html,
		/<a class="brand" href="https:\/\/jacks\.med"><img src="\/brands\/jacks\/icon\.svg"/,
	);
	assert.match(html, /<meta property="og:site_name" content="jacks">/);
	assert.equal(html.includes(APP), false);
};

const card = async (path) => {
	const response = await runtime.dispatchFetch(`${origin}${path}/card`);
	assert.equal(response.status, 200);
	return Buffer.from(await response.arrayBuffer());
};

test("a page made for an oncall ask wears jacks in its preview, tab icon and header with no extra step", async () => {
	const page = await shared("ask-page", "ONCALL1", "ONCALL2");
	wearsJacks(page);
	const asWorm = await shared("ask-page", "ONCALL1", "--brand", fork.slug);
	assert.equal(asWorm.brand, fork.slug);
	assert.notDeepEqual(await card(page.path), await card(asWorm.path));
});

test("each project's asks give its product's brand", async () => {
	for (const [id, brand] of [
		["SENGI1", "sengi"],
		["ZM1", "mezze"],
		["POTLUCK1", "potluck"],
		["POTLUCK2", "potluck"],
	]) {
		const page = await shared("ask-page", id);
		assert.equal(page.brand, brand);
		assert.match(page.html, new RegExp(`<body data-brand="${brand}">`));
	}
});

test("share and share-page take the brand from the spec's asks, the work item or --project", async () => {
	const wrote = await run("ask-page", "ONCALL1", "--out", "spec.json");
	assert.equal(wrote.code, 0, wrote.stderr);
	assert.equal(
		JSON.parse(readFileSync(join(dir, "spec.json"))).questions[0].askId,
		"ONCALL1",
	);
	wearsJacks(await shared("share", "spec.json"));
	wearsJacks(await shared("share-page", "page.html", "--spec", "spec.json"));
	const item = ["--work-item", "oncall-abc1", "--contact", "Test contact"];
	wearsJacks(await shared("share-page", "page.html", ...item));
	wearsJacks(
		await shared(
			"share-page",
			"page.html",
			...item,
			"--project",
			"oncall/solver",
		),
	);
	wearsJacks(await shared("share-page", "page.html", "--project", "oncall"));
	wearsJacks(await shared("share-page", "page.html", "--brand", "jacks"));
});

test("a space made for an oncall work item wears jacks, and so does the page published to it", async () => {
	const made = await shared(
		"space-create",
		"brand-item",
		"--title",
		"Made-up space",
		"--work-item",
		"oncall-abc1",
		"--contact",
		"Test contact",
	);
	wearsJacks(made);
	assert.equal((await run("space-publish", "brand-item", "page.html")).code, 0);
	const html = await (
		await runtime.dispatchFetch(`${origin}/brand-item`)
	).text();
	wearsJacks({ brand: "jacks", html });
	const plain = await shared(
		"space-create",
		"brand-plain",
		"--title",
		"Made-up space",
	);
	assert.equal(plain.brand, fork.slug);
	assert.notDeepEqual(await card(made.path), await card(plain.path));
	wearsJacks(
		await shared(
			"space-create",
			"brand-named",
			"--title",
			"Made-up",
			"--brand",
			"jacks",
		),
	);
});

test("a plain page keeps the default brand", async () => {
	const page = await shared("share-page", "page.html");
	assert.equal(page.brand, fork.slug);
	assert.match(page.html, new RegExp(`<body data-brand="${fork.slug}">`));
});

test("a page whose brand cannot be told is not shared until --brand names one", async () => {
	const home = ["--work-item", "home-abc1", "--contact", "Test contact"];
	await refused(/home.*--brand/s, "ask-page", "HOME1");
	await refused(/oncall.*sengi.*--brand/s, "ask-page", "ONCALL1", "SENGI1");
	await refused(/home.*--brand/s, "ask-page", "ONCALL1", "HOME1");
	await refused(/home.*--brand/s, "share-page", "page.html", ...home);
	await refused(
		/home.*--brand/s,
		"space-create",
		"brand-home",
		"--title",
		"x",
		...home,
	);
	await refused(
		/not_found.*--brand/s,
		"share-page",
		"page.html",
		"--work-item",
		"gone-1",
		"--contact",
		"Test contact",
	);
	await refused(
		/toString.*--brand/s,
		"share-page",
		"page.html",
		"--project",
		"toString",
	);
	wearsJacks(await shared("ask-page", "ONCALL1", "SENGI1", "--brand", "jacks"));
});

test("an unknown brand is refused before anything is uploaded, naming the brands the server knows", async () => {
	const known = new RegExp(BRAND_IDS.join(", "));
	assert.equal(
		(await run("ask-page", "ONCALL1", "--out", "unknown.json")).code,
		0,
	);
	for (const args of [
		["ask-page", "ONCALL1"],
		["ask-page", "ONCALL1", "--out", "never.json"],
		["share", "unknown.json"],
		["share-page", "page.html"],
		["space-create", "brand-unknown", "--title", "x"],
	])
		await refused(known, ...args, "--brand", "acme");
	const response = await runtime.dispatchFetch(`${origin}/api/v1/spaces`, {
		method: "POST",
		headers: { Authorization: `Bearer ${owner}` },
		body: JSON.stringify({ slug: "brand-list", title: "x", brand: "acme" }),
	});
	assert.equal(
		(await response.json()).error,
		`A brand is one of ${BRAND_IDS.join(", ")}.`,
	);
});

test("an option the script does not know is refused, not read as taking the next ask", async () => {
	await refused(
		/no option --brand=sengi/,
		"ask-page",
		"--brand=sengi",
		"ONCALL1",
		"ONCALL2",
	);
	await refused(
		/no option --Brand/,
		"share-page",
		"page.html",
		"--Brand",
		"sengi",
	);
	await refused(
		/--work-item needs a value/,
		"share-page",
		"page.html",
		"--work-item",
		"",
	);
});

test("a page with asks or comments published to a space in the default brand says so", async () => {
	const item = ["--work-item", "oncall-abc1", "--contact", "Test contact"];
	const plain = await run("space-publish", "brand-plain", "page.html", ...item);
	assert.equal(plain.code, 0, plain.stderr);
	assert.match(plain.stderr, new RegExp(`see the ${fork.slug} name`));
	const jacks = await run("space-publish", "brand-named", "page.html", ...item);
	assert.equal(jacks.code, 0, jacks.stderr);
	assert.equal(jacks.stderr, "");
	assert.match(jacks.stdout, /^brand: jacks$/m);
});

test("space-publish refuses --brand, since a space keeps the brand it was made with", async () => {
	await refused(
		/brand it was made with/,
		"space-publish",
		"brand-item",
		"page.html",
		"--brand",
		"sengi",
	);
});
