import { execFileSync } from "node:child_process";
import { tmpdir } from "node:os";
import { join } from "node:path";
import ffmpegPath from "ffmpeg-static";

export type Colour = "red" | "green" | "blue";

const ffmpeg = (args: string[]) =>
	execFileSync(ffmpegPath ?? "ffmpeg", ["-v", "error", "-y", ...args], {
		maxBuffer: 256 * 1024 * 1024,
	});

// Every film is a red, a green and a blue third with a tone under it, so the
// colour on the screen tells which part of the film is showing.
export const film = { path: join(tmpdir(), "cap-film.mp4"), seconds: 30 };
export const shortFilm = {
	path: join(tmpdir(), "cap-short-film.mp4"),
	seconds: 6,
};
export const twoSoundFilm = {
	path: join(tmpdir(), "cap-two-sound-film.mp4"),
	seconds: 6,
	sounds: 2,
};

type Film = { path: string; seconds: number; sounds?: number };

export function makeFilm({ path, seconds, sounds = 1 }: Film) {
	const third = (colour: string) => [
		"-f",
		"lavfi",
		"-i",
		`color=${colour}:s=640x360:r=30:d=${seconds / 3}`,
	];
	ffmpeg([
		...third("red"),
		...third("lime"),
		...third("blue"),
		"-f",
		"lavfi",
		"-i",
		`sine=440:d=${seconds}`,
		"-filter_complex",
		"[0][1][2]concat=n=3[v]",
		"-map",
		"[v]",
		...Array.from({ length: sounds }, () => ["-map", "3:a"]).flat(),
		"-c:v",
		"libx264",
		"-c:a",
		"aac",
		"-movflags",
		"+faststart",
		"-pix_fmt",
		"yuv420p",
		"-g",
		"30",
		path,
	]);
}

export function colourOf([red = 0, green = 0, blue = 0]: ArrayLike<number> &
	Iterable<number>): Colour | null {
	if (red > green + 60 && red > blue + 60) return "red";
	if (green > red + 60 && green > blue + 60) return "green";
	if (blue > red + 60 && blue > green + 60) return "blue";
	return null;
}

const SAMPLES_PER_SECOND = 10;

/** What a finished file holds: its length, and the colours in order. */
export function readPicture(path: string) {
	const pixels = ffmpeg([
		"-i",
		path,
		"-an",
		"-vf",
		`fps=${SAMPLES_PER_SECOND},scale=1:1`,
		"-f",
		"rawvideo",
		"-pix_fmt",
		"rgb24",
		"-",
	]);
	const colours: (Colour | null)[] = [];
	for (let at = 0; at < pixels.length; at += 3) {
		const colour = colourOf(pixels.subarray(at, at + 3));
		if (colour !== colours.at(-1)) colours.push(colour);
	}
	return { seconds: pixels.length / 3 / SAMPLES_PER_SECOND, colours };
}

/** Loudest sample of the sound, 0 to 1. Throws when the file has no sound. */
export function readLoudness(path: string) {
	const sound = ffmpeg(["-i", path, "-map", "0:a:0", "-f", "f32le", "-"]);
	const samples = new Float32Array(
		sound.buffer.slice(
			sound.byteOffset,
			sound.byteOffset + sound.byteLength - (sound.byteLength % 4),
		),
	);
	return samples.reduce((peak, sample) => Math.max(peak, Math.abs(sample)), 0);
}
