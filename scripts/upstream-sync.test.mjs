import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
	chmodSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const script = path.join(
	path.dirname(fileURLToPath(import.meta.url)),
	"upstream-sync.sh",
);

const FAKE_GH = `#!/usr/bin/env node
const fs = require("fs");
const file = process.env.FAKE_GH_STATE;
const state = JSON.parse(fs.readFileSync(file, "utf8"));
const [noun, verb, ...rest] = process.argv.slice(2);
const options = {}, positional = [];
for (let i = 0; i < rest.length; i++) {
	if (rest[i] === "--draft") options.draft = true;
	else if (rest[i].startsWith("--")) options[rest[i].slice(2)] = rest[++i];
	else positional.push(rest[i]);
}
const issue = () => state.issues.find((each) => each.number === Number(positional[0]));
const first = (list) => { const found = list.find((each) => each.open); if (found) console.log(found.number); };
switch (noun + " " + verb) {
	case "label create": break;
	case "issue list": first(state.issues); break;
	case "issue create": state.issues.push({ number: state.issues.length + 1, open: true, title: options.title, body: options.body, comments: [] }); break;
	case "issue view": console.log(issue().body); break;
	case "issue edit": Object.assign(issue(), { title: options.title, body: options.body }); break;
	case "issue comment": issue().comments.push(options.body); break;
	case "issue close": issue().open = false; issue().comments.push(options.comment); break;
	case "pr list": first(state.prs); break;
	case "pr create": state.prs.push({ number: 100 + state.prs.length, open: true, ...options }); break;
	default: console.error("unexpected gh " + noun + " " + verb); process.exit(1);
}
fs.writeFileSync(file, JSON.stringify(state));
`;

const LOCKS = ["Cargo.lock", "apps/desktop-gpui/Cargo.lock", "bun.lock"];

function fixture(t) {
	const dir = mkdtempSync(path.join(os.tmpdir(), "upstream-sync-"));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	const bin = path.join(dir, "bin");
	mkdirSync(bin);
	const tool = (name, body) => {
		writeFileSync(path.join(bin, name), body);
		chmodSync(path.join(bin, name), 0o755);
	};
	tool("gh", FAKE_GH);
	tool(
		"cargo",
		'#!/bin/sh\n[ -z "$GH_TOKEN" ] || exit 9\necho regenerated >> Cargo.lock\n',
	);
	tool(
		"bun",
		'#!/bin/sh\n[ -z "$GH_TOKEN" ] || exit 9\necho regenerated >> bun.lock\n',
	);
	const stateFile = path.join(dir, "gh.json");
	writeFileSync(stateFile, JSON.stringify({ issues: [], prs: [] }));
	const env = {
		...process.env,
		PATH: `${bin}:${process.env.PATH}`,
		FAKE_GH_STATE: stateFile,
		GH_TOKEN: "secret",
		GIT_CONFIG_GLOBAL: path.join(dir, "gitconfig"),
		GIT_CONFIG_NOSYSTEM: "1",
		UPSTREAM_URL: path.join(dir, "upstream.git"),
		GITHUB_OUTPUT: path.join(dir, "output"),
	};
	delete env.DRY_RUN;
	delete env.NODE_TEST_CONTEXT;
	const git = (cwd, ...args) =>
		execFileSync("git", args, { cwd, env, encoding: "utf8" }).trim();
	writeFileSync(
		env.GIT_CONFIG_GLOBAL,
		"[user]\n\tname = github-actions[bot]\n\temail = bot@example.invalid\n[init]\n\tdefaultBranch = main\n",
	);
	const commit = (cwd, files, message, who = "github-actions[bot]") => {
		for (const [name, text] of Object.entries(files)) {
			const file = path.join(cwd, name);
			if (text === null) {
				rmSync(file);
				continue;
			}
			mkdirSync(path.dirname(file), { recursive: true });
			writeFileSync(file, text);
		}
		git(cwd, "add", "-A");
		git(cwd, "-c", `user.name=${who}`, "commit", "-qm", message);
	};
	for (const name of ["upstream", "origin"]) {
		git(dir, "init", "-q", "--bare", `${name}.git`);
	}
	const upstream = path.join(dir, "upstream");
	git(dir, "init", "-q", upstream);
	git(upstream, "remote", "add", "origin", env.UPSTREAM_URL);
	commit(
		upstream,
		{
			"shared.txt": "one\n",
			"other.txt": "one\n",
			".github/workflows/removed.yml": "on: push\n",
			".github/workflows/kept.yml": "on: push\n",
			"scripts/prepare-gpui-dependency.sh": "#!/bin/sh\n",
			"scripts/fork-branding.test.mjs": "",
			...Object.fromEntries(LOCKS.map((lock) => [lock, "base\n"])),
		},
		"base",
	);
	chmodSync(path.join(upstream, "scripts/prepare-gpui-dependency.sh"), 0o755);
	commit(upstream, {}, "executable");
	git(upstream, "push", "-q", "origin", "main");

	const fork = path.join(dir, "fork");
	git(dir, "clone", "-q", env.UPSTREAM_URL, fork);
	git(fork, "remote", "set-url", "origin", path.join(dir, "origin.git"));
	commit(
		fork,
		{
			"shared.txt": "fork\n",
			".github/workflows/removed.yml": null,
			"Cargo.lock": "fork\n",
		},
		"fork",
	);
	git(fork, "push", "-q", "origin", "main");
	return {
		env,
		fork,
		upstream,
		git,
		commit,
		dir,
		state: () => JSON.parse(readFileSync(stateFile, "utf8")),
		advance(files) {
			commit(upstream, files, "upstream moves");
			git(upstream, "push", "-q", "origin", "main");
		},
		run(extra = {}) {
			git(fork, "checkout", "-q", "main");
			const result = spawnSync("bash", [script], {
				cwd: fork,
				env: { ...env, ...extra },
				encoding: "utf8",
			});
			assert.equal(result.status, 0, result.stdout + result.stderr);
			return result.stdout;
		},
		branch: () =>
			git(fork, "ls-remote", "origin", "refs/heads/upkeep/cap-upstream"),
	};
}

