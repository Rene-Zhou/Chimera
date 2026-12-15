/**
 * 全文搜索（F5、S-4、S-5、C10）：调用 `search_start`，轮询 `search_status`，新的查询会取消旧任务。
 *
 * 结果与发起时的完整上下文（书、会话、查询、范围、章节、精确模式）一起保存。失效判断在状态层：
 * 激活标签的书或会话与书内结果的上下文不一致时清除结果（{@link watchSearchContext}），不依赖面板组件的生命周期。
 */
import { create } from "zustand";
import { errorCode, invokeCommand, type SearchInput, type SearchProgress, type SearchReport } from "../ipc/client";
import { chapterOf } from "../lib/sitemap";
import { tocModel } from "./books";
import { useLibrary } from "./library";
import { currentShell } from "./shell";
import { useTocUi } from "./toc";
import { activeTab, useTabs } from "./tabs";

export type SearchScope = "book" | "chapter" | "library";

export interface SearchContext {
  query: string;
  scope: SearchScope;
  exact: boolean;
  /** 书内范围的书与会话（书库范围时为发起标签的，可能为 null）。 */
  book: string | null;
  session: string | null;
  chapterNode: number | null;
  countOnly: boolean;
  /**
   * 手机书库首页的“搜索所有书”：不绑定任何标签会话，打开另一本书的结果后仍保留（不随前台标签切换失效）。
   * 宽屏外壳不设置。
   */
  detached?: boolean;
}

interface SearchState {
  query: string;
  scope: SearchScope;
  exact: boolean;
  /** 用户指定的目录节点固定在当前会话，null 时跟随当前顶层章节。 */
  subtree: number | null;
  countOnly: boolean;
  status: "idle" | "running" | "done" | "error" | "cancelled";
  progress: SearchProgress | null;
  report: SearchReport | null;
  error: string | null;
  /** 发起时的完整上下文：结果说明与失效判断。 */
  ran: SearchContext | null;
  collapsed: ReadonlySet<string>;
  selected: string | null;
  recent: string[];
  set(p: Partial<Pick<SearchState, "query" | "scope" | "exact" | "subtree" | "countOnly" | "collapsed" | "selected">>): void;
}

export const useSearch = create<SearchState>((set) => ({
  query: "",
  scope: "book",
  exact: false,
  subtree: null,
  countOnly: false,
  status: "idle",
  progress: null,
  report: null,
  error: null,
  ran: null,
  collapsed: new Set(),
  selected: null,
  recent: [],
  set(p) {
    set(p);
  },
}));

/** 每本书的结果上限（契约：≤ 200）。 */
export const SEARCH_LIMIT = 200;
const POLL_MS = 80;
const MAX_RETRY_MS = 640;

let current: { job: string | null; token: number } = { job: null, token: 0 };

/**
 * 结果列表的滚动位置：记下列表顶部那一项的键（逐处命中或页面），两套外壳的结果列表都按它恢复，
 * 宽窄切换后仍停在同一条结果（行高不同，不能按像素恢复）。
 */
let resultAnchor: { report: SearchReport; key: string } | null = null;

export function setResultAnchor(report: SearchReport, key: string | null) {
  resultAnchor = key ? { report, key } : null;
}

export function resultAnchorFor(report: SearchReport | null): string | null {
  return report && resultAnchor?.report === report ? resultAnchor.key : null;
}

/** 清除结果（切换书或标签后，旧结果不再对应当前会话）。 */
export function clearResults() {
  resultAnchor = null;
  cancelSearch();
  useSearch.setState({ status: "idle", report: null, progress: null, error: null, selected: null, collapsed: new Set(), ran: null });
}

/**
 * 结果概况：命中处数、展示的页数、实际页数（`total_pages`）与是否被截断。
 * 截断时 `matches` 只统计已展示的页面（界面上写明“已展示的 n 页中”）。
 */
