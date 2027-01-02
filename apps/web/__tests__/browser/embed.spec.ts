import type { Page } from "@playwright/test";
import { expect, test } from "./fixtures";
import { bigPlayButton, filmIn, pictureColour, plays, state } from "./player";

type Message = { event: string; value?: { seconds?: number } };
type HostWindow = Window & {
	heard: Message[];
	send: (method: string, value?: unknown) => void;
};

const hears = (page: Page, event: string) =>
	page.waitForFunction(
		(event) =>
			(window as unknown as HostWindow).heard.some(
				(message) => message.event === event,
			),
		event,
	);

const send = (page: Page, method: string, value?: unknown) =>
	page.evaluate(
		([method, value]) =>
			(window as unknown as HostWindow).send(method as string, value),
		[method, value] as const,
	);

test("another site can follow and steer an embedded film", async ({
	page,
	baseURL,
	addFilm,
}) => {
	const embed = `${baseURL}/embed/${await addFilm()}?t=12`;
	await page.goto(`${process.env.RESEND_BASE_URL}/host`);
	await page.locator("iframe").evaluate((frame: HTMLIFrameElement, src) => {
		frame.src = src;
	}, embed);
	const frame = page.frameLocator("iframe");
	const video = await filmIn(frame);
	await hears(page, "ready");
	await expect.poll(() => pictureColour(video)).toBe("green");
	expect((await state(video)).time).toBeCloseTo(12, 0);

	await bigPlayButton(frame).click();
	await plays(video, 1);
	await hears(page, "play");
	await hears(page, "timeupdate");
	expect((await state(video)).speed).toBe(1.2);

	await send(page, "setCurrentTime", 24);
	await hears(page, "seeked");
	await expect.poll(() => pictureColour(video)).toBe("blue");

	await send(page, "pause");
	await hears(page, "pause");
	expect((await state(video)).paused).toBe(true);
});
