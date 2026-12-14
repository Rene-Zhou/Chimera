import { describe, expect, it } from "vitest";
import tokensCss from "./tokens.css?raw";
import { colorTokens, pageCssVars, presetSchemes } from "./schemes";
import { colors, spineIndexForBook, spines } from "./tokens";

/** 取出某个选择器块里的 `--name: value;` 声明。 */
function declarations(block: string): Map<string, string> {
  const out = new Map<string, string>();
  for (const m of block.matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)) {
    if (m[1] && m[2]) out.set(m[1], m[2].trim());
  }
  return out;
}

function blockAfter(css: string, marker: string): string {
  const i = css.indexOf(marker);
  if (i < 0) throw new Error(`tokens.css 中找不到 ${marker}`);
  const open = css.indexOf("{", i);
  let depth = 0;
  for (let j = open; j < css.length; j += 1) {
    if (css[j] === "{") depth += 1;
    if (css[j] === "}") {
      depth -= 1;
      if (depth === 0) return css.slice(open + 1, j);
    }
  }
  throw new Error("括号不匹配");
}

describe("tokens.css 与 schemes.ts（Nord）一致", () => {
  const root = declarations(blockAfter(tokensCss, ":root {"));
  const darkExplicit = declarations(blockAfter(tokensCss, ':root[data-theme="dark"] {'));
  const darkSystem = declarations(blockAfter(tokensCss, ':root:not([data-theme="light"]) {'));

  it("浅色默认值", () => {
    for (const t of colorTokens) expect(root.get(`--ch-${t}`), t).toBe(presetSchemes.nord.light.ui[t]);
    expect(root.get("--ch-shadow-color")).toBe(presetSchemes.nord.light.shadowRgb);
    for (const [k, v] of Object.entries(pageCssVars(presetSchemes.nord.light.page))) expect(root.get(k), k).toBe(v);
  });

  it("深色（跟随系统与显式选择两处取值相同）", () => {
    for (const block of [darkExplicit, darkSystem]) {
      for (const t of colorTokens) expect(block.get(`--ch-${t}`), t).toBe(presetSchemes.nord.dark.ui[t]);
      expect(block.get("--ch-shadow-color")).toBe(presetSchemes.nord.dark.shadowRgb);
      for (const [k, v] of Object.entries(pageCssVars(presetSchemes.nord.dark.page))) expect(block.get(k), k).toBe(v);
    }
  });

  it("书脊色", () => {
    spines.light.forEach((c, i) => expect(root.get(`--ch-spine-${i + 1}`)).toBe(c));
    spines.dark.forEach((c, i) => expect(darkExplicit.get(`--ch-spine-${i + 1}`)).toBe(c));
    expect(root.get("--ch-fg-on-spine")).toBe(spines.fgOn.light);
    expect(darkExplicit.get("--ch-fg-on-spine")).toBe(spines.fgOn.dark);
  });

  it("tokens.ts 的 colors 就是 Nord", () => {
    expect(colors.light).toBe(presetSchemes.nord.light.ui);
    expect(colors.dark).toBe(presetSchemes.nord.dark.ui);
  });
});

describe("spineIndexForBook", () => {
  it("稳定地落在 1..8", () => {
    const id = "a".repeat(64);
    expect(spineIndexForBook(id)).toBe(spineIndexForBook(id));
    for (const s of ["", "x", "0123456789abcdef", id]) {
      const n = spineIndexForBook(s);
      expect(n).toBeGreaterThanOrEqual(1);
      expect(n).toBeLessThanOrEqual(8);
    }
  });
});
