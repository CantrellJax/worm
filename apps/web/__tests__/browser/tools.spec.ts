import type { Page } from "@playwright/test";
import {
	type Colour,
	readLoudness,
	readPicture,
	shortFilm,
	twoSoundFilm,
} from "./films";
import { expect, ready, test } from "./fixtures";

const chooseFilm = async (page: Page, { path } = shortFilm) =>
	(await ready(page.locator('input[type="file"]'))).setInputFiles(path);

async function download(page: Page, name: RegExp) {
	const button = page.getByRole("button", { name });
	await button.waitFor();
	const [file] = await Promise.all([
		page.waitForEvent("download"),
		button.click(),
	]);
	const path = test.info().outputPath(file.suggestedFilename());
	await file.saveAs(path);
	return path;
}

// A recording in WebKit may open on the empty canvas and holds its last picture
// for a moment. It gets room for that, still short of the 6 seconds that went in.
function expectFilm(
	path: string,
	film: { seconds: number; colours: Colour[] },
	recordedInWebKit = false,
) {
	const { seconds, colours } = readPicture(path);
	if (recordedInWebKit && colours[0] === null) colours.shift();
	expect(colours).toEqual(film.colours);
	expect(seconds).toBeGreaterThan(film.seconds - 0.5);
	expect(seconds).toBeLessThan(film.seconds + (recordedInWebKit ? 2.5 : 0.5));
}

// Where the browser can, the tool cuts straight from the file. It plays and
// records a film with two sounds, so each way gets its own film.
for (const [kind, film] of [
	["one sound", shortFilm],
	["two sounds", twoSoundFilm],
] as const) {
	test(`Trim cuts the start of a film with ${kind} nobody has played yet`, async ({
		page,
		browserName,
	}) => {
		await page.goto("/tools/trim");
		await chooseFilm(page, film);
		await page.locator('input[type="range"]').nth(1).fill("1.7");
		await page.getByRole("button", { name: "Trim Video" }).click();
		const path = await download(page, /^Download/);
		expectFilm(
			path,
			{ seconds: 1.7, colours: ["red"] },
			browserName === "webkit" && film === twoSoundFilm,
		);
		expect(readLoudness(path)).toBeGreaterThan(0.01);
	});
}

test("Trim cuts the middle of a film", async ({ page }) => {
	await page.goto("/tools/trim");
	await chooseFilm(page);
	const [start, end] = [0, 1].map((index) =>
		page.locator('input[type="range"]').nth(index),
	);
	await start?.fill("2.2");
	await end?.fill("3.8");
	await page.getByRole("button", { name: "Trim Video" }).click();
	expectFilm(await download(page, /^Download/), {
		seconds: 1.6,
		colours: ["green"],
	});
});

test("the GIF converter keeps the whole film", async ({ page }) => {
	await page.goto("/tools/convert/mp4-to-gif");
	await chooseFilm(page);
	await page.getByRole("button", { name: /^Convert to GIF/ }).click();
	expectFilm(await download(page, /^Download/), {
		seconds: shortFilm.seconds,
		colours: ["red", "green", "blue"],
	});
});

test("the Speed tool keeps the whole film in half the time", async ({
	page,
	browserName,
}) => {
	await page.goto("/tools/video-speed-controller");
	await chooseFilm(page);
	await page.getByRole("button", { name: /^2x/ }).click();
	await page.getByRole("button", { name: "Speed Up Video (2x)" }).click();
	const path = await download(page, /^Download/);
	expectFilm(
		path,
		{ seconds: shortFilm.seconds / 2, colours: ["red", "green", "blue"] },
		browserName === "webkit",
	);
	expect(readLoudness(path)).toBeGreaterThan(0.01);
});
