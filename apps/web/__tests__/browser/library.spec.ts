import { db } from "@cap/database";
import { comments, videos } from "@cap/database/schema";
import { eq } from "drizzle-orm";
import { expect, ready, test } from "./fixtures";
import { bigPlayButton, filmIn, plays, state } from "./player";

test("the library shows a film and keeps its new name", async ({
	page,
	owner,
	addFilm,
	signInAs,
}) => {
	const name = `Film ${crypto.randomUUID()}`;
	const id = await addFilm({ name });
	await signInAs(owner);
	await page.goto("/dashboard/caps");

	const renamed = `${name} renamed`;
	const title = page.getByRole("button", { name, exact: true });
	await (await ready(title)).click();
	await page.getByRole("textbox").and(page.locator("textarea")).fill(renamed);
	await page.keyboard.press("Enter");
	await expect(
		page.getByRole("button", { name: renamed, exact: true }),
	).toBeVisible();
	await page.reload();
	const card = page.getByRole("group", { name: renamed, exact: true });
	await expect(card).toBeVisible();
	const [saved] = await db().select().from(videos).where(eq(videos.id, id));
	expect(saved?.name).toBe(renamed);

	await expect(card.locator(`a[href*="/s/${id}"]`).first()).toBeVisible();
});

test("a comment is saved with the moment of the film it was written at", async ({
	page,
	owner,
	addFilm,
	signInAs,
}) => {
	const id = await addFilm();
	await signInAs(owner);
	await page.goto(`/s/${id}`);
	const video = await filmIn(page);
	await bigPlayButton(page).click();
	await plays(video, 2);
	await video.evaluate((element: HTMLVideoElement) => element.pause());
	const { time } = await state(video);

	const words = `Comment ${crypto.randomUUID()}`;
	const composer = page.locator("textarea:visible").first();
	await (await ready(composer)).fill(words);
	await page.getByRole("button", { name: "Comment", exact: true }).click();
	await expect(page.getByText(words).first()).toBeVisible();
	await expect
		.poll(() => db().select().from(comments).where(eq(comments.videoId, id)))
		.toEqual([expect.objectContaining({ content: words, authorId: owner.id })]);
	const [comment] = await db()
		.select()
		.from(comments)
		.where(eq(comments.videoId, id));
	expect(comment?.timestamp).toBeCloseTo(time, 0);

	await page.reload();
	await expect(page.getByText(words).first()).toBeVisible();
});