test("a conflict opens one issue, updates it, and closes it once the merge lands", (t) => {
	const f = fixture(t);
	f.advance({ "shared.txt": "upstream\n" });
	f.run();
	let [issue, ...others] = f.state().issues;
	assert.deepEqual(others, []);
	assert.match(issue.body, /- `shared\.txt`/);
	assert.doesNotMatch(issue.body, /Cargo\.lock/);
	assert.equal(f.branch(), "");

	f.advance({ "later.txt": "upstream\n" });
	f.run();
	[issue, ...others] = f.state().issues;
	assert.deepEqual(others, []);
	assert.match(issue.body, /\(3 commits behind\)|\(2 commits behind\)/);
	assert.deepEqual(issue.comments, [], "the same conflicts notify nobody");

	f.commit(f.fork, { "other.txt": "fork\n" }, "fork moves");
	f.git(f.fork, "push", "-q", "origin", "main");
	f.advance({ "other.txt": "upstream\n" });
	f.run();
	[issue, ...others] = f.state().issues;
	assert.deepEqual(others, []);
	assert.equal(issue.comments.length, 1);
	assert.match(issue.comments[0], /- `other\.txt`\n- `shared\.txt`/);

	spawnSync("git", ["merge", "-q", "-X", "ours", "refs/remotes/upstream-sync/main"], {
		cwd: f.fork,
		env: f.env,
	});
	f.git(f.fork, "rm", "-qf", "--ignore-unmatch", ".github/workflows/removed.yml");
	f.git(f.fork, "add", "-A");
	spawnSync("git", ["commit", "-qm", "merge by hand"], { cwd: f.fork, env: f.env });
	f.git(f.fork, "push", "-q", "origin", "main");
	assert.match(f.run(), /already contains/);
	assert.equal(f.state().issues[0].open, false);
});

test("a clean merge is proposed with lockfiles regenerated and workflows left out", (t) => {
	const f = fixture(t);
	f.advance({
		"new.txt": "upstream\n",
		"Cargo.lock": "upstream\n",
		".github/workflows/removed.yml": "on: pull_request\n",
		".github/workflows/added.yml": "on: schedule\n",
	});
	f.run();
	const { issues, prs } = f.state();
	assert.deepEqual(issues, []);
	assert.equal(prs.length, 1);
	assert.equal(prs[0].draft, true);
	assert.match(prs[0].body, /added\.yml/);
	assert.notEqual(f.branch(), "");
	const head = f.git(f.fork, "rev-parse", "upkeep/cap-upstream");
	assert.equal(
		f.git(f.fork, "show", "-s", "--format=%P", head).split(" ").length,
		2,
		"a real merge commit",
	);
	assert.equal(f.git(f.fork, "show", `${head}:Cargo.lock`), "upstream\nregenerated");
	assert.equal(f.git(f.fork, "show", `${head}:shared.txt`), "fork");
	assert.equal(
		f.git(f.fork, "ls-tree", "--name-only", head, ".github/workflows/"),
		".github/workflows/kept.yml",
	);
	assert.match(readFileSync(f.env.GITHUB_OUTPUT, "utf8"), /pushed=true/);
});

test("commits a person added to an open pull request are left alone", (t) => {
	const f = fixture(t);
	f.advance({ "new.txt": "upstream\n" });
	f.run();
	f.commit(f.fork, { "fix.txt": "by hand\n" }, "a fix", "A Person");
	f.git(
		f.fork,
		"-c",
		"user.name=A Person",
		"push",
		"-q",
		"origin",
		"HEAD:upkeep/cap-upstream",
	);
	const held = f.branch();
	f.advance({ "newer.txt": "upstream\n" });
	assert.match(f.run(), /leaving upkeep\/cap-upstream alone/);
	assert.equal(f.branch(), held);
});

test("a failing branding guard is reported and nothing is pushed", (t) => {
	const f = fixture(t);
	f.advance({
		"scripts/fork-branding.test.mjs": "throw new Error('a name escaped');\n",
	});
	f.run();
	const [issue] = f.state().issues;
	assert.match(issue.title, /a check fails/);
	assert.match(issue.body, /a name escaped/);
	assert.equal(f.branch(), "");
});

test("a dry run changes nothing", (t) => {
	const f = fixture(t);
	f.advance({ "shared.txt": "upstream\n" });
	assert.match(f.run({ DRY_RUN: "1" }), /would report/);
	assert.deepEqual(f.state(), { issues: [], prs: [] });
	assert.equal(f.branch(), "");
	assert.equal(existsSync(path.join(f.dir, "output")), false);
});
