/**
 * 外壳动作：打开书、标签与导航、会话、外链、书库。
 *
 * - open_book / library_add / pick_book 只来自主界面的用户操作或系统打开请求，**不会**由内容消息触发
 *   （内容消息只能走 contentHost.ts 中按授权规则映射的动作）。
 * - 每个标签独占一个内容会话：新标签（包括书页请求的新标签）经 `fork_session` 取得同一本书的新会话，
 *   持有者凭证不在标签之间复用；标签关闭或换书时关闭它自己的会话。
 * - 异步动作完成时用 {@link bindingCurrent} 重新核对来源绑定，过期结果丢弃，并经 {@link closeSession}
 *   释放为它创建的会话（失败时统一提示）。
 * - 关闭中的标签（`closing`）不再接受导航、新标签与跨书结果；关闭完成时按标签当时实际持有的会话释放。
 * - 书页发起的请求返回时来源已转到后台：新标签在后台打开，不抢占前台，也不弹出窗口。
 */
import type { HostToContent, Locator, PageLocator } from "../../../bridge/protocol";
import { type ContentConnection, FrameConnection, StagedHit, requestId, type FrameBinding } from "../bridge/connection";
import { isBookPath } from "../bridge/validate";
import { errorCode, invokeCommand, type LibraryBook, type OpenedBook } from "../ipc/client";
import { documentUrl, entryPath, fileName, isDocumentQuery, pageUrl, queryContainsSession } from "../lib/paths";
import { peekHistory } from "../reader/history";
import { forgetPositionSession, waitForSessionPosition } from "../reader/positions";
import { treeFrom, useBooks, type OpenSession } from "./books";
import { savedLocator } from "./credentials";
import { forgetTab } from "./limits";
import { callHooks, hooksOpenLocator } from "./readerHooks";
import { isPreviewTab, makeTab, tabById, useTabs, type Tab } from "./tabs";
import { notify } from "./ui";
import { libraryFile, unavailableFile, useLibrary, withBookOperation } from "./library";
import type { SavedTab } from "./settings";
import { useLayout, leftVisible } from "./layout";
import i18n from "../i18n";

// ───────────── 每个标签的 bridge 连接 ─────────────

/** 宿主释放视图后再关闭逻辑会话，换书和关闭标签共用这一顺序。 */
let releaseReader: ((session: string) => Promise<void>) | null = null;

/** 主窗口安装或移除原生阅读视图的收尾钩子。 */
export function setReaderRelease(release: typeof releaseReader) {
  releaseReader = release;
}

const connections = new Map<string, ContentConnection>();

export function registerConnection(tabId: string, connection: ContentConnection) {
  const old = connections.get(tabId);
  if (old && old !== connection) old.close();
  connections.set(tabId, connection);
}

export function unregisterConnection(tabId: string, connection: ContentConnection) {
  connection.close();
  if (connections.get(tabId) === connection) connections.delete(tabId);
}

export function connectionFor(tabId: string): ContentConnection | null {
  return connections.get(tabId) ?? null;
}

/** 经标签当前加载的 bridge 端口发消息（WP2.5 用于 theme / find）。未就绪时返回 false。 */
export function sendToTab(tabId: string, message: HostToContent): boolean {
  return connections.get(tabId)?.send(message) ?? false;
}

/** 让书页定位并（可选）闪烁高亮。返回 requestId；书页未就绪时返回 null。 */
export function revealInTab(tabId: string, locator: PageLocator, highlight: boolean): number | null {
  const id = requestId();
  if (!sendToTab(tabId, { type: "reveal", payload: { requestId: id, locator, highlight } })) return null;
  useTabs.getState().update(tabId, { revealing: true, revealSettledAt: 0 });
  return id;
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
  if (releaseReader) await releaseReader(session);
  forgetPositionSession(session);
  useBooks.getState().removeSession(session);
  try {
    await invokeCommand("close_session", { session });
  } catch (e) {
    const code = errorCode(e);
    // 会话已被撤销（例如主界面重载）时无需提示。
    if (code !== "session_closed" && code !== "not_found") notify(i18n.t("errors.closeSession"), "warning");
  }
}

// 完成的目录与关键词按书复用，加载中的请求只归发起它的会话所有。
const loadingSessions = new WeakMap<object, string>();

