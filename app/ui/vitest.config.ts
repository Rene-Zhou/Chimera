import { defineConfig } from "vitest/config";

export default defineConfig({
  oxc: { jsx: { runtime: "automatic" } },
  test: {
    include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
    // tokens.test.ts 以 `?raw` 读取 tokens.css 校验与 schemes.ts 一致；默认配置会把 CSS 导入替换为空串。
    css: { include: [/tokens\.css/] },
  },
});
