import { createServer } from "node:http";

// Stands in for the two things outside Cap that the tests need: the email
// provider and somebody else's page with a Cap embed on it.
const { hostname, port } = new URL(
	process.env.RESEND_BASE_URL ?? "http://127.0.0.1:4010",
);
const emails: { to: string; subject: string; html: string }[] = [];

const hostPage = (embedUrl: string) => `<!doctype html>
<title>Somebody else's page</title>
<iframe src="${embedUrl.replaceAll("&", "&amp;").replaceAll('"', "&quot;")}" width="960" height="540" allow="autoplay; fullscreen"></iframe>
<script>
	const frame = document.querySelector("iframe");
	window.heard = [];
	window.send = (method, value) =>
		frame.contentWindow.postMessage(
			JSON.stringify({ context: "player.js", version: "0.0.11", method, value, listener: method + value }),
			"*",
		);
	window.addEventListener("message", ({ source, data }) => {
		if (source !== frame.contentWindow || typeof data !== "string") return;
		const message = JSON.parse(data);
		if (message.context !== "player.js") return;
		window.heard.push(message);
		if (message.event === "ready" && window.heard.length === 1)
			for (const name of ["play", "pause", "timeupdate", "seeked"])
				window.send("addEventListener", name);
	});
</script>`;

createServer(async (request, response) => {
	const url = new URL(request.url ?? "/", `http://${hostname}:${port}`);
	if (url.pathname === "/host") {
		response.setHeader("content-type", "text/html; charset=utf-8");
		response.end(hostPage(url.searchParams.get("embed") ?? ""));
		return;
	}
	if (url.pathname !== "/emails") {
		response.writeHead(404).end();
		return;
	}
	response.setHeader("content-type", "application/json");
	if (request.method === "POST") {
		const chunks: Buffer[] = [];
		for await (const chunk of request) chunks.push(chunk);
		const { to, subject, html } = JSON.parse(Buffer.concat(chunks).toString());
		emails.push({ to: [to].flat().join(), subject, html });
		response.end(JSON.stringify({ id: `email-${emails.length}` }));
		return;
	}
	const to = url.searchParams.get("to");
	response.end(JSON.stringify(emails.filter((email) => email.to === to)));
}).listen(Number(port), hostname);
