/**
 * 设计体系入口。样式请引入 `./tokens.css`（Tailwind v4 再引入 `./theme.css`）。
 * 规格见 docs/DESIGN.md。
 */

export * from "./tokens";
export * from "./color";
export * from "./schemes";
export * from "./content-themes";
// tailwind-preset.ts 是构建期配置，不从这里导出，避免进入运行时包。
