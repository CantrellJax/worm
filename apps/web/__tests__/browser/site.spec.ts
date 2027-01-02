import { expect, isFromCap, ready, test } from "./fixtures";

for (const path of ["/", "/pricing", "/download", "/tools"]) {
	test(`${path} loads everything it asks Cap for`, async ({ page }) => {
		const missing: string[] = [];
		page.on("response", (response) => {
			if (response.status() >= 400 && isFromCap(response.url()))
				missing.push(`${response.status()} ${response.url()}`);
		});
		const response = await page.goto(path);
		expect(response?.status()).toBe(200);
		await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
		await ready(page.getByRole("link", { name: "Cap Logo" }).first());
		expect(missing).toEqual([]);
	});
}

test("the pricing page changes the price with the billing cycle and the seats", async ({
	page,
}) => {
	await page.goto("/pricing");
	const cycle = page
		.getByRole("group", { name: "Billing cycle for Cap Pro" })
		.first();
	const card = page
		.locator("div, article, section")
		.filter({ has: cycle })
		.filter({ hasText: "Total" })
		.last();
	const total = card.getByText("Total", { exact: true }).locator("xpath=..");
	const other = cycle.locator('button[aria-pressed="false"]');
	const before = await total.innerText();
	await (await ready(other)).click();
	await expect(total).not.toHaveText(before);
	const oneSeat = await total.innerText();
	await card.getByRole("button", { name: "Increase user count" }).click();
	await expect(total).not.toHaveText(oneSeat);
});
