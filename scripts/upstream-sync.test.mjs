import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import {
	chmodSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	realpathSync,
	rmSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const script = path.join(here, "upstream-sync.sh");
const SYNC_REF = "refs/heads/upkeep/cap-upstream";

const FAKE_GH = `#!/usr/bin/env node
const fs = require("fs");
if (!process.env.GH_TOKEN) process.exit(9);
const file = process.env.FAKE_GH_STATE;
const state = JSON.parse(fs.readFileSync(file, "utf8"));
const [noun, verb, ...rest] = process.argv.slice(2);
if (noun === "api") {
	const artifacts = "repos/owner/fork/actions/runs/7/artifacts?name=upstream-merge&per_page=100";
	const zip = /^repos\\/owner\\/fork\\/actions\\/artifacts\\/(\\d+)\\/zip$/.exec(verb);
	if (verb === artifacts) console.log(JSON.stringify({ artifacts: state.artifacts }));
	else if (zip) process.stdout.write(fs.readFileSync(state.artifacts.find((each) => each.id === Number(zip[1])).zip));
	else process.exit(1);
	return;
}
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
	case "pr list": first(options.jq.includes("select(.isCrossRepository | not)") ? state.prs.filter((each) => !each.fork) : state.prs); break;
	case "pr create": state.prs.push({ number: 100 + state.prs.length, open: true, createdAt: Date.now(), ...options }); break;
	case "pr view": {
		if (options.json !== "createdAt" || !options.jq.includes("/ 86400 | floor")) process.exit(1);
		const pr = state.prs.find((each) => each.number === Number(positional[0]));
		console.log(Math.floor((Date.now() - pr.createdAt) / 86400e3));
		break;
	}
	default: console.error("unexpected gh " + noun + " " + verb); process.exit(1);
}
fs.writeFileSync(file, JSON.stringify(state));
`;

// Packs [name, text] pairs as they are, whatever the names say and however often one comes.
const PACK = `
import base64, json, sys, warnings, zipfile
warnings.simplefilter("ignore")
with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED) as archive:
    for name, text in json.load(sys.stdin):
        archive.writestr(zipfile.ZipInfo(name), base64.b64decode(text), zipfile.ZIP_DEFLATED)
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
	const ranUpstreamCode = path.join(dir, "ran-upstream-code");
	const upstreamCode = `#!/bin/sh\n[ -z "$GH_TOKEN" ] || exit 9\necho "$PWD" >> '${ranUpstreamCode}'\n`;
	tool("cargo", `${upstreamCode}echo regenerated >> Cargo.lock\n`);
	tool("bun", `${upstreamCode}echo regenerated >> bun.lock\n`);
	const stateFile = path.join(dir, "gh.json");
	writeFileSync(
		stateFile,
		JSON.stringify({ issues: [], prs: [], artifacts: [] }),
	);
	const env = {
		...process.env,
		PATH: `${bin}:${process.env.PATH}`,
		FAKE_GH_STATE: stateFile,
		GH_TOKEN: "secret",
		GH_REPO: "owner/fork",
		GITHUB_RUN_ID: "7",
		GIT_CONFIG_GLOBAL: path.join(dir, "gitconfig"),
		GIT_CONFIG_NOSYSTEM: "1",
		UPSTREAM_URL: path.join(dir, "upstream.git"),
		GITHUB_OUTPUT: path.join(dir, "output"),
	};
	delete env.BASE_SHA;
	delete env.UPSTREAM_SHA;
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
			"scripts/prepare-gpui-dependency.sh": upstreamCode,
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
	const clones = {};
	for (const step of ["merge", "publish"]) {
		clones[step] = path.join(dir, step);
		git(dir, "clone", "-q", path.join(dir, "origin.git"), clones[step]);
	}
	const handoff = path.join(dir, "handoff");
	const received = path.join(dir, "received");
	const step = (mode, commits) => {
		git(clones[mode], "fetch", "-q", "origin");
		git(clones[mode], "checkout", "-q", "-f", "--detach", "origin/main");
		return spawnSync(
			"bash",
			[script, mode, mode === "merge" ? handoff : received],
			{ cwd: clones[mode], env: { ...env, ...commits }, encoding: "utf8" },
		);
	};
	const state = () => JSON.parse(readFileSync(stateFile, "utf8"));
	let uploads = 0;
	const upload = (entries) => {
		uploads += 1;
		const zip = path.join(dir, `artifact-${uploads}.zip`);
		execFileSync("python3", ["-I", "-c", PACK, zip], {
			input: JSON.stringify(
				entries.map(([name, text]) => [
					name,
					Buffer.from(text).toString("base64"),
				]),
			),
		});
		const now = state();
		now.artifacts.unshift({
			id: uploads,
			name: "upstream-merge",
			expired: false,
			zip,
		});
		writeFileSync(stateFile, JSON.stringify(now));
	};
	const fetch = () => {
		rmSync(received, { recursive: true, force: true });
		return spawnSync("bash", [script, "fetch", received], {
			cwd: clones.publish,
			env,
			encoding: "utf8",
		});
	};
	const passed = (result) => {
		assert.equal(result.status, 0, result.stdout + result.stderr);
		return result.stdout;
	};
	const tip = (url) =>
		git(dir, "ls-remote", url, "refs/heads/main").split("\t")[0];
	return {
		env,
		fork,
		upstream,
		clones,
		handoff,
		received,
		upload,
		fetch,
		git,
		commit,
		dir,
		state,
		ranUpstreamCode: () =>
			existsSync(ranUpstreamCode)
				? new Set(
						readFileSync(ranUpstreamCode, "utf8")
							.trim()
							.split("\n")
							.map(
								(cwd) => path.relative(realpathSync(dir), cwd).split("/")[0],
							),
					)
				: new Set(),
		commits: () => ({
			BASE_SHA: tip(path.join(dir, "origin.git")),
			UPSTREAM_SHA: tip(env.UPSTREAM_URL),
		}),
		advance(files) {
			commit(upstream, files, "upstream moves");
			git(upstream, "push", "-q", "origin", "main");
		},
		merge(commits) {
			rmSync(handoff, { recursive: true, force: true });
			return passed(step("merge", commits));
		},
		publish(commits) {
			const files = existsSync(handoff) ? readdirSync(handoff) : [];
			writeFileSync(stateFile, JSON.stringify({ ...state(), artifacts: [] }));
			if (files.length > 0) {
				upload(
					files.map((name) => [name, readFileSync(path.join(handoff, name))]),
				);
			}
			passed(fetch());
			rmSync(env.GITHUB_OUTPUT, { force: true });
			return step("publish", commits);
		},
		run() {
			const commits = this.commits();
			this.merge(commits);
			return passed(this.publish(commits));
		},
		branch: () => git(fork, "ls-remote", "origin", SYNC_REF),
		// Lets the open pull request have waited this many days.
		waited(days) {
			const now = state();
			now.prs.find((each) => !each.fork).createdAt =
				Date.now() - days * 86400e3 - 1000;
			writeFileSync(stateFile, JSON.stringify(now));
		},
		strangersPullRequest() {
			const now = state();
			now.prs.unshift({
				number: 999,
				open: true,
				fork: true,
				createdAt: Date.now(),
			});
			writeFileSync(stateFile, JSON.stringify(now));
		},
		// What the last publish told the workflow.
		outputs: () =>
			existsSync(env.GITHUB_OUTPUT)
				? readFileSync(env.GITHUB_OUTPUT, "utf8")
				: "",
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
	assert.equal(f.outputs(), "needs_person=true\n");

	f.advance({ "later.txt": "upstream\n" });
	f.run();
	assert.equal(
		f.outputs(),
		"needs_person=true\n",
		"every run says so until the merge lands",
	);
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

	f.git(f.fork, "fetch", "-q", f.env.UPSTREAM_URL, "main");
	spawnSync("git", ["merge", "-q", "-X", "ours", "FETCH_HEAD"], {
		cwd: f.fork,
		env: f.env,
	});
	f.git(
		f.fork,
		"rm",
		"-qf",
		"--ignore-unmatch",
		".github/workflows/removed.yml",
	);
	f.git(f.fork, "add", "-A");
	spawnSync("git", ["commit", "-qm", "merge by hand"], {
		cwd: f.fork,
		env: f.env,
	});
	f.git(f.fork, "push", "-q", "origin", "main");
	assert.match(f.run(), /already contains/);
	assert.equal(f.state().issues[0].open, false);
	assert.equal(f.outputs(), "");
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
	const { BASE_SHA, UPSTREAM_SHA } = f.commits();
	f.git(f.fork, "fetch", "-q", "origin", SYNC_REF);
	const head = f.git(f.fork, "rev-parse", "FETCH_HEAD");
	assert.equal(
		f.git(f.fork, "show", "-s", "--format=%P", head),
		`${BASE_SHA} ${UPSTREAM_SHA}`,
		"a real merge commit",
	);
	assert.deepEqual(
		f.ranUpstreamCode(),
		new Set(["merge"]),
		"the step with the token runs nothing from upstream",
	);
	assert.equal(
		f.git(f.fork, "show", `${head}:Cargo.lock`),
		"upstream\nregenerated",
	);
	assert.equal(f.git(f.fork, "show", `${head}:shared.txt`), "fork");
	assert.equal(
		f.git(f.fork, "ls-tree", "--name-only", head, ".github/workflows/"),
		".github/workflows/kept.yml",
	);
	assert.equal(f.outputs(), "pushed=true\n");
});

