/**
 * 内容 iframe 获得焦点时转发的组合键（`key` 消息）。只处理白名单内的组合（protocol.ts 授权规则）：
 * 历史前进/后退、查找、缩放、关闭/新建标签、命令面板。其余一律忽略。
 */
import type { ContentToHost } from "../../../bridge/protocol";

export type KeyPayload = Extract<ContentToHost, { type: "key" }>["payload"];

export type ContentShortcut =
  | "history.back"
  | "history.forward"
  | "find.open"
  | "find.next"
  | "find.prev"
  | "zoom.in"
  | "zoom.out"
  | "zoom.reset"
  | "tab.close"
  | "tab.new"
  | "palette.open";

/** 白名单映射。`mac` 决定主修饰键是 ⌘ 还是 Ctrl。 */
export function contentShortcut(p: KeyPayload, mac: boolean): ContentShortcut | null {
  const key = p.key.toLowerCase();
  if (p.alt) {
    if (p.meta || p.ctrl || p.shift) return null;
    if (key === "arrowleft") return "history.back";
    if (key === "arrowright") return "history.forward";
    return null;
  }
  const mod = mac ? p.meta && !p.ctrl : p.ctrl && !p.meta;
  if (!mod) return null;
  if (p.shift) {
    if (key === "g") return "find.prev";
    if (key === "+" || key === "=") return "zoom.in";
    return null;
  }
  switch (key) {
    case "[":
      return "history.back";
    case "]":
      return "history.forward";
    case "f":
      return "find.open";
    case "g":
      return "find.next";
    case "+":
    case "=":
      return "zoom.in";
    case "-":
      return "zoom.out";
    case "0":
      return "zoom.reset";
    case "w":
      return "tab.close";
    case "t":
      return "tab.new";
    case "k":
      return "palette.open";
    default:
      return null;
  }
}
