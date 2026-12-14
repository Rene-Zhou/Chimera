/**
 * 配色方案（U3）：界面令牌与书页颜色的唯一来源。规格与取值理由见 docs/DESIGN.md §3.2–§3.6。
 *
 * - **界面方案**（{@link ColorScheme}）：同时给出界面令牌和书页颜色，通常有浅色、深色两个变体。
 *   预置 Nord（默认）、GitHub、Solarized；用户可以基于任一预置方案自定义（{@link buildCustomScheme}）。
 * - **阅读方案**（{@link ReadingScheme}）：只有书页颜色，单一明暗：白纸、米黄、豆沙绿、墨黑。
 *   书页默认跟随界面方案，也可以单独指定一个阅读方案，或选“书的原样”（不注入颜色）。
 *
 * 取值都是 `#rrggbb` 或 `rgb(r g b / a)`。对比度规则见 {@link contrastRules}；预置方案全部达标，
 * 由 `schemes.test.ts` 保证。
 */

import {
  bestOn,
  composite,
  contrastRatio,
  deltaE,
  ensureContrast,
  isHex6,
  minContrast,
  mix,
  parseColor,
  relativeLuminance,
  shiftLightness,
  toHex,
  toOklch,
  withAlpha,
} from "./color";

// ───────────────────────── 类型 ─────────────────────────

/** 明暗。 */
export type SchemeMode = "light" | "dark";

/** 界面颜色令牌名（不含 `--ch-` 前缀），与 tokens.css 一一对应。 */
export const colorTokens = [
  "bg-chrome",
  "bg-surface",
  "bg-elevated",
  "bg-sunken",
  "bg-hover",
  "bg-active",
  "bg-selected",
  "border",
  "border-strong",
  "border-control",
  "fg",
  "fg-muted",
  "fg-subtle",
  "accent",
  "accent-hover",
  "accent-soft",
  "fg-on-accent",
  "focus-ring",
  "mark",
  "mark-current",
  "mark-fg",
  "cite-flash",
  "danger",
  "danger-soft",
  "warning",
  "warning-soft",
  "success",
  "success-soft",
  "scrim",
] as const;

export type ColorToken = (typeof colorTokens)[number];

/** 一个变体的全部界面颜色。 */
export type UiColors = Readonly<Record<ColorToken, string>>;

/**
 * 书页颜色。经 bridge `theme{css, remap}` 注入书页（content-themes.ts），
 * 手机阅读页的工具栏、页末导航等贴着书页的外壳元素也用这组颜色（`--ch-page-*`）。
 */
export interface PageColors {
  readonly mode: SchemeMode;
  /** 纸色：页面底色。 */
  readonly paper: string;
  /** 墨色：正文。 */
  readonly ink: string;
  /** 次要文字（图注、页脚、页末导航的说明）。 */
  readonly inkMuted: string;
  readonly link: string;
  /** 发丝线：表格边框、分隔线。 */
  readonly hairline: string;
  /** 选区底色（半透明）。 */
  readonly selection: string;
  /** 搜索命中 / 当前命中底色（其上文字为 ink）。 */
  readonly hit: string;
  readonly hitCurrent: string;
  /** 引用回跳闪烁色（半透明）。 */
  readonly flash: string;
  /** 书中图片的滤镜：深色纸上略降亮度，不反色。 */
  readonly imageFilter: string;
}

/** 推导一个变体所需的基色。预置方案也给出基色，作为用户自定义的起点。 */
export interface SchemeSeeds {
  /** 背景：书页纸色与界面 `bg-surface`。决定明暗。 */
  readonly background: string;
  /** 文字：正文与界面 `fg`。 */
  readonly text: string;
  /** 强调色：位置、焦点、引用、主按钮。 */
  readonly accent: string;
  /** 链接色，可选；缺省时用强调色（按书页对比度调整后）。 */
  readonly link?: string;
}

/** 方案的一个明暗变体。 */
export interface SchemeVariant {
  readonly mode: SchemeMode;
  readonly seeds: SchemeSeeds;
  readonly ui: UiColors;
  /** 阴影颜色的 RGB 三元组（`--ch-shadow-color`），例如 `"46 52 64"`。 */
  readonly shadowRgb: string;
  readonly page: PageColors;
}

/** 界面配色方案。至少有一个变体；只有一个变体时不随明暗切换。 */
export interface ColorScheme {
  readonly id: string;
  /** 中文名（英文见 `labelEn`；界面文案走 i18n，这里只作默认值）。 */
  readonly label: string;
  readonly labelEn: string;
  /** 一句话说明（设置里的副标题）。 */
  readonly description: string;
  readonly light?: SchemeVariant;
  readonly dark?: SchemeVariant;
}

/** 预置界面方案 ID。 */
export type PresetSchemeId = "nord" | "github" | "solarized";

/** 有浅色和深色两个变体的方案（所有预置方案）。 */
export type DualScheme = ColorScheme & { readonly light: SchemeVariant; readonly dark: SchemeVariant };

/** 阅读方案 ID（只影响书页）。 */
export type ReadingSchemeId = "paper" | "sepia" | "green" | "black";

export interface ReadingScheme {
  readonly id: ReadingSchemeId;
  readonly label: string;
  readonly labelEn: string;
  readonly description: string;
  readonly page: PageColors;
}

// ───────────────────────── 预置：Nord（默认） ─────────────────────────

/**
 * Nord 官方 16 色（https://www.nordtheme.com/docs/colors-and-palettes）。
 * Polar Night 0–3、Snow Storm 4–6、Frost 7–10、Aurora 11–15。
 */
export const nordPalette = {
  nord0: "#2e3440",
  nord1: "#3b4252",
  nord2: "#434c5e",
  nord3: "#4c566a",
  nord4: "#d8dee9",
  nord5: "#e5e9f0",
  nord6: "#eceff4",
  nord7: "#8fbcbb",
  nord8: "#88c0d0",
  nord9: "#81a1c1",
  nord10: "#5e81ac",
  nord11: "#bf616a",
  nord12: "#d08770",
  nord13: "#ebcb8b",
  nord14: "#a3be8c",
  nord15: "#b48ead",
} as const;