test("workflows with non-ASCII names are left out like any other", (t) => {
	const f = fixture(t);
	const removed = ".github/workflows/削除.yml";
	const added = ".github/workflows/追加 [a].yml";
	f.advance({ [removed]: "on: push\n" });
	f.git(f.fork, "pull", "-q", "--no-rebase", f.env.UPSTREAM_URL, "main");
	f.commit(f.fork, { [removed]: null }, "remove it here");
	f.git(f.fork, "push", "-q", "origin", "main");
	f.advance({ [removed]: "on: schedule\n", [added]: "on: schedule\n" });
	f.run();
	const { issues, prs } = f.state();
	assert.deepEqual(issues, [], "no person is needed for a workflow left out");
	assert.match(prs[0].body, /- `\.github\/workflows\/追加 \[a\]\.yml`/);
	f.git(f.fork, "fetch", "-q", "origin", SYNC_REF);
	assert.equal(
		f.git(f.fork, "ls-tree", "--name-only", "FETCH_HEAD", ".github/workflows/"),
		".github/workflows/kept.yml",
	);
});

test("commits a person added to an open pull request are left alone", (t) => {
	const f = fixture(t);
	f.advance({ "new.txt": "upstream\n" });
	f.run();
	f.git(f.fork, "fetch", "-q", "origin", SYNC_REF);
	f.git(f.fork, "checkout", "-q", "-B", "fix", "FETCH_HEAD");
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
	assert.equal(f.outputs(), "");
	f.waited(7);
	f.run();
	assert.equal(f.outputs(), "needs_person=true\n");
});

