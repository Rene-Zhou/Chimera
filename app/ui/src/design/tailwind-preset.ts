/**
 * Chimera 的 Tailwind 预设：把 tokens.css 中的 CSS 变量映射为工具类。
 *
 * - Tailwind v3：在 tailwind.config.ts 中 `presets: [chimeraPreset]`。
 * - Tailwind v4（推荐）：直接 `@import "./design/theme.css";`，那里有等价的 `@theme inline` 映射；
 *   如果仍想用 JS 配置，可在 CSS 中 `@config "./tailwind.config.ts";` 并引用本预设。
 *
 * 所有颜色都指向 CSS 变量，因此明暗切换不需要 `dark:` 变体：组件写 `bg-chrome text-fg`
 * 即可在两种主题下正确显示。只有在两种主题下需要**不同结构**时才使用 `dark:`。
 *
 * 类名示例：`bg-chrome`、`bg-surface`、`bg-selected`、`text-fg`、`text-muted`、`text-subtle`、
 * `border-hairline`、`text-accent`、`ring-focus`、`h-row`、`rounded-md`、`shadow-popover`、
 * `duration-base ease-standard`。
 */

import type { Config } from "tailwindcss";

const v = (name: string) => `var(--ch-${name})`;

export const chimeraPreset = {
  // 主题由 tokens.css 的 data-theme / prefers-color-scheme 决定；`dark:` 变体与之对齐。
  darkMode: [
    "variant",
    [
      '@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) & }',
      ':root[data-theme="dark"] &',
    ],
  ],
  theme: {
    // 覆盖而非扩展：避免组件里出现 Tailwind 默认色板（gray-500 等），所有颜色必须来自令牌。
    colors: {
      transparent: "transparent",
      current: "currentColor",
      inherit: "inherit",
      chrome: v("bg-chrome"),
      surface: v("bg-surface"),
      elevated: v("bg-elevated"),
      sunken: v("bg-sunken"),
      hover: v("bg-hover"),
      active: v("bg-active"),
      selected: v("bg-selected"),
      hairline: v("border"),
      "hairline-strong": v("border-strong"),
      control: v("border-control"),
      fg: v("fg"),
      muted: v("fg-muted"),
      subtle: v("fg-subtle"),
      accent: {
        DEFAULT: v("accent"),
        hover: v("accent-hover"),
        soft: v("accent-soft"),
        fg: v("fg-on-accent"),
      },
      focus: v("focus-ring"),
      mark: {
        DEFAULT: v("mark"),
        current: v("mark-current"),
        fg: v("mark-fg"),
      },
      flash: v("cite-flash"),
      danger: { DEFAULT: v("danger"), soft: v("danger-soft") },
      warning: { DEFAULT: v("warning"), soft: v("warning-soft") },
      success: { DEFAULT: v("success"), soft: v("success-soft") },
      scrim: v("scrim"),
      // 贴着书页的外壳元素（手机阅读页工具栏、页末导航）用书页颜色：bg-page、text-page-ink …
      page: {
        DEFAULT: v("page-paper"),
        ink: v("page-ink"),
        "ink-muted": v("page-ink-muted"),
        link: v("page-link"),
        hairline: v("page-hairline"),
        bar: v("page-bar"),
      },
      spine: {
        1: v("spine-1"),
        2: v("spine-2"),
        3: v("spine-3"),
        4: v("spine-4"),
        5: v("spine-5"),
        6: v("spine-6"),
        7: v("spine-7"),
        8: v("spine-8"),
        fg: v("fg-on-spine"),
      },
    },
    fontFamily: {
      ui: v("font-ui"),
      serif: v("font-serif"),
      mono: v("font-mono"),
    },
    fontSize: {
      "2xs": [v("text-2xs"), { lineHeight: "1rem" }],
      xs: [v("text-xs"), { lineHeight: "1.125rem" }],
      sm: [v("text-sm"), { lineHeight: "1.25rem" }],
      md: [v("text-md"), { lineHeight: "1.375rem" }],
      lg: [v("text-lg"), { lineHeight: "1.5rem" }],
      xl: [v("text-xl"), { lineHeight: "1.75rem" }],
      "2xl": [v("text-2xl"), { lineHeight: "2.25rem" }],
    },
    fontWeight: {
      regular: v("weight-regular"),
      medium: v("weight-medium"),
      semibold: v("weight-semibold"),
    },
    lineHeight: {
      tight: v("leading-tight"),
      ui: v("leading-ui"),
      prose: v("leading-prose"),
    },
    borderRadius: {
      none: "0",
      xs: v("radius-xs"),
      sm: v("radius-sm"),
      md: v("radius-md"),
      lg: v("radius-lg"),
      xl: v("radius-xl"),
      sheet: v("radius-sheet"),
      full: v("radius-full"),
    },
    boxShadow: {
      none: "none",
      popover: v("shadow-popover"),
      overlay: v("shadow-overlay"),
      dialog: v("shadow-dialog"),
    },
    extend: {
      spacing: {
        row: v("row-h"),
        "row-2": v("row-h-2line"),
        control: v("control-h"),
        titlebar: v("titlebar-h"),
        activitybar: v("activitybar-w"),
        tabbar: v("tabbar-h"),
        pagebar: v("pagebar-h"),
        statusbar: v("statusbar-h"),
        "left-panel": v("left-panel-w"),
        "right-panel": v("right-panel-w"),
        touch: v("touch-target"),
        "phone-topbar": v("phone-topbar-h"),
        "phone-toolbar": v("phone-toolbar-h"),
      },
      transitionDuration: {
        instant: v("dur-instant"),
        fast: v("dur-fast"),
        base: v("dur-base"),
        slow: v("dur-slow"),
      },
      transitionTimingFunction: {
        standard: v("ease-standard"),
        exit: v("ease-exit"),
      },
      zIndex: {
        sticky: v("z-sticky"),
        "panel-overlay": v("z-panel-overlay"),
        popover: v("z-popover"),
        dialog: v("z-dialog"),
        palette: v("z-palette"),
        toast: v("z-toast"),
      },
      screens: {
        // 与 tokens.ts 的 breakpoints 一致。注意：外壳切换由 shellFor() 决定，不只看宽度。
        medium: "600px",
        expanded: "840px",
        large: "1200px",
      },
    },
  },
} satisfies Partial<Config>;

export default chimeraPreset;
