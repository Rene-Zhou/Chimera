/**
 * 最近页面（PRD U2b ④，DESIGN §5.3、§5.1）：手机外壳用它代替标签栏。
 *
 * - 自动形成：前台标签每显示一页（阅读容器对用户可见），这一页移到列表顶部（按书、规范路径与原始查询串去重），并持续记下停留位置；
 * - 上限 {@link RECENT_MAX} 页；记录只保存 BookId、路径、查询串、标题、章节路径与 Locator，不保存会话凭证或内容地址；
 * - 与宽屏标签的映射：仍然打开着的标签（含从未激活过的后台标签）按最近激活顺序进入列表，显示为“标签”项；
 *   手机外壳切回宽屏时这些标签原样保留。两套外壳只是对同一份状态的两种呈现。
 *
 * 纯函数（{@link touchRecent}、{@link mergeRecent}）便于单元测试；{@link watchRecent} 订阅标签变化，
 * 记录持久化到设置 `phone.recentPages`（节流写入，pagehide 时立即写）。
 */
import { create } from "zustand";
import type { Locator } from "../../../bridge/protocol";
import { layout } from "../design";
import { documentQuery, isDocumentQuery, queryContainsSession } from "../lib/paths";
import { sectionPath } from "../lib/sitemap";
import { useReadingSurface } from "../reader/surface";
import { tocNodeFor } from "../reader/tocSync";
import { tocModel } from "./books";
import { useSettings, type SavedRecentPage } from "./settings";
import { currentShell } from "./shell";
import { isPreviewTab, useTabs, type Tab } from "./tabs";

/** 最近页面上限（DESIGN §10 决定 3）。 */
export const RECENT_MAX = layout.phone.recentPagesMax;

/**
 * 一条记录：`path` 是 Locator 写法的规范路径（与 `Tab.path` 相同），`section` 是目录中的上级章节标题（不含本页），
 * `locator` 是最近一次停留的位置（还没有上报时为 null），`at` 是最近一次显示的时间（毫秒）。
 */
export type RecentPage = SavedRecentPage;

/** 列表项：记录或仍打开着的标签。 */
export interface RecentItem extends RecentPage {
  key: string;
  /** 这一页由一个仍打开的标签承载（不是当前标签）。 */
  tabId: string | null;
  /** 当前阅读页。 */
  current: boolean;
}

export function recentKey(book: string, path: string, query: string | null): string {
  return JSON.stringify([book, path, query]);
}

export function keyOf(p: Pick<RecentPage, "book" | "path" | "query">): string {
  return recentKey(p.book, p.path, p.query);
}

/**
 * 把一页移到顶部（去重）。新记录缺少位置、标题或章节时沿用旧记录的值。返回新数组。
 */
export function touchRecent(list: readonly RecentPage[], page: RecentPage, max = RECENT_MAX): RecentPage[] {
  const key = keyOf(page);
  const old = list.find((p) => keyOf(p) === key);
  const merged: RecentPage = {
    ...page,
    title: page.title || old?.title || "",
    section: page.section.length ? page.section : (old?.section ?? []),
    locator: page.locator ?? old?.locator ?? null,
  };
  return [merged, ...list.filter((p) => keyOf(p) !== key)].slice(0, max);
}

/** 更新某页的停留位置（不改变顺序）。 */
export function placeRecent(list: readonly RecentPage[], key: string, locator: Locator): RecentPage[] {
  let changed = false;
  const next = list.map((p) => {
    if (keyOf(p) !== key || JSON.stringify(p.locator) === JSON.stringify(locator)) return p;
    changed = true;
    return { ...p, locator };
  });
  return changed ? next : (list as RecentPage[]);
}

export interface LiveTabPage {
  tabId: string;
  page: RecentPage;
  /** 最近一次激活的序号（越大越近）；从未激活为 0。 */
  activated: number;
}

