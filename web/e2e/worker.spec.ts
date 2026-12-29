import { becomeOwner, expect, newSession, rows, terminal, test as base, type, withPasskeys } from "./hub";
import { WorkerHub } from "./worker";

const test = base.extend<{ worker: WorkerHub }>({
  // eslint-disable-next-line no-empty-pattern
  worker: async ({}, provide) => {
    const hub = new WorkerHub();
    await hub.start();
    await provide(hub);
    await hub.dispose();
  },
});

test("the Cloudflare hub carries a session through its own restart", async ({ browser, worker }) => {
  test.setTimeout(120_000);
  const context = await browser.newContext();
  const page = await withPasskeys(context);
  await becomeOwner(page, worker);
  await page.getByRole("button", { name: "Add a machine" }).click();
  await page.getByRole("button", { name: "Create a pairing code" }).click();
  worker.startAgent(await page.locator("dialog code", { hasText: "turtty pair" }).innerText());
  await expect(page.getByRole("status")).toContainText("is connected", { timeout: 10_000 });
  await page.getByRole("button", { name: "Close", exact: true }).click();

  await newSession(page, "cloud");
  await type(page, "echo he''llo");
  await expect(rows(page)).toContainText("hello");
  await type(page, "clear; for i in $(seq 1 20); do echo n-$i-n; sleep 0.3; done; echo do''ne");
  await expect(rows(page)).toContainText("n-2-n");
  await worker.stop();
  await expect(terminal(page)).toHaveAttribute("data-state", "connecting");
  await worker.start();
  await expect(terminal(page)).toHaveAttribute("data-state", "live", { timeout: 40_000 });
  await expect(rows(page)).toContainText("done");
  const seen = [...(await rows(page).innerText()).matchAll(/n-(\d+)-n/g)].map((match) => Number(match[1]));
  expect(seen).toEqual(Array.from({ length: 20 }, (_, i) => i + 1));

  // A large burst has to arrive complete and in order.
  await type(page, "clear; seq 1 30000; echo all-se''en");
  await expect(rows(page)).toContainText("all-seen", { timeout: 20_000 });
  await expect(rows(page)).toContainText("30000");
  await context.close();
});