async function loadSitemap(tab: Tab, kind: "toc" | "index") {
  const books = useBooks.getState();
  const st = books.data[tab.bookId]?.[kind];
  if (st && st.status !== "idle" && st.status !== "error") return;
  const loading = { status: "loading" } as const;
  loadingSessions.set(loading, tab.session);
  books.setData(tab.bookId, kind, loading);
  const current = () => useBooks.getState().data[tab.bookId]?.[kind] === loading;
  try {
    const sitemap = await invokeCommand(kind === "toc" ? "book_toc" : "book_index", { session: tab.session });
    if (current()) books.setData(tab.bookId, kind, { status: "ready", value: treeFrom(sitemap) });
  } catch (e) {
    if (current()) books.setData(tab.bookId, kind, { status: "error", code: errorCode(e) });
  }
}

/** 加载目录（按 BookId 缓存）。 */
export function loadToc(tab: Tab) {
  return loadSitemap(tab, "toc");
}

/** 加载关键词索引（按 BookId 缓存）。 */
export function loadIndex(tab: Tab) {
  return loadSitemap(tab, "index");
}

function stripBook(locator: Locator): PageLocator {
  const { book: _book, ...page } = locator;
  return page;
}

/** 由已打开的会话建立书页标签，显示指定地址（默认是会话的默认页）。 */
function pageTabFor(s: OpenSession, opts: { url?: string; path?: string | null; fragment?: string | null; reveal?: { locator: PageLocator; highlight: boolean } | null } = {}): Tab {
  const url = opts.url ?? s.url;
  const path = opts.path ?? null;
  return makeTab({
    kind: "page",
    session: s.session,
    bookId: s.bookId,
    title: path ? fileName(path) : s.info.title,
    url,
    docUrl: documentUrl(url),
    nav: 1,
    path,
    fragment: opts.fragment ?? null,
    pendingReveal: opts.reveal && path ? { path, locator: opts.reveal.locator, highlight: opts.reveal.highlight } : null,
  });
}

interface BookTarget {
  expectedBook?: string;
  /** 用户指定的精确目标。只有阅读位置和标签快照才允许回退。 */
  locator?: Locator;
  query?: string | null;
  valid?: () => boolean;
  /**
   * 仅预览书籍主页的后台预加载：按实际打开的 session 绑定 `previewSession`，
   * 用 `recordOpen: false` 打开，首次提交成功前排除重启快照。
   */
  preview?: boolean;
}

/** 用户主动选文件：先绑定实际文件，再在同一会话内解析该书的位置。失效位置保留默认页。 */
async function resumeFile(opened: OpenedBook, valid: () => boolean): Promise<OpenedBook> {
  const saved = await hooksOpenLocator(opened.info.book);
  if (!saved || !valid()) return opened;
  const session = { session: opened.session, contentBase: opened.content_base };
  const resolved = await resolveTarget(session, {
    path: saved.path, fragment: saved.fragment ?? null, reveal: { locator: stripBook(saved), highlight: false },
  }, true);
  if (!resolved?.exists || !resolved.url.startsWith(opened.content_base)) return opened;
  const resumed = { ...opened, url: resolved.url, locator: { ...saved, path: resolved.path } };
  return validOpened(resumed, opened.info.book, false) ? resumed : opened;
}

/**
 * 按 ID 打开时，连默认页重试也必须由宿主校验同一身份；书籍主页预载传 `recordOpen: false`
 * 且在默认页重试时一并保留，避免污染书库的最近打开时间与位置。
 */
async function openById(
  path: string,
  expectedBook: string,
  locator: Locator | null,
  exact: boolean,
  valid: () => boolean,
  preview = false,
) {
  const args = preview ? { path, expectedBook, recordOpen: false } : { path, expectedBook };
  const request = async (target?: Locator) => {
    try {
      return await invokeCommand("open_book", target ? { ...args, locator: target } : args);
    } catch (e) {
      // 宿主也用 not_found 拒绝已过期的登记。先核对当前书库，不能让旧路径
      // 的错误触发默认页重试，或将新路径标为不可用。
      if (errorCode(e) === "not_found" && valid()) {
        const refreshed = await useLibrary.getState().refresh();
        if (!refreshed || !valid()) return null;
      }
      throw e;
    }
  };
  if (!locator) return request();
  if (locator.book !== expectedBook) throw { code: "invalid_input" };
  try {
    return await request(locator);
  } catch (e) {
    if (exact || !valid() || !["not_found", "invalid_input"].includes(errorCode(e))) throw e;
    return request();
  }
}

