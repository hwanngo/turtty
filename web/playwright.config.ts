import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  testDir: "e2e",
  timeout: 45_000,
  workers: 3,
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  reporter: "list",
  use: { trace: "retain-on-failure" },
  projects: [
    {
      name: "chromium",
      use: {
        ...devices["Desktop Chrome"],
        // Terminals are then drawn as HTML, whose text the tests can read. One test turns it on again.
        launchOptions: { args: ["--disable-3d-apis"] },
      },
    },
  ],
});
