/**
 * 手机外壳的动作：打开书籍主页、继续阅读、打开目录项与定位（搜索命中、书签、最近页面），以及宽窄外壳切换时的状态映射
 * （DESIGN §5.1：宽屏 → 手机时激活标签成为阅读页当前页，其余标签按最近激活顺序进入“最近页面”；手机 → 宽屏时
 * 当前页仍是激活标签，标签一直保留）。
 *
 * 手机上一本书只用一个阅读上下文：同一本书已有标签时激活并在其中导航（算一步阅读历史），不再像桌面那样新开标签。
 */
import type { Locator } from "../../../bridge/protocol";
import type { LibraryBook, OpenedBook } from "../ipc/client";
import { entryPath } from "../lib/paths";
import { ancestors, chapterOf, sectionPath } from "../lib/sitemap";
import { peekHistory } from "../reader/history";
import { savedPosition } from "../reader/positions";
import { tocNodeFor } from "../reader/tocSync";
import { currentFragment } from "../reader/tocSync";
import { documentQuery } from "../lib/paths";
import { adoptOpened, closeSession, isActiveTab, openBookFile, openDefaultPage, openLibraryBook, openPage } from "../state/actions";
import { tocModel } from "../state/books";
import type { AgentShell } from "../state/agent";
import { closeOverlayPanel, leftVisible, rightVisible, showLeft, showRight, useLayout } from "../state/layout";
import { useLibrary } from "../state/library";
import { rememberRecent, useRecent, type RecentItem } from "../state/recent";
import { useSearch } from "../state/search";
import { activeTab, tabById, useTabs, type Tab } from "../state/tabs";
import { notify, toast } from "../state/ui";
import i18n from "../i18n";
import { beginReading, captureOrigin, enterReader, markFromChat, navUp, openChat, push, readerIndex, resetStack, topScreen, usePhoneNav, type NavOrigin, type Screen } from "./nav";

/** 一本书在手机上的阅读上下文：前台标签属于这本书时用它，否则取最近激活过的这本书的标签。 */
export function tabForBook(book: string): Tab | null {
  const { tabs, activeId } = useTabs.getState();
  const live = tabs.filter((t) => t.bookId === book && !t.closing);
  const active = live.find((t) => t.id === activeId);
  if (active) return active;
  const rank = useRecent.getState().activated;
  return [...live].sort((a, b) => (rank[b.id] ?? 0) - (rank[a.id] ?? 0))[0] ?? null;
}

function activate(tab: Tab) {
  if (useTabs.getState().activeId !== tab.id) useTabs.getState().activate(tab.id);
}

/**
 * 捕获手机跨书请求发起时的阅读代次（当前阅读页栈项 ID、导航代次、阅读上下文）：
 * 即使中途退出阅读到目录/主页又重新点击继续阅读回到同一标签，旧跨书结果仍会被判定为过期并释放目标会话。
 */
export function capturePhoneCrossBookGuard(): () => boolean {
  const start = usePhoneNav.getState();
  const top = start.stack.at(-1);
  if (!top || top.screen.kind !== "reader") return () => false;
  const readerId = top.id;
  const epoch = start.epoch;
  const ctx = start.trail.at(-1);
  return () => {
    const now = usePhoneNav.getState();
    return now.stack.at(-1)?.id === readerId && now.epoch === epoch && now.trail.at(-1) === ctx;
  };
}

/**
 * 手机外壳跨书导航：保留来源标签、独立会话、位置与历史，不替换或关闭来源会话；
 * 若等待跨书期间已离开阅读页或切换了前台标签，则释放迟到的目标会话。
 */
export function handlePhoneCrossBook(opened: OpenedBook, current: Tab): boolean {
  const nav = usePhoneNav.getState();
  if (topScreen(nav.stack).kind !== "reader" || !isActiveTab(current.id)) {
    void closeSession(opened.session);
    return true;
  }
  adoptOpened(opened, { newTab: true, after: current.id, activate: true });
  return true;
}

// 用户可能在原生选择器返回、登记仍在途时就点了章节。让最新的导航等待登记，
// 再用当前路径获取会话；旧的主页操作仍由各自的 origin 拦截。
const relocations = new Map<string, Promise<boolean>>();

