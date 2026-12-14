import { describe, expect, it } from "vitest";
import type { ContentRemap, HostToContent } from "../../../bridge/protocol";
import {
  buildContentRemap,
  buildContentThemeCss,
  buildThemePayload,
  defaultReadingSettings,
  remapForPage,
  resolvePageColors,
  type AppearanceContext,
  type ReadingSettings,
  type ThemePayload,
} from "./content-themes";
import { buildCustomScheme, presetSchemes, readingSchemes } from "./schemes";

const nordLight: AppearanceContext = { scheme: presetSchemes.nord, mode: "light" };
const nordDark: AppearanceContext = { scheme: presetSchemes.nord, mode: "dark" };
const githubLight: AppearanceContext = { scheme: presetSchemes.github, mode: "light" };
const settings = (over: Partial<ReadingSettings> = {}): ReadingSettings => ({ ...defaultReadingSettings, ...over });

// 编译期：ThemePayload 必须与 bridge 协议中 theme 消息的 payload 完全一致。
type ProtocolThemePayload = Extract<HostToContent, { type: "theme" }>["payload"];
const _toProtocol = (p: ThemePayload): ProtocolThemePayload => p;
const _fromProtocol = (p: ProtocolThemePayload): ThemePayload => p;
void _toProtocol;
void _fromProtocol;

describe("书页配色的解析", () => {
  it("默认跟随界面方案", () => {
    expect(defaultReadingSettings.pageScheme).toBe("follow");
    expect(resolvePageColors("follow", nordLight)).toBe(presetSchemes.nord.light.page);
    expect(resolvePageColors("follow", nordDark)).toBe(presetSchemes.nord.dark.page);
  });

  it("单独指定阅读方案时不随界面明暗变化", () => {
    expect(resolvePageColors("sepia", nordDark)).toBe(readingSchemes.sepia.page);
    expect(resolvePageColors("black", nordLight)).toBe(readingSchemes.black.page);
  });

  it("书的原样返回 null", () => {
    expect(resolvePageColors("original", nordDark)).toBeNull();
  });

  it("跟随自定义方案", () => {
    const { scheme } = buildCustomScheme({ id: "custom:t", label: "t", base: "nord", dark: { accent: "#ebcb8b" } });
    expect(resolvePageColors("follow", { scheme, mode: "dark" })?.link).toBe(scheme.dark.page.link);
  });
});

