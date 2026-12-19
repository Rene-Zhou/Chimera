import { defineConfig } from "vitest/config";

export default defineConfig({
  oxc: { jsx: { runtime: "automatic" } },
  test: {
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
    // 令牌校验、书页滚动条和触控悬停检查都用 `?raw` 读取 CSS，默认配置会把 CSS 导入替换为空串。
    css: { include: [/(?:tokens|scrollbars|app|phone)\.css/] },
  },
});
