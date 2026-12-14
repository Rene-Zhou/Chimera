/** 复核建议中的竞争条件：书签加载期间切书（S2）、搜索面板卸载后切书（S5）。 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FrameConnection } from "../bridge/connection";
import { installIpc, type IpcMock } from "../test/ipc";
import { connectionFor, registerConnection } from "./actions";
import { addBookmark, toggleBookmark } from "./bookmarkActions";
import { useBookmarks } from "./bookmarks";
import { clearResults, resultsValidFor, runSearch, useSearch, watchSearchContext } from "./search";
import { makeTab, useTabs, type Tab } from "./tabs";
import { buildTree } from "../lib/sitemap";
import { useBooks } from "./books";
import { setTocCurrent } from "./toc";
import { useLibrary } from "./library";
import { useUi } from "./ui";

const A = "a".repeat(64);
const B = "b".repeat(64);
const flush = async () => {
  for (let i = 0; i < 8; i += 1) await new Promise((r) => setTimeout(r, 0));
};
const deferred = <T,>() => {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
};

let ipc: IpcMock;
let tabA: Tab;
let tabB: Tab;

beforeEach(() => {
  useBookmarks.getState().reset();
  clearResults();
  useSearch.setState({ query: "x", scope: "book", exact: false, countOnly: false, subtree: null });
  useUi.setState({ notice: null, toast: null });
  useTabs.setState({ tabs: [], activeId: null });
  tabA = makeTab({ kind: "page", session: "SA", bookId: A, title: "A page", docUrl: "chm://localhost/A/SA/a.htm", path: "/a.htm", ready: true, nav: 1 });
  tabB = makeTab({ kind: "page", session: "SB", bookId: B, title: "B page", docUrl: "chm://localhost/B/SB/a.htm", path: "/a.htm", ready: true, nav: 1 });
  useTabs.getState().add(tabA);
  useTabs.getState().add(tabB, { activate: false });
  const conn = { isReady: true, isClosed: false, send: () => true, requestPosition: async () => null, close() {}, invalidate() {} } as unknown as FrameConnection;
  registerConnection(tabA.id, conn);
  registerConnection(tabB.id, conn);
});

describe("S2：书签操作固定来源", () => {
  it("书签列表加载期间切到另一本书的同名页面：书签仍加在发起时的书与页面上", async () => {
    const gate = deferred<unknown>();
    ipc = installIpc({ bookmarks_list: () => gate.promise, bookmark_add: () => 1 });
    const pending = toggleBookmark();
    await flush();
    useTabs.getState().activate(tabB.id);
    gate.resolve([]);
    await pending;
    await flush();
    const adds = ipc.calls.filter((c) => c.command === "bookmark_add").map((c) => (c.args as { locator: { book: string; path: string } }).locator);
    expect(adds).toEqual([{ book: A, path: "/a.htm" }]);
    expect(ipc.calls.filter((c) => c.command === "bookmarks_list").map((c) => c.args)).toEqual([{ book: A }, { book: A }]);
  });
  it("加载期间同一标签跳到别的页：作废", async () => {
    const gate = deferred<unknown>();
    ipc = installIpc({ bookmarks_list: () => gate.promise, bookmark_add: () => 1 });
    const pending = addBookmark();
    await flush();
    useTabs.getState().update(tabA.id, { path: "/b.htm", nav: 2 });
    gate.resolve([]);
    await pending;
    expect(ipc.calls.map((c) => c.command)).not.toContain("bookmark_add");
  });
  it.each(["closing", "reload"])("列表加载时标签关闭或同路径重载，不能删除书签（%s）", async (kind) => {
    const gate = deferred<unknown>();
    ipc = installIpc({ bookmarks_list: () => gate.promise, bookmark_remove: () => null });
    const pending = toggleBookmark();
    await flush();
    if (kind === "closing") useTabs.getState().update(tabA.id, { closing: true });
    else Object.assign(connectionFor(tabA.id)!, { currentGeneration: 2 });
    gate.resolve([{ id: 1, title: "", locator: { book: A, path: "/a.htm" } }]);
    await pending;
    expect(ipc.calls.map((c) => c.command)).not.toContain("bookmark_remove");
  });
  it("加载失败与没有书签分开处理：失败时提示，不添加", async () => {
    ipc = installIpc({
      bookmarks_list: () => {
        throw { code: "storage" };
      },
      bookmark_add: () => 1,
    });
    await toggleBookmark();
    expect(ipc.calls.map((c) => c.command)).not.toContain("bookmark_add");
    expect(useUi.getState().notice?.text).toBeTruthy();
  });
  it("只删除属于这本书、路径完全一致的书签（不按大小写模糊匹配删除）", async () => {
    ipc = installIpc({
      bookmarks_list: () => [
        { id: 7, title: "x", created_at: 0, locator: { book: A, path: "/A.htm" } },
        { id: 8, title: "y", created_at: 0, locator: { book: B, path: "/a.htm" } },
      ],
      bookmark_add: () => 9,
      bookmark_remove: () => null,
    });
    await toggleBookmark();
    expect(ipc.calls.map((c) => c.command)).not.toContain("bookmark_remove");
    expect(ipc.calls.find((c) => c.command === "bookmark_add")?.args).toMatchObject({ locator: { book: A, path: "/a.htm" } });
  });
});

describe("搜索替换与取消", () => {
  const input = { scope: { type: "session" as const, session: "SA" }, query: "x", exact: false, limit: 10 };
  const finished = { state: "finished", result: { schema_version: 1, groups: [], unavailable_books: [] } };
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it("取消后旧任务仍占用工作线程，最新查询等它退出再启动", async () => {
    let busy = true;
    ipc = installIpc({
      search_start: (args) => {
        if ((args as { request: typeof input }).request.query === "old") return "old-job";
        if (busy) throw { code: "busy" };
        return "new-job";
      },
      search_status: (args) => (args as { job: string }).job === "old-job" ? { state: "running", progress: {} } : finished,
      search_cancel: () => null,
    });
    const old = runSearch({ ...input, query: "old" }, A);
    await vi.advanceTimersByTimeAsync(0);
    const next = runSearch(input, A);
    await vi.advanceTimersByTimeAsync(1000);
    expect(useSearch.getState()).toMatchObject({ status: "running", error: null, ran: { query: "x" } });
    expect(ipc.calls.filter((c) => c.command === "search_cancel").map((c) => c.args)).toEqual([{ job: "old-job" }]);
    busy = false;
    await vi.advanceTimersByTimeAsync(1000);
    await Promise.all([old, next]);
    expect(useSearch.getState()).toMatchObject({ status: "done", report: finished.result });
    expect(ipc.calls.filter((c) => c.command === "search_status").map((c) => c.args)).toEqual([{ job: "old-job" }, { job: "new-job" }]);
  });

  it("等待期间查询失效则停止重试，其他错误直接显示", async () => {
    ipc = installIpc({ search_start: () => { throw { code: "busy" }; } });
    const pending = runSearch(input, A);
    await vi.advanceTimersByTimeAsync(0);
    clearResults();
    await vi.advanceTimersByTimeAsync(1000);
    await pending;
    expect(ipc.calls).toHaveLength(1);
    expect(useSearch.getState().status).toBe("idle");
    ipc.handlers.search_start = () => { throw { code: "invalid_input" }; };
    await runSearch(input, A);
    expect(useSearch.getState()).toMatchObject({ status: "error", error: "invalid_input" });
  });
});

describe("S5：搜索上下文在状态层核对", () => {
  it("书内结果与激活标签的书或会话不一致时清除（不依赖面板组件）", async () => {
    ipc = installIpc({
      search_start: () => "job1",
      search_status: () => ({ state: "finished", result: { schema_version: 1, groups: [], unavailable_books: [] } }),
      search_cancel: () => null,
    });
    const off = watchSearchContext();
    await runSearch({ scope: { type: "session", session: "SA" }, query: "x", exact: false, limit: 10 }, A);
    expect(useSearch.getState()).toMatchObject({ status: "done", ran: { book: A, session: "SA", scope: "book", query: "x" } });
    // 面板已卸载：激活标签切到另一本书
    useTabs.getState().activate(tabB.id);
    expect(useSearch.getState().report).toBeNull();
    expect(useSearch.getState().status).toBe("idle");
    off();
    clearResults();
  });
  it.each([{ query: "y" }, { scope: "library" as const }, { exact: true }])("面板已卸载时修改查询条件 %j，取消在途任务", async (change) => {
    const gate = deferred<unknown>();
    ipc = installIpc({ search_start: () => gate.promise, search_cancel: () => null });
    const off = watchSearchContext();
    try {
      const job = runSearch({ scope: { type: "session", session: "SA" }, query: "x", exact: false, limit: 10 }, A);
      useSearch.getState().set(change);
      gate.resolve("job");
      await job;
      expect(useSearch.getState().status).toBe("idle");
      expect(ipc.calls.map((c) => c.command)).toEqual(["search_start", "search_cancel"]);
    } finally {
      off();
    }
  });
  it("面板已卸载时切换章节，清空当前章结果", async () => {
    installIpc({
      search_start: () => "job",
      search_status: () => ({ state: "finished", result: { schema_version: 1, groups: [], unavailable_books: [] } }),
    });
    useSearch.setState({ scope: "chapter" });
    useBooks.getState().setData(A, "toc", { status: "ready", value: buildTree([0, 1].map((id) => ({
      id, parent_id: null, title: "Chapter " + id, path: "/chapter" + id, fragment: null, href: null,
    }))) });
    setTocCurrent(A, 0);
    const off = watchSearchContext();
    try {
      await runSearch({ scope: { type: "session", session: "SA", toc_node: 0 }, query: "x", exact: false, limit: 10 }, A);
      expect(useSearch.getState().status).toBe("done");
      setTocCurrent(A, 1);
      expect(useSearch.getState()).toMatchObject({ status: "idle", report: null, ran: null });
    } finally {
      off();
    }
  });
  it.each(["switch", "replace", "remove", "register"])("全库轮询期间 %s，取消并丢弃迟到的结果", async change => {
    const gate = deferred<unknown>();
    const book = { book: A, file: "a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: null };
    useLibrary.setState({ books: [book], unavailable: new Set() });
    ipc = installIpc({
      search_start: () => "job", search_status: () => gate.promise, search_cancel: () => null,
      library_remove: () => null, library_list: () => ({ books: [book] }),
      library_add: () => book, pick_book: () => book.file,
    });
    useSearch.setState({ scope: "library" });
    const off = watchSearchContext();
    try {
      const job = runSearch({ scope: { type: "library", session: "SA" }, query: "x", exact: false, limit: 200 }, A);
      await flush();
      if (change === "switch") useTabs.getState().activate(tabB.id);
      if (change === "replace") useTabs.getState().update(tabA.id, { session: "S2", bookId: B });
      if (change === "remove") await useLibrary.getState().remove(A);
      if (change === "register") await useLibrary.getState().pick(A);
      expect(ipc.calls).toContainEqual({ command: "search_cancel", args: { job: "job" } });
      gate.resolve({ state: "finished", result: { schema_version: 1, groups: [], unavailable_books: [A] } });
      await job;
      expect(useSearch.getState()).toMatchObject({ status: "idle", report: null, ran: null });
      expect(useLibrary.getState().unavailable.size).toBe(0);
    } finally { off(); }
  });

  it("迟到的旧书库列表不能复活已移出的书", async () => {
    const gate = deferred<unknown>();
    const book = { book: A, file: "a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: null };
    useLibrary.setState({ books: [book] });
    installIpc({ library_list: () => gate.promise, library_remove: () => null });
    const pending = useLibrary.getState().refresh();
    await useLibrary.getState().remove(A);
    gate.resolve({ books: [book] });
    await pending;
    expect(useLibrary.getState().books).toEqual([]);
  });

  it("无标签全库搜索和书内搜索分别绑定发起时的会话", () => {
    expect(resultsValidFor({ query: "q", scope: "library", exact: false, book: null, session: null, chapterNode: null, countOnly: false }, null)).toBe(true);
    const ran = { query: "q", scope: "book" as const, exact: false, book: A, session: "SA", chapterNode: null, countOnly: false };
    expect(resultsValidFor(ran, { bookId: A, session: "SA" })).toBe(true);
    expect(resultsValidFor(ran, { bookId: A, session: "SX" })).toBe(false);
    expect(resultsValidFor(ran, null)).toBe(false);
  });
});

it("等待书签列表期间同路径查询变化，不删除原查询的书签", async () => {
  useTabs.getState().update(tabA.id, { docUrl: "chm://localhost/A/SA/a.htm?view=2" });
  const gate = deferred<unknown>();
  ipc = installIpc({ bookmarks_list: () => gate.promise, bookmark_remove: () => null });
  const pending = toggleBookmark();
  await flush();
  useTabs.getState().update(tabA.id, { docUrl: "chm://localhost/A/SA/a.htm?view=3" });
  gate.resolve([{ id: 1, locator: { book: A, path: "/a.htm" }, title: "q", query: "view=2", created_at: 0 }]);
  await pending;
  expect(ipc.calls.map((c) => c.command)).toEqual(["bookmarks_list"]);
});

it("不把当前会话的转义凭证写入书签", async () => {
  useTabs.getState().update(tabA.id, { docUrl: "chm://localhost/A/SA/a.htm?view=%53A" });
  ipc = installIpc({ bookmarks_list: () => [], bookmark_add: () => 1 });
  await addBookmark();
  expect(ipc.calls).toHaveLength(0);
});
