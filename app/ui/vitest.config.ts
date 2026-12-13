import { defineConfig } from "vitest/config";

export default defineConfig({
  oxc: { jsx: { runtime: "automatic" } },
  test: {
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
    // 令牌校验和书页滚动条都用 `?raw` 读取 CSS，默认配置会把 CSS 导入替换为空串。
    css: { include: [/(?:tokens|scrollbars)\.css/] },
  },
});
