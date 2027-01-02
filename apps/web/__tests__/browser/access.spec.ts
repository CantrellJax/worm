import { expect, ready, test } from "./fixtures";
import { bigPlayButton, filmIn, plays } from "./player";

test("a private film stays closed to other people", async ({
	page,
	addFilm,
	owner,
}) => {
	const id = await addFilm({ public: false });
	await page.goto(`/s/${id}`);
	await expect(page.getByRole("heading").first()).toBeVisible();
	await expect(page.locator("video")).toHaveCount(0);
	await page.goto(`/embed/${id}`);
	await expect(page.getByRole("heading").first()).toBeVisible();
	await expect(page.locator("video")).toHaveCount(0);
	const playlist = await page.request.get(
		`/api/playlist?userId=${owner.id}&videoId=${id}&videoType=mp4`,
		{ maxRedirects: 0 },
	);
	expect(playlist.status()).toBeGreaterThanOrEqual(400);
});

test("a film with a password opens with the right password only", async ({
	page,
	addFilm,
	owner,
}) => {
	const id = await addFilm({ password: "three colours" });
	const playlist = `/api/playlist?userId=${owner.id}&videoId=${id}&videoType=mp4`;
	await page.goto(`/s/${id}`);
	const password = page.getByLabel("Password");
	await (await ready(password)).fill("two colours");
	await password.press("Enter");
	await expect(page.locator("form").getByRole("alert")).toBeVisible();
	await expect(page.locator("video")).toHaveCount(0);
	const closed = await page.request.get(playlist, { maxRedirects: 0 });
	expect(closed.status()).toBeGreaterThanOrEqual(400);

	await password.fill("three colours");
	await password.press("Enter");
	const video = await filmIn(page);
	await bigPlayButton(page).click();
	await plays(video, 1);
});

test("an embedded film with a password opens with Enter", async ({
	page,
	addFilm,
}) => {
	await page.goto(`/embed/${await addFilm({ password: "three colours" })}`);
	const password = await ready(page.getByLabel("Password", { exact: true }));
	await password.fill("three colours");
	await password.press("Enter");
	const video = await filmIn(page);
	await bigPlayButton(page).click();
	await plays(video, 1);
});
