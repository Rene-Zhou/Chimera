/**
 * 外壳动作：打开书、标签与导航、会话释放、外链、书库。所有对 open_book / library_add / pick_book
 * 的调用都只来自主界面的用户操作或系统打开请求，**不会**由内容消息触发（内容消息只能走
 * contentHost.ts 中按授权规则映射的动作）。
 */
import type { HostToContent, Locator, PageLocator } from "../../../bridge/protocol";
import { FrameConnection, requestId } from "../bridge/connection";
import { errorCode, invokeCommand, type LibraryBook, type OpenedBook } from "../ipc/client";
import { fileName, pageUrl, pathKey } from "../lib/paths";
import { treeFrom, useBooks, type OpenSession } from "./books";
import { callHooks } from "./readerHooks";
import { makeTab, tabById, useTabs, type Tab } from "./tabs";
import { notify } from "./ui";
import { useLibrary } from "./library";
import i18n from "../i18n";

// ───────────── 每个标签的 bridge 连接 ─────────────

const connections = new Map<string, FrameConnection>();

export function registerConnection(tabId: string, connection: FrameConnection) {
  connections.get(tabId)?.close();
  connections.set(tabId, connection);
}

export function unregisterConnection(tabId: string, connection: FrameConnection) {
  connection.close();
  if (connections.get(tabId) === connection) connections.delete(tabId);
}

export function connectionFor(tabId: string): FrameConnection | null {
  return connections.get(tabId) ?? null;
}

/** 经标签当前加载的 bridge 端口发消息（WP2.5 用于 theme / find）。未就绪时返回 false。 */
export function sendToTab(tabId: string, message: HostToContent): boolean {
  return connections.get(tabId)?.send(message) ?? false;
}

/** 让书页定位并（可选）闪烁高亮。返回 requestId；书页未就绪时返回 null。 */
export function revealInTab(tabId: string, locator: PageLocator, highlight: boolean): number | null {
  const id = requestId();
  return sendToTab(tabId, { type: "reveal", payload: { requestId: id, locator, highlight } }) ? id : null;
}

// ───────────── 会话 ─────────────

function session(tab: Tab): OpenSession | null {
  return useBooks.getState().sessions[tab.session] ?? null;
}

export function sessionOf(tab: Tab | null): OpenSession | null {
  return tab ? session(tab) : null;
}

/** 关闭不再被任何标签引用的会话（Rust 同时取消它的检索任务）。 */
export function releaseUnusedSessions() {
  const used = new Set(useTabs.getState().tabs.map((t) => t.session));
  for (const s of Object.keys(useBooks.getState().sessions)) {
    if (used.has(s)) continue;
    useBooks.getState().removeSession(s);
    invokeCommand("close_session", { session: s }).catch(() => {});
  }
}

/** 加载目录（按 BookId 缓存）。 */
export async function loadToc(tab: Tab) {
  const books = useBooks.getState();
  const st = books.data[tab.bookId]?.toc;
  if (st && st.status !== "idle" && st.status !== "error") return;
  books.setData(tab.bookId, "toc", { status: "loading" });
  try {
    const sitemap = await invokeCommand("book_toc", { session: tab.session });
    useBooks.getState().setData(tab.bookId, "toc", { status: "ready", value: treeFrom(sitemap) });
  } catch (e) {
    useBooks.getState().setData(tab.bookId, "toc", { status: "error", code: errorCode(e) });
  }
}

/** 加载关键词索引（按 BookId 缓存）。 */
export async function loadIndex(tab: Tab) {
  const books = useBooks.getState();
  const st = books.data[tab.bookId]?.index;
  if (st && st.status !== "idle" && st.status !== "error") return;
  books.setData(tab.bookId, "index", { status: "loading" });
  try {
    const sitemap = await invokeCommand("book_index", { session: tab.session });
    useBooks.getState().setData(tab.bookId, "index", { status: "ready", value: treeFrom(sitemap) });
  } catch (e) {
    useBooks.getState().setData(tab.bookId, "index", { status: "error", code: errorCode(e) });
  }
}

function stripBook(locator: Locator): PageLocator {
  const { book: _book, ...page } = locator;
  return page;
}

