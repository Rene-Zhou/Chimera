/**
 * 阅读内容主题（U3）。
 *
 * 书页运行在 `chm://` origin 中，界面令牌（tokens.css）进不去；主界面通过 bridge 协议的
 * `theme{css}` 消息把这里生成的 CSS 注入书页。本文件只负责**取值与基础 CSS**，
 * 不做 DOM 操作。需要逐元素处理的部分（书自带的白底、黑字、`<font color>`、`bgcolor`
 * 的颜色重映射，宽表格包裹）由 bridge.js 完成，策略见 docs/DESIGN.md §3.6。
 *
 * 注入的变量统一用 `--chimera-` 前缀，避免与书自身的 CSS 冲突。
 */

import { fonts, type ResolvedUiTheme } from "./tokens";

/** 内容主题 ID。`auto` 跟随界面明暗（浅色 → paper，深色 → night）。 */
export type ContentThemeId = "auto" | "original" | "paper" | "sepia" | "green" | "night" | "black";

/** 一个内容主题的配色。 */
export interface ContentPalette {
  /** 中文名（界面显示用；英文见 i18n 资源）。 */
  readonly label: string;
  /** 纸色：页面底色。 */
  readonly paper: string;
  /** 墨色：正文文字。 */
  readonly ink: string;
  /** 次要文字（图注、页脚）。 */
  readonly inkMuted: string;
  /** 链接。 */
  readonly link: string;
  /** 发丝线（表格边框、分隔线）。 */
  readonly rule: string;
  /** 选区底色。 */
  readonly selection: string;
  /** 搜索命中底色 / 当前命中底色。 */
  readonly mark: string;
  readonly markCurrent: string;
  /** 引用回跳闪烁色。 */
  readonly flash: string;
  /** 书中图片的滤镜：深色纸上略降亮度，不反色。 */
  readonly imageFilter: string;
  readonly scheme: "light" | "dark";
}

/** 主题取值。对比度：ink/paper ≥ 11:1，link/paper ≥ 6.5:1，inkMuted/paper ≥ 5.5:1。 */
export const contentPalettes: Record<Exclude<ContentThemeId, "auto" | "original">, ContentPalette> = {
  paper: {
    label: "白纸",
    paper: "#ffffff",
    ink: "#1f1c24",
    inkMuted: "#5b5664",
    link: "#5a3f86",
    rule: "#e2e0e7",
    selection: "rgb(92 70 118 / 0.18)",
    mark: "#fce7a1",
    markCurrent: "#f5c451",
    flash: "rgb(92 70 118 / 0.22)",
    imageFilter: "none",
    scheme: "light",
  },
  sepia: {
    label: "米黄",
    paper: "#f5eedf",
    ink: "#3a2f24",
    inkMuted: "#6b5b48",
    link: "#7a4320",
    rule: "#e2d6bf",
    selection: "rgb(122 67 32 / 0.16)",
    mark: "#f7dc8a",
    markCurrent: "#eebc45",
    flash: "rgb(122 67 32 / 0.2)",
    imageFilter: "none",
    scheme: "light",
  },
  green: {
    label: "豆沙绿",
    paper: "#c7edcc",
    ink: "#1e2b21",
    inkMuted: "#41574a",
    link: "#2b4f7e",
    rule: "#a9d4b0",
    selection: "rgb(43 79 126 / 0.18)",
    mark: "#f4e48c",
    markCurrent: "#e9c847",
    flash: "rgb(43 79 126 / 0.2)",
    imageFilter: "none",
    scheme: "light",
  },
  night: {
    label: "夜间",
    paper: "#1e1d23",
    ink: "#d4d0da",
    inkMuted: "#9c97a6",
    link: "#b9a6da",
    rule: "#34313c",
    selection: "rgb(185 166 218 / 0.26)",
    mark: "#5a4714",
    markCurrent: "#8c6a12",
    flash: "rgb(185 166 218 / 0.26)",
    imageFilter: "brightness(0.88)",
    scheme: "dark",
  },
  black: {
    label: "墨黑",
    paper: "#000000",
    ink: "#c4c0ca",
    inkMuted: "#8f8a99",
    link: "#a794cb",
    rule: "#26242b",
    selection: "rgb(167 148 203 / 0.28)",
    mark: "#4d3d10",
    markCurrent: "#7a5c0f",
    flash: "rgb(167 148 203 / 0.28)",
    imageFilter: "brightness(0.8)",
    scheme: "dark",
  },
};

/** 正文字体选择。`book` 保持书自己的字体。 */
export type ContentFont = "book" | "sans" | "serif";

/** 内容宽度（行长）。CJK 下 1em ≈ 一个汉字。 */
export type ContentWidth = "narrow" | "medium" | "wide" | "full";

export const contentWidthEm: Record<Exclude<ContentWidth, "full">, number> = {
  narrow: 32,
  medium: 38,
  wide: 46,
};

