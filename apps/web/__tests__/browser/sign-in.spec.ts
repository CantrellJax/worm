import { db } from "@cap/database";
import { users } from "@cap/database/schema";
import type { Page } from "@playwright/test";
import { eq } from "drizzle-orm";
import { expect, ready, test } from "./fixtures";

async function askForCode(page: Page, email: string) {
	await page.goto("/login");
	const box = await ready(page.locator('input[name="email"]'));
	await box.fill(email);
	await page.getByRole("button", { name: "Login with email" }).click();
	await page.waitForURL("**/verify-otp?**");
	const response = await page.request.get(
		`${process.env.RESEND_BASE_URL}/emails?to=${encodeURIComponent(email)}`,
	);
	const emails: { html: string }[] = await response.json();
	expect(emails).toHaveLength(1);
	const code = emails[0]?.html.match(/\b\d{6}\b/)?.[0];
	if (!code) throw Error("The email holds no code");
	return code;
}

async function enterCode(page: Page, code: string) {
	const box = page.locator('input[inputmode="numeric"]').first();
	await (await ready(box)).click();
	await page.keyboard.type(code);
	await page.getByRole("button", { name: "Verify Code" }).click();
}

test("a new person signs in with the code from the email", async ({ page }) => {
	const email = `new-${crypto.randomUUID()}@example.com`;
	await enterCode(page, await askForCode(page, email));
	await page.waitForURL("**/onboarding/**");
	const [user] = await db().select().from(users).where(eq(users.email, email));
	expect(user?.emailVerified).toBeTruthy();
});

test("a wrong code signs nobody in", async ({ page, owner }) => {
	const code = await askForCode(page, owner.email);
	await enterCode(page, code === "111111" ? "222222" : "111111");
	await expect(page.getByText("Invalid code")).toBeVisible();
	await page.goto("/dashboard/caps");
	await page.waitForURL("**/login**");
});

test("an owner signs in and lands in the library", async ({ page, owner }) => {
	await page.goto("/dashboard/caps");
	await page.waitForURL("**/login**");
	await enterCode(page, await askForCode(page, owner.email));
	await page.waitForURL("**/dashboard/caps**");
});
