import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const workflow = readFileSync(
	new URL("../.github/workflows/ux-walk-check.yml", import.meta.url),
	"utf8",
);
const [triggers, jobs] = workflow.split("\njobs:\n");

test("the checks run for the crates and scripts that keep recordings and the sync safe", () => {
	const [, pullRequest, push] = triggers.split(/^ {2}(?:pull_request|push):$/m);
	for (const paths of [pullRequest, push]) {
		assert.match(paths, /^ {6}- crates\/automation\/\*\*$/m);
		assert.match(paths, /^ {6}- scripts\/upstream-sync\*$/m);
	}
});

test("the checks run the safety tests", () => {
	const desktop =
		"--manifest-path apps/desktop-gpui/Cargo.toml --locked --bin cap-gpui";
	const commands = jobs.split("\n").map((line) => line.trim());
	for (const command of [
		`cargo +1.95.0 test ${desktop} automation::tests`,
		`cargo +1.95.0 test ${desktop} deeplink::walk::tests`,
		`cargo +1.95.0 test ${desktop} main_window::ux_walk::tests`,
		"cargo +1.95.0 test --locked -p cap --bin cap automation::tests -- --skip invalid_microphone_does_not_reserve_recording_path",
		"cargo +1.95.0 test --locked -p cap --test fork_commands",
		"cargo +1.95.0 test --locked -p cap-automation",
		"- run: node --test scripts/upstream-sync.test.mjs scripts/ux-walk-check.test.mjs",
	]) {
		assert.ok(commands.includes(command), command);
	}
});