/** 用户的阅读设置（持久化在 settings 中）。 */
export interface ReadingSettings {
  theme: ContentThemeId;
  font: ContentFont;
  /** 正文字号（px），12–28。 */
  fontSize: number;
  /** 正文行高，1.4–2.2。 */
  lineHeight: number;
  width: ContentWidth;
  /** 是否对段落级元素应用行高与字号（关闭时只改颜色，完全保持书的排版）。 */
  refineTypography: boolean;
}

export const defaultReadingSettings: ReadingSettings = {
  theme: "auto",
  font: "book",
  fontSize: 17,
  lineHeight: 1.75,
  width: "medium",
  refineTypography: true,
};

/** 把 `auto` 解析为具体主题。`original` 原样返回（只注入排版，不注入颜色）。 */
export function resolveContentTheme(
  id: ContentThemeId,
  ui: ResolvedUiTheme,
): Exclude<ContentThemeId, "auto"> {
  if (id !== "auto") return id;
  return ui === "dark" ? "night" : "paper";
}

/**
 * 生成注入书页的基础 CSS（经 bridge `theme{css}` 下发）。
 *
 * 只使用保守的选择器，不改变书的布局结构：
 * - 颜色：设在 html/body 和链接上；书中元素自带的颜色由 bridge 的重映射处理。
 * - 排版：只作用于段落级文字元素，表格、定位元素、框架页不动。
 * - 搜索命中与引用闪烁使用 bridge 插入的 `mark[data-chimera-hit]` 与 `[data-chimera-flash]`。
 */
export function buildContentThemeCss(settings: ReadingSettings, ui: ResolvedUiTheme): string {
  const themeId = resolveContentTheme(settings.theme, ui);
  const lines: string[] = [];

  if (themeId !== "original") {
    const p = contentPalettes[themeId];
    lines.push(
      `:root{color-scheme:${p.scheme};--chimera-paper:${p.paper};--chimera-ink:${p.ink};` +
        `--chimera-ink-muted:${p.inkMuted};--chimera-link:${p.link};--chimera-rule:${p.rule};` +
        `--chimera-selection:${p.selection};--chimera-mark:${p.mark};` +
        `--chimera-mark-current:${p.markCurrent};--chimera-flash:${p.flash};` +
        `--chimera-image-filter:${p.imageFilter}}`,
      `html{background:var(--chimera-paper)!important}`,
      `body{background:transparent!important;color:var(--chimera-ink)!important}`,
      `a:link,a:visited{color:var(--chimera-link)!important}`,
      `hr{border-color:var(--chimera-rule)!important}`,
      `::selection{background:var(--chimera-selection)}`,
      `img,svg,video,canvas{filter:var(--chimera-image-filter)}`,
    );
  } else {
    // 原样配色：仍需要命中与闪烁的颜色，取白纸主题的值。
    const p = contentPalettes.paper;
    lines.push(
      `:root{--chimera-mark:${p.mark};--chimera-mark-current:${p.markCurrent};--chimera-flash:${p.flash}}`,
    );
  }

  lines.push(
    `mark[data-chimera-hit]{background:var(--chimera-mark);color:inherit;border-radius:2px;` +
      `box-shadow:0 0 0 1px var(--chimera-mark)}`,
    `mark[data-chimera-hit="current"]{background:var(--chimera-mark-current);` +
      `box-shadow:0 0 0 2px var(--chimera-mark-current)}`,
    `[data-chimera-flash]{background:var(--chimera-flash);border-radius:3px;` +
      `transition:background-color 1600ms linear}`,
    `[data-chimera-flash="done"]{background:transparent}`,
    `@media (prefers-reduced-motion:reduce){[data-chimera-flash]{transition-duration:2400ms}}`,
  );

  if (settings.refineTypography) {
    const family =
      settings.font === "sans" ? fonts.ui : settings.font === "serif" ? fonts.serif : null;
    const width =
      settings.width === "full" ? null : `${contentWidthEm[settings.width]}em`;
    lines.push(
      `body{font-size:${settings.fontSize}px;` +
        (width ? `max-width:${width};margin-inline:auto;` : "") +
        `padding-inline:clamp(16px,4vw,48px);` +
        `-webkit-text-size-adjust:100%;text-size-adjust:100%}`,
      `p,li,dd,dt,blockquote{line-height:${settings.lineHeight}}`,
      // 中文标点与中西文间距：渐进增强，不支持的 WebView 忽略。
      `body{text-spacing-trim:normal;text-autospace:normal;line-break:strict;` +
        `overflow-wrap:break-word}`,
    );
    if (family) {
      lines.push(`body,p,li,dd,dt,td,th,h1,h2,h3,h4,h5,h6{font-family:${family}!important}`);
    }
  }

  return lines.join("\n");
}