const nordLight: SchemeVariant = {
  mode: "light",
  seeds: { background: "#eceff4", text: "#2e3440", accent: "#5e81ac" },
  ui: {
    "bg-chrome": "#e5e9f0", // nord5
    "bg-surface": "#eceff4", // nord6
    "bg-elevated": "#f6f7fa", // nord6 提亮：弹出层要浮在 surface 之上
    "bg-sunken": "#dee3ed",
    "bg-hover": "#e0e5ee",
    "bg-active": "#d8dee9", // nord4
    "bg-selected": "#d4dde9", // nord10 16% 叠在 nord6 上
    border: "#d8dee9", // nord4
    "border-strong": "#bac1ce",
    "border-control": "#7e8696",
    fg: "#2e3440", // nord0
    "fg-muted": "#4c566a", // nord3
    "fg-subtle": "#798191",
    accent: "#42638d", // nord10 压暗：原色在 nord6 上只有 3.5:1，作文字需 ≥ 4.5:1
    "accent-hover": "#32527b",
    "accent-soft": "#d4dde9",
    "fg-on-accent": "#eceff4",
    "focus-ring": "#5d7faa", // ≈ nord10
    mark: "#ecd9b4", // nord13 62% 叠在 nord6 上
    "mark-current": "#ebcb8b", // nord13
    "mark-fg": "#2e3440",
    "cite-flash": "rgb(94 129 172 / 0.22)",
    danger: "#9e444e", // nord11 压暗
    "danger-soft": "#e7d8dd",
    warning: "#95513c", // nord12 压暗
    "warning-soft": "#e9dede",
    success: "#566e40", // nord14 压暗
    "success-soft": "#e0e7e3",
    scrim: "rgb(46 52 64 / 0.32)",
  },
  shadowRgb: "46 52 64",
  page: {
    mode: "light",
    paper: "#eceff4",
    ink: "#2e3440",
    inkMuted: "#4c566a",
    link: "#42638d",
    hairline: "#d8dee9",
    selection: "rgb(94 129 172 / 0.24)",
    hit: "#ecd9b4",
    hitCurrent: "#ebcb8b",
    flash: "rgb(94 129 172 / 0.22)",
    imageFilter: "none",
  },
};

const nordDark: SchemeVariant = {
  mode: "dark",
  seeds: { background: "#2e3440", text: "#eceff4", accent: "#88c0d0" },
  ui: {
    "bg-chrome": "#242933", // nord0 再压暗一级：侧栏与文档区要分得开
    "bg-surface": "#2e3440", // nord0
    "bg-elevated": "#3b4252", // nord1
    "bg-sunken": "#1c2028",
    "bg-hover": "#363c4b",
    "bg-active": "#434c5e", // nord2
    "bg-selected": "#384350", // nord8 12% 叠在 nord0 上
    border: "#3b4252", // nord1
    "border-strong": "#434c5e", // nord2
    "border-control": "#838d9f",
    fg: "#eceff4", // nord6
    "fg-muted": "#a6aebd",
    "fg-subtle": "#838d9e",
    accent: "#88c0d0", // nord8
    "accent-hover": "#98d0e0",
    "accent-soft": "#384350",
    "fg-on-accent": "#2e3440",
    "focus-ring": "#88c0d0",
    mark: "#5b4b28", // nord13 色相，低明度：其上仍用浅色字
    "mark-current": "#705a2c",
    "mark-fg": "#eceff4",
    "cite-flash": "rgb(136 192 208 / 0.24)",
    danger: "#f59199", // nord11 提亮：原色在 nord1 上只有 2.5:1
    "danger-soft": "#4a3e49",
    warning: "#eda189", // nord12 提亮
    "warning-soft": "#4c444a",
    success: "#a8c390", // ≈ nord14
    "success-soft": "#434d4f",
    scrim: "rgb(15 17 22 / 0.6)",
  },
  shadowRgb: "0 0 0",
  page: {
    mode: "dark",
    paper: "#2e3440", // nord0
    ink: "#d8dee9", // nord4：比界面 fg 暗一级，降低大段文字的眩光
    inkMuted: "#a6aebd",
    link: "#88c0d0",
    hairline: "#434c5e",
    selection: "rgb(136 192 208 / 0.26)",
    hit: "#5b4b28",
    hitCurrent: "#705a2c",
    flash: "rgb(136 192 208 / 0.24)",
    imageFilter: "brightness(0.9)",
  },
};

// ───────────────────────── 预置：GitHub（Primer） ─────────────────────────

const githubLight: SchemeVariant = {
  mode: "light",
  seeds: { background: "#ffffff", text: "#1f2328", accent: "#0969da" },
  ui: {
    "bg-chrome": "#f6f8fa",
    "bg-surface": "#ffffff",
    "bg-elevated": "#ffffff",
    "bg-sunken": "#eff2f5",
    "bg-hover": "#eff2f5",
    "bg-active": "#e6eaef",
    "bg-selected": "#ddf4ff",
    border: "#d1d9e0",
    "border-strong": "#c1cad4",
    "border-control": "#818b98",
    fg: "#1f2328",
    "fg-muted": "#59636e",
    "fg-subtle": "#818b98",
    accent: "#0969da",
    "accent-hover": "#0550ae",
    "accent-soft": "#ddf4ff",
    "fg-on-accent": "#ffffff",
    "focus-ring": "#0969da",
    mark: "#fbe7a6",
    "mark-current": "#f2cc60",
    "mark-fg": "#1f2328",
    "cite-flash": "rgb(9 105 218 / 0.16)",
    danger: "#d1242f",
    "danger-soft": "#ffebe9",
    warning: "#9a6700",
    "warning-soft": "#fff8c5",
    success: "#1a7f37",
    "success-soft": "#dafbe1",
    scrim: "rgb(31 35 40 / 0.3)",
  },
  shadowRgb: "31 35 40",
  page: {
    mode: "light",
    paper: "#ffffff",
    ink: "#1f2328",
    inkMuted: "#59636e",
    link: "#0969da",
    hairline: "#d1d9e0",
    selection: "rgb(9 105 218 / 0.2)",
    hit: "#fbe7a6",
    hitCurrent: "#f2cc60",
    flash: "rgb(9 105 218 / 0.16)",
    imageFilter: "none",
  },
};

