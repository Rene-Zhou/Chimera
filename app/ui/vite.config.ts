import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

// 主界面只加载应用自身的资源：不引用在线字体、CDN 或任何远程地址（AGENTS.md 离线约束）。
export default defineConfig({
  plugins: [tailwindcss()],
  oxc: { jsx: { runtime: "automatic" } },
  server: { port: 5173, strictPort: true },
  preview: { port: 4173, strictPort: true },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    // WebView 均支持 modulepreload；不需要 polyfill。
    modulePreload: { polyfill: false },
    chunkSizeWarningLimit: 800,
    rolldownOptions: {
      onLog(level, log, handler) {
        // 依赖中的 "use client" 指令对单页应用无意义。
        if (log.code === "MODULE_LEVEL_DIRECTIVE") return;
        handler(level, log);
      },
    },
  },
});
