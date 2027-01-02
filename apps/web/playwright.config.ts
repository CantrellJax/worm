import { defineConfig, devices } from "@playwright/test";

const webUrl = process.env.WEB_URL ?? "http://localhost:3000";
const outsideUrl = process.env.RESEND_BASE_URL ?? "http://127.0.0.1:4010";

export default defineConfig({
	testDir: "./__tests__/browser",
	outputDir: "./test-results",
	globalSetup: "./__tests__/browser/global-setup.ts",
	fullyParallel: true,
	forbidOnly: true,
	retries: 0,
	workers: 4,
	timeout: 60_000,
	expect: { timeout: 20_000 },
	reporter: [
		["list"],
		["json", { outputFile: "test-results/report.json" }],
		["html", { open: "never", outputFolder: "playwright-report" }],
	],
	use: {
		baseURL: webUrl,
		trace: "retain-on-failure",
		screenshot: "only-on-failure",
		// Nothing listens on port 9, so every request to another host fails at
		// once and the pages have to work without it.
		proxy: { server: "http://127.0.0.1:9", bypass: "localhost,127.0.0.1" },
	},
	projects: [
		{ name: "chromium", use: devices["Desktop Chrome"] },
		{
			name: "webkit",
			use: devices["Desktop Safari"],
			// Cap's session and password cookies are Secure, and WebKit keeps
			// those off plain http, localhost included. WebKit has the recorder
			// the tools use only on macOS.
			testIgnore:
				process.platform === "darwin"
					? /(access|library|sign-in)\.spec\.ts/
					: /(access|library|sign-in|tools)\.spec\.ts/,
		},
	],
	webServer: [
		{
			command: "bun __tests__/browser/outside-server.ts",
			url: `${outsideUrl}/emails`,
		},
		{
			command: "bun run start",
			url: `${webUrl}/login`,
			env: {
				NODE_USE_ENV_PROXY: "1",
				HTTP_PROXY: "http://127.0.0.1:9",
				HTTPS_PROXY: "http://127.0.0.1:9",
				NO_PROXY: "localhost,127.0.0.1",
			},
		},
	],
});