/** 由已打开的会话建立书页标签。 */
function pageTabFor(s: OpenSession, locator: Locator | null): Tab {
  const path = locator?.path ?? null;
  return makeTab({
    kind: "page",
    session: s.session,
    bookId: s.bookId,
    title: s.info.title || fileName(path ?? "/"),
    url: s.url,
    nav: 1,
    path,
    pendingReveal: locator ? { path: locator.path, locator: stripBook(locator), highlight: true } : null,
  });
}

/** 打开一本书（用户操作或系统打开请求）。在新标签中显示默认页或深链接位置。 */
export async function openBookFile(path: string, locator?: Locator | null): Promise<boolean> {
  try {
    const opened = await invokeCommand("open_book", locator ? { path, locator } : { path });
    adoptOpened(opened, { newTab: true });
    void useLibrary.getState().refresh();
    return true;
  } catch (e) {
    notify(i18n.t(`errors.open.${errorCode(e)}`, { defaultValue: i18n.t("errors.open.default") }), "danger");
    return false;
  }
}

/** 登记新会话并在新标签或指定标签中显示。 */
export function adoptOpened(opened: OpenedBook, opts: { newTab: boolean; replace?: Tab | null; activate?: boolean }): Tab {
  const s = useBooks.getState().addSession(opened);
  const tab = pageTabFor(s, opened.locator);
  const tabs = useTabs.getState();
  if (!opts.newTab && opts.replace) {
    // 同一标签换书：新会话 → ContentFrame 以新的 key 换一个 iframe 元素（不同书不共享浏览上下文）。
    const old = opts.replace;
    tabs.update(old.id, { ...tab, id: old.id });
    releaseUnusedSessions();
    void loadToc({ ...tab, id: old.id });
    return { ...tab, id: old.id };
  }
  tabs.add(tab, { activate: opts.activate !== false });
  void loadToc(tab);
  return tab;
}

export async function pickAndOpen() {
  try {
    const path = await invokeCommand("pick_book");
    if (path) await openBookFile(path);
  } catch (e) {
    notify(i18n.t(`errors.open.${errorCode(e)}`, { defaultValue: i18n.t("errors.open.default") }), "danger");
  }
}

export function openLibraryBook(book: LibraryBook) {
  return openBookFile(book.file);
}

// ───────────── 标签内导航 ─────────────

export interface OpenTarget {
  path: string;
  fragment?: string | null;
  /** 打开后定位（C10 搜索命中、书签、引用）。 */
  reveal?: { locator: PageLocator; highlight: boolean } | null;
  newTab?: boolean;
  /** 已经按授权规则校验过的完整地址（内容链接）；省略时由路径生成。 */
  url?: string;
}

/**
 * 在标签中打开书内页面。同一文档（路径相同，大小写不敏感）且书页已就绪时**不设置 src**：
 * 只改锚点的导航不触发 load，端口会断开，所以改用 bridge `reveal` 定位。
 */
export async function openPage(tabId: string, target: OpenTarget): Promise<Tab | null> {
  const tab = tabById(tabId);
  if (!tab) return null;
  const s = session(tab);
  if (!s) return null;
  const fragment = target.fragment ?? null;
  const locator: PageLocator = target.reveal?.locator ?? { path: target.path, ...(fragment ? { fragment } : {}) };
  const highlight = target.reveal?.highlight ?? false;
  if (target.newTab) {
    const url = target.url ?? pageUrl(s.contentBase, target.path, fragment);
    if (!url) return null;
    const created = makeTab({
      kind: "page",
      session: s.session,
      bookId: s.bookId,
      title: fileName(target.path),
      url,
      nav: 1,
      path: target.path,
      fragment,
      pendingReveal: target.reveal || fragment ? { path: target.path, locator, highlight } : null,
    });
    useTabs.getState().add(created, { after: tab.id });
    return created;
  }
  callHooks("beforeNavigate", tab, { path: target.path, fragment });
  const conn = connections.get(tab.id);
  if (tab.kind === "page" && tab.ready && tab.path && conn?.isReady && pathKey(tab.path) === pathKey(target.path)) {
    if (target.reveal || fragment) revealInTab(tab.id, locator, highlight || Boolean(target.reveal?.highlight));
    else revealInTab(tab.id, { path: tab.path, progress: 0 }, false);
    useTabs.getState().update(tab.id, { fragment });
    return tabById(tab.id);
  }
  const url = target.url ?? pageUrl(s.contentBase, target.path, fragment);
  if (!url) {
    notify(i18n.t("errors.linkTooLong"));
    return null;
  }
  // 导航前取回当前位置（关闭旧端口会错过 pagehide 的最后一次 position）。
  if (conn?.isReady) {
    const position = await conn.requestPosition(150);
    if (position) {
      useTabs.getState().update(tab.id, { position: { ...position, book: tab.bookId } });
      const updated = tabById(tab.id);
      if (updated) callHooks("onPosition", updated);
    }
  }
  const current = tabById(tab.id);
  if (!current || current.session !== s.session) return null;
  useTabs.getState().update(tab.id, (t) => ({
    kind: "page",
    url,
    nav: t.nav + 1,
    ready: false,
    path: target.path,
    fragment,
    headings: [],
    error: null,
    pendingReveal: target.reveal || fragment ? { path: target.path, locator, highlight } : null,
  }));
  return tabById(tab.id);
}

