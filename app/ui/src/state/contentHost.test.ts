import { beforeEach, describe, expect, it } from "vitest";
import type { HostToContent } from "../../../bridge/protocol";
import type { FrameBinding, FrameConnection } from "../bridge/connection";
import { installIpc, type IpcMock } from "../test/ipc";
import { closeTab, newHomeTab, openPage, recordPosition, registerConnection } from "./actions";
import { useBooks } from "./books";
import { useLibrary } from "./library";
import { snapshotTabs } from "../reader/restore";
import { handleContentMessage, openKlinkTarget } from "./contentHost";
import { resetWindowLimits, trackedTabs } from "./limits";
import { registerReaderHooks } from "./readerHooks";
import { makeTab, tabById, useTabs, type Tab } from "./tabs";
import { useUi } from "./ui";
import { buildTree } from "../lib/sitemap";

const BOOK = "a".repeat(64);
const OTHER = "b".repeat(64);
const base = (book: string, token: string) => `chm://localhost/${book}/${token}/`;
const B = base(BOOK, "TOKEN_A");
const info = (book: string, title: string) => ({ schema_version: 1 as const, book, file: title + ".chm", title, default_topic: "/index.htm", lcid: 2052, encoding: "gbk", entry_count: 3, keyword_count: 1 });

interface Fake {
  sent: HostToContent[];
  navigated: string[];
  conn: FrameConnection & { currentGeneration: number; isClosed: boolean };
}

function fakeConnection(generation = 1): Fake {
  const sent: HostToContent[] = [];
  const navigated: string[] = [];
  const conn = {
    currentGeneration: generation,
    isReady: true,
    isClosed: false,
    send: (m: HostToContent) => (sent.push(m), true),
    requestPosition: async () => null,
    navigate: (url: string) => navigated.push(url),
    invalidate: () => {
      conn.currentGeneration += 1;
    },
    close: () => {
      conn.isClosed = true;
    },
  } as unknown as Fake["conn"];
  return { sent, navigated, conn };
}

let ipc: IpcMock;
let tab: Tab;
let fake: Fake;
let clock = 0;
let forks = 0;
const now = () => (clock += 10_000);
const deferred = <T,>() => {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
};
/** 默认取连接当前的加载代次（主界面导航会同步递增它）。 */
const bind = (over: Partial<FrameBinding> = {}): FrameBinding => ({ tabId: tab.id, bookId: BOOK, session: "S1", generation: fake.conn.currentGeneration, connection: fake.conn, ...over });
const flush = async () => {
  for (let i = 0; i < 5; i += 1) await new Promise((r) => setTimeout(r, 0));
};
const opened = (book: string, session: string, token: string) => ({ info: info(book, book === BOOK ? "Book" : "Other"), session, content_base: base(book, token), url: base(book, token) + "index.htm", locator: null });

