/**
 * 快捷键（DESIGN §5.2 快捷键表）。主窗口的 keydown 与书页转发的 `key` 消息（已按白名单映射）
 * 都经 {@link runShortcut} 执行。历史、查找、缩放由 WP2.5 经 readerHooks 处理。
 */
import { openSettings } from "../app/desktop";
import type { ContentShortcut } from "../bridge/keys";
import { matchShortcut, type Shortcut } from "../lib/platform";
import { useV1Import } from "../reader/v1Import";
import { closeTab, newHomeTab, switchToIndex } from "./actions";
import { newConversation, requestAgentFocus, useAgent } from "./agent";
import { toggleBookmark } from "./bookmarkActions";
import { closeOverlayPanel, rightVisible, setFocus, showLeft, showRight, toggleLeft, toggleRight, useLayout, type LeftView } from "./layout";
import { handledByHooks } from "./readerHooks";
import { activeTab, useTabs } from "./tabs";
import { useSearch } from "./search";
import { requestFocus, useUi } from "./ui";

export type ShellAction =
  | ContentShortcut
  /** 只供外壳路由：Esc（没有对话框、命令面板与有内容的输入框时）。 */
  | "escape"
  | "sidebar.toggle"
  | "agent.toggle"
  | "agent.new"
  | "focus.toggle"
  | "view.toc"
  | "view.search"
  | "view.index"
  | "view.bookmarks"
  | "view.library"
  | "bookmark.toggle"
  | "settings.open";

export const SHORTCUTS: { action: ShellAction; keys: Shortcut[] }[] = [
  { action: "palette.open", keys: [{ mod: true, key: "k" }] },
  { action: "sidebar.toggle", keys: [{ mod: true, key: "b" }] },
  { action: "agent.toggle", keys: [{ mod: true, alt: true, key: "b" }] },
  { action: "agent.new", keys: [{ mod: true, alt: true, key: "n" }] },
  { action: "focus.toggle", keys: [{ mod: true, shift: true, key: "Enter" }] },
  { action: "view.toc", keys: [{ mod: true, shift: true, key: "e" }] },
  { action: "view.search", keys: [{ mod: true, shift: true, key: "f" }] },
  { action: "view.index", keys: [{ mod: true, shift: true, key: "i" }] },
  { action: "view.bookmarks", keys: [{ mod: true, shift: true, key: "d" }] },
  { action: "view.library", keys: [{ mod: true, shift: true, key: "l" }] },
  { action: "bookmark.toggle", keys: [{ mod: true, key: "d" }] },
  { action: "tab.new", keys: [{ mod: true, key: "t" }] },
  { action: "tab.close", keys: [{ mod: true, key: "w" }] },
  { action: "settings.open", keys: [{ mod: true, key: "," }] },
  { action: "find.open", keys: [{ mod: true, key: "f" }] },
  { action: "find.next", keys: [{ mod: true, key: "g" }] },
  { action: "find.prev", keys: [{ mod: true, shift: true, key: "g" }] },
  { action: "history.back", keys: [{ mod: true, key: "[" }, { alt: true, key: "ArrowLeft" }] },
  { action: "history.forward", keys: [{ mod: true, key: "]" }, { alt: true, key: "ArrowRight" }] },
  { action: "zoom.in", keys: [{ mod: true, key: "=" }, { mod: true, shift: true, key: "=" }, { mod: true, key: "+" }] },
  { action: "zoom.out", keys: [{ mod: true, key: "-" }] },
  { action: "zoom.reset", keys: [{ mod: true, key: "0" }] },
];

/** 快捷键的显示键位（提示与菜单用）。 */
export function shortcutFor(action: ShellAction): Shortcut | null {
  return SHORTCUTS.find((s) => s.action === action)?.keys[0] ?? null;
}

const VIEW: Partial<Record<ShellAction, LeftView>> = {
  "view.toc": "toc",
  "view.search": "search",
  "view.index": "index",
  "view.bookmarks": "bookmarks",
  "view.library": "library",
};

/** 外壳接管的快捷键（手机外壳把视图类动作映射为整页，历史动作按返回规则处理）。返回 true 表示已处理。 */
let router: ((action: ShellAction) => boolean) | null = null;

export function setShortcutRouter(fn: ((action: ShellAction) => boolean) | null) {
  router = fn;
}

export function runShortcut(action: ShellAction): boolean {
  if (router?.(action)) return true;
  const ui = useUi.getState();
  const view = VIEW[action];
  if (view) {
    showLeft(view);
    if (view === "search") {
      useSearch.getState().set({ scope: activeTab() ? "book" : "library" });
      requestFocus("search");
    }
    return true;
  }
  switch (action) {
    case "escape":
      return false;
    case "palette.open":
      ui.set({ palette: true, settings: null });
      return true;
    case "sidebar.toggle":
      toggleLeft();
      return true;
    case "agent.toggle":
      toggleAgent();
      return true;
    case "agent.new":
      showRight();
      newConversation();
      return true;
    case "focus.toggle":
      setFocus(!useLayout.getState().focus);
      return true;
    case "bookmark.toggle":
      void toggleBookmark();
      return true;
    case "tab.new":
      newHomeTab();
      return true;
    case "tab.close": {
      const id = useTabs.getState().activeId;
      if (id) closeTab(id);
      return true;
    }
    case "settings.open":
      void openSettings("general");
      return true;
    default:
      // 视图类动作已在上面处理；其余都是历史、查找、缩放（WP2.5）。
      return handledByHooks(action as ContentShortcut, activeTab());
  }
}

/** 打开或收起问答栏。打开时焦点进入输入框。 */
export function toggleAgent(trigger?: HTMLElement | null) {
  toggleRight(trigger);
  if (rightVisible(useLayout.getState())) requestAgentFocus();
}

/** 主窗口 keydown：返回 true 表示已处理（调用方 preventDefault）。 */
export function handleKeydown(e: KeyboardEvent): boolean {
  if (e.isComposing || (e.target instanceof Element && e.target.closest(".scope-picker"))) return false;
  const mac = /mac/i.test(navigator.platform);
  const mod = mac ? e.metaKey : e.ctrlKey;
  // ⌘1–9 切换标签（9 为最后一个）。
  if (mod && !e.shiftKey && !e.altKey && /^Digit[1-9]$/.test(e.code)) {
    switchToIndex(Number(e.code.slice(5)) - 1);
    return true;
  }
  if (e.key === "Escape") {
    const ui = useUi.getState();
    // 对话框、命令面板与 v1 导入弹窗自己处理 Esc；输入框里有内容时 Esc 先清空输入。
    if (ui.palette || ui.settings || ui.klink || useV1Import.getState().open || useAgent.getState().confirm) return false;
    if ((e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) && e.target.value) return false;
    if (runShortcut("escape")) return true;
    const layout = useLayout.getState();
    if (layout.overlay) {
      closeOverlayPanel();
      return true;
    }
    if (layout.focus) {
      setFocus(false);
      return true;
    }
    return false;
  }
  for (const s of SHORTCUTS) {
    if (s.keys.some((k) => matchShortcut(e, k, mac))) {
      // 输入框中保留 ⌘F / ⌘Z 等编辑键的原生行为，只拦截全局导航类快捷键。
      return runShortcut(s.action);
    }
  }
  return false;
}
