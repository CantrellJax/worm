import type { FrameLocator, Locator, Page } from "@playwright/test";
import { colourOf } from "./films";

type Place = Page | FrameLocator;

/** The film's video element, once it can show a picture. */
export async function filmIn(place: Place) {
	const video = place.locator('[data-slot="media-player-video"]');
	await video.evaluate(
		(element: HTMLVideoElement) =>
			new Promise<void>((resolve, reject) => {
				// A seek takes the picture away again, and "loadeddata" comes once.
				const check = () => {
					if (element.error) reject(Error(element.error.message));
					if (element.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA)
						resolve();
				};
				for (const event of ["loadeddata", "canplay", "seeked", "error"])
					element.addEventListener(event, check);
				check();
			}),
	);
	return video;
}

/** Resolves when the film has played this many seconds on from where it is. */
export const plays = (video: Locator, seconds: number) =>
	video.evaluate(
		(element: HTMLVideoElement, seconds) =>
			new Promise<void>((resolve) => {
				const from = element.currentTime;
				const check = () => {
					if (element.paused || element.currentTime < from + seconds) return;
					element.removeEventListener("timeupdate", check);
					resolve();
				};
				element.addEventListener("timeupdate", check);
			}),
		seconds,
	);

export const state = (video: Locator) =>
	video.evaluate((element: HTMLVideoElement) => ({
		time: element.currentTime,
		duration: element.duration,
		paused: element.paused,
		speed: element.playbackRate,
	}));

/** The colour of the picture on the screen, read from the video itself. */
export async function pictureColour(video: Locator) {
	const pixel = await video.evaluate((element: HTMLVideoElement) => {
		if (element.seeking) return [];
		const canvas = document.createElement("canvas");
		canvas.width = 1;
		canvas.height = 1;
		const context = canvas.getContext("2d");
		context?.drawImage(element, 0, 0, 1, 1);
		return Array.from(context?.getImageData(0, 0, 1, 1).data ?? []);
	});
	return colourOf(pixel);
}

export const bigPlayButton = (place: Place) =>
	place.locator(".player-brand-play");