const githubDark: SchemeVariant = {
  mode: "dark",
  seeds: { background: "#0d1117", text: "#f0f6fc", accent: "#4493f8" },
  ui: {
    "bg-chrome": "#010409",
    "bg-surface": "#0d1117",
    "bg-elevated": "#151b23",
    "bg-sunken": "#0d1117",
    "bg-hover": "#151b23",
    "bg-active": "#212830",
    "bg-selected": "#13233a",
    border: "#30363d",
    "border-strong": "#3d444d",
    "border-control": "#656c76",
    fg: "#f0f6fc",
    "fg-muted": "#9198a1",
    "fg-subtle": "#656c76",
    accent: "#4493f8",
    "accent-hover": "#58a6ff",
    "accent-soft": "#13233a",
    "fg-on-accent": "#0d1117",
    "focus-ring": "#4493f8",
    mark: "#533d11",
    "mark-current": "#83631e",
    "mark-fg": "#f0f6fc",
    "cite-flash": "rgb(56 139 253 / 0.24)",
    danger: "#f85149",
    "danger-soft": "#301b1f",
    warning: "#d29922",
    "warning-soft": "#2b2519",
    success: "#3fb950",
    "success-soft": "#152a20",
    scrim: "rgb(1 4 9 / 0.6)",
  },
  shadowRgb: "0 0 0",
  page: {
    mode: "dark",
    paper: "#0d1117",
    ink: "#e6edf3",
    inkMuted: "#9198a1",
    link: "#4493f8",
    hairline: "#30363d",
    selection: "rgb(56 139 253 / 0.3)",
    hit: "#533d11",
    hitCurrent: "#83631e",
    flash: "rgb(56 139 253 / 0.24)",
    imageFilter: "brightness(0.9)",
  },
};

// ───────────────────────── 预置：Solarized ─────────────────────────

/** Solarized 官方 16 色（https://ethanschoonover.com/solarized/）。 */
export const solarizedPalette = {
  base03: "#002b36",
  base02: "#073642",
  base01: "#586e75",
  base00: "#657b83",
  base0: "#839496",
  base1: "#93a1a1",
  base2: "#eee8d5",
  base3: "#fdf6e3",
  yellow: "#b58900",
  orange: "#cb4b16",
  red: "#dc322f",
  magenta: "#d33682",
  violet: "#6c71c4",
  blue: "#268bd2",
  cyan: "#2aa198",
  green: "#859900",
} as const;

const solarizedLight: SchemeVariant = {
  mode: "light",
  seeds: { background: "#fdf6e3", text: "#586e75", accent: "#268bd2" },
  ui: {
    "bg-chrome": "#eee8d5", // base2
    "bg-surface": "#fdf6e3", // base3
    "bg-elevated": "#fffaee",
    "bg-sunken": "#e3dfcf",
    "bg-hover": "#f2ecd9",
    "bg-active": "#dddbcc",
    "bg-selected": "#e1e7e2",
    border: "#d4d4c6",
    "border-strong": "#c0c4bb",
    "border-control": "#78888a",
    fg: "#354950", // base01 压暗：原配色正文 base00 只有 4.1:1
    "fg-muted": "#51666e", // base00 压暗
    "fg-subtle": "#7a8888",
    accent: "#006baa", // blue 压暗
    "accent-hover": "#00598f",
    "accent-soft": "#e1e7e2",
    "fg-on-accent": "#fdf6e3",
    "focus-ring": "#2489d0", // ≈ blue
    mark: "#ebd6a3",
    "mark-current": "#deb866",
    "mark-fg": "#354950",
    "cite-flash": "rgb(38 139 210 / 0.2)",
    danger: "#c7151c", // red
    "danger-soft": "#fddac6",
    warning: "#b33b00", // orange
    "warning-soft": "#f8dcc4",
    success: "#5f6d00", // green
    "success-soft": "#e9e7c5",
    scrim: "rgb(0 43 54 / 0.3)",
  },
  shadowRgb: "0 43 54",
  page: {
    mode: "light",
    paper: "#fdf6e3",
    ink: "#354950",
    inkMuted: "#51666e",
    link: "#006baa",
    hairline: "#d4d4c6",
    selection: "rgb(38 139 210 / 0.2)",
    hit: "#ebd6a3",
    hitCurrent: "#deb866",
    flash: "rgb(38 139 210 / 0.2)",
    imageFilter: "none",
  },
};

const solarizedDark: SchemeVariant = {
  mode: "dark",
  seeds: { background: "#002b36", text: "#93a1a1", accent: "#268bd2" },
  ui: {
    "bg-chrome": "#001d25",
    "bg-surface": "#002b36", // base03
    "bg-elevated": "#073642", // base02
    "bg-sunken": "#00131a",
    "bg-hover": "#04323d",
    "bg-active": "#1f444e",
    "bg-selected": "#03394c",
    border: "#073642",
    "border-strong": "#234651",
    "border-control": "#677d85",
    fg: "#b3c1c1", // base1 提亮：原配色正文 base0 只有 4.8:1
    "fg-muted": "#8e9fa1",
    "fg-subtle": "#677d85",
    accent: "#43a3eb", // blue 提亮
    "accent-hover": "#54b3fc",
    "accent-soft": "#03394c",
    "fg-on-accent": "#002b36",
    "focus-ring": "#268bd2", // blue
    mark: "#514019",
    "mark-current": "#61480c",
    "mark-fg": "#b3c1c1",
    "cite-flash": "rgb(38 139 210 / 0.26)",
    danger: "#ff7064",
    "danger-soft": "#383439",
    warning: "#fb7648",
    "warning-soft": "#333637",
    success: "#97ad2a",
    "success-soft": "#1c4039",
    scrim: "rgb(0 15 20 / 0.6)",
  },
  shadowRgb: "0 0 0",
  page: {
    mode: "dark",
    paper: "#002b36",
    ink: "#b3c1c1",
    inkMuted: "#8e9fa1",
    link: "#43a3eb",
    hairline: "#234651",
    selection: "rgb(38 139 210 / 0.3)",
    hit: "#514019",
    hitCurrent: "#61480c",
    flash: "rgb(38 139 210 / 0.26)",
    imageFilter: "brightness(0.88)",
  },
};