async function bookContext(book: string, valid: () => boolean): Promise<Tab | null> {
  const pending = relocations.get(book);
  if (pending) await pending;
  if (!valid()) return null;
  const tab = tabForBook(book);
  if (tab) return tab;
  const entry = useLibrary.getState().books.find(b => b.book === book);
  if (!entry || !await openLibraryBook(entry, { valid, preview: true }) || !valid()) return null;
  return tabForBook(book);
}

/** 进入书籍主页。已有会话只用作操作上下文，阅读选择保留到正文显示时再切换。 */
export async function openBookHome(book: Pick<LibraryBook, "book" | "file">): Promise<void> {
  push({ kind: "book", book: book.book });
  const origin = captureOrigin();
  const tab = await bookContext(book.book, origin.valid);
  if (tab && origin.valid() && !isActiveTab(tab.id)) useTabs.getState().activate(tab.id, { contextOnly: true });
}

/** 重新登记成功后，若仍在原主页则使用当前登记预载。正式阅读的标签继续复用。 */
export async function relocateBook(book: string, entryId?: number): Promise<void> {
  if (relocations.has(book)) return;
  const origin = captureOrigin(entryId);
  const pending = useLibrary.getState().pick(book);
  relocations.set(book, pending);
  let ok: boolean;
  try {
    ok = await pending;
  } finally {
    relocations.delete(book);
  }
  if (ok && origin.valid()) await bookContext(book, origin.valid);
}

/** 搜本书、关键词和问答使用目标书的当前会话，避免重定位正在提交时沿用旧标签。 */
export async function openBookSection(book: string, kind: "search" | "index" | "agent", entryId: number) {
  const origin = captureOrigin(entryId);
  const tab = await bookContext(book, origin.valid);
  if (!tab || !origin.valid()) return;
  if (!isActiveTab(tab.id)) useTabs.getState().activate(tab.id, { contextOnly: true });
  if (kind === "search") useSearch.getState().set({ scope: "book", subtree: null });
  if (kind === "agent") openChat();
  else push({ kind, book });
}

/** 书籍主页的“继续阅读”：书页标签直接进入阅读页；书籍首页标签打开上次的位置或默认页。 */
export function resumeBook(book: string, opts: { entryId?: number; origin?: NavOrigin } = {}): Promise<boolean> {
  return enterReader(async (valid) => {
    const tab = await bookContext(book, valid);
    if (!tab || !valid()) return false;
    if (tab.kind === "page") {
      activate(tab);
      return true;
    }
    const saved = await savedPosition(book);
    if (!valid()) return false;
    const current = tabById(tab.id);
    if (!current || current.closing || current.bookId !== book) return false;
    if (saved?.book === book) {
      const { book: _b, ...locator } = saved;
      const opened = await openPage(tab.id, { path: saved.path, fragment: saved.fragment ?? null, reveal: { locator, highlight: false }, valid });
      if (opened && valid()) {
        activate(opened);
        return true;
      }
      if (!valid()) return false;
    }
    activate(current);
    openDefaultPage(tab.id);
    return true;
  }, opts);
}

/** 书库首页的“继续阅读”卡片：栈为“书库 › 书籍主页 › 阅读页”（DESIGN §5.3），全程绑定同一来源代次。 */
export async function resumeFromLibrary(book: Pick<LibraryBook, "book" | "file">): Promise<void> {
  push({ kind: "book", book: book.book });
  const origin = captureOrigin();
  await resumeBook(book.book, { origin });
}

/** 在这本书的阅读上下文中打开一个目录项、关键词目标等书内地址。 */
export function openInBook(book: string, target: { path: string; query?: string | null; fragment?: string | null }, entryId?: number): Promise<boolean> {
  return enterReader(async (valid) => {
    const tab = await bookContext(book, valid);
    if (!tab || !valid()) return false;
    const opened = await openPage(tab.id, { path: target.path, query: target.query ?? null, fragment: target.fragment ?? null, valid });
    if (!opened || !valid()) return false;
    activate(opened);
    return true;
  }, { ...(entryId !== undefined && { entryId }) });
}