/**
 * 合并记录与仍打开的标签：当前页在最前；标签按最近激活排在记录之前的相应时间位置；
 * 同一页同时有记录和标签时只出现一次（显示为标签，位置取较新的那个）。最多 `max` 项。
 */
export function mergeRecent(records: readonly RecentPage[], tabs: readonly LiveTabPage[], current: string | null, max = RECENT_MAX): RecentItem[] {
  const items = new Map<string, RecentItem>();
  for (const r of records) items.set(keyOf(r), { ...r, key: keyOf(r), tabId: null, current: false });
  for (const t of tabs) {
    const key = keyOf(t.page);
    const existing = items.get(key);
    const isCurrent = t.tabId === current;
    if (existing && (existing.current || (existing.tabId && !isCurrent))) continue;
    const at = Math.max(t.page.at, existing?.at ?? 0);
    items.set(key, {
      ...(existing ?? t.page),
      ...t.page,
      locator: t.page.locator ?? existing?.locator ?? null,
      section: t.page.section.length ? t.page.section : (existing?.section ?? []),
      at,
      key,
      tabId: isCurrent ? null : t.tabId,
      current: isCurrent,
    });
  }
  const order = [...items.values()];
  const rank = new Map(tabs.map((t) => [t.tabId, t.activated]));
  order.sort((a, b) => {
    if (a.current !== b.current) return a.current ? -1 : 1;
    if (b.at !== a.at) return b.at - a.at;
    return (rank.get(b.tabId ?? "") ?? -1) - (rank.get(a.tabId ?? "") ?? -1);
  });
  return order.slice(0, max);
}

// ───────────── 状态与订阅 ─────────────

interface RecentState {
  pages: RecentPage[];
  /** 标签最近一次激活的序号。 */
  activated: Readonly<Record<string, number>>;
  /** 标签最近一次激活的时间（毫秒），用于和记录一起排序。 */
  activatedAt: Readonly<Record<string, number>>;
  /** 仅在手机书籍主页后台预加载、尚未在阅读容器可见过的标签：不进入最近页面，也不取代“继续阅读”。 */
  unviewed: ReadonlySet<string>;
  /** 仅因书籍主页预加载而触发 open_book 的书 -> 预加载前的真实 last_opened_at（从未读过为 null）。真正进入阅读后清除。 */
  preloadedOpenedAt: ReadonlyMap<string, number | null>;
}

export const useRecent = create<RecentState>(() => ({
  pages: [],
  activated: {},
  activatedAt: {},
  unviewed: new Set(),
  preloadedOpenedAt: new Map(),
}));

/** 登记一本书仅为查看书籍主页而预加载（记下预加载前真实的 last_opened_at，未曾读过为 null）。 */
export function markBookPreloaded(book: string, prevOpenedAt: number | null) {
  const cur = useRecent.getState();
  if (cur.preloadedOpenedAt.has(book) || cur.pages.some((p) => p.book === book)) return;
  const next = new Map(cur.preloadedOpenedAt);
  next.set(book, prevOpenedAt);
  useRecent.setState({ preloadedOpenedAt: next });
}

/** 书在阅读容器真正可见后解除预加载标记。 */
export function clearBookPreloaded(book: string) {
  const cur = useRecent.getState().preloadedOpenedAt;
  if (!cur.has(book)) return;
  const next = new Map(cur);
  next.delete(book);
  useRecent.setState({ preloadedOpenedAt: next });
}

/** 标签当前页的查询串（含会话凭证的查询不记录）。 */
function tabQuery(tab: Tab): string | null | undefined {
  const query = documentQuery(tab.docUrl);
  if (query !== null && (!isDocumentQuery(query) || queryContainsSession(query, tab.session))) return undefined;
  return query;
}

