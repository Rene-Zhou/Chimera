/**
 * Chimera v2 设计令牌（TypeScript 形式）。
 *
 * 与 `tokens.css` 一一对应：组件样式一律通过 CSS 变量（或 Tailwind 预设）取值；
 * 这里的常量只给需要在 JS 中计算的地方使用，例如虚拟列表行高、断点判断、
 * Tauri 原生窗口背景色、动画时长。修改任何取值时请同时修改 `tokens.css`。
 *
 * 规格说明见 `docs/DESIGN.md` §3。
 */

/** 界面主题。`system` 表示跟随系统，不在 `<html>` 上设置 `data-theme`。 */
export type UiTheme = "system" | "light" | "dark";

/** 解析后的界面明暗。 */
export type ResolvedUiTheme = "light" | "dark";

/** 界面颜色令牌名（不含 `--ch-` 前缀）。 */
export type ColorToken =
  | "bg-chrome"
  | "bg-surface"
  | "bg-elevated"
  | "bg-sunken"
  | "bg-hover"
  | "bg-active"
  | "bg-selected"
  | "border"
  | "border-strong"
  | "border-control"
  | "fg"
  | "fg-muted"
  | "fg-subtle"
  | "accent"
  | "accent-hover"
  | "accent-soft"
  | "fg-on-accent"
  | "focus-ring"
  | "mark"
  | "mark-current"
  | "mark-fg"
  | "cite-flash"
  | "danger"
  | "danger-soft"
  | "warning"
  | "warning-soft"
  | "success"
  | "success-soft"
  | "scrim";

/** 浅色与深色界面的颜色取值（与 tokens.css 相同）。 */
export const colors: Record<ResolvedUiTheme, Record<ColorToken, string>> = {
  light: {
    "bg-chrome": "#f3f2f6",
    "bg-surface": "#ffffff",
    "bg-elevated": "#ffffff",
    "bg-sunken": "#ebe9ef",
    "bg-hover": "#e9e7ee",
    "bg-active": "#e1dee7",
    "bg-selected": "#ece6f4",
    border: "#e2e0e7",
    "border-strong": "#cfcbd6",
    "border-control": "#8e8999",
    fg: "#1f1c24",
    "fg-muted": "#5b5664",
    "fg-subtle": "#7c7787",
    accent: "#5c4676",
    "accent-hover": "#4d3a64",
    "accent-soft": "#ece6f4",
    "fg-on-accent": "#ffffff",
    "focus-ring": "#7b5fa6",
    mark: "#fce7a1",
    "mark-current": "#f5c451",
    "mark-fg": "#1f1c24",
    "cite-flash": "rgb(92 70 118 / 0.22)",
    danger: "#9f2f28",
    "danger-soft": "#fbe9e7",
    warning: "#8a5a00",
    "warning-soft": "#fbf1dc",
    success: "#2f6b45",
    "success-soft": "#e6f2ea",
    scrim: "rgb(24 20 30 / 0.32)",
  },
  dark: {
    "bg-chrome": "#18171c",
    "bg-surface": "#1e1d23",
    "bg-elevated": "#26252c",
    "bg-sunken": "#131217",
    "bg-hover": "#24232a",
    "bg-active": "#2c2b33",
    "bg-selected": "#2d2639",
    border: "#2e2c35",
    "border-strong": "#403d48",
    "border-control": "#747080",
    fg: "#e8e6ed",
    "fg-muted": "#a8a3b2",
    "fg-subtle": "#8a8594",
    accent: "#b9a6da",
    "accent-hover": "#cbbbe6",
    "accent-soft": "#2d2639",
    "fg-on-accent": "#1a1520",
    "focus-ring": "#c6b3e6",
    mark: "#5a4714",
    "mark-current": "#8c6a12",
    "mark-fg": "#f4f1f7",
    "cite-flash": "rgb(185 166 218 / 0.24)",
    danger: "#f08a80",
    "danger-soft": "#3a2523",
    warning: "#e0b55c",
    "warning-soft": "#3a3020",
    success: "#7fc79a",
    "success-soft": "#1f3328",
    scrim: "rgb(6 5 9 / 0.56)",
  },
};

/**
 * 书脊色：每本书按 `BookId` 稳定地取一个，用于封面、标签上的书标记、手机书籍主页页头。
 * 浅色界面下作为底色（其上文字为白色），深色界面下使用较亮的一组（其上文字为深色）。
 */
export const spines = {
  names: ["黛紫", "靛青", "松绿", "赭石", "朱砂", "藤黄", "苍灰", "檀褐"],
  light: ["#5c4676", "#3d5a80", "#2f6b5a", "#8a5a2b", "#9a3d3d", "#8c7322", "#56606b", "#6b4a3a"],
  dark: ["#b9a6da", "#93b3db", "#86c2ae", "#d9a877", "#e39a93", "#d8c06c", "#aab4bf", "#c9a48f"],
  fgOn: { light: "#ffffff", dark: "#1a1520" },
} as const;

/**
 * 由 BookId（内容哈希字符串）得到书脊色序号 1..8（对应 `--ch-spine-N`）。
 * 使用 FNV-1a 32 位，结果稳定且与平台无关。
 */
export function spineIndexForBook(bookId: string): number {
  let hash = 0x811c9dc5;
  for (let i = 0; i < bookId.length; i += 1) {
    hash ^= bookId.charCodeAt(i);
    hash = Math.imul(hash, 0x01000193);
  }
  return ((hash >>> 0) % spines.light.length) + 1;
}

