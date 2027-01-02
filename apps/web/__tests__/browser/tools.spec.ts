import type { Page } from "@playwright/test";
import { readLoudness, readPicture, shortFilm, shortWebm } from "./films";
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

// The tool cuts an MP4 straight from the file where the browser can, and plays
// and records everything else, so each way gets its own film.
for (const [kind, film] of [
	["MP4", shortFilm],
	["WebM", shortWebm],
] as const) {
	test(`Trim cuts the start of a ${kind} film nobody has played yet`, async ({
		page,
		browserName,
	}) => {
		await page.goto("/tools/trim");
		await chooseFilm(page, film);
		await page.locator('input[type="range"]').nth(1).fill("2");
		await page.getByRole("button", { name: "Trim Video" }).click();
		const path = await download(page, /^Download/);
		const { seconds, colours } = readPicture(path);
		expect(colours).toEqual(["red"]);
		expect(seconds).toBeGreaterThan(1.6);
		expect(seconds).toBeLessThan(2.4);
		// WebKit gives Web Audio nothing but silence from a WebM film.
		if (kind === "MP4" || browserName === "chromium")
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
	const { seconds, colours } = readPicture(await download(page, /^Download/));
	expect(colours).toEqual(["green"]);
	expect(seconds).toBeGreaterThan(1.2);
	expect(seconds).toBeLessThan(2);
});

test("the GIF converter keeps the whole film", async ({ page }) => {
	await page.goto("/tools/convert/mp4-to-gif");
	await chooseFilm(page);
	await page.getByRole("button", { name: /^Convert to GIF/ }).click();
	const { seconds, colours } = readPicture(await download(page, /^Download/));
	expect(colours).toEqual(["red", "green", "blue"]);
	expect(seconds).toBeGreaterThan(shortFilm.seconds - 0.5);
	expect(seconds).toBeLessThan(shortFilm.seconds + 0.5);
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
	const { seconds, colours } = readPicture(path);
	// In WebKit the file can open on the canvas before the film is drawn on it.
	if (browserName === "webkit" && colours[0] === null) colours.shift();
	expect(colours).toEqual(["red", "green", "blue"]);
	expect(seconds).toBeGreaterThan(shortFilm.seconds / 2 - 0.5);
	expect(seconds).toBeLessThan(shortFilm.seconds / 2 + 0.5);
	expect(readLoudness(path)).toBeGreaterThan(0.01);
});
