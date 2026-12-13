/**
 * 外壳动作：打开书、标签与导航、会话、外链、书库。
 *
 * - open_book / library_add / pick_book 只来自主界面的用户操作或系统打开请求，**不会**由内容消息触发
 *   （内容消息只能走 contentHost.ts 中按授权规则映射的动作）。
 * - 每个标签独占一个内容会话：新标签（包括书页请求的新标签）经 `fork_session` 取得同一本书的新会话，
 *   持有者凭证不在标签之间复用；标签关闭或换书时关闭它自己的会话。
 * - 异步动作完成时用 {@link bindingCurrent} 重新核对来源绑定，过期结果丢弃，并释放为它创建的会话。
 * - 同一会话内的页面地址一律经 Rust `resolve_page_target` 解析（lib/pageTarget.ts），文档身份是
 *   （规范路径，查询参数）；前端只做结构性快速拒绝。
 * - 关闭中的标签（`closing`）不再接受导航、新标签与跨书结果；关闭完成时按标签当时实际持有的会话释放。
 */
import type { HostToContent, Locator, PageLocator } from "../../../bridge/protocol";
import { FrameConnection, requestId, type FrameBinding } from "../bridge/connection";
import { errorCode, invokeCommand, type LibraryBook, type OpenedBook } from "../ipc/client";
import { fileName } from "../lib/paths";
import { rebaseUrl, resolveBookPath, resolvePageHref, sameDocumentTarget, type PageTarget } from "../lib/pageTarget";
import { treeFrom, useBooks, type OpenSession } from "./books";
import { forgetTab } from "./limits";
import { callHooks, hooksOpenLocator } from "./readerHooks";
import { makeTab, tabById, useTabs, type Tab } from "./tabs";
import { notify } from "./ui";
import { useLibrary } from "./library";
import i18n from "../i18n";

// ───────────── 每个标签的 bridge 连接 ─────────────

const connections = new Map<string, FrameConnection>();

