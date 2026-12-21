import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { CheckpointJobs } from "./checkpoint-jobs.mjs";
import { CheckpointStore } from "./checkpoint-store.mjs";
import {
	recordingTranscriber,
	systemAudioSpeech,
	withSelectedLiveLimit,
} from "./walk-project.mjs";

const local = new URL("./src/transcribe.mjs", import.meta.url);
const engine = fs.existsSync(local)
	? new URL("./src/", import.meta.url)
	: new URL("../../../vendor/ux-walk/src/", import.meta.url);
const { walkTranscriber } = await import(new URL("transcribe.mjs", engine));
const { loadConfig } = await import(new URL("config.mjs", engine));

const ready = { access: async () => ({ key: "k" }) };
const none = { access: async () => null };
const solo = { kind: "walk", speakers: ["Ann"], callSpeech: false };
// What an existing ElevenLabs user's settings load as: no solo choice saved.
const existing = { transcriber: "elevenlabs", soloTranscriber: "" };

test("the solo setting is unset until the user chooses", () => {
	assert.equal(loadConfig().soloTranscriber ?? null, "");
});

test("a solo walk defaults to Cloudflare; others keep the selected provider", async () => {
	const pick = (cfg, walk, access = ready) =>
		walkTranscriber(cfg, { ...solo, ...walk }, access);
	assert.equal(await pick(existing, {}), "cloudflare");
	assert.equal(await pick(existing, { kind: "diatribe" }), "cloudflare");
	assert.equal(await pick(existing, { speakers: ["Ann", "Bo"] }), "elevenlabs");
	assert.equal(await pick(existing, { speakers: [] }), "elevenlabs");
	assert.equal(await pick(existing, { callSpeech: true }), "elevenlabs");
	assert.equal(await pick(existing, { callSpeech: null }), "elevenlabs");
	assert.equal(await pick(existing, { kind: "notes" }), "elevenlabs");
	assert.equal(await pick(existing, {}, none), "elevenlabs");
	for (const chosen of ["elevenlabs", "assemblyai", "fal"])
		assert.equal(
			await pick({ ...existing, soloTranscriber: chosen }, {}),
			chosen,
		);
	assert.equal(await pick({ ...existing, transcriber: "none" }, {}), "none");
	// A hand-edited choice that cannot transcribe live is ignored.
	assert.equal(
		await pick({ ...existing, soloTranscriber: "descript" }, {}),
		"cloudflare",
	);
});

function walk(t, systemSource) {
	const directory = fs.mkdtempSync(path.join(os.tmpdir(), "uxw-solo-"));
	t.after(() => fs.rmSync(directory, { recursive: true, force: true }));
	const project = path.join(directory, "source.cap");
	const segment = path.join(project, "content/segments/segment-0");
	fs.mkdirSync(segment, { recursive: true });
	if (systemSource)
		execFileSync("ffmpeg", [
			"-v",
			"error",
			"-f",
			"lavfi",
			"-i",
			systemSource,
			"-t",
			"5",
			"-c:a",
			"aac",
			path.join(segment, "system_audio.m4a"),
		]);
	return {
		request: { directory, speakers: ["Ann"], kind: "walk" },
		sourceProject: project,
	};
}

test("system audio keeps a walk solo only while it holds no speech", async (t) => {
	const quiet = walk(t, "anullsrc=r=48000:cl=mono");
	const loud = walk(t, "sine=frequency=440");
	const absent = walk(t, null);
	for (const [journal, speech, provider] of [
		[quiet, false, "cloudflare"],
		[loud, true, "elevenlabs"],
		[absent, false, "cloudflare"],
	]) {
		assert.equal(
			await systemAudioSpeech(
				journal.request.directory,
				journal.sourceProject,
			),
			speech,
		);
		assert.equal(
			await recordingTranscriber(journal, existing, ready),
			provider,
		);
	}
	// An Instant recording has one mixed track: solo only when system audio was off.
	const directory = absent.request.directory;
	assert.equal(await systemAudioSpeech(directory, null), null);
	fs.writeFileSync(
		path.join(directory, "checkpoint-heartbeat.json"),
		JSON.stringify({ expectedAudio: { systemAudio: false } }),
	);
	assert.equal(await systemAudioSpeech(directory, null), false);
});

test("a selected provider without live jobs never makes the finish wait for them", () => {
	assert.equal(
		withSelectedLiveLimit({ transcriber: "descript" }).liveTranscription,
		false,
	);
	const cfg = { transcriber: "elevenlabs" };
	assert.equal(withSelectedLiveLimit(cfg), cfg);
});

test("live jobs ask for the provider before each request and record who answered", async (t) => {
	const root = fs.mkdtempSync(path.join(os.tmpdir(), "uxw-route-"));
	t.after(() => fs.rmSync(root, { recursive: true, force: true }));
	const store = new CheckpointStore(root, {
		recordingId: "11111111-1111-4111-8111-111111111111",
		generation: "22222222-2222-4222-8222-222222222222",
		endpoint: "",
	});
	const routes = ["cloudflare", "elevenlabs"];
	const used = [];
	const jobs = new CheckpointJobs(store, existing, {
		route: async () => routes.shift(),
		words: async (_audio, cfg) => {
			used.push(cfg.transcriber);
			return [];
		},
		materialize: async () => "synthetic.wav",
	});
	const first = jobs.prepare("segment-0:microphone", [], 0, 300000);
	const second = jobs.prepare("segment-0:microphone", [], 300000, 600000);
	await jobs.runNext();
	await jobs.runNext();
	await jobs.runNext();
	assert.deepEqual(used, ["cloudflare", "elevenlabs"]);
	assert.equal(jobs.read(first.jobId).state, "complete");
	assert.equal(jobs.read(second.jobId).state, "complete");
});