export function summarize(report: SearchReport) {
  let matches = 0;
  let shown = 0;
  let pages = 0;
  for (const g of report.groups) {
    shown += g.hits.length;
    pages += Math.max(g.total_pages, g.hits.length);
    for (const h of g.hits) matches += h.matches_total;
  }
  return { matches, shown, pages, truncated: pages > shown };
}

/** 保留当前查询上下文，避免 Enter 后尚未到期的防抖再次启动已取消的任务。 */
export function stopSearch() {
  cancelSearch();
  useSearch.setState({ status: "cancelled", progress: null });
}

function cancelSearch() {
  const job = current.job;
  current = { job: null, token: current.token + 1 };
  if (job) invokeCommand("search_cancel", { job }).catch(() => {});
}

/** 构造 search_start 的输入。 */
export function searchInput(
  query: string,
  scope: SearchScope,
  exact: boolean,
  ctx: { session: string | null; chapterNode: number | null; countOnly?: boolean },
): SearchInput | null {
  if (!query.trim()) return null;
  const limit = ctx.countOnly ? 0 : SEARCH_LIMIT;
  if (scope === "library") return { scope: ctx.session ? { type: "library", session: ctx.session } : { type: "library" }, query, exact, limit };
  if (!ctx.session) return null;
  if (scope === "chapter") {
    if (ctx.chapterNode === null) return null;
    return { scope: { type: "session", session: ctx.session, toc_node: ctx.chapterNode }, query, exact, limit };
  }
  return { scope: { type: "session", session: ctx.session }, query, exact, limit };
}

/** 由输入与发起时的书得到完整上下文。 */
export function contextOf(input: SearchInput, book: string | null): SearchContext {
  const sc = input.scope;
  return {
    query: input.query,
    scope: sc.type === "library" ? "library" : sc.toc_node !== undefined ? "chapter" : "book",
    exact: input.exact,
    countOnly: input.limit === 0,
    book,
    session: sc.session ?? null,
    chapterNode: sc.type === "session" ? (sc.toc_node ?? null) : null,
  };
}

/** 核对来源会话。无标签时的全库搜索在打开书后也要重新绑定；手机书库首页发起的全库搜索不绑定标签。 */
export function resultsValidFor(ran: SearchContext | null, tab: { bookId: string; session: string } | null): boolean {
  if (!ran) return true;
  if (ran.detached && ran.scope === "library" && ran.session === null) return true;
  if (!tab) return ran.scope === "library" && ran.session === null && ran.book === null;
  return ran.book === tab.bookId && ran.session === tab.session;
}

/** 面板卸载后仍核对查询条件、标签与当前章。清空的同时取消任务，迟到的响应不能再写回。 */
export function watchSearchContext(): () => void {
  function check() {
    const { ran, status, query, exact, scope, subtree, countOnly } = useSearch.getState();
    if (!ran || status === "idle") return;
    const { tabs, activeId } = useTabs.getState();
    const tab = tabs.find((t) => t.id === activeId) ?? null;
    // 手机外壳中已完成的书库范围搜索（含从宽屏带入的结果）允许切换前台标签读取他书命中，
    // 但仍核对来源会话是否仍存活（未关闭、未换书）、查询条件与书库 revision。
    const phoneLibraryAlive =
      currentShell() === "phone" &&
      ran.scope === "library" &&
      status === "done" &&
      (ran.session === null || tabs.some((t) => !t.closing && t.bookId === ran.book && t.session === ran.session));
    const effectiveScope = tab || ran.detached || phoneLibraryAlive ? scope : "library";
    const tabOk = phoneLibraryAlive || (!(tab?.closing && !ran.detached) && resultsValidFor(ran, tab));
    if (!tabOk || ran.query !== query || ran.scope !== effectiveScope || ran.exact !== exact || ran.countOnly !== countOnly) {
      clearResults();
      return;
    }
    if (ran.scope === "chapter" && ran.book) {
      const model = tocModel(ran.book);
      const node = useTocUi.getState().current[ran.book];
      const selected = subtree ?? (model && node != null ? chapterOf(model, node) : model?.roots[0]);
      if (selected !== ran.chapterNode) clearResults();
    }
  }
  let session = activeTab()?.session;
  const offTabs = useTabs.subscribe(() => {
    const next = activeTab()?.session;
    if (session !== next) {
      session = next;
      if (useSearch.getState().scope === "chapter") useSearch.setState({ scope: "book", subtree: null });
      else useSearch.setState({ subtree: null });
    }
    check();
  });
  const offLibrary = useLibrary.subscribe((s, prev) => {
    if (s.revision !== prev.revision && useSearch.getState().ran?.scope === "library") clearResults();
  });
  const offToc = useTocUi.subscribe((s, prev) => {
    if (s.current !== prev.current) check();
  });
  const offSearch = useSearch.subscribe((s, prev) => {
    if (s.query !== prev.query || s.exact !== prev.exact || s.scope !== prev.scope || s.subtree !== prev.subtree || s.countOnly !== prev.countOnly) check();
  });
  return () => { offTabs(); offToc(); offSearch(); offLibrary(); };
}

