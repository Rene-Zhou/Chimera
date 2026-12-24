import { defineConfig } from "@playwright/test";

// 真实模型评测与默认测试完全分离。页面和构建资源由 Playwright 在内存中提供。
export default defineConfig({
  testDir: ".",
  testMatch: "model.live.ts",
  timeout: 600_000,
  retries: 0,
  use: { browserName: "chromium", trace: "off" },
});
