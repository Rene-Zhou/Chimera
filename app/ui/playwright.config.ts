import { defineConfig } from "@playwright/test";

// 前端测试：在浏览器中模拟 IPC（window.chimeraInvoke），书页用 A 层样本经真实 sandbox iframe 与 bridge 握手。
// 并行 worktree 可用 CHIMERA_UI_PORT 换用其他端口（默认 4173）。
const port = Number(process.env.CHIMERA_UI_PORT ?? 4173);

export default defineConfig({
  testDir: "tests/e2e",
  testMatch: "**/*.spec.ts",
  projects: [
    { name: "chromium", use: { browserName: "chromium" } },
    { name: "webkit", use: { browserName: "webkit" } },
  ],
  use: { viewport: { width: 1360, height: 820 }, baseURL: `http://127.0.0.1:${port}`, locale: "zh-CN" },
  webServer: {
    command: `pnpm exec vite preview --host 127.0.0.1 --port ${port} --strictPort`,
    url: `http://127.0.0.1:${port}`,
    // 并行 worktree 可能在同一端口预览另一份构建，不能复用它来验收当前代码。
    reuseExistingServer: false,
    timeout: 30_000,
  },
  // macOS WebKit 单进程累计超过 ~60 个上下文后易在 page.goto 卡住；用 3 个 worker 将每进程分摊到 ~35 个用例。
  workers: process.platform === "darwin" ? 3 : 2,
  reporter: "list",
});
