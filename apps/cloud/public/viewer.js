const STRAY = new Set("])}>.,;:!?'\"");

// Same rule as trimStray in src/shared.ts: a message app can glue closing
// punctuation onto a pasted link, which the fragment never lets the server fix.
function trimStray(value) {
	let end = value.length;
	for (;;) {
		if (end > 0 && STRAY.has(value[end - 1])) {
			end -= 1;
			continue;
		}
		const encoded = /%([0-9a-fA-F]{2})$/.exec(value.slice(0, end));
		if (encoded && STRAY.has(String.fromCharCode(Number(`0x${encoded[1]}`)))) {
			end -= 3;
			continue;
		}
		return value.slice(0, end);
	}
}

// The page runs sandboxed and never sees the read key, only this derived
// answer credential; the server holds its SHA-256 (answerToken in src/answers.ts).
async function answerToken(readToken) {
	const digest = await crypto.subtle.digest(
		"SHA-256",
		new TextEncoder().encode(`share-answer/1:${readToken}`),
	);
	return Array.from(new Uint8Array(digest), (byte) =>
		byte.toString(16).padStart(2, "0"),
	).join("");
}

// The page stays inside this viewer so the address bar keeps /s/ID#KEY, which
// reopens after a reload or from another app; the page's own URL needs the
// session cookie and a SameSite=Strict cookie is not sent from other apps.
function showPage(src, title) {
	const frame = document.createElement("iframe");
	frame.className = "page";
	frame.title = title;
	frame.setAttribute("sandbox", "allow-scripts allow-forms");
	frame.src = src;
	document.title = title;
	document.body.className = "page-view";
	document.body.replaceChildren(frame);
	offerVoice(frame);
}

const VOICE_LIMIT_MS = 120_000;
const VOICE_TYPES = [
	"audio/webm;codecs=opus",
	"audio/mp4",
	"audio/ogg;codecs=opus",
];

const clock = (ms) => {
	const seconds = Math.floor(ms / 1000);
	return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
};

function button(text, className) {
	const element = document.createElement("button");
	element.type = "button";
	element.className = className;
	element.textContent = text;
	return element;
}