/** 预置界面方案。顺序即设置里的显示顺序。 */
export const presetSchemes: Readonly<Record<PresetSchemeId, DualScheme>> = {
  nord: {
    id: "nord",
    label: "Nord",
    labelEn: "Nord",
    description: "北极蓝灰，默认方案",
    light: nordLight,
    dark: nordDark,
  },
  github: {
    id: "github",
    label: "GitHub",
    labelEn: "GitHub",
    description: "白底与高对比的蓝色链接",
    light: githubLight,
    dark: githubDark,
  },
  solarized: {
    id: "solarized",
    label: "Solarized",
    labelEn: "Solarized",
    description: "暖米色与深青色，正文已加深以便长时间阅读",
    light: solarizedLight,
    dark: solarizedDark,
  },
};

export const presetSchemeIds = Object.keys(presetSchemes) as PresetSchemeId[];

/** 默认界面方案。 */
export const defaultSchemeId: PresetSchemeId = "nord";

// ───────────────────────── 阅读方案（只影响书页） ─────────────────────────

export const readingSchemes: Readonly<Record<ReadingSchemeId, ReadingScheme>> = {
  paper: {
    id: "paper",
    label: "白纸",
    labelEn: "Paper",
    description: "纯白纸面，与多数书的原色一致",
    page: {
      mode: "light",
      paper: "#ffffff",
      ink: "#2e3440",
      inkMuted: "#4c566a",
      link: "#42638d",
      hairline: "#e5e9f0",
      selection: "rgb(94 129 172 / 0.24)",
      hit: "#f4e3c0",
      hitCurrent: "#ebcb8b",
      flash: "rgb(94 129 172 / 0.22)",
      imageFilter: "none",
    },
  },
  sepia: {
    id: "sepia",
    label: "米黄",
    labelEn: "Sepia",
    description: "暖色纸面，适合长时间阅读",
    page: {
      mode: "light",
      paper: "#f5eedf",
      ink: "#3a2f24",
      inkMuted: "#6b5b48",
      link: "#7a4320",
      hairline: "#e2d6bf",
      selection: "rgb(122 67 32 / 0.16)",
      hit: "#f7dc8a",
      hitCurrent: "#eebc45",
      flash: "rgb(122 67 32 / 0.2)",
      imageFilter: "none",
    },
  },
  green: {
    id: "green",
    label: "豆沙绿",
    labelEn: "Green",
    description: "国内读者熟悉的护眼色（RGB 199, 237, 204）",
    page: {
      mode: "light",
      paper: "#c7edcc",
      ink: "#1e2b21",
      inkMuted: "#41574a",
      link: "#2b4f7e",
      hairline: "#a9d4b0",
      selection: "rgb(43 79 126 / 0.18)",
      hit: "#f4e48c",
      hitCurrent: "#e9c847",
      flash: "rgb(43 79 126 / 0.2)",
      imageFilter: "none",
    },
  },
  black: {
    id: "black",
    label: "墨黑",
    labelEn: "Black",
    description: "纯黑纸面，适合 OLED 屏幕和夜间",
    page: {
      mode: "dark",
      paper: "#000000",
      ink: "#c7ccd7",
      inkMuted: "#7d8697",
      link: "#75a7b5",
      hairline: "#20242b",
      selection: "rgb(136 192 208 / 0.28)",
      hit: "#4b3b18",
      hitCurrent: "#654f20",
      flash: "rgb(136 192 208 / 0.26)",
      imageFilter: "brightness(0.8)",
    },
  },
};

export const readingSchemeIds = Object.keys(readingSchemes) as ReadingSchemeId[];

/**
 * 取方案在指定明暗下的变体。方案缺少该明暗时返回它唯一的变体（单一明暗的方案不随系统切换）。
 */
export function resolveVariant(scheme: ColorScheme, mode: SchemeMode): SchemeVariant {
  const v = scheme[mode] ?? scheme[mode === "light" ? "dark" : "light"];
  if (!v) throw new RangeError(`配色方案 ${scheme.id} 没有任何变体`);
  return v;
}

/** 由背景色判断明暗：相对亮度低于 0.18（黑字与白字对比度相等的分界）为深色。 */
export function modeForBackground(background: string): SchemeMode {
  return relativeLuminance(background) < 0.18 ? "dark" : "light";
}

// ───────────────────────── 对比度规则 ─────────────────────────

/** 对比度阈值（WCAG 2.x）。 */
export const contrastTargets = {
  /** 正文（书页 ink、界面 fg 在主要底色上）：预置方案要求，长时间阅读的建议值（AAA）。 */
  body: 7,
  /** 需要读到的文字：次要文字、强调色作文字、链接、语义色、命中上的文字。正文的硬下限也是它。 */
  text: 4.5,
  /** 非文字：控件边界、焦点环、占位与禁用文字、装饰图标。 */
  nonText: 3,
} as const;

/** 规则中引用颜色的方式：令牌名，或“半透明令牌叠在某个底色令牌上”。 */
export type ColorRef<K extends string> = K | { readonly over: K; readonly layer: K };