export function registerConnection(tabId: string, connection: FrameConnection) {
  const old = connections.get(tabId);
  if (old && old !== connection) old.close();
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

/**
 * 绑定是否仍然有效：标签存在且是书页、会话与 BookId 未变、连接实例仍是该标签当前的连接、
 * 加载代次未变（导航、重载、换书都会让它失效）。异步动作完成时与用户确认时都要重新核对。
 */
export function bindingCurrent(binding: FrameBinding): Tab | null {
  const tab = tabById(binding.tabId);
  if (!tab || tab.closing || tab.kind !== "page" || tab.session !== binding.session || tab.bookId !== binding.bookId) return null;
  const conn = connections.get(tab.id);
  if (!conn || conn !== binding.connection || conn.isClosed || conn.currentGeneration !== binding.generation) return null;
  return tab;
}

// ───────────── 会话 ─────────────

export function sessionOf(tab: Tab | null): OpenSession | null {
  return tab ? (useBooks.getState().sessions[tab.session] ?? null) : null;
}

/** 标签是否为当前激活标签。 */
export function isActiveTab(tabId: string): boolean {
  return useTabs.getState().activeId === tabId;
}

/**
 * 关闭一个会话（Rust 同时取消它的检索任务）。失败时提示，不静默忽略；不记录会话值。
 * 过期的 fork、跨书结果（从未交给任何标签的会话）也经这里释放，失败时同样提示。
 */
export async function closeSession(session: string): Promise<void> {
  useBooks.getState().removeSession(session);
  try {
    await invokeCommand("close_session", { session });
  } catch (e) {
    const code = errorCode(e);
    // 会话已被撤销（例如主界面重载）时无需提示。
    if (code !== "session_closed" && code !== "not_found") notify(i18n.t("errors.closeSession"), "warning");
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

/** Rust 生成的地址中的查询参数（不含 `?`）。 */
function queryOf(url: string): string | null {
  try {
    const q = new URL(url).search;
    return q ? q.slice(1) : null;
  } catch {
    return null;
  }
}

function stripBook(locator: Locator): PageLocator {
  const { book: _book, ...page } = locator;
  return page;
}

/** 由已打开的会话建立书页标签，显示指定地址（默认是会话的默认页）。 */
function pageTabFor(
  s: OpenSession,
  opts: { url?: string; path?: string | null; query?: string | null; fragment?: string | null; reveal?: { locator: PageLocator; highlight: boolean } | null } = {},
): Tab {
  const url = opts.url ?? s.url;
  const path = opts.path ?? null;
  return makeTab({
    kind: "page",
    session: s.session,
    bookId: s.bookId,
    title: path ? fileName(path) : s.info.title,
    url,
    loadPending: true,
    nav: 1,
    path,
    query: opts.query ?? queryOf(url),
    fragment: opts.fragment ?? null,
    pendingReveal: opts.reveal && path ? { path, locator: opts.reveal.locator, highlight: opts.reveal.highlight } : null,
  });
}

/**
 * 打开一本书（用户操作或系统打开请求）。在新标签中显示深链接位置；未指定位置时恢复上次的阅读位置（F11），
 * 没有保存的位置时显示默认页。保存的位置失效（页面已不存在）时退回默认页。
 */
export async function openBookFile(path: string, locator?: Locator | null): Promise<boolean> {
  try {
    let opened: OpenedBook;
    let highlight = true;
    const saved = locator ? null : await hooksOpenLocator(path);
    if (saved) {
      highlight = false;
      try {
        opened = await invokeCommand("open_book", { path, locator: saved });
      } catch {
        opened = await invokeCommand("open_book", { path });
      }
    } else opened = await invokeCommand("open_book", locator ? { path, locator } : { path });
    adoptOpened(opened, { newTab: true, highlight });
    void useLibrary.getState().refresh();
    return true;
  } catch (e) {
    notify(i18n.t(`errors.open.${errorCode(e)}`, { defaultValue: i18n.t("errors.open.default") }), "danger");
    return false;
  }
}

/** 登记新会话并在新标签中显示，或替换指定标签（换书：旧会话随即关闭）。 */
export function adoptOpened(
  opened: OpenedBook,
  opts: { newTab: boolean; replace?: Tab | null; activate?: boolean; after?: string | null; highlight?: boolean; home?: boolean },
): Tab {
  const s = useBooks.getState().addSession(opened);
  const locator = opened.locator;
  const tab = opts.home
    ? makeTab({ kind: "home", session: s.session, bookId: s.bookId, title: s.info.title })
    : pageTabFor(s, locator ? { path: locator.path, reveal: { locator: stripBook(locator), highlight: opts.highlight ?? true } } : {});
  const tabs = useTabs.getState();
  if (!opts.newTab && opts.replace) {
    // 同一标签换书：新会话 → ContentFrame 以新的 key 换一个 iframe 元素（不同书不共享浏览上下文）。
    // 替换按标签当时实际持有的会话释放旧会话（调用方已核对标签未在关闭）。
    const current = tabById(opts.replace.id);
    if (!current || current.closing) {
      void closeSession(s.session);
      return opts.replace;
    }
    const replaced = { ...tab, id: current.id };
    lastRecorded.delete(current.id);
    connections.get(current.id)?.invalidate();
    tabs.update(current.id, replaced);
    if (current.session !== s.session) void closeSession(current.session);
    void loadToc(replaced);
    return replaced;
  }
  tabs.add(tab, { activate: opts.activate !== false, ...(opts.after !== undefined && { after: opts.after }) });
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

/** 新标签中要显示的页面：Rust 解析过的本会话地址（新会话下保留路径、查询与锚点）。 */
export interface ForkPage {
  kind: "page";
  /** 来源会话下的完整地址（`resolve_page_target` 的结果）。 */
  url: string;
  path: string;
  query: string | null;
  fragment: string | null;
  reveal?: { locator: PageLocator; highlight: boolean } | null;
}

/**
 * 为同一本书新开标签：`fork_session` 取得独立的新会话（新凭证、新内容前缀），把来源地址的相对部分
 * （路径、查询、锚点原文）移到新会话前缀下。
 * - 返回后重新核对来源：书页发起的请求核对完整绑定（`binding`），主界面发起的核对标签、会话与 BookId；
 *   来源过期就丢弃结果并经 {@link closeSession} 释放新会话（失败时统一提示）。
 * - 书页发起的请求返回时来源已不在前台：新标签在后台打开，不抢占前台。
 */
export async function forkTab(
  source: Tab,
  target: { kind: "home" } | ForkPage,
  opts: { binding?: FrameBinding; activate?: boolean } = {},
): Promise<Tab | null> {
  if (source.closing) return null;
  const sourceSession = sessionOf(source);
  let opened: OpenedBook;
  try {
    opened = await invokeCommand("fork_session", { session: source.session });
  } catch (e) {
    notify(i18n.t(`errors.fork.${errorCode(e)}`, { defaultValue: i18n.t("errors.fork.default") }));
    return null;
  }
  const sourceNow = opts.binding ? bindingCurrent(opts.binding) : tabById(source.id);
  if (!sourceNow || sourceNow.closing || sourceNow.session !== source.session || sourceNow.bookId !== source.bookId || opened.info.book !== source.bookId) {
    // 从未交给任何标签的会话：直接关闭，失败时统一提示。
    void closeSession(opened.session);
    return null;
  }
  const s = useBooks.getState().addSession(opened);
  let tab: Tab;
  if (target.kind === "home") {
    tab = makeTab({ kind: "home", session: s.session, bookId: s.bookId, title: s.info.title });
  } else {
    const url = sourceSession ? rebaseUrl(target.url, sourceSession.contentBase, s.contentBase) : null;
    if (!url) {
      void closeSession(s.session);
      notify(i18n.t("errors.linkTooLong"));
      return null;
    }
    const reveal = target.reveal ?? (target.fragment ? { locator: { path: target.path, fragment: target.fragment }, highlight: false } : null);
    tab = pageTabFor(s, { url, path: target.path, query: target.query, fragment: target.fragment, reveal });
  }
  const background = opts.binding !== undefined && !isActiveTab(sourceNow.id);
  useTabs.getState().add(tab, { after: sourceNow.id, activate: opts.activate !== false && !background });
  return tab;
}

// ───────────── 位置 ─────────────

const lastRecorded = new Map<string, string>();

/**
 * 位置采集的唯一入口：书页上报的 position 与导航、关闭标签前主动请求到的位置都经这里。
 * 补全 book，更新标签状态；与上一次相同的位置不重复调用 WP2.5 的 `onPosition`。
 */
export function recordPosition(tabId: string, locator: PageLocator) {
  const tab = tabById(tabId);
  if (!tab) return;
  const full: Locator = { ...locator, book: tab.bookId };
  const key = JSON.stringify(full);
  if (lastRecorded.get(tabId) === key) return;
  lastRecorded.set(tabId, key);
  useTabs.getState().update(tabId, { position: full });
  const updated = tabById(tabId);
  if (updated) callHooks("onPosition", updated);
}

/** 有时限地取回当前位置并记录（导航或关闭标签前）。 */
async function capturePosition(tab: Tab, timeoutMs = 150) {
  const conn = connections.get(tab.id);
  if (!conn?.isReady) return;
  const position = await conn.requestPosition(timeoutMs);
  if (position) recordPosition(tab.id, position);
}

// ───────────── 标签内导航 ─────────────

export interface OpenTarget {
  /** 书内路径（目录项、书签、搜索命中、历史项：来自 Rust 的数据）。书页链接给出 `href` 时只用于退回规则。 */
  path: string;
  fragment?: string | null;
  /** 打开后定位（C10 搜索命中、书签、引用）。 */
  reveal?: { locator: PageLocator; highlight: boolean } | null;
  newTab?: boolean;
  /** 书页链接：已按授权规则做过结构检查的完整地址，交给 `resolve_page_target` 解析。 */
  href?: string;
  /** 书页链接在 Rust 尚未提供解析命令时的前端解码结果（过渡）。 */
  legacy?: { path: string; fragment: string | null } | null;
  /** 书页发起的请求：异步步骤完成后据此重新核对。 */
  binding?: FrameBinding;
  /** 历史前进后退自身发起的导航：不新增历史项。 */
  replace?: boolean;
}

/** 来源仍然有效：标签存在、未在关闭、会话未变；书页发起的请求还要核对完整绑定。 */
function stillValid(tabId: string, session: string, binding?: FrameBinding): Tab | null {
  const tab = tabById(tabId);
  if (!tab || tab.closing || tab.session !== session) return null;
  if (binding && !bindingCurrent(binding)) return null;
  return tab;
}

function notifyResolveError(code: string) {
  notify(i18n.t(`errors.page.${code}`, { defaultValue: i18n.t("errors.page.default") }));
}

/**
 * 在标签中打开书内页面。
 * - 先经 Rust 解析到实际条目（规范路径、查询、锚点与地址）；条目不存在时提示，不导航。
 * - 新标签：`fork_session` 取得新会话，地址移到新会话前缀下。
 * - 同一文档（规范路径与查询都相同）且书页已就绪：**不设置 src**（只改锚点的导航不触发 load，端口会断开），
 *   改用 bridge `reveal` 定位。
 * - 跨文档：先有时限地取回当前位置，再同步递增加载代次、关闭旧端口、设置 src；清空该页专属的状态。
 */
export async function openPage(tabId: string, target: OpenTarget): Promise<Tab | null> {
  const tab = tabById(tabId);
  if (!tab || tab.closing) return null;
  const s = sessionOf(tab);
  if (!s) return null;
  const resolved = target.href
    ? await resolvePageHref(s.session, s.contentBase, target.href, target.legacy ?? null)
    : await resolveBookPath(s.session, s.contentBase, target.path, target.fragment ?? null);
  const current = stillValid(tab.id, s.session, target.binding);
  if (!current) return null;
  if (!resolved.ok) {
    notifyResolveError(resolved.code);
    return null;
  }
  const page: PageTarget = resolved.target;
  if (!page.exists) {
    notifyResolveError("not_found");
    return null;
  }
  const fragment = page.fragment;
  if (target.newTab) {
    return forkTab(
      current,
      { kind: "page", url: page.url, path: page.path, query: page.query, fragment, reveal: target.reveal ?? null },
      target.binding ? { binding: target.binding } : {},
    );
  }
  const locator: PageLocator = target.reveal?.locator ? { ...target.reveal.locator, path: page.path } : { path: page.path, ...(fragment ? { fragment } : {}) };
  const highlight = target.reveal?.highlight ?? false;
  callHooks("beforeNavigate", current, { path: page.path, fragment, ...(target.replace && { replace: true }) });
  const conn = connections.get(current.id);
  if (current.kind === "page" && current.ready && current.docConfirmed && conn?.isReady && sameDocumentTarget(page, current)) {
    if (target.reveal || fragment) revealInTab(current.id, locator, highlight);
    else revealInTab(current.id, { path: page.path, progress: 0 }, false);
    useTabs.getState().update(current.id, { fragment });
    return tabById(current.id);
  }
  await capturePosition(current);
  const now = stillValid(tab.id, s.session, target.binding);
  if (!now) return null;
  lastRecorded.delete(now.id);
  // 同步递增加载代次：旧文档的消息与以旧代次为绑定的异步结果立即失效。
  connections.get(now.id)?.invalidate();
  useTabs.getState().update(now.id, (t) => ({
    kind: "page",
    url: page.url,
    docConfirmed: false,
    loadPending: true,
    nav: t.nav + 1,
    ready: false,
    path: page.path,
    query: page.query,
    fragment,
    headings: [],
    position: null,
    selection: null,
    scroll: null,
    error: null,
    pendingReveal: target.reveal || fragment ? { path: page.path, locator, highlight } : null,
  }));
  return tabById(now.id);
}

/** 在当前激活标签打开（没有标签时什么也不做）。 */
export function openInActive(target: OpenTarget) {
  const { activeId } = useTabs.getState();
  if (activeId) return openPage(activeId, target);
  return Promise.resolve(null);
}

/**
 * 新建标签：书籍首页（DESIGN §10 决定 11），与来源标签同一本书但会话独立。
 * 书页转发的快捷键（`binding`）由 contentHost 先扣减敏感预算，返回时核对来源绑定。
 */
export function newHomeTab(fromTabId?: string | null, binding?: FrameBinding): Promise<Tab | null> {
  const { tabs, activeId } = useTabs.getState();
  const source = binding ? tabById(binding.tabId) : (tabs.find((t) => t.id === (fromTabId ?? activeId) && !t.closing) ?? tabs.filter((t) => !t.closing).at(-1));
  if (!source || source.closing) return Promise.resolve(null);
  return forkTab(source, { kind: "home" }, binding ? { binding } : {});
}

/**
 * 关闭标签：先标记为关闭中（此后不再接受导航、新标签与跨书结果），有时限地取回位置，
 * 再移除标签、关闭端口，并按标签**此刻实际持有**的会话释放（等待期间不会再被替换）。
 */
export async function closeTab(id: string): Promise<void> {
  const tab = tabById(id);
  if (!tab || tab.closing) return;
  useTabs.getState().update(id, { closing: true });
  await capturePosition(tab);
  const final = tabById(id);
  if (!final) return;
  useTabs.getState().remove(id);
  const conn = connections.get(id);
  if (conn) unregisterConnection(id, conn);
  lastRecorded.delete(id);
  forgetTab(id);
  void closeSession(final.session);
}

export function switchToIndex(i: number) {
  const { tabs } = useTabs.getState();
  const tab = i === 8 ? tabs[tabs.length - 1] : tabs[i];
  if (tab) useTabs.getState().activate(tab.id);
}

/** 书籍首页的“打开首页”：在当前首页标签中加载默认页。 */
export function openDefaultPage(tabId: string) {
  const tab = tabById(tabId);
  const s = tab && sessionOf(tab);
  if (!tab || !s) return;
  if (tab.closing) return;
  connections.get(tab.id)?.invalidate();
  lastRecorded.delete(tab.id);
  useTabs.getState().update(tab.id, (t) => ({
    kind: "page",
    url: s.url,
    docConfirmed: false,
    loadPending: true,
    nav: t.nav + 1,
    ready: false,
    path: null,
    query: queryOf(s.url),
    fragment: null,
    pendingReveal: null,
    error: null,
    position: null,
    selection: null,
    scroll: null,
  }));
}

/**
 * ready 时核对文档：只有主界面发起的导航之后第一次 ready、且路径与导航目标的规范路径完全一致时，
 * 才确认书页停在该文档（之后可走同文档快捷路径）。书页自己导航时返回 false。
 */
export function confirmDocument(tab: Tab, readyPath: string): boolean {
  return tab.loadPending && tab.path !== null && tab.path === readyPath;
}

/** 书页自己导航（不经主界面）或同路径重载：该标签的位置去重记录失效。 */
export function forgetRecordedPosition(tabId: string) {
  lastRecorded.delete(tabId);
}

/** 关闭标签前或跨书替换前有时限地采集位置（导出给 contentHost）。 */
export function capturePositionOf(tab: Tab, timeoutMs = 150) {
  return capturePosition(tab, timeoutMs);
}

// ───────────── 外链 ─────────────

let externalBusy = false;

/**
 * 外链：`prepare_external_link`（绑定来源标签的会话）取得规范化地址与一次性凭证，`open_external_link`
 * 由 Rust 弹出原生确认对话框并返回 `{ opened }`。主界面不自己确认，也不使用 window.confirm。
 * 同一时间只处理一个外链请求；书页发起的请求在凭证返回后重新核对绑定，过期则不再提交。
 */
export async function openExternal(session: string, url: string, binding?: FrameBinding): Promise<void> {
  if (externalBusy) return;
  externalBusy = true;
  try {
    const confirmation = await invokeCommand("prepare_external_link", { session, url });
    // 请求发起后来源已过期或转到后台：不弹出确认框。
    if (binding) {
      const tab = bindingCurrent(binding);
      if (!tab || !isActiveTab(tab.id)) return;
    }
    const result = await invokeCommand("open_external_link", { token: confirmation.token });
    if (binding && !bindingCurrent(binding)) return;
    if (!result.opened) notify(i18n.t("external.notOpened"), "info");
  } catch (e) {
    if (binding && !bindingCurrent(binding)) return;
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
