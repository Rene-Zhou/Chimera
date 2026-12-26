import { defineConfig } from "@playwright/test";

// 前端测试：在浏览器中模拟 IPC（window.chimeraInvoke），书页用 A 层样本经真实 sandbox iframe 与 bridge 握手。
// 并行 worktree 可用 CHIMERA_UI_PORT 换用其他端口（默认 4173）。
const port = Number(process.env.CHIMERA_UI_PORT ?? 4173);

export default defineConfig({
  testDir: "tests/e2e",
  testMatch: "**/*.spec.ts",
  projects: [
    { name: "chromium", use: { browserName: "chromium" } },
    // macOS WebKit 单进程跑到第 64 个用例时会卡在 page.goto。不同项目不共用进程，每组须少于 60 项。
    { name: "webkit-phone", testMatch: /\/phone\.spec\.ts/, use: { browserName: "webkit" } },
    { name: "webkit-reader", testMatch: /\/(reader|shell|sessions)\.spec\.ts/, use: { browserName: "webkit" } },
    { name: "webkit-agent", testMatch: /\/agent\.spec\.ts/, use: { browserName: "webkit" } },
    { name: "webkit-other", testIgnore: /\/(phone|reader|shell|sessions|agent)\.spec\.ts/, use: { browserName: "webkit" } },
    // 独立进程运行正式 CSP 下的问答测试，避免与阅读器累积 WebKit 上下文。
    { name: "agent-chromium", testDir: "tests/agent", use: { browserName: "chromium" } },
    { name: "agent-webkit", testDir: "tests/agent", testIgnore: /\/(security|effort)\.spec\.ts/, use: { browserName: "webkit" } },
    { name: "agent-webkit-effort", testDir: "tests/agent", testMatch: /\/effort\.spec\.ts/, use: { browserName: "webkit" } },
    { name: "agent-webkit-security", testDir: "tests/agent", testMatch: /\/security\.spec\.ts/, use: { browserName: "webkit" } },
  ],
  use: { viewport: { width: 1360, height: 820 }, baseURL: `http://127.0.0.1:${port}`, locale: "zh-CN" },
  webServer: {
    command: `pnpm exec vite preview --host 127.0.0.1 --port ${port} --strictPort`,
    url: `http://127.0.0.1:${port}`,
    // 并行 worktree 可能在同一端口预览另一份构建，不能复用它来验收当前代码。
    reuseExistingServer: false,
    timeout: 30_000,
  },
  workers: process.platform === "darwin" ? 5 : 2,
  reporter: "list",
});
