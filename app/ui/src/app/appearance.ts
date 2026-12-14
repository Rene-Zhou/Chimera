/**
 * 把明暗与配色方案应用到 `<html>`（DESIGN §3.1 约定）：
 * - 明暗：跟随系统时不设 `data-theme`，否则设 `light|dark`；
 * - 方案：Nord 即 tokens.css 默认值；其他方案注入 `buildUiSchemeCss()` 并设 `data-scheme`。
 *
 * 与 DESIGN 的差异：主界面 CSP 是 `style-src 'self'`，运行时插入的 `<style>` 会被拦截，
 * 因此方案样式用 Constructable Stylesheet（`document.adoptedStyleSheets`）注入，效果相同。
 */
import { buildUiSchemeCss, type ColorScheme, type SchemeMode, type UiTheme } from "../design";

let sheet: CSSStyleSheet | null = null;

export function applyAppearance(mode: UiTheme, scheme: ColorScheme) {
  const root = document.documentElement;
  if (mode === "system") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", mode);
  const css = scheme.id === "nord" ? "" : buildUiSchemeCss(scheme);
  if (scheme.id === "nord") root.removeAttribute("data-scheme");
  else root.setAttribute("data-scheme", scheme.id);
  if (!sheet) {
    sheet = new CSSStyleSheet();
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
  }
  sheet.replaceSync(css);
}

export function systemDark(): boolean {
  return typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: dark)").matches;
}

/** 解析后的明暗。 */
export function resolvedMode(mode: UiTheme, dark = systemDark()): SchemeMode {
  return mode === "system" ? (dark ? "dark" : "light") : mode;
}