/** 宿主可返回容错解析后的规范路径。核对书籍身份及会话内地址，不在界面猜测条目大小写。 */
function validOpened(opened: OpenedBook, expectedBook: string | undefined, exact: boolean): boolean {
  const { locator, info, url, content_base: base } = opened;
  if ((expectedBook && info.book !== expectedBook) || !url.startsWith(base)) return false;
  if (!locator) return !exact;
  return locator.book === info.book && isBookPath(locator.path) &&
    pageUrl(base, entryPath(locator.path)) === documentUrl(url).split("?", 1)[0];
}

function openForTab(path: string, target: BookTarget, restore?: SavedTab): Promise<Tab | null> {
  const expectedBook = target.expectedBook ?? target.locator?.book;
  const exact = Boolean(target.locator);
  return withBookOperation(expectedBook, expectedBook ? "open" : "file", async (current, finishWrite) => {
    const valid = () => current() && (!expectedBook || libraryFile(expectedBook) === path) && (!target.valid || target.valid());
    if (!valid()) return null;
    try {
      let opened: OpenedBook;
      if (expectedBook) {
        const locator = target.locator ?? (restore ? restore.locator : await hooksOpenLocator(expectedBook));
        if (!valid()) return null;
        const result = await openById(path, expectedBook, locator, exact, valid, Boolean(target.preview));
        if (!result) return null;
        opened = result;
      } else {
        opened = await invokeCommand("open_book", { path });
      }
      const { book, file, title } = opened.info;
      // 旧库可能保存路径别名。刷新时只接受原路径或宿主为同一本书确认的规范路径。
      const registered = expectedBook && libraryFile(expectedBook);
      const pathCurrent = !expectedBook || registered === path || (book === expectedBook && registered === file);
      // 登记规范路径会同步清空全库搜索结果，先核对触发打开的那次选择。
      const requested = pathCurrent && (!target.valid || target.valid());
      finishWrite(pathCurrent && (!expectedBook || book === expectedBook) ? { book, file, title } : undefined);
      if (!requested || !current() || (book === expectedBook && libraryFile(book) !== file)) {
        await closeSession(opened.session);
        return null;
      }
      if (!validOpened(opened, expectedBook, exact)) {
        await closeSession(opened.session);
        throw { code: "invalid_input" };
      }
      if (!expectedBook) {
        // 未绑定打开已取得实际身份。读取位置时该路径仍可能被另一书占用。
        const stillRegistered = () => valid() && libraryFile(book) === file;
        try {
          opened = await resumeFile(opened, stillRegistered);
        } catch (e) {
          await closeSession(opened.session);
          throw e;
        }
        if (!stillRegistered()) {
          await closeSession(opened.session);
          return null;
        }
      }
      // 只在定位成功时恢复原始查询串，默认页不继承失效位置的参数。
      const query = restore?.query ?? target.query;
      if (query != null && opened.locator) {
        const url = isDocumentQuery(query) && !queryContainsSession(query, opened.session) &&
          pageUrl(opened.content_base, entryPath(opened.locator.path), opened.locator.fragment, query);
        if (url) opened = { ...opened, url };
        else if (exact) {
          await closeSession(opened.session);
          throw { code: "invalid_input" };
        }
      }
      const tab = adoptOpened(opened, restore
        ? { newTab: true, activate: false, after: useTabs.getState().tabs.at(-1)?.id ?? null, highlight: false, home: restore.kind === "home" }
        : { newTab: true, highlight: exact, ...(target.preview && { preview: true }) });
      if (!restore) void useLibrary.getState().refresh();
      return tab;
    } catch (e) {
      finishWrite();
      if (!valid()) return null;
      if (!expectedBook && errorCode(e) === "not_found") {
        await useLibrary.getState().refresh();
        if (!valid()) return null;
      }
      const missing = expectedBook && unavailableFile(e, exact);
      if (missing) useLibrary.getState().mark(expectedBook, true);
      if (restore) throw e;
      if (missing) {
        const layout = useLayout.getState();
        if (!leftVisible(layout) || layout.leftView !== "library") notify(i18n.t("library.locateHint"), "warning");
      } else if (exact && ["not_found", "invalid_input"].includes(errorCode(e))) {
        notify(i18n.t("errors.page.default"));
      } else {
        notify(i18n.t(`errors.open.${errorCode(e)}`, { defaultValue: i18n.t("errors.open.default") }), "danger");
      }
      return null;
    }
  });
}