/** 由标签的当前页得到记录；书页未就绪、不是书页或查询串不可记录时为 null。 */
export function pageOfTab(tab: Tab, at: number): RecentPage | null {
  if (tab.kind !== "page" || !tab.ready || !tab.path || tab.closing) return null;
  const query = tabQuery(tab);
  if (query === undefined) return null;
  const model = tocModel(tab.bookId);
  const node = model ? tocNodeFor(model, tab.path, null, query) : null;
  const section = model && node !== null ? sectionPath(model, node).slice(0, -1) : [];
  const pos = tab.position;
  const locator = pos && pos.book === tab.bookId && pos.path === tab.path ? pos : null;
  return { book: tab.bookId, path: tab.path, query, title: tab.title, section, locator, at };
}

/** 仍打开的标签承载的页面（按最近激活排序用；跳过手机主页后台预加载、尚未真正阅读的标签）。 */
export function liveTabPages(tabs: readonly Tab[], state: Pick<RecentState, "activated" | "activatedAt"> & { unviewed?: ReadonlySet<string> }): LiveTabPage[] {
  const out: LiveTabPage[] = [];
  for (const tab of tabs) {
    if (isPreviewTab(tab) || state.unviewed?.has(tab.id)) continue;
    const page = pageOfTab(tab, state.activatedAt[tab.id] ?? 0);
    if (page) out.push({ tabId: tab.id, page, activated: state.activated[tab.id] ?? 0 });
  }
  return out;
}

/** 当前的最近页面列表（含仍打开的标签）。 */
export function recentItems(): RecentItem[] {
  const { tabs, activeId } = useTabs.getState();
  const state = useRecent.getState();
  return mergeRecent(state.pages, liveTabPages(tabs, state), activeId);
}

/** 移除一条记录（不关闭标签）。 */
export function forgetRecent(key: string) {
  const pages = useRecent.getState().pages.filter((p) => keyOf(p) !== key);
  useRecent.setState({ pages });
  schedulePersist();
}

/** 只保留当前页的记录。 */
export function keepOnlyRecent(key: string | null) {
  useRecent.setState({ pages: useRecent.getState().pages.filter((p) => keyOf(p) === key) });
  schedulePersist();
}

// ───────────── 持久化 ─────────────

const PERSIST_MS = 1500;
let persistTimer: ReturnType<typeof setTimeout> | null = null;
let lastPersisted = "";

function schedulePersist() {
  if (persistTimer) clearTimeout(persistTimer);
  persistTimer = setTimeout(flushRecent, PERSIST_MS);
}

/** 立即写入最近页面记录。 */
export function flushRecent() {
  if (persistTimer) clearTimeout(persistTimer);
  persistTimer = null;
  const settings = useSettings.getState();
  if (!settings.loaded) return;
  const pages = useRecent.getState().pages;
  const key = JSON.stringify(pages);
  if (key === lastPersisted) return;
  lastPersisted = key;
  settings.set("recentPages", pages);
}

let activationSeq = 0;

/**
 * 订阅标签：前台标签显示新页时移到顶部，停留位置变化时更新；记录标签激活顺序。返回注销函数。
 * `now` 可注入（测试）。
 */