beforeEach(() => {
  forks = 0;
  ipc = installIpc({
    resolve_open_book: () => opened(OTHER, "S2", "TOKEN_B"),
    resolve_page_target: (args) => {
      const { session, href } = args as { session: string; href: string };
      const prefix = useBooks.getState().sessions[session]?.contentBase;
      if (!prefix || !href.startsWith(prefix)) throw { code: "invalid_input" };
      const parsed = new URL(href);
      if (!parsed.href.startsWith(prefix)) throw { code: "invalid_input" };
      const raw = parsed.href.slice(prefix.length).split(/[?#]/, 1)[0]!;
      const path = "/" + decodeURIComponent(raw).replaceAll("%25", "%2525").replaceAll("%23", "%2523").replaceAll("#", "%23");
      if (path.toLowerCase().startsWith("/_chimera/")) throw { code: "invalid_input" };
      return { path, fragment: parsed.hash ? decodeURIComponent(parsed.hash.slice(1)) : null, url: parsed.href, query: parsed.search.slice(1) || null, exists: true };
    },
    fork_session: () => {
      forks += 1;
      return opened(BOOK, `F${forks}`, `TOKEN_F${forks}`);
    },
    prepare_external_link: (a) => ({ url: (a as { url: string }).url, token: "tok-1" }),
    open_external_link: () => ({ opened: true }),
    book_toc: () => ({ schema_version: 1, book: OTHER, nodes: [] }),
    book_index: () => ({
      schema_version: 1,
      book: BOOK,
      nodes: [
        { id: 0, parent_id: null, title: "Fire", path: "/fire.htm", fragment: null, href: null },
        { id: 1, parent_id: null, title: "Ice", path: "/ice.htm", fragment: null, href: null },
      ],
    }),
    close_session: () => null,
  });
  resetWindowLimits();
  useTabs.setState({ tabs: [], activeId: null });
  useBooks.setState({ sessions: {}, data: {} });
  useUi.setState({ palette: false, klink: null, notice: null, settings: null });
  useBooks.getState().addSession(opened(BOOK, "S1", "TOKEN_A"));
  useBooks.getState().setData(BOOK, "toc", {
    status: "ready",
    value: buildTree([
      { id: 0, parent_id: null, title: "目录标题", path: "/Dir/Page.htm", fragment: null, href: null },
      { id: 1, parent_id: null, title: "小写写法", path: "/dir/page.htm", fragment: null, href: null },
    ]),
  });
  tab = makeTab({ kind: "page", session: "S1", bookId: BOOK, title: "Book", url: B + "Dir/Page.htm", docUrl: B + "Dir/Page.htm", nav: 1 });
  useTabs.getState().add(tab);
  fake = fakeConnection();
  registerConnection(tab.id, fake.conn);
});

const ready = (path = "/Dir/Page.htm", title = "  页面\n标题 ", b = bind()) => handleContentMessage({ type: "ready", payload: { path, query: null, title, headings: [] } }, b, now());
const navigate = (href: string, newTab = false, at = now(), b = bind()) => handleContentMessage({ type: "navigate", payload: { href, newTab } }, b, at);
const commands = () => ipc.calls.map((c) => c.command);
const sessionsClosed = () => ipc.calls.filter((c) => c.command === "close_session").map((c) => (c.args as { session: string }).session).sort();

describe("绑定核对", () => {
  it("过期的加载代次、其他会话、其他书或其他连接实例的消息被丢弃", () => {
    for (const b of [bind({ generation: 0 }), bind({ session: "S9" }), bind({ bookId: OTHER }), bind({ connection: fakeConnection().conn })]) ready("/a.htm", "x", b);
    expect(tabById(tab.id)?.ready).toBe(false);
  });
  it("连接已关闭（iframe 被移除）后的消息被丢弃", () => {
    fake.conn.close();
    ready();
    expect(tabById(tab.id)?.ready).toBe(false);
  });
});

describe("ready", () => {
  it("路径含有效会话凭证时不接受", () => {
    const token = "Synthetic-credential_".padEnd(43, "0");
    const { sessions } = useBooks.getState();
    useBooks.setState({ sessions: { ...sessions, S1: { ...sessions.S1!, contentBase: base(BOOK, token) } } });
    ready(`/${token}.htm`);
    expect(tabById(tab.id)?.ready).toBe(false);
    ready();
    expect(tabById(tab.id)?.ready).toBe(true);
  });
  it("清理标题、执行待定的 reveal；目录标题按精确路径优先", () => {
    useTabs.getState().update(tab.id, { docUrl: B + "dir/page.htm", pendingReveal: { path: "/dir/page.htm", locator: { path: "/dir/page.htm", quote: { exact: "x" } }, highlight: true } });
    ready("/dir/page.htm", "   ");
    const t = tabById(tab.id)!;
    expect(t.path).toBe("/dir/page.htm");
    expect(t.title).toBe("小写写法");
    expect(fake.sent).toEqual([{ type: "reveal", payload: { requestId: expect.any(Number), locator: { path: "/dir/page.htm", quote: { exact: "x" } }, highlight: true } }]);
  });
  it("书页自己换了文档（路径与 docUrl 不符）时不再走同文档快捷路径，并清空上一页的状态", () => {
    ready();
    useTabs.getState().update(tab.id, { selection: { text: "x", locator: null } });
    ready("/other.htm", "Other");
    const t = tabById(tab.id)!;
    expect(t.docUrl).toBeNull();
    expect(t.selection).toBeNull();
  });
  it("同路径的查询变化会丢弃旧锚点与待定位请求，空查询也不同于无查询", async () => {
    const path = "/Dir/Page.htm";
    useTabs.getState().update(tab.id, {
      path, fragment: "old", docUrl: B + "Dir/Page.htm?view=1",
      pendingReveal: { path, locator: { path, fragment: "old" }, highlight: true },
    });
    handleContentMessage({ type: "ready", payload: { path, query: "", title: "", headings: [] } }, bind(), now());
    expect(tabById(tab.id)).toMatchObject({ docUrl: B + "Dir/Page.htm?", fragment: null, pendingReveal: null });
    expect(fake.sent).toEqual([]);
    await openPage(tab.id, { path });
    expect(tabById(tab.id)).toMatchObject({ nav: 2, url: B + "Dir/Page.htm" });
  });
  it.each([{}, { query: "q=%531" }])("缺少查询或参数包含当前凭证时不保留文档地址 %j", (fields) => {
    handleContentMessage({ type: "ready", payload: { path: "/Dir/Page.htm", title: "", headings: [], ...fields } }, bind(), now());
    expect(tabById(tab.id)?.docUrl).toBeNull();
  });
});

describe("ready（S6）", () => {
  it("同路径重载与书页自己导航都会清空选区、滚动、位置与位置去重记录", () => {
    const seen: unknown[] = [];
    const off = registerReaderHooks({ onPosition: (t) => seen.push(t.position) });
    ready();
    recordPosition(tab.id, { path: "/Dir/Page.htm", progress: 0.2 });
    useTabs.getState().update(tab.id, { selection: { text: "x", locator: null }, scroll: { atTop: false, atEnd: false, direction: "down" } });
    ready();
    expect(tabById(tab.id)).toMatchObject({ selection: null, scroll: null, position: null });
    // 重载后同一位置再次上报：去重记录已清空，仍然通知 WP2.5
    recordPosition(tab.id, { path: "/Dir/Page.htm", progress: 0.2 });
    off();
    expect(seen).toHaveLength(2);
  });
  it("待定的 reveal 只在导航目标那次加载执行；书页自己导航到别处时丢弃", () => {
    useTabs.getState().update(tab.id, { path: "/Dir/Page.htm", pendingReveal: { path: "/Dir/Page.htm", locator: { path: "/Dir/Page.htm", progress: 0.5 }, highlight: false } });
    ready("/elsewhere.htm");
    expect(fake.sent).toEqual([]);
    expect(tabById(tab.id)?.docUrl).toBeNull();
  });
});

describe("navigate（授权规则）", () => {
  it("S1：导航时同步递增加载代次，旧文档此后的消息作废", async () => {
    ready();
    const before = fake.conn.currentGeneration;
    navigate(B + "next.htm");
    await flush();
    expect(fake.conn.currentGeneration).toBe(before + 1);
    handleContentMessage({ type: "selection", payload: { text: "stale", locator: null } }, bind({ generation: before }), now());
    expect(tabById(tab.id)?.selection).toBeNull();
  });
  it("同文档锚点：改用 reveal，不设置 src（端口保持连接）", async () => {
    ready();
    navigate(B + "Dir/Page.htm#sec");
    await flush();
    navigate(B + "Dir/Page.htm#sec2");
    await flush();
    expect(tabById(tab.id)?.nav).toBe(1);
    expect(fake.sent.map((m) => m.type === "reveal" && m.payload.locator)).toEqual([
      { path: "/Dir/Page.htm", fragment: "sec" },
      { path: "/Dir/Page.htm", fragment: "sec2" },
    ]);
  });
  it("路径大小写或查询参数不同视为不同文档（与 Rust 精确匹配优先一致）", async () => {
    ready();
    navigate(B + "dir/page.htm#sec");
    await flush();
    expect(tabById(tab.id)).toMatchObject({ nav: 2, url: B + "dir/page.htm#sec", path: "/dir/page.htm" });
    ready("/dir/page.htm", "x", bind({ generation: 1 }));
    navigate(B + "dir/page.htm?x=1");
    await flush();
    expect(tabById(tab.id)?.nav).toBe(3);
  });
  it("跨文档：取位置后更新地址，清空上一页的位置与选区", async () => {
    ready();
    recordPosition(tab.id, { path: "/Dir/Page.htm", progress: 0.5 });
    useTabs.getState().update(tab.id, { selection: { text: "x", locator: null }, scroll: { atTop: false, atEnd: true, direction: "down" } });
    navigate(B + "next.htm");
    await flush();
    expect(tabById(tab.id)).toMatchObject({ url: B + "next.htm", nav: 2, ready: false, position: null, selection: null, scroll: null });
    expect(commands()).not.toContain("open_book");
  });
  it("保留 GBK 转义和点段，使用 Rust 返回的地址与区分大小写的路径", async () => {
    ready();
    const href = B + "dir/%2e%2e/%81%5C.htm#%81%5C";
    ipc.handlers.resolve_page_target = () => ({
      path: "/乗.htm", query: null, fragment: "乗", url: B + "%E4%B9%97.htm#%E4%B9%97", exists: true,
    });
    navigate(href);
    await flush();
    expect(ipc.calls.find(c => c.command === "resolve_page_target")?.args).toEqual({ session: "S1", href });
    expect(tabById(tab.id)).toMatchObject({ path: "/乗.htm", fragment: "乗", url: B + "%E4%B9%97.htm#%E4%B9%97", nav: 2 });
  });
  it("区分文件名中的问号与原始查询串", async () => {
    ready();
    navigate(B + "a.htm%3Fx");
    await flush();
    ready("/a.htm?x");
    navigate(B + "a.htm?x");
    await flush();
    expect(tabById(tab.id)).toMatchObject({ path: "/a.htm", url: B + "a.htm?x", nav: 3 });
  });
  it("两个书签分别指向含井号和含字面 %23 的文件名", async () => {
    ready();
    for (const path of ["/hash%23.htm", "/hash%2523.htm"]) {
      await openPage(tab.id, { path, reveal: { locator: { path }, highlight: false } });
      expect(tabById(tab.id)).toMatchObject({ url: B + path.slice(1), path });
    }
  });
  it("同书解析完成前连接换代时，丢弃目标并且不创建新会话", async () => {
    ready();
    const gate = deferred<unknown>();
    ipc.handlers.resolve_page_target = () => gate.promise;
    navigate(B + "next.htm", true);
    await flush();
    fake.conn.currentGeneration = 2;
    gate.resolve({ path: "/next.htm", query: null, fragment: null, url: B + "next.htm", exists: true });
    await flush();
    expect(commands()).toEqual(["resolve_page_target"]);
    expect(useTabs.getState().tabs).toHaveLength(1);
  });
  it("newTab：fork_session 取得新会话，凭证不复用", async () => {
    ready();
    navigate(B + "next.htm?mode=one+two#part", true);
    await flush();
    const tabs = useTabs.getState().tabs;
    expect(tabs).toHaveLength(2);
    expect(ipc.calls.find((c) => c.command === "fork_session")?.args).toEqual({ session: "S1" });
    expect(tabs[1]).toMatchObject({ session: "F1", url: base(BOOK, "TOKEN_F1") + "next.htm?mode=one+two#part", path: "/next.htm" });
    expect(tabs[1]!.url).not.toContain("TOKEN_A");
    expect(tabs[0]!.session).not.toBe(tabs[1]!.session);
  });
  it("fork 返回时来源已导航走：丢弃结果并关闭新会话", async () => {
    ready();
    const gate = deferred<unknown>();
    ipc.handlers.fork_session = () => gate.promise;
    navigate(B + "next.htm", true);
    await flush();
    fake.conn.currentGeneration = 2;
    gate.resolve(opened(BOOK, "F9", "TOKEN_F9"));
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args)).toEqual([{ session: "F9" }]);
  });
  it("open-book：只调用 resolve_open_book，在当前标签换书，旧会话关闭", async () => {
    ready();
    const href = B + "_chimera/open-book?file=other.chm&path=%2Findex.htm";
    navigate(href);
    await flush();
    expect(ipc.calls.find((c) => c.command === "resolve_open_book")?.args).toEqual({ session: "S1", href });
    expect(commands()).not.toContain("open_book");
    expect(tabById(tab.id)).toMatchObject({ session: "S2", bookId: OTHER });
    expect(ipc.calls.find((c) => c.command === "close_session")?.args).toEqual({ session: "S1" });
  });
  it("跨书登记已成功但列表未返回时，重启快照也包含新书", async () => {
    ready();
    useLibrary.setState({ books: [], status: "ready" });
    const list = deferred<unknown>();
    ipc.handlers.library_list = () => list.promise;
    navigate(B + "_chimera/open-book?file=other.chm&path=%2Findex.htm");
    await flush();
    expect(snapshotTabs().tabs).toMatchObject([{ book: OTHER, file: "Other.chm" }]);
    expect(commands()).not.toContain("library_add");
    expect(commands()).not.toContain("open_book");
    list.resolve({ books: [] });
    await flush();
  });
  it.each([false, true])("跨书打开在宿主写库前遇到移出，丢弃目标会话且不补发登记或移出（先移出：%s）", async first => {
    ready();
    const entry = { book: OTHER, file: "Other.chm", title: "Other", size: 1, mtime: 1, added_at: 1, last_opened_at: null };
    useLibrary.setState({ books: [entry], status: "ready" });
    const slow = deferred<void>();
    const writes: string[] = [];
    ipc.handlers.resolve_open_book = async () => {
      await slow.promise;
      writes.push("resolve");
      return opened(OTHER, "S2", "TOKEN_B");
    };
    ipc.handlers.library_remove = async () => { await slow.promise; writes.push("remove"); };
    const previous = first && useLibrary.getState().remove(OTHER);
    navigate(B + "_chimera/open-book?file=other.chm&path=%2Findex.htm");
    const removal = useLibrary.getState().remove(OTHER);
    await flush();
    slow.resolve();
    await Promise.all([previous, removal]);
    await flush();
    expect(writes).toEqual(first ? ["remove", "resolve", "remove"] : ["resolve", "remove"]);
    expect(sessionsClosed()).toEqual(["S2"]);
    expect(tabById(tab.id)?.bookId).toBe(BOOK);
    expect(useLibrary.getState().books).toEqual([]);
    expect(commands()).not.toContain("library_add");
    expect(commands()).not.toContain("open_book");
  });
  it("跨书结果返回较晚、用户已导航到同会话的另一页：不替换，并关闭目标会话", async () => {
    ready();
    const gate = deferred<unknown>();
    ipc.handlers.resolve_open_book = () => gate.promise;
    navigate(B + "_chimera/open-book?file=other.chm&path=%2Findex.htm");
    await flush();
    await openPage(tab.id, { path: "/next.htm" });
    fake.conn.currentGeneration = 2;
    gate.resolve(opened(OTHER, "S2", "TOKEN_B"));
    await flush();
    expect(tabById(tab.id)).toMatchObject({ session: "S1", bookId: BOOK, path: "/next.htm" });
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args)).toEqual([{ session: "S2" }]);
  });
  it("B1：关闭标签等待位置采集期间跨书结果返回：不替换，两个会话都被释放", async () => {
    ready();
    const gate = deferred<unknown>();
    ipc.handlers.resolve_open_book = () => gate.promise;
    const pos = deferred<null>();
    (fake.conn as unknown as { requestPosition: () => Promise<null> }).requestPosition = () => pos.promise;
    navigate(B + "_chimera/open-book?file=other.chm&path=%2Findex.htm");
    await flush();
    const closing = closeTab(tab.id);
    await flush();
    expect(tabById(tab.id)?.closing).toBe(true);
    gate.resolve(opened(OTHER, "S2", "TOKEN_B"));
    await flush();
    expect(tabById(tab.id)).toMatchObject({ session: "S1", bookId: BOOK });
    pos.resolve(null);
    await closing;
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(0);
    expect(sessionsClosed()).toEqual(["S1", "S2"]);
  });
  it("B1：跨书在原标签替换前先采集位置；采集期间标签开始关闭则不替换", async () => {
    ready();
    const pos = deferred<{ path: string; progress: number } | null>();
    let asked = 0;
    (fake.conn as unknown as { requestPosition: () => Promise<unknown> }).requestPosition = () => (asked += 1, pos.promise);
    navigate(B + "_chimera/open-book?file=other.chm&path=%2Findex.htm");
    await flush();
    expect(asked).toBe(1);
    const closing = closeTab(tab.id);
    pos.resolve({ path: "/Dir/Page.htm", progress: 0.4 });
    await closing;
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(0);
    expect(sessionsClosed()).toEqual(["S1", "S2"]);
  });
  it("B1：关闭中的标签不再接受导航与新标签", async () => {
    ready();
    const pos = deferred<null>();
    (fake.conn as unknown as { requestPosition: () => Promise<null> }).requestPosition = () => pos.promise;
    const closing = closeTab(tab.id);
    await flush();
    expect(await openPage(tab.id, { path: "/next.htm" })).toBeNull();
    expect(await openPage(tab.id, { path: "/next.htm", newTab: true })).toBeNull();
    pos.resolve(null);
    await closing;
    expect(commands()).not.toContain("fork_session");
    expect(commands()).not.toContain("resolve_page_target");
  });
  it("S1：fork 返回时来源已转到后台：新标签在后台打开，不抢占前台", async () => {
    ready();
    const gate = deferred<unknown>();
    ipc.handlers.fork_session = () => gate.promise;
    navigate(B + "next.htm", true);
    await flush();
    useBooks.getState().addSession(opened(BOOK, "S8", "TOKEN_S8"));
    const other = makeTab({ kind: "page", session: "S8", bookId: BOOK, title: "other", url: base(BOOK, "TOKEN_S8") + "a.htm", nav: 1 });
    useTabs.getState().add(other);
    gate.resolve(opened(BOOK, "F7", "TOKEN_F7"));
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(3);
    expect(useTabs.getState().activeId).toBe(other.id);
  });
  it("S1：过期的 fork 结果关闭失败时统一提示", async () => {
    ready();
    const gate = deferred<unknown>();
    ipc.handlers.fork_session = () => gate.promise;
    ipc.handlers.close_session = () => {
      throw { code: "io" };
    };
    navigate(B + "next.htm", true);
    await flush();
    fake.conn.currentGeneration = 9;
    gate.resolve(opened(BOOK, "F9", "TOKEN_F9"));
    await flush();
    expect(useUi.getState().notice?.text).toBeTruthy();
  });
  it("S1：主界面发起的 fork（无绑定）返回时来源已换会话：丢弃并关闭新会话", async () => {
    const gate = deferred<unknown>();
    ipc.handlers.fork_session = () => gate.promise;
    const pending = newHomeTab(tab.id);
    await flush();
    useTabs.getState().update(tab.id, { session: "S5" });
    gate.resolve(opened(BOOK, "F4", "TOKEN_F4"));
    expect(await pending).toBeNull();
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(sessionsClosed()).toEqual(["F4"]);
  });
  it("S1：外链凭证返回时来源已转到后台：不弹出确认框", async () => {
    const gate = deferred<unknown>();
    ipc.handlers.prepare_external_link = () => gate.promise;
    navigate("https://example.com/x");
    await flush();
    useBooks.getState().addSession(opened(BOOK, "S8", "TOKEN_S8"));
    useTabs.getState().add(makeTab({ kind: "page", session: "S8", bookId: BOOK, title: "o", nav: 1 }));
    gate.resolve({ url: "https://example.com/x", token: "tok-1" });
    await flush();
    expect(commands()).toEqual(["prepare_external_link"]);
  });
  it("跨书结果返回时来源标签已关闭：不新开标签，关闭目标会话", async () => {
    ready();
    const gate = deferred<unknown>();
    ipc.handlers.resolve_open_book = () => gate.promise;
    navigate(B + "_chimera/open-book?file=other.chm&path=%2Findex.htm", true);
    await flush();
    await closeTab(tab.id);
    gate.resolve(opened(OTHER, "S2", "TOKEN_B"));
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(0);
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args)).toEqual([{ session: "S1" }, { session: "S2" }]);
  });
  it("外链：prepare_external_link（带来源会话）→ open_external_link，不自建确认框", async () => {
    navigate("https://example.com/x");
    await flush();
    expect(commands()).toEqual(["prepare_external_link", "open_external_link"]);
    expect(ipc.calls[0]!.args).toEqual({ session: "S1", url: "https://example.com/x" });
    expect(ipc.calls[1]!.args).toEqual({ token: "tok-1" });
  });
  it("外链凭证返回前标签已导航：不再提交 open_external_link", async () => {
    const gate = deferred<unknown>();
    ipc.handlers.prepare_external_link = () => gate.promise;
    navigate("https://example.com/x");
    await flush();
    fake.conn.currentGeneration = 5;
    gate.resolve({ url: "https://example.com/x", token: "tok-1" });
    await flush();
    expect(commands()).toEqual(["prepare_external_link"]);
  });
  it("外链未打开时给出非阻断提示", async () => {
    ipc.handlers.open_external_link = () => ({ opened: false });
    navigate("https://example.com/x");
    await flush();
    expect(useUi.getState().notice?.tone).toBe("info");
  });
  it("直接写出的保留地址、其他会话与其他 scheme 不触发 IPC", async () => {
    for (const href of [
      B + "_chimera/bridge.js",
      base(OTHER, "TOKEN_B") + "a.htm",
      "javascript:alert(1)",
      "file:///etc/passwd",
      "http://ipc.localhost/library_list",
    ])
      navigate(href);
    await flush();
    expect(ipc.calls).toEqual([]);
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(tabById(tab.id)?.nav).toBe(1);
  });
  it("Rust 拒绝编码写法的保留路径后，不打开页面或新标签", async () => {
    navigate(B + "%5Fchimera/bridge.js", true);
    await flush();
    expect(commands()).toEqual(["resolve_page_target"]);
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(tabById(tab.id)?.nav).toBe(1);
  });
  it("klink：只在当前书索引中查询关键词；点击时绑定仍有效才打开", async () => {
    navigate(B + "_chimera/klink?type=klink&keywords=fire%3Bnone&file=x.chm");
    await flush();
    expect(commands()).toEqual(["book_index"]);
    expect(useUi.getState().klink).toMatchObject({ binding: { tabId: tab.id, session: "S1", generation: 1 }, type: "klink", keywords: ["fire", "none"], targets: [{ title: "Fire", path: "/fire.htm", fragment: null }] });
    ready();
    openKlinkTarget({ path: "/fire.htm", fragment: null });
    await flush();
    expect(tabById(tab.id)).toMatchObject({ path: "/fire.htm", nav: 2 });
  });
  it("klink：查询期间标签换了书，结果丢弃；列表打开后来源过期，点击无效", async () => {
    const gate = deferred<unknown>();
    ipc.handlers.book_index = () => gate.promise;
    navigate(B + "_chimera/klink?type=klink&keywords=fire");
    await flush();
    useTabs.getState().update(tab.id, { session: "S2", bookId: OTHER });
    gate.resolve({ schema_version: 1, book: BOOK, nodes: [{ id: 0, parent_id: null, title: "Fire", path: "/fire.htm", fragment: null, href: null }] });
    await flush();
    expect(useUi.getState().klink).toBeNull();
    // 列表已显示，随后来源导航走
    useTabs.getState().update(tab.id, { session: "S1", bookId: BOOK });
    navigate(B + "_chimera/klink?type=klink&keywords=fire", false, now() + 5_000_000);
    await flush();
    expect(useUi.getState().klink).not.toBeNull();
    fake.conn.currentGeneration = 9;
    openKlinkTarget({ path: "/fire.htm", fragment: null });
    await flush();
    expect(tabById(tab.id)?.nav).toBe(1);
  });
});