/** 主动按路径打开不绑定旧身份。书库、书签、搜索和深链接明确指定 BookId。 */
export async function openBookFile(path: string, target: BookTarget = {}): Promise<boolean> {
  return (await openForTab(path, target)) !== null;
}

/** 只从当前可见书库恢复，不用旧快照里的路径重新登记已隐藏的书。 */
export async function restoreBookTab(entry: SavedTab): Promise<Tab | null> {
  const path = libraryFile(entry.book);
  return path ? openForTab(path, { expectedBook: entry.book }, entry) : null;
}

/** 登记新会话并在新标签中显示，或替换指定标签（换书：旧会话随即关闭）。 */
export function adoptOpened(
  opened: OpenedBook,
  opts: { newTab: boolean; replace?: Tab | null; activate?: boolean; after?: string | null; highlight?: boolean; home?: boolean; preview?: boolean },
): Tab {
  const s = useBooks.getState().addSession(opened);
  const locator = opened.locator;
  const previewSession = opts.preview ? s.session : null;
  const tab = opts.home
    ? makeTab({ kind: "home", session: s.session, bookId: s.bookId, title: s.info.title, previewSession })
    : {
        ...pageTabFor(s, locator ? { path: locator.path, fragment: locator.fragment ?? null, reveal: { locator: stripBook(locator), highlight: opts.highlight ?? true } } : {}),
        previewSession,
      };
  const tabs = useTabs.getState();
  if (!opts.newTab && opts.replace) {
    // 同一标签换书：新会话 → ContentFrame 以新的 key 换一个 iframe 元素（不同书不共享浏览上下文）。
    // 按标签当时实际持有的会话释放旧会话；标签已在关闭时不替换，释放新会话。
    const current = tabById(opts.replace.id);
    if (!current || current.closing) {
      void closeSession(s.session);
      return opts.replace;
    }
    const replaced = { ...tab, id: current.id };
    lastRecorded.delete(current.id);
    connections.get(current.id)?.invalidate();
    tabs.update(current.id, replaced);
    if (current.session !== s.session) {
      void waitForSessionPosition(current.bookId, current.session).then(() => closeSession(current.session));
    }
    void loadToc(replaced);
    return replaced;
  }
  tabs.add(tab, { activate: opts.activate !== false, ...(opts.after !== undefined && { after: opts.after }) });
  void loadToc(tab);
  return tab;
}

/** 从文件选择器打开，取消时保持面板和当前标签不变。 */
export async function pickAndOpen(): Promise<boolean> {
  try {
    const path = await invokeCommand("pick_book");
    return path ? await openBookFile(path) : false;
  } catch (e) {
    if (errorCode(e) !== "cancelled") notify(i18n.t(`errors.open.${errorCode(e)}`, { defaultValue: i18n.t("errors.open.default") }), "danger");
    return false;
  }
}

/** 从书库、最近阅读和书切换器按身份打开。 */
export function openLibraryBook(book: Pick<LibraryBook, "book" | "file">, opts: { valid?: () => boolean; preview?: boolean } = {}) {
  return openBookFile(book.file, {
    expectedBook: book.book,
    ...(opts.valid && { valid: opts.valid }),
    ...(opts.preview && { preview: true }),
  });
}

/**
 * 为同一本书新开标签：`fork_session` 取得独立的新会话（新凭证、新内容前缀），在新会话下生成地址。
 * 返回后重新核对来源：书页发起的请求核对完整绑定（`binding`），主界面发起的核对标签、会话与 BookId；
 * 来源过期（含正在关闭）就丢弃结果并经 {@link closeSession} 释放新会话。书页发起的请求返回时来源已不在前台，
 * 新标签在后台打开。
 */