test("a run needs a person while a reported failure is open, whoever is on the branch", (t) => {
	const f = fixture(t);
	f.advance({ "new.txt": "upstream\n" });
	f.run();
	f.advance({
		"scripts/fork-branding.test.mjs": "throw new Error('a name escaped');\n",
	});
	f.run();
	assert.equal(f.state().issues[0].open, true);
	f.git(f.fork, "fetch", "-q", "origin", SYNC_REF);
	f.git(f.fork, "checkout", "-q", "-B", "fix", "FETCH_HEAD");
	f.commit(f.fork, { "fix.txt": "half a fix\n" }, "a fix", "A Person");
	f.git(f.fork, "push", "-q", "origin", "HEAD:upkeep/cap-upstream");
	assert.match(f.run(), /leaving upkeep\/cap-upstream alone/);
	assert.equal(f.state().issues[0].open, true);
	assert.equal(f.outputs(), "needs_person=true\n");
});

test("a clean merge nobody reviews needs a person after a week, and is still kept current", (t) => {
	const f = fixture(t);
	f.advance({ "new.txt": "upstream\n" });
	f.run();
	const before = f.branch();
	f.advance({ "newer.txt": "upstream\n" });
	f.waited(6);
	f.run();
	assert.equal(f.outputs(), "pushed=true\n");
	assert.notEqual(f.branch(), before);
	f.waited(7);
	f.strangersPullRequest();
	assert.match(f.run(), /#100 has waited 7 days/);
	assert.equal(f.outputs(), "needs_person=true\npushed=true\n");
	assert.deepEqual(f.state().issues, []);
});

test("a conflicted file's name cannot give the runner a command", (t) => {
	const f = fixture(t);
	const name = "::add-mask::true";
	f.commit(f.fork, { [name]: "fork\n" }, "fork adds it");
	f.git(f.fork, "push", "-q", "origin", "main");
	f.advance({ [name]: "upstream\n" });
	const commits = f.commits();
	const logs = f.merge(commits) + f.publish(commits).stdout;
	assert.doesNotMatch(logs, /^\s*::add-mask/m);
	assert.ok(f.state().issues[0].body.includes(`- \`${name}\``));
	assert.equal(f.outputs(), "needs_person=true\n");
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
	assert.equal(f.outputs(), "needs_person=true\n");
});

test("a check's log cannot leave its code block", (t) => {
	const f = fixture(t);
	f.advance({
		"scripts/fork-branding.test.mjs":
			"console.log('```\\n@someone <!-- upstream-sync 0 -->'); process.exit(1);\n",
	});
	f.run();
	const [issue] = f.state().issues;
	assert.equal(issue.body.match(/```/g).length, 2);
	assert.match(issue.body, /<!-- upstream-sync [0-9a-f]{40} -->$/);
});

test("a long or unreadable log is shown short and as plain text", (t) => {
	const f = fixture(t);
	f.advance({
		"scripts/fork-branding.test.mjs":
			"console.log('x'.repeat(3_000_000) + '\\n\\u202eover\\u001b[2J'); process.exitCode = 1;\n",
	});
	f.run();
	const [issue] = f.state().issues;
	assert.match(issue.title, /a check fails/);
	assert.ok(issue.body.length < 20_000);
	assert.match(issue.body, /over\[2J/);
	assert.match(issue.body, /^[\t\n -~]*$/);
});

test("the two commits chosen first are the ones merged", (t) => {
	const f = fixture(t);
	f.advance({ "new.txt": "upstream\n" });
	const commits = f.commits();
	f.advance({ "newer.txt": "upstream\n" });
	f.merge(commits);
	assert.equal(f.publish(commits).status, 0);
	f.git(f.fork, "fetch", "-q", "origin", SYNC_REF);
	assert.equal(
		f.git(f.fork, "show", "-s", "--format=%P", "FETCH_HEAD"),
		`${commits.BASE_SHA} ${commits.UPSTREAM_SHA}`,
	);
});

test("only the planned merge of the two expected commits is pushed", (t) => {
	const f = fixture(t);
	f.advance({
		"new.txt": "upstream\n",
		".github/workflows/added.yml": "on: schedule\n",
		".github/workflows/追加.yml": "on: schedule\n",
	});
	const commits = f.commits();
	const clone = f.clones.merge;
	const git = (...args) => f.git(clone, ...args);
	const amend = (files) => {
		for (const [name, text] of Object.entries(files)) {
			mkdirSync(path.dirname(path.join(clone, name)), { recursive: true });
			writeFileSync(path.join(clone, name), text);
			git("add", "--", name);
		}
		git("commit", "-q", "--amend", "--no-edit");
	};
	const forgeries = {
		"is not one merge": () =>
			git("commit", "-q", "--allow-empty", "-m", "more"),
		"is not one merge of": () => {
			const tree = git("rev-parse", "HEAD^{tree}");
			const alone = git(
				"commit-tree",
				tree,
				"-p",
				commits.BASE_SHA,
				"-m",
				"one parent",
			);
			git("reset", "-q", "--hard", alone);
		},
		"new\\.txt is not what merging gives": () =>
			amend({ "new.txt": "changed\n" }),
		"extra\\.txt is not what merging gives": () =>
			amend({ "extra.txt": "added\n" }),
		"extra\\?bun\\.lock is not what merging gives": () =>
			amend({ "extra\nbun.lock": "added\n" }),
		"kept\\.yml is not what merging gives": () =>
			amend({ ".github/workflows/kept.yml": "on: schedule\n" }),
		"mine\\.yml is not what merging gives": () =>
			amend({ ".github/workflows/mine.yml": "on: push\n" }),
		"it adds \\.github/workflows/added\\.yml": () =>
			amend({ ".github/workflows/added.yml": "on: schedule\n" }),
		"it adds \\.github/workflows/追加\\.yml": () =>
			amend({ ".github/workflows/追加.yml": "on: schedule\n" }),
		"bun\\.lock is not what merging gives": () => {
			rmSync(path.join(clone, "bun.lock"));
			symlinkSync("/etc/passwd", path.join(clone, "bun.lock"));
			git("add", "bun.lock");
			git("commit", "-q", "--amend", "--no-edit");
		},
	};
	for (const [reason, forge] of Object.entries(forgeries)) {
		f.merge(commits);
		forge();
		const bundle = path.join(f.handoff, "merge.bundle");
		git(
			"bundle",
			"create",
			"-q",
			bundle,
			SYNC_REF,
			`^${commits.BASE_SHA}`,
			`^${commits.UPSTREAM_SHA}`,
		);
		const result = f.publish(commits);
		assert.equal(result.status, 1, reason);
		assert.match(result.stdout, new RegExp(reason));
		assert.equal(f.branch(), "", reason);
	}

	f.merge(commits);
	writeFileSync(path.join(f.handoff, "merge.bundle"), "not a bundle");
	assert.match(f.publish(commits).stdout, /refused: it cannot be read/);
	rmSync(f.handoff, { recursive: true });
	assert.match(f.publish(commits).stdout, /refused: there is none/);
	assert.deepEqual(f.state(), { issues: [], prs: [], artifacts: [] });
	assert.equal(f.branch(), "");
});

test("a zip that holds anything but the two files once is refused whole", (t) => {
	const f = fixture(t);
	const ours = path.join(f.dir, "publish/scripts/upstream-sync.sh");
	mkdirSync(path.dirname(ours), { recursive: true });
	writeFileSync(ours, "ours\n");
	const bundle = ["merge.bundle", "a bundle"];
	const before = readdirSync(f.dir);
	const hostile = {
		"a path out of the folder": [
			bundle,
			["x/../../publish/scripts/upstream-sync.sh", "theirs\n"],
		],
		"a path up": [bundle, ["../escaped", "theirs\n"]],
		"an absolute path": [[path.join(f.dir, "escaped"), "theirs\n"]],
		"a name in a folder": [["x/merge.bundle", "theirs\n"]],
		"a folder": [["merge.bundle/", ""]],
		"another file": [bundle, ["outcome", "merged\n"]],
		"another case": [["Merge.bundle", "theirs\n"]],
		"the same name twice": [bundle, bundle],
		"a log that unpacks too large": [["checks.log", "x".repeat(2 ** 20 + 1)]],
		"a bundle that unpacks too large": [
			["merge.bundle", Buffer.alloc(32 * 2 ** 20 + 1)],
		],
	};
	for (const [what, entries] of Object.entries(hostile)) {
		f.upload(entries);
		const result = f.fetch();
		assert.equal(result.status, 1, what);
		assert.match(result.stderr, /files are refused/, what);
		assert.deepEqual(readdirSync(f.received), [], what);
		assert.equal(readFileSync(ours, "utf8"), "ours\n", what);
	}
	assert.deepEqual(
		readdirSync(f.dir).filter((name) => !name.startsWith("artifact-")),
		[...before, "received"].sort(),
	);

	f.upload([bundle, ["checks.log", "a log"]]);
	assert.equal(f.fetch().status, 0);
	assert.deepEqual(readdirSync(f.received).sort(), [
		"checks.log",
		"merge.bundle",
	]);
	assert.equal(
		readFileSync(path.join(f.received, "merge.bundle"), "utf8"),
		"a bundle",
	);
	const again = spawnSync("bash", [script, "fetch", f.received], {
		cwd: f.clones.publish,
		env: f.env,
	});
	assert.notEqual(again.status, 0, "only a new folder is written to");
});

test("the pushed commit takes only its files from the merge step", (t) => {
	const f = fixture(t);
	f.advance({ "new.txt": "upstream\n" });
	const commits = f.commits();
	f.merge(commits);
	const clone = f.clones.merge;
	const forged = f.git(
		clone,
		"-c",
		"user.name=A Person",
		"-c",
		"user.email=person@example.invalid",
		"commit-tree",
		"HEAD^{tree}",
		"-p",
		commits.BASE_SHA,
		"-p",
		commits.UPSTREAM_SHA,
		"-m",
		"Fixes #1",
	);
	f.git(clone, "update-ref", SYNC_REF, forged);
	f.git(
		clone,
		"bundle",
		"create",
		"-q",
		path.join(f.handoff, "merge.bundle"),
		SYNC_REF,
		`^${commits.BASE_SHA}`,
		`^${commits.UPSTREAM_SHA}`,
	);
	const result = f.publish(commits);
	assert.equal(result.status, 0, result.stdout + result.stderr);

	f.git(f.fork, "fetch", "-q", "origin", SYNC_REF);
	const show = (format, commit = "FETCH_HEAD") =>
		f.git(f.fork, "show", "-s", `--format=${format}`, commit);
	const bot =
		"github-actions[bot] <41898282+github-actions[bot]@users.noreply.github.com>";
	assert.equal(show("%an <%ae>"), bot);
	assert.equal(show("%cn <%ce>"), bot);
	assert.equal(
		show("%B"),
		`Merge upstream Cap main @ ${commits.UPSTREAM_SHA.slice(0, 10)}`,
	);
	assert.equal(show("%P"), `${commits.BASE_SHA} ${commits.UPSTREAM_SHA}`);
	assert.equal(show("%T"), f.git(clone, "rev-parse", `${forged}^{tree}`));
	const [pr] = f.state().prs;
	assert.match(
		pr.body,
		/lockfiles come from the job that runs upstream's code/,
	);
	assert.match(pr.body, /Check the lockfile changes before merging/);
});

test("a run with no step changes nothing", (t) => {
	const f = fixture(t);
	f.advance({ "shared.txt": "upstream\n" });
	const result = spawnSync("bash", [script], {
		cwd: f.clones.publish,
		env: f.env,
		encoding: "utf8",
	});
	assert.equal(result.status, 0, result.stderr);
	assert.match(result.stdout, /would report/);
	assert.deepEqual(f.state(), { issues: [], prs: [], artifacts: [] });
	assert.equal(f.branch(), "");
	assert.equal(existsSync(path.join(f.dir, "output")), false);
});

test("the workflow lets upstream's code write nothing and hand over two files only", () => {
	const workflow = readFileSync(
		path.join(here, "../.github/workflows/ux-walk-upstream.yml"),
		"utf8",
	);
	const [head, body] = workflow.split("\njobs:\n");
	const jobs = body.split(/^ {2}(?=[a-z]+:\n)/m);
	assert.match(head, /^permissions:\n {2}contents: read\n\n/m);
	const job = (name) => jobs.find((each) => each.startsWith(`${name}:`));
	const permissions = (name) =>
		/^ {4}permissions:\n((?: {6}.*\n)+)/m
			.exec(job(name))[1]
			.trim()
			.split(/\n */);
	assert.match(job("merge"), /upstream-sync\.sh merge /);
	assert.deepEqual(permissions("merge"), ["contents: read"]);
	assert.match(job("merge"), /persist-credentials: false/);
	assert.match(job("merge"), /no-cache: true/);
	assert.doesNotMatch(job("merge"), /github\.token|secrets\.|outputs:\n/);

	assert.match(job("publish"), /upstream-sync\.sh fetch [\s\S]*sh publish /);
	assert.deepEqual(permissions("publish"), [
		"contents: write",
		"pull-requests: write",
		"issues: write",
		"actions: read",
	]);
	assert.deepEqual(job("publish").match(/uses: .*/g), [
		"uses: actions/checkout@v4",
	]);
	assert.doesNotMatch(job("publish"), /rustup|cargo|node /);
	assert.deepEqual(permissions("dispatch"), ["actions: write"]);

	assert.match(
		job("publish"),
		/ {8}id: proposal\n(?: {8}.*\n)* {8}run: scripts\/upstream-sync\.sh publish /,
	);
	for (const output of ["pushed", "needs_person"]) {
		assert.ok(
			job("publish").includes(
				`\n      ${output}: \${{ steps.proposal.outputs.${output} }}\n`,
			),
			output,
		);
	}
	assert.match(
		job("verdict"),
		/^verdict:\n {4}needs: publish\n {4}if: needs\.publish\.outputs\.needs_person == 'true'\n/,
	);
	assert.match(job("verdict"), /^ {4}permissions: \{\}\n/m);
	assert.match(job("verdict"), /\n {10}exit 1\n$/);
	assert.doesNotMatch(workflow, /continue-on-error/);
	assert.doesNotMatch(
		workflow,
		/download-artifact|needs\.merge|artifact-id|actions\/cache/,
	);
});
