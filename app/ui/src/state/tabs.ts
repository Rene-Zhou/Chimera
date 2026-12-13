/**
 * 标签页（F7）。每个标签独占一个内容会话（自己的凭证与内容前缀）和自己的 iframe：
 * 同一本书的新标签经 `fork_session` 取得新会话，标签关闭时各自 `close_session`。
 *
 * - `home`：书籍首页（应用自己渲染，不加载书页；DESIGN §10 决定 11：新建标签显示书籍首页）。
 * - `page`：书页 iframe。`url` 是最近一次由主界面发起的跨文档导航地址，`nav` 每次递增以触发 iframe 导航。
 */
import { create } from "zustand";
import type { ContentToHost, Heading, Locator, PageLocator } from "../../../bridge/protocol";
import type { BookId, SessionId } from "../ipc/client";

export type ScrollState = Extract<ContentToHost, { type: "scroll" }>["payload"];

export interface PendingReveal {
  /** 目标页的规范路径；ready 的页面与它不同时丢弃。 */
  path: string;
  locator: PageLocator;
  highlight: boolean;
}

export type TabError =
  | { kind: "cross-book"; code: string }
  | { kind: "open"; code: string };

export interface Tab {
  id: string;
  kind: "home" | "page";
  session: SessionId;
  bookId: BookId;
  /** 最近一次由主界面发起的跨文档导航地址（Rust 生成，含会话凭证，只写入本标签的 iframe）。 */
  url: string | null;
  /**
   * 书页确实停在主界面最近一次导航的文档上（ready 的路径与导航目标的规范路径一致）。
   * 书页自己导航后为 false，此时不走同文档快捷路径。
   */
  docConfirmed: boolean;
  /** 主界面发起的导航尚未收到 ready。 */
  loadPending: boolean;
  nav: number;
  /** 当前页的规范路径（导航时为 Rust 解析出的条目路径，ready 之后为书页上报的路径）。 */
  path: string | null;
  /** 当前文档的查询参数（不含 `?`）；与 path 一起构成文档身份。书页自己导航后未知（null）。 */
  query: string | null;
  fragment: string | null;
  title: string;
  ready: boolean;
  headings: Heading[];
  position: Locator | null;
  selection: { text: string; locator: Locator | null } | null;
  scroll: ScrollState | null;
  pendingReveal: PendingReveal | null;
  error: TabError | null;
  /** 正在关闭（等待位置采集）：不再接受导航、新标签与跨书结果。 */
  closing: boolean;
}

interface TabsState {
  tabs: Tab[];
  activeId: string | null;
  add(tab: Tab, opts?: { after?: string | null; activate?: boolean }): void;
  update(id: string, patch: Partial<Tab> | ((tab: Tab) => Partial<Tab>)): void;
  remove(id: string): void;
  activate(id: string): void;
}

let seq = 0;
export function newTabId(): string {
  seq += 1;
  return `t${seq}`;
}

export function makeTab(p: Pick<Tab, "kind" | "session" | "bookId" | "title"> & Partial<Tab>): Tab {
  return {
    id: newTabId(),
    url: null,
    docConfirmed: false,
    loadPending: false,
    nav: 0,
    path: null,
    query: null,
    fragment: null,
    ready: false,
    headings: [],
    position: null,
    selection: null,
    scroll: null,
    pendingReveal: null,
    error: null,
    closing: false,
    ...p,
  };
}

export const useTabs = create<TabsState>((set) => ({
  tabs: [],
  activeId: null,
  add(tab, opts = {}) {
    set((st) => {
      const tabs = [...st.tabs];
      const after = opts.after === undefined ? st.activeId : opts.after;
      const i = after ? tabs.findIndex((t) => t.id === after) : -1;
      tabs.splice(i >= 0 ? i + 1 : tabs.length, 0, tab);
      return { tabs, activeId: opts.activate === false && st.activeId ? st.activeId : tab.id };
    });
  },
  update(id, patch) {
    set((st) => ({
      tabs: st.tabs.map((t) => (t.id === id ? { ...t, ...(typeof patch === "function" ? patch(t) : patch) } : t)),
    }));
  },
  remove(id) {
    set((st) => {
      const i = st.tabs.findIndex((t) => t.id === id);
      if (i < 0) return st;
      const tabs = st.tabs.filter((t) => t.id !== id);
      let activeId = st.activeId;
      if (activeId === id) activeId = tabs[Math.min(i, tabs.length - 1)]?.id ?? null;
      return { tabs, activeId };
    });
  },
  activate(id) {
    set((st) => (st.tabs.some((t) => t.id === id) ? { activeId: id } : st));
  },
}));

export function activeTab(): Tab | null {
  const { tabs, activeId } = useTabs.getState();
  return tabs.find((t) => t.id === activeId) ?? null;
}

export function tabById(id: string): Tab | null {
  return useTabs.getState().tabs.find((t) => t.id === id) ?? null;
}