/**
 * 打开一个 Locator（搜索命中、书签、最近页面）：同一本书或已打开的另一本书先完成导航、复核 valid 后再激活
 * （避免提前激活导致全库搜索上下文被清掉）；书库中未打开的书按身份打开。返回是否打开。
 */
export async function openLocatorHere(locator: Locator, opts: { highlight: boolean; query?: string | null; valid?: () => boolean }): Promise<boolean> {
  const { book: _book, ...page } = locator;
  const target = {
    path: locator.path,
    fragment: locator.fragment ?? null,
    query: opts.query ?? null,
    reveal: { locator: page, highlight: opts.highlight },
    ...(opts.valid && { valid: opts.valid }),
  };
  const pending = relocations.has(locator.book);
  const tab = pending ? await bookContext(locator.book, opts.valid ?? (() => true)) : tabForBook(locator.book);
  if ((pending && !tab) || (opts.valid && !opts.valid())) return false;
  if (tab) {
    const opened = await openPage(tab.id, target);
    if (!opened || (opts.valid && !opts.valid())) return false;
    activate(opened);
    return true;
  }
  let book = useLibrary.getState().books.find((b) => b.book === locator.book);
  if (!book) {
    await useLibrary.getState().refresh();
    if (opts.valid && !opts.valid()) return false;
    book = useLibrary.getState().books.find((b) => b.book === locator.book);
  }
  if (!book) {
    notify(i18n.t("errors.deepLinkMissing"));
    return false;
  }
  return openBookFile(book.file, { locator, expectedBook: book.book, query: opts.query ?? null, ...(opts.valid && { valid: opts.valid }) });
}

/** 打开定位并进入（或回到）阅读页。 */
export function readLocator(locator: Locator, opts: { highlight: boolean; query?: string | null; valid?: () => boolean; entryId?: number }): Promise<boolean> {
  return enterReader(
    (valid) => openLocatorHere(locator, { highlight: opts.highlight, ...(opts.query !== undefined && { query: opts.query }), valid }),
    {
      ...(opts.entryId !== undefined && { entryId: opts.entryId }),
      ...(opts.valid && { valid: opts.valid }),
    },
  );
}

// ───────────── 问答 ─────────────

/** 点引用：问答页关闭，阅读页跳到该处并闪烁，之后可以返回对话。 */
export async function readCitation(locator: Locator): Promise<void> {
  if (await readLocator(locator, { highlight: true })) markFromChat();
}

/** 手机外壳的问答接入。 */
export const phoneAgentShell: AgentShell = {
  // 手机没有“在新标签中打开”，一律进入阅读页。
  openCitation: (locator) => readCitation(locator),
  // 模型不能让用户离开对话：放进最近页面，由用户自己打开。
  async openForModel(locator, valid) {
    const known = tabForBook(locator.book) ?? useLibrary.getState().books.find((b) => b.book === locator.book);
    if (!known || !valid()) throw { code: "not_found" };
    const title = pageTitle(locator.book, locator.path, null, locator.fragment ?? null);
    const model = tocModel(locator.book);
    const node = model ? tocNodeFor(model, locator.path, locator.fragment ?? null, null) : null;
    rememberRecent({ book: locator.book, path: locator.path, query: null, title, section: model && node !== null ? sectionPath(model, node).slice(0, -1) : [], locator, at: Date.now() });
    toast(i18n.t("agent.openedRecent", { title }));
  },
  async openBook(book) {
    const origin = captureOrigin();
    const tab = await bookContext(book, origin.valid);
    if (tab && origin.valid() && !isActiveTab(tab.id)) useTabs.getState().activate(tab.id, { contextOnly: true });
  },
};

/** 最近页面中点一项：仍打开的标签切换为当前阅读上下文；记录按保存的位置打开，都算一步。 */
export function openRecent(item: RecentItem, entryId?: number): Promise<boolean> {
  return enterReader(async (valid) => {
    if (!valid()) return false;
    const tab = item.tabId ? tabById(item.tabId) : null;
    if (tab && !tab.closing) {
      activate(tab);
      return true;
    }
    if (item.current) return true;
    const locator = item.locator ?? { book: item.book, path: item.path };
    return openLocatorHere(locator, { highlight: false, query: item.query, valid });
  }, { ...(entryId !== undefined && { entryId }) });
}

