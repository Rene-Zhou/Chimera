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
  /** Rust 返回的目标路径。ready 上报另一条目时丢弃。 */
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
  url: string | null;
  /**
   * 当前文档去掉锚点后的 Rust 规范地址。只有确认书页确实停在这个地址时才有值；
   * 书页自己导航（ready 的路径对不上）时为 null，此时不走同文档快捷路径。
   */
  docUrl: string | null;
  nav: number;
  /** 本次导航是否已在候选 iframe 中确认引用。 */
  hitPrepared?: boolean;
  /** 本标签的前进和后退可复用上一份复杂文档，并恢复焦点。 */
  historyNavigation?: boolean;
  /** 规范化后的当前页路径（ready 之后才可靠）。 */
  path: string | null;
  fragment: string | null;
  title: string;
  ready: boolean;
  headings: Heading[];
  position: Locator | null;
  /** 内容页快捷键仅调整本次会话，不写入用户偏好或标签快照。 */
  sessionZoom: number | null;
  selection: { text: string; locator: Locator | null } | null;
  scroll: ScrollState | null;
  pendingReveal: PendingReveal | null;
  /** 正在执行程序化定位（reveal 尚未收到 revealResult），供手机沉浸模式区分程序滚动与用户滚动。 */
  revealing: boolean;
  /** 最近一次 reveal 结束后的短稳定截止时间戳（performance.now()）；0 表示本次加载无程序化定位。 */
  revealSettledAt: number;
  error: TabError | null;
  /** 正在关闭（等待位置采集）：不再接受导航、新标签与跨书结果。 */
  closing: boolean;
  /**
   * 仅因手机书籍主页预加载创建的会话：绑定到实际 `session`（与当前 `session` 一致时生效），
   * 在标签加入/激活前即标记，用于排除重启快照 `session.tabs`、最近页面和普通位置写入。
   * 正文可见并带 firstReadSession 提交位置成功后清除。
   */
  previewSession: SessionId | null;
}

/** 该标签的预载会话是否尚未成功提交首次阅读。 */
export function isPreviewTab(tab: Pick<Tab, "session" | "previewSession"> | null | undefined): boolean {
  return Boolean(tab && tab.previewSession !== null && tab.previewSession === tab.session);
}

interface TabsState {
  tabs: Tab[];
  activeId: string | null;
  /** 手机主页或书内搜索临时激活另一标签时，保留之前的阅读选择。 */
  priorReadingId: string | null;
  add(tab: Tab, opts?: { after?: string | null; activate?: boolean }): void;
  update(id: string, patch: Partial<Tab> | ((tab: Tab) => Partial<Tab>)): void;
  remove(id: string): void;
  activate(id: string, opts?: { contextOnly: boolean }): void;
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
    docUrl: null,
    nav: 0,
    path: null,
    fragment: null,
    ready: false,
    headings: [],
    position: null,
    sessionZoom: null,
    selection: null,
    scroll: null,
    pendingReveal: null,
    revealing: false,
    revealSettledAt: 0,
    error: null,
    closing: false,
    previewSession: null,
    ...p,
  };
}

export const useTabs = create<TabsState>((set) => ({
  tabs: [],
  activeId: null,
  priorReadingId: null,
  add(tab, opts = {}) {
    set((st) => {
      const tabs = [...st.tabs];
      const after = opts.after === undefined ? st.activeId : opts.after;
      const i = after ? tabs.findIndex((t) => t.id === after) : -1;
      tabs.splice(i >= 0 ? i + 1 : tabs.length, 0, tab);
      if (opts.activate === false && st.activeId) return { tabs };
      // 新预载自身已有 previewSession，快照会按真实激活顺序回落到可恢复的标签。
      return { tabs, activeId: tab.id, priorReadingId: isPreviewTab(tab) ? st.priorReadingId : null };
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
      const prior = st.priorReadingId === id ? null : st.priorReadingId;
      if (st.activeId !== id) return { tabs, priorReadingId: prior };
      const activeId = prior ?? tabs[Math.min(i, tabs.length - 1)]?.id ?? null;
      return { tabs, activeId, priorReadingId: null };
    });
  },
  activate(id, opts) {
    set((st) => {
      if (!st.tabs.some(t => t.id === id)) return st;
      const prior = opts?.contextOnly ? readingTabId(st) : null;
      return { activeId: id, priorReadingId: prior === id ? null : prior };
    });
  },
}));

/** 快照和最近页面使用的阅读选择，独立于书籍主页操作所用的活动会话。 */
export function readingTabId(state: TabsState): string | null {
  return state.priorReadingId ?? state.activeId;
}

export function activeTab(): Tab | null {
  const { tabs, activeId } = useTabs.getState();
  return tabs.find((t) => t.id === activeId) ?? null;
}

export function tabById(id: string): Tab | null {
  return useTabs.getState().tabs.find((t) => t.id === id) ?? null;
}
