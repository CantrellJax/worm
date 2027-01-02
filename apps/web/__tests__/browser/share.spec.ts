import { film } from "./films";
import { expect, test } from "./fixtures";
import { bigPlayButton, filmIn, pictureColour, plays, state } from "./player";

test("a shared film plays, pauses and seeks", async ({ page, addFilm }) => {
	await page.goto(`/s/${await addFilm()}`);
	const video = await filmIn(page);
	expect((await state(video)).duration).toBeCloseTo(film.seconds, 0);
	await bigPlayButton(page).click();
	await plays(video, 2);
	expect(await pictureColour(video)).toBe("red");

	await video.hover();
	const seekBar = page.locator('[data-slot="media-player-seek"]');
	const width = (await seekBar.boundingBox())?.width ?? 0;
	await seekBar.click({ position: { x: width * 0.45, y: 2 } });
	await expect.poll(() => pictureColour(video)).toBe("green");
	await plays(video, 1);

	await video.hover();
	await page.getByRole("button", { name: "Pause", exact: true }).click();
	await expect.poll(async () => (await state(video)).paused).toBe(true);
	const { time } = await state(video);
	expect(time).toBeGreaterThan(film.seconds * 0.4);
	expect(time).toBeLessThan(film.seconds * 0.6);

	await page.getByRole("button", { name: /^Forward/ }).click();
	await expect
		.poll(async () => (await state(video)).time)
		.toBeGreaterThan(time + 1);

	await seekBar.click({ position: { x: width * 0.9, y: 2 } });
	await expect.poll(() => pictureColour(video)).toBe("blue");
	expect((await state(video)).paused).toBe(true);
});

test("a film that loads before the page's scripts starts at Cap's speed", async ({
	page,
	addFilm,
	browserName,
}) => {
	const id = await addFilm();
	// Safari gets the film after the scripts, so there is nothing to hold back.
	const scripts = Promise.withResolvers<void>();
	if (browserName === "webkit") scripts.resolve();
	await page.route("**/_next/static/**/*.js*", async (route) => {
		await scripts.promise;
		await route.continue();
	});
	await page.goto(`/s/${id}`, { waitUntil: "commit" });
	const video = await filmIn(page);
	scripts.resolve();
	await bigPlayButton(page).click();
	await plays(video, 2);
	expect((await state(video)).speed).toBe(1.2);
});
