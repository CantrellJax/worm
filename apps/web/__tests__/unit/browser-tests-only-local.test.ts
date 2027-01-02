import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { onlyLocal } from "../browser/only-local";

describe("browser tests stay on this machine", () => {
	beforeEach(() => {
		vi.stubEnv("WEB_URL", "http://localhost:3000");
		vi.stubEnv("RESEND_BASE_URL", "http://127.0.0.1:4010");
		vi.stubEnv("S3_PUBLIC_ENDPOINT", "http://localhost:9000");
		vi.stubEnv("S3_INTERNAL_ENDPOINT", "http://127.0.0.1:9000");
		vi.stubEnv("DATABASE_URL", "mysql://root@127.0.0.1:3306/cap_browser_tests");
	});
	afterEach(() => {
		vi.unstubAllEnvs();
	});

	it("starts on local services and the test database", () => {
		expect(onlyLocal()).toEqual({
			webUrl: "http://localhost:3000",
			outsideUrl: "http://127.0.0.1:4010",
		});
	});

	it.each([
		["DATABASE_URL", "mysql://root@db.example.com/cap_browser_tests"],
		["DATABASE_URL", "mysql://root@localhost.example.com/cap_browser_tests"],
		["DATABASE_URL", "mysql://root@127.0.0.1:3306/cap"],
		["S3_INTERNAL_ENDPOINT", "https://s3.example.com"],
		["S3_PUBLIC_ENDPOINT", "https://s3.example.com"],
		["RESEND_BASE_URL", "https://mail.example.com"],
		["WEB_URL", "https://app.example.com"],
	])("refuses %s=%s", (name, value) => {
		vi.stubEnv(name, value);
		expect(onlyLocal).toThrow();
	});

	it.each([
		"DATABASE_URL",
		"S3_INTERNAL_ENDPOINT",
		"S3_PUBLIC_ENDPOINT",
		"RESEND_BASE_URL",
		"WEB_URL",
	])("refuses a missing %s, which .env could fill in", (name) => {
		vi.stubEnv(name, undefined);
		expect(onlyLocal).toThrow(name);
	});
});
