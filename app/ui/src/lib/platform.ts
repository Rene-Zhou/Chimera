/** 平台与快捷键显示（DESIGN §7：macOS 显示 ⌘⌥⇧，Windows/Linux 显示 Ctrl+Alt+Shift+，由一个函数统一生成）。 */

export function isMac(): boolean {
  const nav = globalThis.navigator as (Navigator & { userAgentData?: { platform?: string } }) | undefined;
  const platform = nav?.userAgentData?.platform ?? nav?.platform ?? "";
  return /mac|iphone|ipad/i.test(platform);
}

export type RuntimePlatform = "ios" | "android" | "mac" | "windows" | "linux" | "other";

type NavigatorLike = Pick<Navigator, "platform" | "userAgent" | "maxTouchPoints"> & { userAgentData?: { platform?: string; mobile?: boolean } };

/**
 * 运行平台（按系统识别，不按屏幕宽度）。iPadOS 的 WebView 默认报告桌面版 `MacIntel`，
 * 用多点触控区分：Mac 没有触摸屏，`maxTouchPoints` 为 0。
 */
export function runtimePlatform(nav: NavigatorLike | undefined = globalThis.navigator as NavigatorLike | undefined): RuntimePlatform {
  if (!nav) return "other";
  const hinted = nav.userAgentData?.platform ?? "";
  const platform = hinted || nav.platform || "";
  const ua = nav.userAgent || "";
  if (/android/i.test(platform) || /android/i.test(ua)) return "android";
  if (/iphone|ipad|ipod|ios/i.test(platform) || /iphone|ipad|ipod/i.test(ua)) return "ios";
  if (/mac/i.test(platform)) return (nav.maxTouchPoints ?? 0) > 1 ? "ios" : "mac";
  if (/win/i.test(platform)) return "windows";
  if (/linux|x11|cros/i.test(platform)) return "linux";
  return "other";
}

/** iOS、iPadOS 与 Android：没有桌面版 v1 数据，也没有桌面专属的窗口与文件入口。 */
export function isMobilePlatform(nav?: NavigatorLike): boolean {
  const p = runtimePlatform(nav);
  return p === "ios" || p === "android";
}

/** 桌面 macOS（v1 只有 macOS 桌面版）。 */
export function isDesktopMac(nav?: NavigatorLike): boolean {
  return runtimePlatform(nav) === "mac";
}

export interface Shortcut {
  /** 主修饰键：macOS ⌘，其他平台 Ctrl。 */
  mod?: boolean;
  shift?: boolean;
  alt?: boolean;
  key: string;
}

const MAC_KEYS: Record<string, string> = { Enter: "↵", ArrowLeft: "←", ArrowRight: "→", ArrowUp: "↑", ArrowDown: "↓", Escape: "esc" };
const PC_KEYS: Record<string, string> = { Enter: "Enter", ArrowLeft: "←", ArrowRight: "→", ArrowUp: "↑", ArrowDown: "↓", Escape: "Esc" };

export function formatShortcut(s: Shortcut, mac = isMac()): string {
  const key = (mac ? MAC_KEYS : PC_KEYS)[s.key] ?? (s.key.length === 1 ? s.key.toUpperCase() : s.key);
  if (mac) return `${s.mod ? "⌘" : ""}${s.alt ? "⌥" : ""}${s.shift ? "⇧" : ""}${key}`;
  return [s.mod && "Ctrl", s.alt && "Alt", s.shift && "Shift", key].filter(Boolean).join("+");
}

/** 键盘事件是否恰好匹配快捷键（修饰键必须完全一致）。 */
export function matchShortcut(e: Pick<KeyboardEvent, "key" | "metaKey" | "ctrlKey" | "shiftKey" | "altKey" | "code">, s: Shortcut, mac = isMac()): boolean {
  const mod = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
  if (Boolean(s.mod) !== mod) return false;
  if (!s.mod && (e.metaKey || e.ctrlKey)) return false;
  if (Boolean(s.shift) !== e.shiftKey || Boolean(s.alt) !== e.altKey) return false;
  if (s.key.length === 1) {
    // ⌥ 与 ⇧ 会改变 e.key（例如 ⌥B → ∫），用物理键位兜底。
    const k = s.key.toLowerCase();
    if (e.key.toLowerCase() === k) return true;
    if (/^[a-z]$/.test(k)) return e.code === "Key" + k.toUpperCase();
    if (/^[0-9]$/.test(k)) return e.code === "Digit" + k;
    if (k === ",") return e.code === "Comma";
    return false;
  }
  return e.key === s.key;
}