export interface ContrastRule<K extends string> {
  readonly id: string;
  readonly label: string;
  readonly fg: K;
  readonly bg: readonly ColorRef<K>[];
  readonly min: number;
  /** `recommended`：预置方案必须达标；自定义方案不达标时只提示，不强制调整。 */
  readonly level: "required" | "recommended";
}

export type PageColorKey = Exclude<keyof PageColors, "mode" | "imageFilter">;

/** 界面令牌的对比度规则。 */
export const uiContrastRules: readonly ContrastRule<ColorToken>[] = [
  {
    id: "fg-body",
    label: "主文字",
    fg: "fg",
    bg: ["bg-chrome", "bg-surface", "bg-elevated", "bg-sunken"],
    min: contrastTargets.body,
    level: "recommended",
  },
  {
    id: "fg-floor",
    label: "主文字（下限）",
    fg: "fg",
    bg: ["bg-chrome", "bg-surface", "bg-elevated", "bg-sunken", "bg-hover", "bg-active", "bg-selected"],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "fg-muted",
    label: "次要文字",
    fg: "fg-muted",
    bg: ["bg-chrome", "bg-surface", "bg-elevated", "bg-sunken", "bg-hover", "bg-selected"],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "fg-subtle",
    label: "占位与禁用文字",
    fg: "fg-subtle",
    bg: ["bg-chrome", "bg-surface", "bg-elevated"],
    min: contrastTargets.nonText,
    level: "required",
  },
  {
    id: "border-control",
    label: "控件边界",
    fg: "border-control",
    bg: ["bg-chrome", "bg-surface", "bg-elevated"],
    min: contrastTargets.nonText,
    level: "required",
  },
  {
    id: "focus-ring",
    label: "焦点环",
    fg: "focus-ring",
    bg: ["bg-chrome", "bg-surface", "bg-elevated", "bg-selected"],
    min: contrastTargets.nonText,
    level: "required",
  },
  {
    id: "accent-text",
    label: "强调色作文字",
    fg: "accent",
    bg: ["bg-chrome", "bg-surface", "bg-elevated", "bg-selected"],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "on-accent",
    label: "主按钮文字",
    fg: "fg-on-accent",
    bg: ["accent", "accent-hover"],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "mark",
    label: "搜索命中上的文字",
    fg: "mark-fg",
    bg: ["mark", "mark-current"],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "cite-flash",
    label: "回跳闪烁上的文字",
    fg: "fg",
    bg: [{ over: "bg-surface", layer: "cite-flash" }],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "danger",
    label: "危险",
    fg: "danger",
    bg: ["bg-surface", "bg-elevated", "danger-soft"],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "warning",
    label: "警告",
    fg: "warning",
    bg: ["bg-surface", "bg-elevated", "warning-soft"],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "success",
    label: "成功",
    fg: "success",
    bg: ["bg-surface", "bg-elevated", "success-soft"],
    min: contrastTargets.text,
    level: "required",
  },
];

/** 书页颜色的对比度规则。 */
export const pageContrastRules: readonly ContrastRule<PageColorKey>[] = [
  { id: "ink-body", label: "正文", fg: "ink", bg: ["paper"], min: contrastTargets.body, level: "recommended" },
  { id: "ink-floor", label: "正文（下限）", fg: "ink", bg: ["paper"], min: contrastTargets.text, level: "required" },
  { id: "ink-muted", label: "次要文字", fg: "inkMuted", bg: ["paper"], min: contrastTargets.text, level: "required" },
  { id: "link", label: "链接", fg: "link", bg: ["paper"], min: contrastTargets.text, level: "required" },
  {
    id: "hit",
    label: "命中上的正文",
    fg: "ink",
    bg: ["hit", "hitCurrent"],
    min: contrastTargets.text,
    level: "required",
  },
  {
    id: "selection",
    label: "选区与闪烁上的正文",
    fg: "ink",
    bg: [
      { over: "paper", layer: "selection" },
      { over: "paper", layer: "flash" },
    ],
    min: contrastTargets.text,
    level: "required",
  },
];

/** 一条规则在一个底色上的检查结果。 */
export interface ContrastResult {
  readonly rule: string;
  readonly label: string;
  /** 前景与背景的描述，例如 `accent` / `bg-selected`、`ink` / `selection over paper`。 */
  readonly fg: string;
  readonly bg: string;
  readonly fgValue: string;
  readonly bgValue: string;
  readonly ratio: number;
  readonly min: number;
  readonly level: "required" | "recommended";
  readonly pass: boolean;
}

function runRules<K extends string>(
  rules: readonly ContrastRule<K>[],
  get: (k: K) => string,
): ContrastResult[] {
  const out: ContrastResult[] = [];
  for (const rule of rules) {
    const fgValue = get(rule.fg);
    for (const ref of rule.bg) {
      const [bgName, bgValue] =
        typeof ref === "string"
          ? [ref as string, get(ref)]
          : [`${ref.layer} over ${ref.over}`, composite(get(ref.layer), get(ref.over))];
      const ratio = contrastRatio(fgValue, bgValue);
      out.push({
        rule: rule.id,
        label: rule.label,
        fg: rule.fg,
        bg: bgName,
        fgValue,
        bgValue,
        ratio,
        min: rule.min,
        level: rule.level,
        // 留 0.005 的余量，避免 4.499… 与 4.5 的浮点抖动
        pass: ratio >= rule.min - 0.005,
      });
    }
  }
  return out;
}

/** 检查界面令牌。 */
export function checkUiColors(ui: UiColors): ContrastResult[] {
  return runRules(uiContrastRules, (k) => ui[k]);
}

/** 检查书页颜色。 */
export function checkPageColors(page: PageColors): ContrastResult[] {
  return runRules(pageContrastRules, (k) => page[k]);
}

/** 检查一个变体的界面令牌与书页颜色。 */
export function checkVariant(v: SchemeVariant): ContrastResult[] {
  return [...checkUiColors(v.ui), ...checkPageColors(v.page)];
}

// ───────────────────────── 自定义：从基色推导 ─────────────────────────

