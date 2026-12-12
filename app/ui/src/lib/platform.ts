/** 平台与快捷键显示（DESIGN §7：macOS 显示 ⌘⌥⇧，Windows/Linux 显示 Ctrl+Alt+Shift+，由一个函数统一生成）。 */

export function isMac(): boolean {
  const nav = globalThis.navigator as (Navigator & { userAgentData?: { platform?: string } }) | undefined;
  const platform = nav?.userAgentData?.platform ?? nav?.platform ?? "";
  return /mac|iphone|ipad/i.test(platform);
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