// ───────────── 目录 ─────────────

/** 阅读页当前页对应的目录节点。 */
export function currentNode(tab: Tab | null): number | null {
  if (!tab || tab.kind !== "page" || !tab.path) return null;
  const model = tocModel(tab.bookId);
  return model ? tocNodeFor(model, tab.path, currentFragment(tab), documentQuery(tab.docUrl)) : null;
}

/** 阅读页工具栏“目录”：当前页父级的目录层级页；当前页不在目录中时打开整页目录。 */
export function tocScreenForReading(tab: Tab): Screen {
  const model = tocModel(tab.bookId);
  const node = currentNode(tab);
  if (!model || node === null) return { kind: "toc", book: tab.bookId, node: null };
  return { kind: "toc", book: tab.bookId, node: model.nodes[node]?.parent_id ?? null };
}

/** 当前页在指定目录层级中所在的那一项（“在读”标记）：当前节点或它的某个祖先恰好是这一层的子项。 */
export function readingChild(book: string, children: readonly number[]): number | null {
  const tab = activeTab();
  if (!tab || tab.bookId !== book) return null;
  const node = currentNode(tab);
  const model = tocModel(book);
  if (node === null || !model) return null;
  const chain = new Set([...ancestors(model, node), node]);
  return children.find((c) => chain.has(c)) ?? null;
}

/** 当前页所在的顶层章节（搜索“本章”）。 */
export function readingChapter(tab: Tab | null): number | null {
  const node = currentNode(tab);
  const model = tab ? tocModel(tab.bookId) : null;
  return model && node !== null ? chapterOf(model, node) : null;
}

/** 目录节点的子节点（先序中的直接子项）。 */
export function childrenOf(book: string, node: number | null): number[] {
  const model = tocModel(book);
  if (!model) return [];
  if (node === null) return [...model.roots];
  const out: number[] = [];
  const end = model.end[node]!;
  for (let i = node + 1; i < end; ) {
    out.push(i);
    i = model.end[i]!;
  }
  return out;
}

/** 页面在目录中的标题；不在目录中时用文件名。 */
export function pageTitle(book: string, path: string, query: string | null = null, fragment: string | null = null): string {
  const model = tocModel(book);
  const node = model ? tocNodeFor(model, path, fragment, query) : null;
  if (model && node !== null) return model.nodes[node]!.title;
  return entryPath(path).split("/").pop() || path;
}

// ───────────── 外壳切换 ─────────────

/** 手机外壳上次的活动标签快照：切回手机时据此判断原来的栈是否仍然对应同一处阅读（含同书同会话内导航）。 */
let lastPhone: {
  activeId: string | null;
  session: string | null;
  kind: Tab["kind"] | null;
  bookId: string | null;
  nav: number | null;
  path: string | null;
  docUrl: string | null;
  fragment: string | null;
  historyIndex: number | null;
  tabs: number;
} | null = null;

function historyIndexSnapshot(tab: Tab | null): number | null {
  if (tab?.kind !== "page") return null;
  const h = peekHistory(tab.id);
  // 首个 ready 只建立第 0 项。尚未收到它与位于第 0 项表示同一起点。
  return h && h.session === tab.session ? Math.max(h.index, 0) : 0;
}

/** 本次进入手机外壳时宽屏的问答栏开着。 */
let chatFromWide = false;

/** 由宽屏状态建立手机导航栈：激活标签成为阅读页当前页（整段阅读历史保留），左栏正在搜索时盖上搜索页，问答栏开着时盖上问答页。 */
export function stackFromWide(): Screen[] {
  const tab = activeTab();
  if (!tab) return rightVisible(useLayout.getState()) ? [{ kind: "library" }, { kind: "agent" }] : [{ kind: "library" }];
  const screens: Screen[] = [{ kind: "library" }, { kind: "book", book: tab.bookId }];
  if (tab.kind === "page") screens.push({ kind: "reader" });
  const layout = useLayout.getState();
  if (leftVisible(layout) && layout.leftView === "search" && useSearch.getState().query.trim()) screens.push({ kind: "search", book: tab.bookId });
  if (rightVisible(layout)) screens.push({ kind: "agent" });
  return screens;
}