/** 推导时对用户基色做的自动调整（只记录基色，不记录派生令牌）。 */
export interface SeedAdjustment {
  readonly seed: "text" | "accent" | "link";
  readonly from: string;
  readonly to: string;
  /** 调整依据的阈值与底色说明。 */
  readonly target: number;
  readonly against: string;
  readonly ratioBefore: number;
  readonly ratioAfter: number;
}

export type SchemeWarning =
  /** 正文对比度在 4.5–7 之间：可用，但低于长时间阅读的建议值。 */
  | { readonly kind: "body-below-recommended"; readonly ratio: number }
  /** 变体槽位与背景明暗不一致（例如在“浅色”变体里用了深色背景）。 */
  | { readonly kind: "mode-mismatch"; readonly slot: SchemeMode; readonly actual: SchemeMode }
  /** 沿明度轴调整到头仍达不到阈值（背景处于中间灰附近时可能发生）。 */
  | { readonly kind: "unreachable"; readonly seed: SeedAdjustment["seed"]; readonly ratio: number; readonly target: number }
  /** 强调色与搜索命中色色相相差 < 30°：“位置”和“命中”会被混淆（DESIGN §3.3）。 */
  | { readonly kind: "accent-near-hit"; readonly hueDelta: number };

export interface DeriveReport {
  readonly mode: SchemeMode;
  readonly adjustments: readonly SeedAdjustment[];
  readonly warnings: readonly SchemeWarning[];
  /** 推导结果中未达标的检查（含 `recommended` 级）。 */
  readonly issues: readonly ContrastResult[];
}

export interface DeriveResult {
  readonly variant: SchemeVariant;
  readonly report: DeriveReport;
}

const WHITE = "#ffffff";
const BLACK = "#000000";

function normHex(value: string, field: string): string {
  if (!isHex6(value)) throw new RangeError(`${field} 必须是 #rrggbb：${value}`);
  return value.toLowerCase();
}

/** 两色的 OKLCH 色相差（0–180°）；任一方几乎无彩（C < 0.03）时返回 null。 */
export function hueDistance(a: string, b: string): number | null {
  const x = toOklch(a);
  const y = toOklch(b);
  if (x.c < 0.03 || y.c < 0.03) return null;
  const d = Math.abs(x.h - y.h) % 360;
  return d > 180 ? 360 - d : d;
}

/**
 * 半透明强调色（选区、闪烁）：从 `alpha` 开始每次降低 0.02，直到叠在 `over` 上后 `text` 仍 ≥ 4.5:1，
 * 最低 0.06。
 */
function fitAlpha(color: string, alpha: number, over: string, text: string): string {
  let a = alpha;
  while (a > 0.06 && contrastRatio(text, composite(withAlpha(color, a), over)) < contrastTargets.text) a -= 0.02;
  return withAlpha(color, Math.max(0.06, a));
}

const rgbTriplet = (color: string) => {
  const c = parseColor(color);
  return `${c.r} ${c.g} ${c.b}`;
};

/**
 * 从基色推导一个完整变体（界面令牌 + 书页颜色），规则见 DESIGN §3.5：
 *
 * 1. **背景不改**；明暗由背景亮度决定（{@link modeForBackground}）。
 * 2. **文字**：对背景低于 4.5:1 时沿明度轴自动调整到 4.5:1；4.5–7:1 之间保留并给出提示。
 * 3. **强调色**：填充用途（选中底色、闪烁、选区）用原色；作文字（`accent`）时调整到在
 *    chrome / surface / elevated / selected 上都 ≥ 4.5:1；焦点环调整到 ≥ 3:1。
 * 4. **链接**：缺省用调整后的强调色；给出时调整到在纸色上 ≥ 4.5:1。
 * 5. **中性色**：背景与文字都与 `base` 相同时沿用 `base` 的手调中性色（只改强调色时界面其余部分不变）；
 *    否则在 OKLab 中由背景向文字按固定比例混合得出，次要文字、占位文字、控件边界再调整到各自阈值。
 * 6. **语义色与命中色**：取 `base`（或同明暗的 Nord）的色相，按新底色调整到阈值。
 *
 * @param seeds 基色，必须是 `#rrggbb`。
 * @param base 起点变体（通常是所基于预置方案的同明暗变体）。
 * @throws RangeError 基色格式不对时。
 */
