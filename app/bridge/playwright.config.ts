import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "tests",
  testMatch: "**/*.spec.ts",
  projects: [{ name: "chromium", use: { browserName: "chromium" } },
             { name: "webkit", use: { browserName: "webkit" } }],
  use: { viewport: { width: 1360, height: 720 } },
  workers: 2,
  reporter: "list",
});
