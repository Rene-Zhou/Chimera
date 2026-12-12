import { describe, expect, it } from "vitest";
import { contrastRatio, deltaE, minContrast } from "./color";
import {
  buildCustomScheme,
  buildUiSchemeCss,
  checkPageColors,
  checkVariant,
  colorTokens,
  contrastTargets,
  defaultSchemeId,
  deriveVariant,
  isCustomSchemeId,
  modeForBackground,
  nordPalette,
  presetSchemeIds,
  presetSchemes,
  readingSchemeIds,
  readingSchemes,
  resolveVariant,
  type ContrastResult,
  type SchemeMode,
} from "./schemes";
import { spines } from "./tokens";

const modes: SchemeMode[] = ["light", "dark"];

/** 失败时打印出具体哪一对不达标，便于定位。 */
function describeFailures(results: readonly ContrastResult[]): string[] {
  return results
    .filter((r) => !r.pass)
    .map((r) => `${r.rule}: ${r.fg}(${r.fgValue}) / ${r.bg}(${r.bgValue}) = ${r.ratio.toFixed(2)} < ${r.min}`);
}

describe("预置界面方案", () => {
  it("默认方案是 Nord，三个预置方案都有浅色与深色变体", () => {
    expect(defaultSchemeId).toBe("nord");
    expect(presetSchemeIds).toEqual(["nord", "github", "solarized"]);
    for (const id of presetSchemeIds) {
      expect(presetSchemes[id].light.mode).toBe("light");
      expect(presetSchemes[id].dark.mode).toBe("dark");
    }
  });

  for (const id of presetSchemeIds) {
    for (const mode of modes) {
      it(`${id} ${mode}：所有对比度规则（含正文 ≥ 7:1）达标`, () => {
        const v = presetSchemes[id][mode];
        expect(describeFailures(checkVariant(v))).toEqual([]);
      });

      it(`${id} ${mode}：令牌齐全、格式正确，明暗与背景一致`, () => {
        const v = presetSchemes[id][mode];
        for (const t of colorTokens) {
          expect(v.ui[t], t).toMatch(/^(#[0-9a-f]{6}|rgb\(\d{1,3} \d{1,3} \d{1,3} \/ 0?\.\d+\))$/);
        }
        expect(v.page.paper).toMatch(/^#[0-9a-f]{6}$/);
        expect(modeForBackground(v.ui["bg-surface"])).toBe(mode);
        expect(v.page.mode).toBe(mode);
        expect(v.shadowRgb).toMatch(/^\d{1,3} \d{1,3} \d{1,3}$/);
      });
    }
  }

  it("Nord 使用官方取值：浅色 Snow Storm 底 + Polar Night 字，深色反之，强调色来自 Frost", () => {
    const { light, dark } = presetSchemes.nord;
    expect(light.ui["bg-surface"]).toBe(nordPalette.nord6);
    expect(light.ui["bg-chrome"]).toBe(nordPalette.nord5);
    expect(light.ui.fg).toBe(nordPalette.nord0);
    expect(light.page.paper).toBe(nordPalette.nord6);
    expect(dark.ui["bg-surface"]).toBe(nordPalette.nord0);
    expect(dark.ui.fg).toBe(nordPalette.nord6);
    expect(dark.ui.accent).toBe(nordPalette.nord8);
    expect(dark.page.ink).toBe(nordPalette.nord4);
    // 浅色强调色是 nord10 沿明度轴压暗（色相不变），原色作文字只有 3.5:1
    expect(contrastRatio(nordPalette.nord10, nordPalette.nord6)).toBeLessThan(4.5);
    expect(deltaE(light.ui.accent, nordPalette.nord10)).toBeLessThan(0.12);
    expect(light.ui["mark-current"]).toBe(nordPalette.nord13);
  });

  it("没有残留旧的黛紫强调色", () => {
    const all = JSON.stringify([presetSchemes, readingSchemes, spines]).toLowerCase();
    for (const old of ["#5c4676", "#b9a6da", "#7b5fa6", "#5a3f86", "#a794cb"]) {
      expect(all).not.toContain(old);
    }
  });
});

describe("阅读方案", () => {
  it("包含白纸、米黄、豆沙绿、墨黑", () => {
    expect(readingSchemeIds).toEqual(["paper", "sepia", "green", "black"]);
    expect(readingSchemes.green.page.paper).toBe("#c7edcc");
    expect(readingSchemes.black.page.paper).toBe("#000000");
    expect(readingSchemes.black.page.mode).toBe("dark");
  });

  for (const id of readingSchemeIds) {
    it(`${id}：书页对比度规则（含正文 ≥ 7:1）达标`, () => {
      expect(describeFailures(checkPageColors(readingSchemes[id].page))).toEqual([]);
    });
  }
});

describe("书脊色", () => {
  it("浅色一组上白字 ≥ 4.5:1，深色一组上 nord0 字 ≥ 4.5:1", () => {
    expect(spines.light).toHaveLength(8);
    expect(spines.dark).toHaveLength(8);
    for (const c of spines.light) expect(contrastRatio(spines.fgOn.light, c)).toBeGreaterThanOrEqual(4.5);
    for (const c of spines.dark) expect(contrastRatio(spines.fgOn.dark, c)).toBeGreaterThanOrEqual(4.5);
  });
});

describe("resolveVariant", () => {
  it("按明暗取变体；只有一个变体时始终返回它", () => {
    expect(resolveVariant(presetSchemes.github, "dark")).toBe(presetSchemes.github.dark);
    const single = { id: "custom:x", label: "x", labelEn: "x", description: "", light: presetSchemes.nord.light };
    expect(resolveVariant(single, "dark")).toBe(presetSchemes.nord.light);
  });
});

describe("deriveVariant：从基色推导", () => {
  it("合格的基色不做调整，结果全部达标", () => {
    const { variant, report } = deriveVariant({ background: "#fbfaf7", text: "#202124", accent: "#1a6b52" });
    expect(report.mode).toBe("light");
    expect(report.adjustments).toEqual([]);
    expect(report.warnings).toEqual([]);
    expect(describeFailures(report.issues)).toEqual([]);
    expect(variant.ui["bg-surface"]).toBe("#fbfaf7");
    expect(variant.page.paper).toBe("#fbfaf7");
    expect(variant.ui.accent).toBe("#1a6b52");
  });

  it("背景决定明暗；深色背景得到深色变体", () => {
    const { variant, report } = deriveVariant({ background: "#1b1d22", text: "#e6e6e6", accent: "#e0a458" });
    expect(variant.mode).toBe("dark");
    expect(variant.page.imageFilter).toMatch(/brightness/);
    expect(describeFailures(report.issues)).toEqual([]);
  });

  it("强调色太浅时：作文字的 accent 自动压暗到 4.5:1，填充用途保留原色", () => {
    const { variant, report } = deriveVariant({ background: "#eceff4", text: "#2e3440", accent: "#88c0d0" });
    const adj = report.adjustments.find((a) => a.seed === "accent");
    expect(adj?.from).toBe("#88c0d0");
    expect(adj?.ratioBefore).toBeLessThan(4.5);
    expect(adj?.ratioAfter).toBeGreaterThanOrEqual(4.5);
    expect(variant.ui.accent).toBe(adj?.to);
    expect(variant.ui["cite-flash"]).toBe("rgb(136 192 208 / 0.22)");
    expect(minContrast(variant.ui.accent, [variant.ui["bg-chrome"], variant.ui["bg-selected"]])).toBeGreaterThanOrEqual(4.5);
    expect(describeFailures(report.issues.filter((r) => r.level === "required"))).toEqual([]);
  });

  it("文字低于 4.5:1 时自动调整到 4.5:1，并提示低于建议的 7:1", () => {
    const { variant, report } = deriveVariant({ background: "#fdf6e3", text: "#93a1a1", accent: "#268bd2" });
    const adj = report.adjustments.find((a) => a.seed === "text");
    expect(adj).toBeDefined();
    expect(contrastRatio(variant.ui.fg, "#fdf6e3")).toBeGreaterThanOrEqual(4.5);
    expect(contrastRatio(variant.ui.fg, "#fdf6e3")).toBeLessThan(contrastTargets.body);
    expect(report.warnings).toContainEqual(expect.objectContaining({ kind: "body-below-recommended" }));
    // 唯一未达标的是 recommended 级的正文 7:1
    expect(report.issues.every((r) => r.level === "recommended")).toBe(true);
  });

  it("文字在 4.5–7:1 之间时保留用户的选择，只提示", () => {
    const { variant, report } = deriveVariant({ background: "#ffffff", text: "#666666", accent: "#0b57d0" });
    expect(variant.ui.fg).toBe("#666666");
    expect(report.adjustments.some((a) => a.seed === "text")).toBe(false);
    expect(report.warnings.map((w) => w.kind)).toEqual(["body-below-recommended"]);
  });

  it("单独指定的链接色也按纸色调整", () => {
    const { variant, report } = deriveVariant({ background: "#1b1d22", text: "#e6e6e6", accent: "#e0a458", link: "#3355aa" });
    expect(report.adjustments.map((a) => a.seed)).toContain("link");
    expect(contrastRatio(variant.page.link, "#1b1d22")).toBeGreaterThanOrEqual(4.5);
  });

  it("所有派生令牌都通过 required 级检查（随机抽样的基色）", () => {
    const samples: [string, string, string][] = [
      ["#ffffff", "#000000", "#ff0000"],
      ["#f0e6d2", "#3b2f2f", "#d4a017"],
      ["#101418", "#c0c0c0", "#00ffaa"],
      ["#2b2b2b", "#f5f5f5", "#7f00ff"],
      ["#e8f4ea", "#1e2b21", "#2b4f7e"],
      ["#000000", "#9a9a9a", "#ffcc00"],
    ];
    for (const [background, text, accent] of samples) {
      const { report } = deriveVariant({ background, text, accent });
      expect(describeFailures(report.issues.filter((r) => r.level === "required")), background).toEqual([]);
    }
  });

  it("强调色与命中黄色相接近时提示", () => {
    const near = deriveVariant({ background: "#eceff4", text: "#2e3440", accent: "#d0a030" });
    expect(near.report.warnings).toContainEqual(expect.objectContaining({ kind: "accent-near-hit" }));
    const far = deriveVariant({ background: "#eceff4", text: "#2e3440", accent: "#5e81ac" });
    expect(far.report.warnings.some((w) => w.kind === "accent-near-hit")).toBe(false);
  });

  it("基色格式不对时抛出 RangeError", () => {
    expect(() => deriveVariant({ background: "white", text: "#000000", accent: "#123456" })).toThrow(RangeError);
    expect(() => deriveVariant({ background: "#ffffff", text: "#000", accent: "#123456" })).toThrow(RangeError);
  });
});

describe("buildCustomScheme：基于预置方案自定义", () => {
  it("只改强调色时沿用 Nord 的手调中性色与书页墨色", () => {
    const { scheme, reports } = buildCustomScheme({
      id: "custom:aurora",
      label: "极光",
      base: "nord",
      light: { accent: "#b48ead" },
    });
    const base = presetSchemes.nord.light;
    for (const t of ["bg-chrome", "bg-surface", "bg-elevated", "border", "fg", "fg-muted"] as const) {
      expect(scheme.light.ui[t], t).toBe(base.ui[t]);
    }
    expect(scheme.light.page.ink).toBe(base.page.ink);
    expect(scheme.light.ui.accent).not.toBe(base.ui.accent);
    expect(describeFailures(checkVariant(scheme.light).filter((r) => r.level === "required"))).toEqual([]);
    // 没有覆盖的明暗直接用预置变体
    expect(scheme.dark).toBe(presetSchemes.nord.dark);
    expect(reports.dark).toBeUndefined();
    expect(reports.light?.mode).toBe("light");
  });

  it("改背景色后重新推导中性色", () => {
    const { scheme, reports } = buildCustomScheme({
      id: "custom:warm",
      label: "暖纸",
      base: "nord",
      light: { background: "#f6f1e7" },
    });
    expect(scheme.light.ui["bg-surface"]).toBe("#f6f1e7");
    expect(scheme.light.page.paper).toBe("#f6f1e7");
    expect(scheme.light.ui["bg-chrome"]).not.toBe(presetSchemes.nord.light.ui["bg-chrome"]);
    expect(describeFailures(reports.light?.issues ?? [])).toEqual([]);
  });

  it("在浅色变体里用了深色背景时给出 mode-mismatch 提示", () => {
    const { reports } = buildCustomScheme({ id: "custom:odd", label: "odd", base: "github", light: { background: "#111111" } });
    expect(reports.light?.warnings).toContainEqual({ kind: "mode-mismatch", slot: "light", actual: "dark" });
  });

  it("ID 必须是 custom: 前缀的安全字符", () => {
    expect(isCustomSchemeId("custom:my-scheme-2")).toBe(true);
    expect(isCustomSchemeId("custom:\"]{}")).toBe(false);
    expect(isCustomSchemeId("nord")).toBe(false);
    expect(() => buildCustomScheme({ id: "nord", label: "x", base: "nord" })).toThrow(RangeError);
  });
});

describe("buildUiSchemeCss", () => {
  it("生成带 data-scheme 选择器的浅色、跟随系统深色、显式深色三段", () => {
    const css = buildUiSchemeCss(presetSchemes.github);
    expect(css).toContain(':root[data-scheme="github"]{color-scheme:light;--ch-bg-chrome:#f6f8fa');
    expect(css).toContain('@media (prefers-color-scheme: dark){:root[data-scheme="github"]:not([data-theme="light"]){color-scheme:dark;');
    expect(css).toContain(':root[data-scheme="github"][data-theme="dark"]{color-scheme:dark;--ch-bg-chrome:#010409');
    expect(css).toContain("--ch-page-paper:#0d1117");
    for (const t of colorTokens) expect(css).toContain(`--ch-${t}:`);
  });

  it("拒绝不安全的 ID", () => {
    expect(() => buildUiSchemeCss({ ...presetSchemes.nord, id: 'x"]{}*{' })).toThrow(RangeError);
  });
});