export function deriveVariant(seeds: SchemeSeeds, base?: SchemeVariant): DeriveResult {
  const B = normHex(seeds.background, "背景");
  const T0 = normHex(seeds.text, "文字");
  const A0 = normHex(seeds.accent, "强调色");
  const L0 = seeds.link === undefined ? undefined : normHex(seeds.link, "链接色");
  const mode = modeForBackground(B);
  const light = mode === "light";
  const adjustments: SeedAdjustment[] = [];
  const warnings: SchemeWarning[] = [];

  const adjust = (
    seed: SeedAdjustment["seed"],
    from: string,
    against: readonly string[],
    target: number,
    againstLabel: string,
  ): string => {
    const to = ensureContrast(from, against, target);
    const after = minContrast(to, against);
    if (to !== from) {
      adjustments.push({
        seed,
        from,
        to,
        target,
        against: againstLabel,
        ratioBefore: minContrast(from, against),
        ratioAfter: after,
      });
    }
    if (after < target - 0.005) warnings.push({ kind: "unreachable", seed, ratio: after, target });
    return to;
  };

  // 5. 中性色（由用户给的原始文字色 T0 混合得出；文字的调整在下面，对所有底色一起做）
  const sameBase =
    base !== undefined &&
    base.mode === mode &&
    base.ui["bg-surface"].toLowerCase() === B &&
    base.ui.fg.toLowerCase() === T0;
  let chrome: string;
  let elevated: string;
  let sunken: string;
  let hover: string;
  let active: string;
  let border: string;
  let borderStrong: string;
  let scrim: string;
  let shadowRgb: string;
  if (sameBase && base) {
    ({
      "bg-chrome": chrome,
      "bg-elevated": elevated,
      "bg-sunken": sunken,
      "bg-hover": hover,
      "bg-active": active,
      border,
      "border-strong": borderStrong,
      scrim,
    } = base.ui);
    shadowRgb = base.shadowRgb;
  } else if (light) {
    chrome = mix(B, T0, 0.045);
    elevated = mix(B, WHITE, 0.55);
    sunken = mix(B, T0, 0.08);
    hover = mix(B, T0, 0.06);
    active = mix(B, T0, 0.11);
    border = mix(B, T0, 0.12);
    borderStrong = mix(B, T0, 0.22);
    scrim = withAlpha(mix(T0, BLACK, 0.3), 0.32);
    shadowRgb = rgbTriplet(mix(T0, BLACK, 0.3));
  } else {
    chrome = mix(B, BLACK, 0.18);
    elevated = mix(B, T0, 0.07);
    sunken = mix(B, BLACK, 0.3);
    hover = mix(B, T0, 0.05);
    active = mix(B, T0, 0.1);
    border = mix(B, T0, 0.1);
    borderStrong = mix(B, T0, 0.17);
    scrim = withAlpha(mix(B, BLACK, 0.6), 0.6);
    shadowRgb = "0 0 0";
  }

  // 3. 强调色
  const selected = mix(B, A0, light ? 0.16 : 0.12);

  // 2. 文字：对背景和所有派生底色都 ≥ 4.5:1（硬下限），对背景 < 7:1 时提示
  const T = adjust("text", T0, [B, chrome, elevated, sunken, hover, active, selected], contrastTargets.text, "背景与界面底色");
  const bodyRatio = contrastRatio(T, B);
  if (bodyRatio < contrastTargets.body - 0.005) {
    warnings.push({ kind: "body-below-recommended", ratio: bodyRatio });
  }

  const accentBgs = [chrome, B, elevated, selected];
  const accent = adjust("accent", A0, accentBgs, contrastTargets.text, "界面底色与选中底色");
  const accentHover = shiftLightness(accent, light ? -0.06 : 0.05);
  const onAccentCandidates = [B, T, WHITE, BLACK];
  const fgOnAccent =
    onAccentCandidates.find((c) => minContrast(c, [accent, accentHover]) >= contrastTargets.text) ??
    bestOn(accent, [WHITE, BLACK]);
  const focusRing = ensureContrast(A0, accentBgs, contrastTargets.nonText);

  // 5（续）文字层级
  const allBgs = [chrome, B, elevated, sunken, hover, selected];
  const fgMuted = sameBase && base ? base.ui["fg-muted"] : ensureContrast(mix(T, B, 0.3), allBgs, contrastTargets.text);
  const fgSubtle =
    sameBase && base
      ? base.ui["fg-subtle"]
      : ensureContrast(mix(T, B, 0.48), [chrome, B, elevated], contrastTargets.nonText);
  const borderControl =
    sameBase && base
      ? base.ui["border-control"]
      : ensureContrast(mix(B, T, 0.5), [chrome, B, elevated], contrastTargets.nonText);

  // 6. 语义色与命中色
  const ref = base && base.mode === mode ? base : presetSchemes.nord[mode];
  const semantic = (name: "danger" | "warning" | "success") => {
    const hue = ref.ui[name];
    const soft = mix(B, hue, light ? 0.14 : 0.18);
    return [ensureContrast(hue, [B, elevated, soft], contrastTargets.text), soft] as const;
  };
  const [danger, dangerSoft] = semantic("danger");
  const [warning, warningSoft] = semantic("warning");
  const [success, successSoft] = semantic("success");
  const markFg = T;
  const mark = ensureContrast(ref.ui.mark, [markFg], contrastTargets.text);
  const markCurrent = ensureContrast(ref.ui["mark-current"], [markFg], contrastTargets.text);
  const citeFlash = fitAlpha(A0, light ? 0.22 : 0.24, B, T);
  const hueDelta = hueDistance(A0, ref.ui["mark-current"]);
  if (hueDelta !== null && hueDelta < 30) warnings.push({ kind: "accent-near-hit", hueDelta });

  const ui: UiColors = {
    "bg-chrome": chrome,
    "bg-surface": B,
    "bg-elevated": elevated,
    "bg-sunken": sunken,
    "bg-hover": hover,
    "bg-active": active,
    "bg-selected": selected,
    border,
    "border-strong": borderStrong,
    "border-control": borderControl,
    fg: T,
    "fg-muted": fgMuted,
    "fg-subtle": fgSubtle,
    accent,
    "accent-hover": accentHover,
    "accent-soft": selected,
    "fg-on-accent": fgOnAccent,
    "focus-ring": focusRing,
    mark,
    "mark-current": markCurrent,
    "mark-fg": markFg,
    "cite-flash": citeFlash,
    danger,
    "danger-soft": dangerSoft,
    warning,
    "warning-soft": warningSoft,
    success,
    "success-soft": successSoft,
    scrim,
  };

  // 4. 书页
  const link = L0 === undefined ? ensureContrast(accent, [B], contrastTargets.text) : adjust("link", L0, [B], contrastTargets.text, "纸色");
  const keepPage = sameBase ? base : undefined;
  const page: PageColors = {
    mode,
    paper: B,
    ink: keepPage ? keepPage.page.ink : T,
    inkMuted: keepPage ? keepPage.page.inkMuted : ensureContrast(fgMuted, [B], contrastTargets.text),
    link,
    hairline: keepPage ? keepPage.page.hairline : light ? border : borderStrong,
    selection: fitAlpha(A0, light ? 0.22 : 0.28, B, keepPage ? keepPage.page.ink : T),
    hit: mark,
    hitCurrent: markCurrent,
    flash: fitAlpha(A0, light ? 0.22 : 0.24, B, keepPage ? keepPage.page.ink : T),
    imageFilter: light ? "none" : "brightness(0.9)",
  };

  const seedsOut: SchemeSeeds = L0 === undefined ? { background: B, text: T0, accent: A0 } : { background: B, text: T0, accent: A0, link: L0 };
  const variant: SchemeVariant = { mode, seeds: seedsOut, ui, shadowRgb, page };
  const issues = checkVariant(variant).filter((r) => !r.pass);
  return { variant, report: { mode, adjustments, warnings, issues } };
}