/** 在当前激活标签打开（没有标签时什么也不做）。 */
export function openInActive(target: OpenTarget) {
  const { activeId } = useTabs.getState();
  if (activeId) return openPage(activeId, target);
  return Promise.resolve(null);
}

/** 新建标签：书籍首页（DESIGN §10 决定 11），与当前标签共享会话。 */
export function newHomeTab(fromTabId?: string | null) {
  const { tabs, activeId } = useTabs.getState();
  const source = tabs.find((t) => t.id === (fromTabId ?? activeId)) ?? tabs[tabs.length - 1];
  if (!source) return null;
  const s = session(source);
  if (!s) return null;
  const tab = makeTab({ kind: "home", session: s.session, bookId: s.bookId, title: s.info.title });
  useTabs.getState().add(tab, { after: source.id });
  return tab;
}

export function closeTab(id: string) {
  useTabs.getState().remove(id);
  releaseUnusedSessions();
}

export function switchToIndex(i: number) {
  const { tabs } = useTabs.getState();
  const tab = i === 8 ? tabs[tabs.length - 1] : tabs[i];
  if (tab) useTabs.getState().activate(tab.id);
}

/** 书籍首页的“打开默认页”：在当前首页标签中加载默认页。 */
export function openDefaultPage(tabId: string) {
  const tab = tabById(tabId);
  const s = tab && session(tab);
  if (!tab || !s) return;
  useTabs.getState().update(tab.id, (t) => ({ kind: "page", url: s.url, nav: t.nav + 1, ready: false, path: null, fragment: null, pendingReveal: null, error: null }));
}

// ───────────── 外链 ─────────────

let externalBusy = false;

/**
 * 外链：`prepare_external_link`（绑定来源标签的会话）取得规范化地址与一次性凭证，`open_external_link`
 * 由 Rust 弹出原生确认对话框并返回 `{ opened }`。主界面不自己确认，也不使用 window.confirm。同一时间只处理一个外链请求。
 */
export async function openExternal(session: string, url: string): Promise<void> {
  if (externalBusy) return;
  externalBusy = true;
  try {
    const confirmation = await invokeCommand("prepare_external_link", { session, url });
    const result = await invokeCommand("open_external_link", { token: confirmation.token });
    if (!result.opened) notify(i18n.t("external.notOpened"), "info");
  } catch (e) {
    notify(i18n.t(`external.error.${errorCode(e)}`, { defaultValue: i18n.t("external.error.default") }));
  } finally {
    externalBusy = false;
  }
}

// ───────────── 系统打开请求（文件关联、单实例、深链接） ─────────────

export async function handleOpenRequests() {
  const requests = await invokeCommand("take_open_requests");
  for (const r of requests) {
    if (r.type === "rejected") {
      notify(i18n.t(`errors.open.${r.error.code}`, { defaultValue: i18n.t("errors.open.default") }), "danger");
    } else if (r.type === "file") {
      await openBookFile(r.path);
    } else {
      const library = await invokeCommand("library_list");
      const book = library.books.find((b) => b.book === r.locator.book);
      if (book) await openBookFile(book.file, r.locator);
      else notify(i18n.t("errors.deepLinkMissing"));
    }
  }
}
