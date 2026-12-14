/**
 * Chimera v2 设计令牌（TypeScript 形式）。
 *
 * 与 `tokens.css` 一一对应：组件样式一律通过 CSS 变量（或 Tailwind 预设）取值；
 * 这里的常量只给需要在 JS 中计算的地方使用，例如虚拟列表行高、断点判断、
 * Tauri 原生窗口背景色、动画时长。修改任何取值时请同时修改 `tokens.css`。
 *
 * 规格说明见 `docs/DESIGN.md` §3。颜色的唯一来源是 `schemes.ts`（配色方案），这里只转出默认方案的取值。
 */

import { presetSchemes, type ColorToken, type SchemeMode, type UiColors } from "./schemes";

/** 界面主题。`system` 表示跟随系统，不在 `<html>` 上设置 `data-theme`。 */
export type UiTheme = "system" | "light" | "dark";

/** 解析后的界面明暗。 */
export type ResolvedUiTheme = SchemeMode;

/** 界面颜色令牌名（不含 `--ch-` 前缀）。定义在 schemes.ts，这里转出以保持原有导入路径。 */
export type { ColorToken } from "./schemes";

/**
 * 默认配色方案（Nord）的界面颜色，与 tokens.css 中的默认值相同（`tokens.test.ts` 校验两者一致）。
 * 其他方案与自定义方案见 schemes.ts；Tauri 原生窗口背景色等需要在 JS 中取色的地方，
 * 应按当前方案用 `resolveVariant(scheme, mode).ui` 取值，这里只是默认值。
 */
export const colors: Record<ResolvedUiTheme, UiColors> = {
  light: presetSchemes.nord.light.ui,
  dark: presetSchemes.nord.dark.ui,
};

/**
 * 书脊色：每本书按 `BookId` 稳定地取一个，用于封面、标签上的书标记、手机书籍主页页头。
 * 取自 Nord 的 Frost 与 Aurora 色组和 Polar Night，与所有配色方案无关（书的“身份色”不随方案变化）。
 * 浅色界面下作为底色（其上文字为白色，≥ 4.7:1），深色界面下用较亮的一组（其上文字为 nord0，≥ 5:1）。
 */
export const spines = {
  names: ["霜蓝", "冰青", "绯红", "暮橙", "麦黄", "苔绿", "藕紫", "岩灰"],
  /** 对应的 Nord 色（亮度经过调整，色相不变）。 */
  source: ["nord10", "nord7", "nord11", "nord12", "nord13", "nord14", "nord15", "nord3"],
  light: ["#5376a0", "#507b7b", "#b35760", "#a7614c", "#8d6f30", "#637b4c", "#8d6886", "#4c566a"],
  dark: ["#82a7d3", "#8fbcbb", "#ea888f", "#dc927a", "#ebcb8b", "#a3be8c", "#bf99b8", "#9aa5b8"],
  fgOn: { light: "#ffffff", dark: "#2e3440" },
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
export function cssVar(name: ColorToken | (string & {})): string {
  return `var(--ch-${name})`;
}
