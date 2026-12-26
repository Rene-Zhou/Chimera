/**
 * 书页配色与排版下发（U3，DESIGN §3.6）：按阅读设置、界面方案与明暗，经 `buildThemePayload()` 生成
 * bridge `theme{css, remap}`，在每次 `ready` 之后以及设置、系统明暗变化时下发给所有已就绪的书页。
 * 缩放（⌘+/⌘-）追加在 css 末尾（见 zoom.ts）。
 */
import { useSyncExternalStore } from "react";
import { resolvedMode, systemDark } from "../app/appearance";
import { buildThemePayload, pageCssVars, resolvePageColors, resolveVariant, type ContentThemeOptions, type ThemePayload } from "../design";
import { sendToTab } from "../state/actions";
import { effectiveScheme, readingSettings, useSettings, type Settings, type SchemeDraft } from "../state/settings";
import { tabById, useTabs } from "../state/tabs";
import { zoomCss } from "./zoom";

type ThemeInputs = Pick<Settings, "pageScheme" | "reading" | "scheme" | "customSchemes" | "mode" | "zoom"> & { draft: SchemeDraft | null };

/**
 * 外壳给出的版面参数（手机阅读页的页末空白，DESIGN §5.3）。宽屏外壳不设置，书页主题与原来完全相同。
 */
let layoutOptions: ContentThemeOptions = {};

/** 设置版面参数并下发给所有已就绪的书页（值未变时不下发）。 */
export function setThemeLayout(options: ContentThemeOptions) {
  const next = options.endSpacePx ? { endSpacePx: Math.max(0, Math.round(options.endSpacePx)) } : {};
  if ((next.endSpacePx ?? 0) === (layoutOptions.endSpacePx ?? 0)) return;
  layoutOptions = next;
  broadcastTheme();
}

/** 当前版面参数（测试与诊断用）。 */
export function themeLayout(): ContentThemeOptions {
  return layoutOptions;
}

/** 由设置与系统明暗生成 theme 消息的 payload。 */
export function themePayloadFor(state: ThemeInputs, dark: boolean, options: ContentThemeOptions = layoutOptions): ThemePayload {
  const ctx = { scheme: effectiveScheme(state), mode: resolvedMode(state.mode, dark) };
  const settings = readingSettings(state);
  const payload = buildThemePayload(settings, ctx, options);
  const zoom = zoomCss(state.zoom, settings.refineTypography ? settings.fontSize : null);
  return zoom ? { css: payload.css + "\n" + zoom, remap: payload.remap } : payload;
}

/**
 * 文档区（书页容器）的颜色变量：`--ch-page-*` 与 iframe 的纸色、墨色和明暗。
 * 书页加载前和主题下发前，iframe 底色就是书页纸色；“书的原样”时书自己的底色未知，按白纸显示，
 * 外壳其余部分用当前界面方案的书页颜色（DESIGN §3.6“外壳里的书页颜色”）。
 */
export function pageVarsFor(state: ThemeInputs, dark: boolean): Record<string, string> {
  const ctx = { scheme: effectiveScheme(state), mode: resolvedMode(state.mode, dark) };
  const page = resolvePageColors(state.pageScheme, ctx);
  const vars = pageCssVars(page ?? resolveVariant(ctx.scheme, ctx.mode).page);
  vars["--ch-frame-paper"] = page ? page.paper : "#ffffff";
  vars["--ch-frame-ink"] = page ? page.ink : "#000000";
  vars["--ch-frame-scheme"] = page ? page.mode : "light";
  return vars;
}

// ───────────── 系统明暗 ─────────────

const darkListeners = new Set<() => void>();
let darkQuery: MediaQueryList | null = null;

function ensureDarkQuery() {
  if (darkQuery || typeof matchMedia !== "function") return;
  darkQuery = matchMedia("(prefers-color-scheme: dark)");
  darkQuery.addEventListener("change", () => {
    for (const l of darkListeners) l();
  });
}

export function subscribeSystemDark(listener: () => void): () => void {
  ensureDarkQuery();
  darkListeners.add(listener);
  return () => darkListeners.delete(listener);
}

export function useSystemDarkValue(): boolean {
  return useSyncExternalStore(subscribeSystemDark, systemDark, () => false);
}

/** 文档区颜色变量（React）。 */
export function usePageVars(): Record<string, string> {
  const dark = useSystemDarkValue();
  const state = useSettings();
  return pageVarsFor(state, dark);
}

// ───────────── 下发 ─────────────

let lastKey = "";

/** 当前主题。 */
export function currentTheme(zoom?: number | null): ThemePayload {
  const state = useSettings.getState();
  const payload = themePayloadFor(zoom == null ? state : { ...state, zoom }, systemDark());
  if (typeof window !== "undefined" && window.chimeraMacWindow === "main") {
    // macOS WebKit 在试载页滚到深处后，首次局部重绘可能只留下文档顶部的图块。
    // 命中期间让正文独立合成，轮廓淡出后仍保留。零优先级让书页自身的 transform 优先。
    payload.css += '\n:where(body:has(mark[data-chimera-hit="current"])){transform:translateZ(0)}';
  }
  return payload;
}

/** 给一个标签下发主题（ready 之后）。 */
export function sendTheme(tabId: string, payload: ThemePayload = currentTheme(tabById(tabId)?.sessionZoom)): boolean {
  return sendToTab(tabId, { type: "theme", payload });
}

/** 主题变化时下发给所有已就绪的书页（包括后台标签）。 */
export function broadcastTheme(force = false) {
  const payload = currentTheme();
  const key = JSON.stringify(payload);
  if (!force && key === lastKey) return;
  lastKey = key;
  for (const tab of useTabs.getState().tabs) {
    if (tab.kind === "page" && tab.ready) sendTheme(tab.id, tab.sessionZoom == null ? payload : currentTheme(tab.sessionZoom));
  }
}

/** 订阅设置与系统明暗，返回注销函数。 */
export function watchTheme(): () => void {
  lastKey = JSON.stringify(currentTheme());
  const offSettings = useSettings.subscribe((s, prev) => {
    if (
      s.pageScheme !== prev.pageScheme ||
      s.reading !== prev.reading ||
      s.scheme !== prev.scheme ||
      s.customSchemes !== prev.customSchemes ||
      s.mode !== prev.mode ||
      s.draft !== prev.draft ||
      s.zoom !== prev.zoom
    ) {
      broadcastTheme();
    }
  });
  const offDark = subscribeSystemDark(() => broadcastTheme());
  return () => {
    offSettings();
    offDark();
  };
}
