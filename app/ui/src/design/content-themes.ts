/**
 * 书页配色与排版（U3）：生成 bridge `theme{css, remap}` 消息的两部分。
 *
 * 书页运行在 `chm://` origin 中，界面令牌（tokens.css）进不去；主界面把这里生成的 CSS 和重映射参数
 * 经 bridge 下发。本文件只负责**取值与基础 CSS**，不做 DOM 操作。需要逐元素处理的部分（书自带的白底、
 * 黑字、`<font color>`、`bgcolor` 的颜色重映射，宽表格包裹）由 bridge.js 完成，策略见 docs/DESIGN.md §3.6。
 *
 * 注入的变量统一用 `--chimera-` 前缀，避免与书自身的 CSS 冲突。
 */

import scrollbars from "../styles/scrollbars.css?raw";
import type { ContentRemap } from "../../../bridge/protocol";
import {
  readingSchemes,
  resolveVariant,
  isWhitePaper,
  type ColorScheme,
  type PageColors,
  type ReadingSchemeId,
  type SchemeMode,
} from "./schemes";
import { fonts } from "./tokens";

/**
 * 书页配色的选择：
 * - `follow`：跟随界面方案（默认），用当前界面方案、当前明暗的书页颜色；
 * - `original`：书的原样，不注入任何颜色（只注入排版与命中样式）；
 * - 阅读方案 ID：固定使用该阅读方案，不随界面明暗变化。
 */
export type PageSchemeChoice = "follow" | "original" | ReadingSchemeId;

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
  pageScheme: PageSchemeChoice;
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
  pageScheme: "follow",
  font: "book",
  fontSize: 17,
  lineHeight: 1.75,
  width: "medium",
  refineTypography: true,
};

/** 当前界面外观：生效的界面方案和解析后的明暗。 */
export interface AppearanceContext {
  scheme: ColorScheme;
  mode: SchemeMode;
}

/** 生成书页主题时外壳给出的额外参数。 */
export interface ContentThemeOptions {
  /**
   * 页末预留的空白高度（px），只有手机阅读页使用：外壳在书页滚到底时把“上一篇 · 目录 · 下一篇”
   * 卡片显示在这块空白上（DESIGN §5.3）。缺省为 0，即不预留。
   */
  endSpacePx?: number;
}

/**
 * 解析书页实际使用的颜色。返回 null 表示“书的原样”（不注入颜色）。
 */
export function resolvePageColors(choice: PageSchemeChoice, ctx: AppearanceContext): PageColors | null {
  if (choice === "original") return null;
  if (choice === "follow") return resolveVariant(ctx.scheme, ctx.mode).page;
  return readingSchemes[choice].page;
}

/**
 * 颜色重映射参数（bridge `theme.remap`）。以下情况为 null，bridge 撤销已做的重映射：
 * 1. “书的原样”（`page` 为 null）；
 * 2. 浅色且纸色与白色无可见差别（{@link isWhitePaper}，例如白纸、GitHub 浅色）：书的白底本来就是纸色，
 *    重映射没有可见效果，省掉一次全 DOM 遍历；书里显式写的黑字保持原样。
 *
 * 其余情况（Nord 浅色的 nord6 纸、米黄、豆沙绿、所有深色）都需要重映射；`dark` 等于纸色是否为深色。
 */
export function remapForPage(page: PageColors | null): ContentRemap | null {
  if (!page) return null;
  if (page.mode === "light" && isWhitePaper(page.paper)) return null;
  return { paper: page.paper, ink: page.ink, link: page.link, dark: page.mode === "dark" };
}

/** “书的原样”时命中与闪烁仍需要颜色：书的底色未知，按白纸取值。 */
const originalHitColors = readingSchemes.paper.page;

/**
 * 生成注入书页的基础 CSS（bridge `theme.css`）。
 *
 * 只使用保守的选择器，不改变书的布局结构：
 * - 颜色：设在 html/body 和链接上；书中元素自带的颜色由 bridge 的重映射处理。
 * - 排版：只作用于段落级文字元素，表格、定位元素、框架页不动。
 * - 搜索命中与引用闪烁使用 bridge 插入的 `mark[data-chimera-hit]` 与 `[data-chimera-flash]`。
 * - 页末空白（手机）：`html` 的下内边距，不插入任何元素。
 */