/** 字体栈。不打包字体：拉丁字母用系统界面字体，汉字回退到各平台中文系统字体。 */
export const fonts = {
  ui: 'system-ui, -apple-system, "Segoe UI Variable Text", "Segoe UI", "PingFang SC", "Hiragino Sans GB", "Microsoft YaHei UI", "Microsoft YaHei", "Noto Sans CJK SC", "Source Han Sans SC", "Noto Sans SC", "Helvetica Neue", Arial, sans-serif, "Apple Color Emoji", "Segoe UI Emoji"',
  uiTc: 'system-ui, -apple-system, "Segoe UI Variable Text", "Segoe UI", "PingFang TC", "Microsoft JhengHei UI", "Microsoft JhengHei", "Noto Sans CJK TC", "Source Han Sans TC", "Noto Sans TC", sans-serif',
  serif:
    '"Iowan Old Style", Charter, Georgia, "Noto Serif", "Songti SC", STSong, "Noto Serif CJK SC", "Source Han Serif SC", "Noto Serif SC", SimSun, serif',
  mono: 'ui-monospace, "SF Mono", "Cascadia Mono", "Cascadia Code", Menlo, Consolas, "Noto Sans Mono", "Liberation Mono", monospace',
} as const;

/** 界面字号（px，桌面密度；CSS 中以 rem 表示）。 */
export const fontSize = {
  "2xs": 11,
  xs: 12,
  sm: 13,
  md: 14,
  lg: 16,
  xl: 20,
  "2xl": 28,
} as const;

/** 手机外壳的字号阶梯（px）。手机上界面正文用 15/17，跟随系统字号缩放。 */
export const phoneFontSize = {
  caption: 12,
  footnote: 13,
  subhead: 15,
  body: 17,
  title3: 20,
  title2: 22,
  largeTitle: 28,
} as const;

export const lineHeight = { tight: 1.25, ui: 1.5, prose: 1.75 } as const;

/** 4px 栅格（px）。 */
export const space = {
  0: 0,
  0.5: 2,
  1: 4,
  1.5: 6,
  2: 8,
  3: 12,
  4: 16,
  5: 20,
  6: 24,
  8: 32,
  10: 40,
  12: 48,
  16: 64,
} as const;

export const radius = { xs: 3, sm: 5, md: 7, lg: 10, xl: 14, sheet: 18, full: 999 } as const;

/** 动效时长（ms）。`prefers-reduced-motion` 时请用 `reducedDuration`。 */
export const duration = { instant: 80, fast: 140, base: 220, slow: 300, flash: 1600 } as const;
export const reducedDuration = { instant: 80, fast: 0, base: 80, slow: 80, flash: 2400 } as const;

export const easing = {
  standard: "cubic-bezier(0.2, 0, 0, 1)",
  exit: "cubic-bezier(0.3, 0, 1, 1)",
  linear: "linear",
} as const;

export const zIndex = { sticky: 10, panelOverlay: 30, popover: 40, dialog: 50, palette: 55, toast: 60 } as const;

/** 布局尺寸（px）。 */
export const layout = {
  titlebarH: 40,
  activitybarW: 44,
  tabbarH: 36,
  pagebarH: 36,
  statusbarH: 24,
  leftPanel: { default: 288, min: 220, max: 480 },
  rightPanel: { default: 360, min: 300, max: 560 },
  /** 停靠面板后文档区不得窄于此宽度，否则后打开的面板改为浮层。 */
  contentMinW: 560,
  /** 桌面窗口最小尺寸：保证桌面始终使用宽屏外壳。 */
  desktopWindowMin: { w: 640, h: 480 },
  phone: { topbarH: 44, toolbarH: 56, touchTarget: 44, recentPagesMax: 12 },
} as const;

/** 密度：桌面（精确指针）为 compact，触控为 touch。 */
export const density = {
  compact: { rowH: 28, row2LineH: 52, controlH: 28, iconSize: 16, treeIndent: 14 },
  touch: { rowH: 44, row2LineH: 64, controlH: 40, iconSize: 20, treeIndent: 16 },
} as const;

export const iconStroke = 1.75;

/**
 * 断点（dp / CSS px）。宽度类沿用 Android 窗口尺寸类：
 * compact < 600 ≤ medium < 840 ≤ expanded < 1200 ≤ large。
 */
export const breakpoints = { medium: 600, expanded: 840, large: 1200 } as const;

/** 手机横屏判定：宽度 ≥ 600 但高度低于此值时仍使用手机外壳。 */
export const phoneLandscapeMaxH = 480;

export type Shell = "phone" | "wide";
export type WidthClass = "compact" | "medium" | "expanded" | "large";

/** 按窗口尺寸判定宽度类。 */
export function widthClass(width: number): WidthClass {
  if (width < breakpoints.medium) return "compact";
  if (width < breakpoints.expanded) return "medium";
  if (width < breakpoints.large) return "expanded";
  return "large";
}

/**
 * 选择外壳（DESIGN.md §5.1）：宽度 < 600，或宽度 ≥ 600 但高度 < 480（手机横屏）时用手机外壳；
 * 其余用宽屏外壳（600–839 左右栏为浮层）。
 */
export function shellFor(width: number, height: number): Shell {
  if (width < breakpoints.medium) return "phone";
  if (height < phoneLandscapeMaxH) return "phone";
  return "wide";
}

/** 读取 CSS 变量的引用字符串，例如 `cssVar("accent")` → `var(--ch-accent)`。 */
export function cssVar(name: ColorToken | string): string {
  return `var(--ch-${name})`;
}