/** 后端取消立即生效，但旧线程完成索引收尾前仍占用唯一的执行位。仅当前查询可以重试。 */
async function startSearch(input: SearchInput, token: number) {
  let delay = POLL_MS;
  while (current.token === token) {
    try {
      return await invokeCommand("search_start", { request: input });
    } catch (e) {
      if (errorCode(e) !== "busy") throw e;
      if (current.token !== token) return null;
      await new Promise((resolve) => setTimeout(resolve, delay));
      delay = Math.min(delay * 2, MAX_RETRY_MS);
    }
  }
  return null;
}

export async function runSearch(input: SearchInput, book: string | null, opts: { detached?: boolean } = {}) {
  cancelSearch();
  const token = current.token;
  const ran = contextOf(input, book);
  if (opts.detached && ran.scope === "library" && ran.session === null) ran.detached = true;
  resultAnchor = null;
  // 新查询运行期间不显示旧结果（旧结果可能来自另一本书或另一个标签的会话）。
  useSearch.setState({ status: "running", progress: null, error: null, selected: null, collapsed: new Set(), report: null, ran });
  try {
    const job = await startSearch(input, token);
    if (job === null) return;
    if (current.token !== token) {
      invokeCommand("search_cancel", { job }).catch(() => {});
      return;
    }
    current.job = job;
    while (current.token === token) {
      const status = await invokeCommand("search_status", { job });
      if (current.token !== token) return;
      if (status.state === "running") {
        useSearch.setState({ progress: status.progress });
        await new Promise((r) => setTimeout(r, POLL_MS));
        continue;
      }
      current.job = null;
      if (status.state === "finished") {
        if (input.scope.type === "library") {
          const unavailable = new Set(status.result.unavailable_books);
          useLibrary.setState({ unavailable });
        }
        const recent = [input.query, ...useSearch.getState().recent.filter((q) => q !== input.query)].slice(0, 8);
        useSearch.setState({ status: "done", report: status.result, progress: null, recent });
      } else if (status.state === "failed") useSearch.setState({ status: "error", error: status.error.code, progress: null });
      else useSearch.setState({ status: "cancelled", progress: null });
      return;
    }
  } catch (e) {
    if (current.token === token) {
      cancelSearch();
      useSearch.setState({ status: "error", error: errorCode(e), progress: null });
    }
  }
}

/** 搜索结果分组：按章节路径（父级）分组，保持相关性顺序中各组首次出现的次序（S-5）。 */
export function groupHits<T extends { section_path: string[] }>(hits: readonly T[]): { key: string; path: string[]; hits: T[] }[] {
  const groups = new Map<string, { key: string; path: string[]; hits: T[] }>();
  for (const hit of hits) {
    // section_path 含本页自己的目录标题，分组用父级章节；顶层页面与不在目录中的页面归入同一组（path 为空）。
    const path = hit.section_path.slice(0, -1);
    const key = JSON.stringify(path);
    let g = groups.get(key);
    if (!g) {
      g = { key, path, hits: [] };
      groups.set(key, g);
    }
    g.hits.push(hit);
  }
  return [...groups.values()];
}