describe("颜色重映射 remap 的 null 条件", () => {
  it("书的原样 → null", () => {
    expect(buildContentRemap(settings({ pageScheme: "original" }), nordLight)).toBeNull();
    expect(remapForPage(null)).toBeNull();
  });

  it("浅色白纸（白纸阅读方案、GitHub 浅色）→ null", () => {
    expect(buildContentRemap(settings({ pageScheme: "paper" }), nordDark)).toBeNull();
    expect(buildContentRemap(settings(), githubLight)).toBeNull();
  });

  it("Nord 浅色的纸色不是白色 → 需要重映射，dark 为 false", () => {
    const remap = buildContentRemap(settings(), nordLight);
    expect(remap).toEqual<ContentRemap>({ paper: "#eceff4", ink: "#2e3440", link: "#42638d", dark: false });
  });

  it("米黄、豆沙绿 → 需要重映射", () => {
    expect(buildContentRemap(settings({ pageScheme: "sepia" }), nordLight)?.paper).toBe("#f5eedf");
    expect(buildContentRemap(settings({ pageScheme: "green" }), nordLight)?.dark).toBe(false);
  });

  it("所有深色（跟随深色界面、墨黑）→ 需要重映射，dark 为 true", () => {
    expect(buildContentRemap(settings(), nordDark)).toEqual<ContentRemap>({
      paper: "#2e3440",
      ink: "#d8dee9",
      link: "#88c0d0",
      dark: true,
    });
    expect(buildContentRemap(settings({ pageScheme: "black" }), githubLight)?.dark).toBe(true);
    expect(buildContentRemap(settings(), { scheme: presetSchemes.github, mode: "dark" })?.dark).toBe(true);
  });

  it("接近白但有可见色差的纸（Solarized 浅色）→ 需要重映射", () => {
    expect(buildContentRemap(settings(), { scheme: presetSchemes.solarized, mode: "light" })).not.toBeNull();
  });

  it("remap 中的颜色都是 #rrggbb", () => {
    for (const ctx of [nordLight, nordDark, { scheme: presetSchemes.solarized, mode: "dark" } as const]) {
      const r = buildContentRemap(settings(), ctx);
      for (const v of [r?.paper, r?.ink, r?.link]) expect(v).toMatch(/^#[0-9a-f]{6}$/);
    }
  });
});

describe("buildContentThemeCss", () => {
  it("注入纸色、墨色、链接色与命中样式", () => {
    const css = buildContentThemeCss(settings(), nordLight);
    expect(css).toContain("--chimera-paper:#eceff4");
    expect(css).toContain("--chimera-ink:#2e3440");
    expect(css).toContain("--chimera-link:#42638d");
    expect(css).toContain("mark[data-chimera-hit]");
    expect(css).toContain('[data-chimera-flash="done"]');
    expect(css).toContain("color-scheme:light");
  });

  it("书的原样不注入纸色和墨色，但保留命中与闪烁颜色", () => {
    const css = buildContentThemeCss(settings({ pageScheme: "original" }), nordDark);
    expect(css).not.toContain("--chimera-paper");
    expect(css).not.toContain("html{background");
    expect(css).toContain(`--chimera-mark:${readingSchemes.paper.page.hit}`);
  });

  it("深色书页给图片降亮度、不反色", () => {
    const css = buildContentThemeCss(settings(), nordDark);
    expect(css).toContain("--chimera-image-filter:brightness(0.9)");
    expect(css).not.toContain("invert");
  });

  it("关闭优化排版时只改颜色", () => {
    const css = buildContentThemeCss(settings({ refineTypography: false, font: "serif" }), nordLight);
    expect(css).not.toContain("font-size:");
    expect(css).not.toContain("line-height");
    expect(css).not.toContain("font-family");
  });

  it("排版：字号、行高、行宽与字体", () => {
    const css = buildContentThemeCss(settings({ fontSize: 19, lineHeight: 1.8, width: "narrow", font: "serif" }), nordLight);
    expect(css).toContain("font-size:19px");
    expect(css).toContain("line-height:1.8");
    expect(css).toContain("max-width:32em");
    expect(css).toContain("Songti SC");
  });

  it("手机页末空白只在给出 endSpacePx 时出现", () => {
    expect(buildContentThemeCss(settings(), nordLight)).not.toContain("--chimera-end-space");
    const css = buildContentThemeCss(settings(), nordLight, { endSpacePx: 132.4 });
    expect(css).toContain("--chimera-end-space:132px");
    expect(css).toContain("html{padding-bottom:var(--chimera-end-space)!important}");
  });
});

describe("buildThemePayload", () => {
  it("同时给出 css 与 remap", () => {
    const p = buildThemePayload(settings({ pageScheme: "sepia" }), nordDark);
    expect(p.css).toContain("--chimera-paper:#f5eedf");
    expect(p.remap).toEqual({ paper: "#f5eedf", ink: "#3a2f24", link: "#7a4320", dark: false });
    expect(buildThemePayload(settings({ pageScheme: "original" }), nordDark).remap).toBeNull();
  });
});

it("跟随、单独配色和原样书页均使用外壳的细滚动条", () => {
  for (const pageScheme of ["follow", "black", "original"] as const) {
    const css = buildContentThemeCss(settings({ pageScheme, refineTypography: false }), nordDark);
    expect(css).toContain("::-webkit-scrollbar { width: 9px; height: 9px; }");
    expect(css).toContain("::-webkit-scrollbar-thumb:hover");
    expect(css).toContain("scrollbar-width: thin");
  }
});