describe("限流", () => {
  it("单个标签：短时间内大量 navigate 只处理前几次", async () => {
    ready();
    for (let i = 0; i < 20; i += 1) navigate(B + `p${i}.htm`, true, 5_000_000 + i);
    await flush();
    expect(useTabs.getState().tabs.length).toBeLessThanOrEqual(5);
  });
  it("窗口级共享预算：多个标签累计发起时被拦下", async () => {
    const others: { tab: Tab; fake: Fake }[] = [];
    for (let i = 0; i < 4; i += 1) {
      useBooks.getState().addSession(opened(BOOK, `X${i}`, `TOKEN_X${i}`));
      const t = makeTab({ kind: "page", session: `X${i}`, bookId: BOOK, title: "x", url: base(BOOK, `TOKEN_X${i}`) + "a.htm", nav: 1 });
      useTabs.getState().add(t, { activate: false });
      const f = fakeConnection();
      registerConnection(t.id, f.conn);
      others.push({ tab: t, fake: f });
    }
    // 每个标签都在自己的预算内（每个只发 2 次），但窗口级 navigate 预算为 8。
    let at = 7_000_000;
    for (const o of [{ tab, fake }, ...others]) {
      for (let i = 0; i < 2; i += 1) {
        handleContentMessage({ type: "navigate", payload: { href: base(BOOK, o.tab.session === "S1" ? "TOKEN_A" : `TOKEN_${o.tab.session}`) + `n${i}.htm`, newTab: false } }, { tabId: o.tab.id, bookId: BOOK, session: o.tab.session, generation: 1, connection: o.fake.conn }, (at += 1));
      }
    }
    await flush();
    expect(commands().filter(c => c === "resolve_page_target")).toHaveLength(8);
    expect([tab, ...others.map(o => o.tab)].map(t => tabById(t.id)?.nav)).toEqual([2, 2, 2, 2, 1]);
  });
  it("后台标签不能新开标签、弹出外链或 klink 列表", async () => {
    useBooks.getState().addSession(opened(BOOK, "S9", "TOKEN_S9"));
    const front = makeTab({ kind: "page", session: "S9", bookId: BOOK, title: "front", url: base(BOOK, "TOKEN_S9") + "a.htm", nav: 1 });
    useTabs.getState().add(front);
    registerConnection(front.id, fakeConnection().conn);
    ready();
    navigate(B + "next.htm", true);
    navigate("https://example.com/");
    navigate(B + "_chimera/klink?type=klink&keywords=fire");
    await flush();
    expect(ipc.calls).toEqual([]);
    expect(useTabs.getState().tabs).toHaveLength(2);
    // 后台标签在自己标签里跳页仍然可以
    navigate(B + "next.htm");
    await flush();
    expect(tabById(tab.id)?.nav).toBe(2);
  });
  it("关闭标签时清理它的限流状态，并有时限地采集一次位置", async () => {
    ready();
    navigate(B + "Dir/Page.htm#x");
    const before = trackedTabs();
    let asked = 0;
    (fake.conn as unknown as { requestPosition: () => Promise<unknown> }).requestPosition = async () => (asked += 1, { path: "/Dir/Page.htm", progress: 0.9 });
    const positions: unknown[] = [];
    const off = registerReaderHooks({ onPosition: (t) => positions.push(t.position) });
    await closeTab(tab.id);
    off();
    expect(asked).toBe(1);
    expect(positions).toEqual([{ book: BOOK, path: "/Dir/Page.htm", progress: 0.9 }]);
    expect(trackedTabs()).toBe(before - 1);
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args)).toEqual([{ session: "S1" }]);
  });
});