/** 用户自定义方案（持久化在设置中）。 */
export interface CustomSchemeSpec {
  /** `custom:` 前缀 + 小写字母、数字、连字符，1–40 个字符。 */
  readonly id: string;
  readonly label: string;
  /** 基于哪个预置方案。没有覆盖的明暗直接沿用它的变体。 */
  readonly base: PresetSchemeId;
  readonly light?: Partial<SchemeSeeds>;
  readonly dark?: Partial<SchemeSeeds>;
}

const CUSTOM_ID_RE = /^custom:[a-z0-9-]{1,40}$/;

/** 是否为合法的自定义方案 ID（会出现在 CSS 属性选择器里，所以字符集受限）。 */
export function isCustomSchemeId(id: string): boolean {
  return CUSTOM_ID_RE.test(id);
}

export interface CustomSchemeResult {
  readonly scheme: DualScheme;
  /** 只包含有覆盖的明暗。 */
  readonly reports: Partial<Record<SchemeMode, DeriveReport>>;
}

/**
 * 由自定义规格生成方案：每个明暗把覆盖的基色合并到基础方案该明暗的基色上，再调用 {@link deriveVariant}。
 * 没有覆盖的明暗直接使用基础方案的变体。
 *
 * @throws RangeError ID 或颜色格式不对时。
 */
export function buildCustomScheme(spec: CustomSchemeSpec): CustomSchemeResult {
  if (!isCustomSchemeId(spec.id)) throw new RangeError(`自定义方案 ID 不合法：${spec.id}`);
  const base = presetSchemes[spec.base];
  const reports: Partial<Record<SchemeMode, DeriveReport>> = {};
  const build = (slot: SchemeMode): SchemeVariant => {
    const over = spec[slot];
    const baseVariant = base[slot];
    if (!over || Object.values(over).every((v) => v === undefined)) return baseVariant;
    const merged: SchemeSeeds = { ...baseVariant.seeds, ...stripUndefined(over) };
    // 基础方案的基色是官方原色，ui.fg/ui["bg-surface"] 可能是调整后的值；
    // 用户没改背景和文字时，让推导识别为“同一底色”，沿用手调中性色。
    const seeds: SchemeSeeds = {
      ...merged,
      background: over.background ?? baseVariant.ui["bg-surface"],
      text: over.text ?? baseVariant.ui.fg,
    };
    const { variant, report } = deriveVariant(seeds, baseVariant);
    const warnings =
      variant.mode === slot ? report.warnings : [...report.warnings, { kind: "mode-mismatch", slot, actual: variant.mode } as const];
    reports[slot] = { ...report, warnings };
    return variant;
  };
  const scheme: DualScheme = {
    id: spec.id,
    label: spec.label,
    labelEn: spec.label,
    description: `基于 ${base.label} 自定义`,
    light: build("light"),
    dark: build("dark"),
  };
  return { scheme, reports };
}

function stripUndefined<T extends object>(o: T): Partial<T> {
  return Object.fromEntries(Object.entries(o).filter(([, v]) => v !== undefined)) as Partial<T>;
}

// ───────────────────────── 应用到界面 ─────────────────────────

/** 一个变体对应的 CSS 声明（`--ch-*` 与 `color-scheme`），不含选择器。 */
export function uiVariantDeclarations(v: SchemeVariant): string {
  const decls = [`color-scheme:${v.mode}`];
  for (const token of colorTokens) decls.push(`--ch-${token}:${v.ui[token]}`);
  decls.push(`--ch-shadow-color:${v.shadowRgb}`);
  for (const [name, value] of Object.entries(pageCssVars(v.page))) decls.push(`${name}:${value}`);
  return decls.join(";");
}

/**
 * 生成切换到某个方案的样式表（WP2.4 注入 `<style id="ch-scheme">`，并在 `<html>` 上设 `data-scheme`）。
 * 明暗仍由 `data-theme` / `prefers-color-scheme` 决定，与 tokens.css 的判定一致。
 * Nord 的取值已在 tokens.css 中作为默认值，选 Nord 时不需要注入。
 */
export function buildUiSchemeCss(scheme: ColorScheme): string {
  if (!isCustomSchemeId(scheme.id) && !(scheme.id in presetSchemes)) {
    throw new RangeError(`配色方案 ID 不合法：${scheme.id}`);
  }
  const sel = `:root[data-scheme="${scheme.id}"]`;
  const light = resolveVariant(scheme, "light");
  const dark = resolveVariant(scheme, "dark");
  return [
    `${sel}{${uiVariantDeclarations(light)}}`,
    `@media (prefers-color-scheme: dark){${sel}:not([data-theme="light"]){${uiVariantDeclarations(dark)}}}`,
    `${sel}[data-theme="dark"]{${uiVariantDeclarations(dark)}}`,
  ].join("\n");
}

/**
 * 书页颜色在应用 origin 里的 CSS 变量（`--ch-page-*`）。手机阅读页的顶栏、底部工具栏、页末导航，
 * 以及书页加载前的占位底色使用它们，保证外壳与书页颜色一致。
 */
export function pageCssVars(page: PageColors): Record<string, string> {
  return {
    "--ch-page-paper": page.paper,
    "--ch-page-ink": page.ink,
    "--ch-page-ink-muted": page.inkMuted,
    "--ch-page-link": page.link,
    "--ch-page-hairline": page.hairline,
    "--ch-page-bar": withAlpha(page.paper, 0.86),
  };
}

/** 纸色是否与白色无可见差别（ΔE_ok < 0.01）。用于决定是否需要颜色重映射。 */
export function isWhitePaper(paper: string): boolean {
  return deltaE(toHex(parseColor(paper)), WHITE) < 0.01;
}