// Browsers refuse the microphone to a sandboxed page's opaque origin, so this
// viewer records on the page's behalf behind its own consent panel, which the
// page cannot draw over or click, and hands the clip back to the page.
function recordVoice(label) {
	return new Promise((resolve, reject) => {
		const panel = document.createElement("div");
		panel.className = "voice-panel";
		panel.setAttribute("role", "dialog");
		panel.setAttribute("aria-label", "Voice note");
		const text = document.createElement("p");
		text.textContent = label
			? `Record a voice note about: ${label}`
			: "Record a voice note";
		const note = document.createElement("p");
		note.className = "voice-note";
		note.textContent = "Up to 2 minutes. Nothing is sent until you press Send.";
		const start = button("Start recording", "voice-primary");
		const cancel = button("Cancel", "voice-secondary");
		const actions = document.createElement("div");
		actions.className = "voice-actions";
		actions.append(start, cancel);
		panel.append(text, note, actions);
		document.body.append(panel);
		start.focus();
		let stream;
		let recorder;
		let timer;
		const finish = (error, result) => {
			clearInterval(timer);
			for (const track of stream?.getTracks() ?? []) track.stop();
			panel.remove();
			if (error) reject(error);
			else resolve(result);
		};
		cancel.addEventListener("click", () => {
			if (recorder?.state === "recording") {
				recorder.onstop = null;
				recorder.stop();
			}
			finish(new Error("cancelled"));
		});
		start.addEventListener("click", async () => {
			start.disabled = true;
			try {
				stream = await navigator.mediaDevices.getUserMedia({ audio: true });
			} catch {
				finish(new Error("microphone unavailable"));
				return;
			}
			const mimeType = VOICE_TYPES.find((type) =>
				MediaRecorder.isTypeSupported(type),
			);
			recorder = new MediaRecorder(stream, mimeType ? { mimeType } : {});
			const parts = [];
			const began = Date.now();
			recorder.ondataavailable = (event) => {
				if (event.data.size) parts.push(event.data);
			};
			recorder.onstop = () => {
				const contentType = (recorder.mimeType || mimeType || "audio/webm")
					.split(";")[0]
					.replace(/^video\//, "audio/");
				finish(null, {
					blob: new Blob(parts, { type: contentType }),
					contentType,
					durationMs: Math.min(Date.now() - began, VOICE_LIMIT_MS),
				});
			};
			recorder.start(1000);
			text.textContent = "Recording…";
			note.textContent = `0:00 of ${clock(VOICE_LIMIT_MS)}`;
			const stop = button("Stop", "voice-primary");
			actions.replaceChildren(stop, cancel);
			stop.focus();
			stop.addEventListener("click", () => recorder.stop());
			timer = setInterval(() => {
				const elapsed = Date.now() - began;
				note.textContent = `${clock(elapsed)} of ${clock(VOICE_LIMIT_MS)}`;
				if (elapsed >= VOICE_LIMIT_MS - 500 && recorder.state === "recording")
					recorder.stop();
			}, 250);
		});
	});
}

function offerVoice(frame) {
	const available =
		!!navigator.mediaDevices?.getUserMedia &&
		typeof MediaRecorder !== "undefined";
	const send = (message) => frame.contentWindow?.postMessage(message, "*");
	frame.addEventListener("load", () => send({ type: "worm:voice", available }));
	let busy = false;
	window.addEventListener("message", (event) => {
		if (event.source !== frame.contentWindow) return;
		const { type, anchor, label } = event.data ?? {};
		if (type !== "worm:record") return;
		const tag = typeof anchor === "string" ? anchor.slice(0, 80) : "";
		if (!available || busy) {
			send({
				type: "worm:record-failed",
				anchor: tag,
				reason: available ? "busy" : "unsupported",
			});
			return;
		}
		busy = true;
		recordVoice(typeof label === "string" ? label.slice(0, 120) : "")
			.then((result) => send({ type: "worm:recorded", anchor: tag, ...result }))
			.catch((error) =>
				send({
					type:
						error.message === "cancelled"
							? "worm:record-cancelled"
							: "worm:record-failed",
					anchor: tag,
					reason: error.message,
				}),
			)
			.finally(() => {
				busy = false;
			});
	});
}

async function openShare() {
	const id = trimStray(location.pathname).split("/").at(-1);
	const base = `/api/v1/shares/${id}`;
	const token = trimStray(location.hash.slice(1));
	if (token) {
		const access = await fetch(`${base}/access`, {
			method: "POST",
			headers: { Authorization: `Bearer ${token}` },
			credentials: "same-origin",
		});
		if (!access.ok)
			throw new Error("This link has expired, was revoked, or is incomplete.");
	}
	const response = await fetch(`${base}/metadata`, {
		credentials: "same-origin",
	});
	if (!response.ok)
		throw new Error(
			"Open the full link you were sent to view this. It may have expired or been revoked.",
		);
	const share = await response.json();
	if (share.contentType === "text/html") {
		const answer =
			token && (share.questions || share.comments)
				? `#answer=${await answerToken(token)}`
				: "";
		showPage(`${base}/page${answer}`, share.title);
		return;
	}
	document.title = document.title.replace("Shared recording", share.title);
	document.getElementById("title").textContent = share.title;
	document.getElementById("status").textContent =
		`Available until ${new Date(share.expiresAt).toLocaleString()}`;
	const element = document.getElementById(
		share.contentType === "video/mp4" ? "video" : "image",
	);
	element.src = `${base}/media`;
	if (share.captions && share.contentType === "video/mp4") {
		const track = document.createElement("track");
		Object.assign(track, {
			kind: "captions",
			label: "English",
			srclang: "en",
			src: `${base}/captions`,
			default: true,
		});
		element.append(track);
	}
	element.hidden = false;
}
openShare().catch((error) => {
	document.getElementById("title").textContent = "Link unavailable";
	document.getElementById("status").textContent = error.message;
});