export function buildContentThemeCss(
  settings: ReadingSettings,
  ctx: AppearanceContext,
  options: ContentThemeOptions = {},
): string {
  const p = resolvePageColors(settings.pageScheme, ctx);
  const lines: string[] = [scrollbars];

  if (p) {
    lines.push(
      `:root{color-scheme:${p.mode};--chimera-scroll-ink:var(--chimera-ink);--chimera-scroll-track:var(--chimera-paper);` +
        `--chimera-paper:${p.paper};--chimera-ink:${p.ink};` +
        `--chimera-ink-muted:${p.inkMuted};--chimera-link:${p.link};--chimera-rule:${p.hairline};` +
        `--chimera-selection:${p.selection};--chimera-mark:${p.hit};` +
        `--chimera-mark-current:${p.hitCurrent};--chimera-flash:${p.flash};` +
        `--chimera-image-filter:${p.imageFilter}}`,
      `html{background:var(--chimera-paper)!important}`,
      `body{background:transparent!important;color:var(--chimera-ink)!important}`,
      `a:link,a:visited{color:var(--chimera-link)!important}`,
      `hr{border-color:var(--chimera-rule)!important}`,
      `::selection{background:var(--chimera-selection)}`,
      `img,svg,video,canvas{filter:var(--chimera-image-filter)}`,
    );
  } else {
    const o = originalHitColors;
    lines.push(`:root{--chimera-mark:${o.hit};--chimera-mark-current:${o.hitCurrent};--chimera-flash:${o.flash}}`);
  }

  lines.push(
    // 跨页时 reveal 先于 theme，mark 已按浏览器默认黄底排过版。命中底与墨色必须同时生效，
    // 不能从黄底渐变，也不能继承链接或书页彩字。原样模式只给标记本身配色。
    `mark[data-chimera-hit]{background:var(--chimera-mark)!important;color:${(p ?? originalHitColors).ink}!important;` +
      `-webkit-text-fill-color:currentColor!important;transition:none!important;border-radius:2px;` +
      `box-shadow:0 0 0 1px var(--chimera-mark)}`,
    `mark[data-chimera-hit="current"]{background:var(--chimera-mark-current)!important;` +
      `box-shadow:0 0 0 2px var(--chimera-mark-current)}`,
    // bridge 在静置后标为 done（减少动态效果时静置更久）。只淡出轮廓，保留当前命中。
    `mark[data-chimera-hit][data-chimera-flash]{outline:2px solid currentColor}`,
    `mark[data-chimera-hit][data-chimera-flash="done"]{outline-color:transparent;transition:outline-color 1600ms linear!important}`,
    `[data-chimera-flash]:not([data-chimera-hit]){background:var(--chimera-flash);border-radius:3px;` +
      `transition:background-color 1600ms linear}`,
    `[data-chimera-flash="done"]:not([data-chimera-hit]){background:transparent}`,
    `@media (prefers-reduced-motion:reduce){[data-chimera-flash]:not([data-chimera-hit]){transition-duration:2400ms}}`,
  );

  const endSpace = Math.max(0, Math.round(options.endSpacePx ?? 0));
  if (endSpace > 0) {
    lines.push(`:root{--chimera-end-space:${endSpace}px}`, `html{padding-bottom:var(--chimera-end-space)!important}`);
  }

  if (settings.refineTypography) {
    const family = settings.font === "sans" ? fonts.ui : settings.font === "serif" ? fonts.serif : null;
    const width = settings.width === "full" ? null : `${contentWidthEm[settings.width]}em`;
    lines.push(
      `body{font-size:${settings.fontSize}px;` +
        (width ? `max-width:${width};margin-inline:auto;` : "") +
        `padding-inline:clamp(16px,4vw,48px);` +
        `-webkit-text-size-adjust:100%;text-size-adjust:100%}`,
      `p,li,dd,dt,blockquote{line-height:${settings.lineHeight}}`,
      // 中文标点与中西文间距：渐进增强，不支持的 WebView 忽略。
      `body{text-spacing-trim:normal;text-autospace:normal;line-break:strict;` + `overflow-wrap:break-word}`,
    );
    if (family) {
      lines.push(`body,p,li,dd,dt,td,th,h1,h2,h3,h4,h5,h6{font-family:${family}!important}`);
    }
  }

  return lines.join("\n");
}

/** 颜色重映射参数，等价于 `remapForPage(resolvePageColors(...))`。 */
export function buildContentRemap(settings: ReadingSettings, ctx: AppearanceContext): ContentRemap | null {
  return remapForPage(resolvePageColors(settings.pageScheme, ctx));
}

/** bridge `theme` 消息的 payload（`HostToContent` 中 `type: "theme"` 的 `payload`）。 */
export interface ThemePayload {
  css: string;
  remap: ContentRemap | null;
}

/** 一次生成 bridge `theme{css, remap}` 消息的两部分。界面方案、明暗或阅读设置变化时重新调用并下发。 */
export function buildThemePayload(
  settings: ReadingSettings,
  ctx: AppearanceContext,
  options: ContentThemeOptions = {},
): ThemePayload {
  return {
    css: buildContentThemeCss(settings, ctx, options),
    remap: buildContentRemap(settings, ctx),
  };
}