export function watchRecent(now: () => number = Date.now): () => void {
  const loadedOnce = { done: false };
  const hydrate = () => {
    if (loadedOnce.done || !useSettings.getState().loaded) return;
    loadedOnce.done = true;
    const saved = useSettings.getState().recentPages;
    lastPersisted = JSON.stringify(saved);
    // 本次运行中已经记下的页面优先。
    let pages = [...useRecent.getState().pages];
    for (const p of saved) if (!pages.some((x) => keyOf(x) === keyOf(p))) pages.push(p);
    pages = pages.slice(0, RECENT_MAX);
    useRecent.setState({ pages });
  };
  hydrate();
  const offSettings = useSettings.subscribe((s, prev) => {
    if (s.loaded && !prev.loaded) hydrate();
  });
  const activate = (id: string | null) => {
    if (!id) return;
    activationSeq += 1;
    const s = useRecent.getState();
    useRecent.setState({ activated: { ...s.activated, [id]: activationSeq }, activatedAt: { ...s.activatedAt, [id]: now() } });
  };
  activate(useTabs.getState().activeId);
  /**
   * 前台标签的书页真正显示给用户时（阅读容器可见，见 reader/surface.ts）才算看过这一页：移到顶部。
   * 手机书籍主页后面预先加载的书页在进入阅读页之前不记录。停留位置与标题随时更新，不改变顺序。
   */
  const check = () => {
    const { tabs, activeId } = useTabs.getState();
    const active = tabs.find((t) => t.id === activeId);
    if (!active) return;
    const page = pageOfTab(active, now());
    if (!page) return;
    const key = keyOf(page);
    const surface = useReadingSurface.getState();
    const pages = useRecent.getState().pages;
    if (surface.visible && surface.tabId === active.id && (!pages[0] || keyOf(pages[0]) !== key)) {
      useRecent.setState({ pages: touchRecent(pages, page) });
      schedulePersist();
      return;
    }
    const i = pages.findIndex((p) => keyOf(p) === key);
    if (i < 0) return;
    let next = page.locator ? placeRecent(pages, key, page.locator) : pages;
    const old = next[i]!;
    if (page.title && old.title !== page.title) {
      next = next.map((p, j) => (j === i ? { ...p, title: page.title, section: page.section.length ? page.section : p.section } : p));
    }
    if (next !== pages) {
      useRecent.setState({ pages: next });
      schedulePersist();
    }
  };
  const offTabs = useTabs.subscribe((s, prev) => {
    if (s.tabs !== prev.tabs) {
      const prevIds = new Set(prev.tabs.map((t) => t.id));
      const liveIds = new Set(s.tabs.map((t) => t.id));
      const surface = useReadingSurface.getState();
      const curUnviewed = useRecent.getState().unviewed;
      let nextUnviewed: Set<string> | null = null;
      for (const id of curUnviewed) {
        if (!liveIds.has(id)) {
          nextUnviewed ??= new Set(curUnviewed);
          nextUnviewed.delete(id);
        }
      }
      if (currentShell() === "phone") {
        for (const t of s.tabs) {
          if (!prevIds.has(t.id) && !(surface.visible && surface.tabId === t.id)) {
            nextUnviewed ??= new Set(curUnviewed);
            nextUnviewed.add(t.id);
          }
        }
      }
      if (nextUnviewed) useRecent.setState({ unviewed: nextUnviewed });
    }
    if (s.activeId !== prev.activeId) activate(s.activeId);
    if (s.tabs !== prev.tabs || s.activeId !== prev.activeId) check();
  });
  const offSurface = useReadingSurface.subscribe((s, prev) => {
    if (s.visible && s.tabId) {
      const tab = useTabs.getState().tabs.find((t) => t.id === s.tabId);
      if (tab) clearBookPreloaded(tab.bookId);
      if (useRecent.getState().unviewed.has(s.tabId)) {
        const next = new Set(useRecent.getState().unviewed);
        next.delete(s.tabId);
        useRecent.setState({ unviewed: next });
      }
    }
    if (s.visible !== prev.visible || s.tabId !== prev.tabId) check();
  });
  const offHide = () => flushRecent();
  window.addEventListener("pagehide", offHide);
  return () => {
    offSettings();
    offTabs();
    offSurface();
    window.removeEventListener("pagehide", offHide);
    if (persistTimer) clearTimeout(persistTimer);
    persistTimer = null;
  };
}

/** 测试用。 */
export function resetRecent() {
  if (persistTimer) clearTimeout(persistTimer);
  persistTimer = null;
  lastPersisted = "";
  activationSeq = 0;
  useRecent.setState({ pages: [], activated: {}, activatedAt: {}, unviewed: new Set(), preloadedOpenedAt: new Map() });
}