export async function forkTab(
  source: Tab,
  target: { kind: "home" } | { kind: "page"; path: string; fragment: string | null; url?: string; reveal?: { locator: PageLocator; highlight: boolean } | null },
  opts: { binding?: FrameBinding; activate?: boolean; valid?: () => boolean } = {},
): Promise<Tab | null> {
  if (source.closing) return null;
  const origin = sessionOf(source);
  if (!origin) return null;
  const resolved = target.kind === "page" && !target.url ? await resolveTarget(origin, target) : null;
  const url = target.kind === "page" ? target.url ?? resolved?.url : null;
  if (target.kind === "page" && !url?.startsWith(origin.contentBase)) return null;
  let opened: OpenedBook;
  try {
    opened = await invokeCommand("fork_session", { session: source.session });
  } catch (e) {
    if (opts.valid && !opts.valid()) return null;
    notify(i18n.t(`errors.fork.${errorCode(e)}`, { defaultValue: i18n.t("errors.fork.default") }));
    return null;
  }
  const sourceNow = opts.binding ? bindingCurrent(opts.binding) : tabById(source.id);
  if ((opts.valid && !opts.valid()) || !sourceNow || sourceNow.closing || sourceNow.session !== source.session || sourceNow.bookId !== source.bookId || opened.info.book !== source.bookId) {
    // 从未交给任何标签的会话：直接关闭，失败时统一提示。
    void closeSession(opened.session);
    return null;
  }
  const s = useBooks.getState().addSession(opened);
  let tab: Tab;
  if (target.kind === "home") {
    tab = makeTab({ kind: "home", session: s.session, bookId: s.bookId, title: s.info.title });
  } else {
    const path = resolved ? resolved.path : target.path;
    const fragment = resolved ? resolved.fragment : target.fragment;
    const reveal = target.reveal ?? (fragment ? { locator: { path, fragment }, highlight: false } : null);
    // 同一本书已由 Rust 解析。只把已核对的规范后缀接到新会话前缀。
    const rebased = s.contentBase + url!.slice(origin.contentBase.length);
    tab = pageTabFor(s, { url: rebased, path, fragment, reveal });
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
  if (!tab?.ready || tab.kind !== "page" || tab.path !== locator.path) return;
  // 位置会写入阅读记录、最近页面与书签。锚点、选择器与引文由书页上报，先去除会话凭证。
  const full = savedLocator({ ...locator, book: tab.bookId });
  if (!full) return;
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
  const generation = conn.currentGeneration;
  const position = await conn.requestPosition(timeoutMs);
  const current = tabById(tab.id);
  if (position && current?.session === tab.session && current.nav === tab.nav &&
      connections.get(tab.id) === conn && conn.currentGeneration === generation && !conn.isClosed) {
    recordPosition(tab.id, position);
  }
}

// ───────────── 标签内导航 ─────────────

type PageAddress = { path: string; fragment?: string | null; query?: string | null } | { href: string };

export type OpenTarget = PageAddress & {
  /** 打开后定位（C10 搜索命中、书签、引用）。 */
  reveal?: { locator: PageLocator; highlight: boolean } | null;
  newTab?: boolean;
  /** 宽屏阅读器点击引用或搜索结果，跨文档时先在独立 iframe 中确认定位。 */
  prepareHit?: boolean;
  /** 问答的跨页引用只有实际命中引文时才能接管正文。 */
  requireQuote?: boolean;
  /** 搜索命中仍属于本次查询和来源标签。 */
  valid?: () => boolean;
  /** 书页发起的请求：异步步骤完成后据此重新核对。 */
  binding?: FrameBinding;
  /** 历史前进后退自身发起的导航：不新增历史项。 */
  historyDirection?: -1 | 1;
};

async function resolveTarget(session: Pick<OpenSession, "session" | "contentBase">, target: OpenTarget, silent = false) {
  const href = "href" in target ? target.href : pageUrl(
    session.contentBase, target.reveal ? entryPath(target.path) : target.path, target.fragment, target.query,
  );
  if (!href) {
    if (!silent) notify(i18n.t("errors.linkTooLong"));
    return null;
  }
  try {
    const result = await invokeCommand("resolve_page_target", { session: session.session, href });
    // 旧版 CLI 定位可能直接使用文件名中的百分号。
    if (!result.exists && "path" in target && target.reveal && target.path.includes("%")) {
      const legacy = pageUrl(session.contentBase, target.path, target.fragment, target.query);
      if (legacy && legacy !== href) {
        const fallback = await invokeCommand("resolve_page_target", { session: session.session, href: legacy });
        if (fallback.exists) return fallback;
      }
    }
    return result;
  } catch (e) {
    if (!silent && !("href" in target) && errorCode(e) === "invalid_input") notify(i18n.t("errors.linkTooLong"));
    return null;
  }
}

/**
 * 在标签中打开书内页面。
 * - 新标签：`fork_session` 取得新会话。
 * - 同一文档（去掉锚点后的规范地址与当前文档完全相同，路径区分大小写、包含查询参数）且书页已就绪：
 *   **不设置 src**（只改锚点的导航不触发 load，端口会断开），改用 bridge `reveal` 定位。
 * - 跨文档：先有时限地取回当前位置，再同步递增加载代次、关闭旧端口、设置 src；清空该页专属的位置、选区与滚动状态。
 * - 关闭中的标签不再导航；异步步骤之后都重新核对（会话、导航代次、书页绑定、是否在关闭）。
 */
export async function openPage(tabId: string, target: OpenTarget): Promise<Tab | null> {
  const tab = tabById(tabId);
  if (!tab || tab.closing) return null;
  const s = sessionOf(tab);
  if (!s) return null;
  // 在异步解析前绑定来源。目录、书签和历史即使指向同页同锚点，也取代尚未完成的引用。
  const origin = connections.get(tab.id);
  const source = !target.newTab && origin instanceof FrameConnection ? origin : null;
  const latest = source?.beginNavigation();
  const preparing = source && target.prepareHit && target.reveal?.locator.quote && !target.historyDirection;
  const stage = preparing ? source.stageHit : undefined;
  if (preparing && (!stage || !isActiveTab(tab.id))) return null;
  // 前进、后退的目标来自本标签历史。并行取回当前位置与解析目标，慢页沿用最近上报的位置。
  const leaving = target.historyDirection ? capturePosition(tab, 24) : null;
  const exact = Boolean(target.reveal && !target.historyDirection);
  const resolved = await resolveTarget(s, target, exact);
  const navigationCurrent = () => {
    const current = tabById(tab.id);
    return current?.session === tab.session && current.nav === tab.nav && current.fragment === tab.fragment && !current.closing &&
      (!preparing || (latest?.() === true && isActiveTab(tab.id) && connections.get(tab.id) === source && source.stageHit === stage)) &&
      (!target.valid || target.valid()) && (!target.binding || bindingCurrent(target.binding) !== null);
  };
  if (!navigationCurrent()) return null;
  if (!resolved || !resolved.url.startsWith(s.contentBase) || (exact && !resolved.exists)) {
    if (exact) notify(i18n.t("errors.page.default"));
    return null;
  }
  const { path, fragment, url } = resolved;
  const reveal = target.reveal ? { ...target.reveal, locator: { ...target.reveal.locator, path } } : null;
  if (target.newTab) {
    return forkTab(tab, { kind: "page", path, fragment, url, reveal }, { ...(target.binding && { binding: target.binding }), ...(target.valid && { valid: target.valid }) });
  }
  const locator: PageLocator = reveal?.locator ?? { path, ...(fragment ? { fragment } : {}) };
  const highlight = reveal?.highlight ?? false;
  // 先记录真正离开的历史项，避免把同路径、不同查询串的旧位置写入目标项。
  await (leaving ?? capturePosition(tab));
  if (!navigationCurrent()) return null;
  const beforeNavigate = () => callHooks("beforeNavigate", tab, {
    path,
    fragment,
    query: resolved.query,
    ...(reveal && !target.historyDirection && { reveal: reveal.locator }),
    ...(target.historyDirection && { historyDirection: target.historyDirection }),
  });
  const conn = connections.get(tab.id);
  const doc = documentUrl(url);
  if (tab.kind === "page" && tab.ready && conn?.isReady && doc === tab.docUrl) {
    beforeNavigate();
    if (target.reveal || fragment) revealInTab(tab.id, { ...locator, path }, highlight);
    else revealInTab(tab.id, { path, progress: 0 }, false);
    lastRecorded.delete(tab.id);
    useTabs.getState().update(tab.id, { fragment, position: null, historyNavigation: Boolean(target.historyDirection) });
    // 重复点击同一引文可能没有滚动事件，仍要拿到本次定位后的位置。
    if (target.prepareHit && highlight && conn instanceof FrameConnection) conn.send({ type: "requestPosition", payload: {} });
    return tabById(tab.id);
  }
  const commit = (located: boolean) => {
    beforeNavigate();
    lastRecorded.delete(tab.id);
    // 同步递增加载代次：旧文档此后的消息与以旧代次为绑定的异步结果立即失效（不等 ContentFrame 设置 src）。
    connections.get(tab.id)?.invalidate();
    useTabs.getState().update(tab.id, (t) => ({
      kind: "page",
      url,
      docUrl: doc,
      nav: t.nav + 1,
      historyNavigation: Boolean(target.historyDirection),
      ready: false,
      path,
      fragment,
      headings: [],
      position: null,
      selection: null,
      scroll: null,
      error: null,
      revealing: false,
      revealSettledAt: 0,
      hitPrepared: located,
      pendingReveal: !located && (target.reveal || fragment) ? { path, locator, highlight } : null,
    }));
    return tabById(tab.id);
  };
  // 跨页引用在原连接存活期间试载。失败不写入历史，来源导航或重新加载后拒绝迟到的结果。
  if (stage && highlight) {
    return new Promise(resolve => {
      stage(new StagedHit(url, locator, (found) => {
        if (!found) {
          if (found === false) notify(i18n.t("errors.page.default"));
          resolve(null);
          return false;
        }
        resolve(commit(true));
        return true;
      }, target.requireQuote, navigationCurrent));
    });
  }
  return commit(false);
}

/** 在当前激活标签打开（没有标签时什么也不做）。 */
export function openInActive(target: OpenTarget) {
  const { activeId } = useTabs.getState();
  if (activeId) return openPage(activeId, target);
  return Promise.resolve(null);
}

/**
 * 新建标签：书籍首页（DESIGN §10 决定 11），与来源标签同一本书但会话独立。
 * 书页转发的快捷键（`binding`）由 contentHost 先扣减敏感预算，fork 返回时核对来源绑定。
 */
export function newHomeTab(fromTabId?: string | null, binding?: FrameBinding): Promise<Tab | null> {
  const { tabs, activeId } = useTabs.getState();
  const live = tabs.filter((t) => !t.closing);
  const source = binding ? tabById(binding.tabId) : (live.find((t) => t.id === (fromTabId ?? activeId)) ?? live[live.length - 1]);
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
  if (releaseReader) await releaseReader(tab.session);
  else await capturePosition(tab);
  const final = tabById(id);
  if (!final) return;
  await waitForSessionPosition(final.bookId, final.session);
  const latest = tabById(id);
  if (!latest) return;
  detachTab(id);
  void closeSession(latest.session);
}

function detachTab(id: string) {
  useTabs.getState().remove(id);
  const conn = connections.get(id);
  if (conn) unregisterConnection(id, conn);
  lastRecorded.delete(id);
  forgetTab(id);
}

/**
 * 主动重新登记会撤销同书预载资格，移出、改址和路径被其他书占用也会使旧预载失效。
 * 同步解绑以阻止旧页面、搜索或位置回执进入新会话。普通刷新和正式阅读的标签不受影响。
 */
export function watchPreviewRegistrations(): () => void {
  return useLibrary.subscribe((s, prev) => {
    if (s.revision === prev.revision) return;
    const change = s.registration !== prev.registration ? s.registration : null;
    for (const tab of useTabs.getState().tabs) {
      if (!isPreviewTab(tab)) continue;
      const file = sessionOf(tab)?.info.file;
      const registered = libraryFile(tab.bookId);
      const replaced = file && (change?.file === file || (registered && registered !== file));
      if (tab.bookId !== change?.book && !replaced) continue;
      detachTab(tab.id);
      // 已完成的目录和索引按内容身份复用。在途请求绑定旧会话，不能压住下次加载。
      const books = useBooks.getState();
      for (const kind of ["toc", "index"] as const) {
        const request = books.data[tab.bookId]?.[kind];
        if (request?.status === "loading" && loadingSessions.get(request) === tab.session) {
          books.setData(tab.bookId, kind, { status: "idle" });
        }
      }
      void waitForSessionPosition(tab.bookId, tab.session, { registrationRevoked: true }).then(() => closeSession(tab.session));
    }
  });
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
  if (!tab || !s || tab.closing) return;
  connections.get(tab.id)?.invalidate();
  lastRecorded.delete(tab.id);
  useTabs.getState().update(tab.id, (t) => ({
    kind: "page",
    url: s.url,
    hitPrepared: false,
    docUrl: documentUrl(s.url),
    nav: t.nav + 1,
    ready: false,
    path: null,
    fragment: null,
    pendingReveal: null,
    revealing: false,
    revealSettledAt: 0,
    error: null,
    position: null,
    selection: null,
    scroll: null,
  }));
}

/** 仅对已知路径采用实际加载的查询串。无法确认时禁用同文档快捷路径。 */
export function confirmDocument(tab: Tab, readyPath: string, query: string | null | undefined): string | null {
  const s = sessionOf(tab);
  if (!s || !tab.docUrl || query === undefined) return null;
  if (query !== null && queryContainsSession(query, tab.session)) return null;
  const path = entryPath(readyPath);
  if (pageUrl(s.contentBase, path) !== tab.docUrl.split("?", 1)[0]) return null;
  return pageUrl(s.contentBase, path, null, query);
}

/**
 * 外壳切换（宽屏 ⇄ 手机）前调用：两套外壳各自放置阅读容器，切换后书页 iframe 重新加载。为每个书页标签记下当前的
 * 语义位置（Locator，C9），新文档就绪时按它定位，字号与宽度改变后仍回到同一段落。
 */
export function prepareFramesForRemount() {
  const tabs = useTabs.getState();
  for (const tab of tabs.tabs) {
    if (tab.kind !== "page" || tab.closing || !tab.path) continue;
    const s = sessionOf(tab);
    const pos = tab.position;
    const locator: PageLocator | null = pos && pos.book === tab.bookId && pos.path === tab.path
      ? stripBook(pos)
      : tab.pendingReveal?.path === tab.path ? tab.pendingReveal.locator : tab.fragment ? { path: tab.path, fragment: tab.fragment } : null;
    // 书页脚本可能已自行切换同路径查询串（或路径）：tab.docUrl 已确认最新文档，而 tab.url 仍是旧地址。
    // 重挂前同步为已确认的文档地址（不含旧锚点，精确定位交由 pendingReveal），保留无/空/转义原始查询串。
    let nextUrl = tab.url;
    let nextDocUrl = tab.docUrl;
    if (s) {
      if (tab.docUrl && tab.docUrl.startsWith(s.contentBase)) {
        nextUrl = tab.docUrl;
      } else {
        const hist = peekHistory(tab.id);
        const query = hist && hist.session === tab.session && hist.current?.path === tab.path ? hist.current.query : null;
        if (query === null || (isDocumentQuery(query) && !queryContainsSession(query, tab.session))) {
          const rebuilt = pageUrl(s.contentBase, entryPath(tab.path), null, query);
          if (rebuilt && rebuilt.startsWith(s.contentBase)) {
            nextUrl = rebuilt;
            nextDocUrl = rebuilt;
          }
        }
      }
    }
    lastRecorded.delete(tab.id);
    tabs.update(tab.id, {
      url: nextUrl,
      docUrl: nextDocUrl,
      ready: false,
      position: null,
      scroll: null,
      selection: null,
      revealing: false,
      revealSettledAt: 0,
      pendingReveal: locator ? { path: tab.path, locator, highlight: false } : null,
    });
  }
}

/** 书页自己导航（不经主界面）或同路径重载：该标签的位置去重记录失效。 */
export function forgetRecordedPosition(tabId: string) {
  lastRecorded.delete(tabId);
}

/** 跨书在原标签替换前有时限地采集位置（导出给 contentHost）。 */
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
    // 返回时来源已过期：不再给出提示。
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

/** 系统打开请求成功打开书后通知外壳（手机外壳据此进入阅读页）。宽屏外壳不需要。 */
let openedExternally: (() => void) | null = null;

export function onExternalOpen(fn: (() => void) | null) {
  openedExternally = fn;
}

export async function handleOpenRequests() {
  const requests = await invokeCommand("take_open_requests");
  for (const r of requests) {
    if (r.type === "rejected") {
      notify(i18n.t(`errors.open.${r.error.code}`, { defaultValue: i18n.t("errors.open.default") }), "danger");
    } else if (r.type === "file") {
      if (await openBookFile(r.path)) openedExternally?.();
    } else {
      await useLibrary.getState().refresh();
      const book = useLibrary.getState().books.find((b) => b.book === r.locator.book);
      if (book) {
        if (await openBookFile(book.file, { expectedBook: book.book, locator: r.locator })) openedExternally?.();
      } else notify(i18n.t("errors.deepLinkMissing"));
    }
  }
}