describe("会话关闭", () => {
  it("close_session 失败时提示，不静默忽略；会话已撤销时不提示", async () => {
    ipc.handlers.close_session = () => {
      throw { code: "io" };
    };
    await closeTab(tab.id);
    await flush();
    expect(useUi.getState().notice?.text).toBeTruthy();
    useUi.setState({ notice: null });
    const { closeSession } = await import("./actions");
    ipc.handlers.close_session = () => {
      throw { code: "session_closed" };
    };
    await closeSession("S7");
    expect(useUi.getState().notice).toBeNull();
  });
});

describe("其他消息", () => {
  it("书页转发的缩放只影响来源会话，不改变全局偏好或另一标签", async () => {
    const { useSettings, flushSettings } = await import("./settings");
    const { watchTheme } = await import("../reader/theme");
    const another = makeTab({ kind: "page", session: "S2", bookId: OTHER, title: "B", ready: true });
    const peer = fakeConnection();
    registerConnection(another.id, peer.conn);
    useTabs.getState().add(another, { activate: false });
    ready();
    const off = watchTheme();
    const mac = /mac/i.test(navigator.platform);
    try {
      handleContentMessage({ type: "key", payload: { key: "=", meta: mac, ctrl: !mac, shift: false, alt: false } }, bind(), now());
      expect(tabById(tab.id)?.sessionZoom).toBe(110);
      expect(fake.sent.at(-1)?.type).toBe("theme");
      expect(peer.sent).toEqual([]);
      expect(useSettings.getState().zoom).toBe(100);
      await flushSettings();
      expect(commands()).not.toContain("settings_merge");
    } finally {
      off();
    }
  });
  it("position：补全 book，相同位置不重复调用 onPosition", () => {
    const seen: unknown[] = [];
    const off = registerReaderHooks({ onPosition: (t) => seen.push(t.position) });
    recordPosition(tab.id, { path: "/early.htm" });
    ready("/a.htm");
    recordPosition(tab.id, { path: "/A.htm" });
    handleContentMessage({ type: "position", payload: { locator: { path: "/a.htm", progress: 0.3 } } }, bind(), now());
    handleContentMessage({ type: "position", payload: { locator: { path: "/a.htm", progress: 0.3 } } }, bind(), now());
    recordPosition(tab.id, { path: "/a.htm", progress: 0.3 });
    off();
    expect(seen).toEqual([{ book: BOOK, path: "/a.htm", progress: 0.3 }]);
  });
  it("selection 补全 book，只更新状态", () => {
    handleContentMessage({ type: "selection", payload: { text: "abc", locator: { path: "/a.htm", quote: { exact: "abc" } } } }, bind(), now());
    expect(tabById(tab.id)?.selection).toEqual({ text: "abc", locator: { book: BOOK, path: "/a.htm", quote: { exact: "abc" } } });
    expect(ipc.calls).toEqual([]);
  });
  it("B2：书页转发的 ⌘T 与书页新标签请求共用敏感预算", async () => {
    ready();
    const mac = /mac/i.test(navigator.platform);
    const t = { type: "key" as const, payload: { key: "t", meta: mac, ctrl: !mac, shift: false, alt: false } };
    for (let i = 0; i < 12; i += 1) handleContentMessage(t, bind(), 9_000_000 + i);
    await flush();
    const forks = commands().filter((c) => c === "fork_session").length;
    expect(forks).toBeGreaterThan(0);
    expect(forks).toBeLessThanOrEqual(4);
  });
  it("B2：书页 ⌘T 的 fork 返回时来源已导航：丢弃并关闭新会话", async () => {
    ready();
    const gate = deferred<unknown>();
    ipc.handlers.fork_session = () => gate.promise;
    const mac = /mac/i.test(navigator.platform);
    handleContentMessage({ type: "key", payload: { key: "t", meta: mac, ctrl: !mac, shift: false, alt: false } }, bind(), now());
    await flush();
    fake.conn.currentGeneration = 3;
    gate.resolve(opened(BOOK, "F6", "TOKEN_F6"));
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(sessionsClosed()).toEqual(["F6"]);
  });
  it("key：白名单内的组合执行，其余忽略", () => {
    const mac = /mac/i.test(navigator.platform);
    const k = (key: string) => ({ type: "key" as const, payload: { key, meta: mac, ctrl: !mac, shift: false, alt: false } });
    handleContentMessage(k("o"), bind(), now());
    handleContentMessage(k(","), bind(), now());
    expect(useUi.getState().palette).toBe(false);
    expect(useUi.getState().settings).toBeNull();
    handleContentMessage(k("k"), bind(), now());
    expect(useUi.getState().palette).toBe(true);
  });
  it("scroll 只更新外壳状态", () => {
    handleContentMessage({ type: "scroll", payload: { atTop: false, atEnd: true, direction: "down" } }, bind(), now());
    expect(tabById(tab.id)?.scroll).toEqual({ atTop: false, atEnd: true, direction: "down" });
  });
});