/** 进入手机外壳。原来的栈仍对应同一处阅读（含页面与历史位置未变）时保留，否则按宽屏状态重建。问答的开合以宽屏为准。 */
export function enterPhone() {
  chatFromWide = rightVisible(useLayout.getState());
  restorePhoneStack();
  const chat = topScreen(usePhoneNav.getState().stack).kind === "agent";
  if (chatFromWide && !chat) openChat();
  else if (!chatFromWide && chat) navUp();
}

function restorePhoneStack() {
  const { activeId, tabs } = useTabs.getState();
  const active = tabs.find((t) => t.id === activeId) ?? null;
  const nav = usePhoneNav.getState();
  const reader = readerIndex(nav.stack) >= 0;
  const topCtx = nav.trail.at(-1);
  const keep = lastPhone !== null &&
    lastPhone.activeId === activeId &&
    lastPhone.session === (active?.session ?? null) &&
    lastPhone.kind === (active?.kind ?? null) &&
    lastPhone.bookId === (active?.bookId ?? null) &&
    lastPhone.nav === (active?.nav ?? null) &&
    // 无定位的默认页在首次 ready 前还不知道规范路径，文档地址、会话和导航代次仍须相同。
    (lastPhone.path === null || lastPhone.path === active?.path) &&
    lastPhone.docUrl === (active?.docUrl ?? null) &&
    lastPhone.fragment === (active?.fragment ?? null) &&
    lastPhone.historyIndex === historyIndexSnapshot(active) &&
    lastPhone.tabs === tabs.length &&
    (!reader || (topCtx?.tabId === activeId && topCtx?.session === (active?.session ?? null)));
  if (keep) {
    if (reader && active && topCtx) {
      const h = peekHistory(active.id);
      if (h && h.session === active.session && topCtx.base > h.index) {
        const trail = [...nav.trail.slice(0, -1), { ...topCtx, base: Math.max(0, h.index) }];
        usePhoneNav.setState({ sheet: null, trail });
        return;
      }
    }
    usePhoneNav.setState({ sheet: null });
    return;
  }
  resetStack(stackFromWide());
  if (readerIndex(usePhoneNav.getState().stack) >= 0) beginReading(true);
}

/** 离开手机外壳：记下状态（含同书当前页与历史位置）；栈顶是搜索、目录、关键词或书签时在宽屏左栏显示同一视图。 */
export function leavePhone() {
  const { activeId, tabs } = useTabs.getState();
  const active = tabs.find((t) => t.id === activeId) ?? null;
  lastPhone = {
    activeId,
    session: active?.session ?? null,
    kind: active?.kind ?? null,
    bookId: active?.bookId ?? null,
    nav: active?.nav ?? null,
    path: active?.path ?? null,
    docUrl: active?.docUrl ?? null,
    fragment: active?.fragment ?? null,
    historyIndex: historyIndexSnapshot(active),
    tabs: tabs.length,
  };
  const top = topScreen(usePhoneNav.getState().stack);
  const view = top.kind === "search" ? "search" : top.kind === "toc" ? "toc" : top.kind === "index" ? "index" : top.kind === "bookmarks" ? "bookmarks" : null;
  if (view && (view === "search" || activeTab())) showLeft(view);
  if (top.kind === "agent") showRight();
  else if (chatFromWide && rightVisible(useLayout.getState())) {
    // 在手机上已经离开问答，展开后不再弹出。
    if (useLayout.getState().overlay === "right") closeOverlayPanel();
    else useLayout.getState().patch({ rightOpen: false });
  }
}

/** 测试用：清空外壳切换快照。 */
export function resetPhoneFlows() {
  lastPhone = null;
  chatFromWide = false;
}

/** 系统打开请求在手机上打开了书：栈为“书库 › 书籍主页 › 阅读页”。 */
export function showExternallyOpened() {
  const tab = activeTab();
  if (!tab) return;
  resetStack([{ kind: "library" }, { kind: "book", book: tab.bookId }, { kind: "reader" }]);
  beginReading();
}
