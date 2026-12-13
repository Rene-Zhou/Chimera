import { beforeEach, describe, expect, it } from "vitest";
import type { HostToContent } from "../../../bridge/protocol";
import type { FrameBinding, FrameConnection } from "../bridge/connection";
import { installIpc, type IpcMock } from "../test/ipc";
import { closeTab, openPage, recordPosition, registerConnection } from "./actions";
import { useBooks } from "./books";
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
const bind = (over: Partial<FrameBinding> = {}): FrameBinding => ({ tabId: tab.id, bookId: BOOK, session: "S1", generation: 1, connection: fake.conn, ...over });
const flush = async () => {
  for (let i = 0; i < 5; i += 1) await new Promise((r) => setTimeout(r, 0));
};
/** 模拟 Rust resolve_page_target：前缀内的地址按 UTF-8 解码；含编码分隔符、反斜杠或点段的视为无效；/missing.htm 不存在。 */
function resolveMock(args: unknown) {
  const { session, href } = args as { session: string; href: string };
  const s = useBooks.getState().sessions[session];
  if (!s || !href.startsWith(s.contentBase)) throw { code: "forbidden" };
  const rest = href.slice(s.contentBase.length);
  const hash = rest.indexOf("#");
  const beforeHash = hash < 0 ? rest : rest.slice(0, hash);
  const q = beforeHash.indexOf("?");
  const raw = q < 0 ? beforeHash : beforeHash.slice(0, q);
  if (/%(2f|5c)|\\|(^|\/)\.\.?(\/|$)/i.test(raw)) throw { code: "invalid_input" };
  const path = "/" + decodeURIComponent(raw);
  return { path, query: q < 0 ? null : beforeHash.slice(q + 1), fragment: hash < 0 ? null : decodeURIComponent(rest.slice(hash + 1)), url: href, exists: path !== "/missing.htm" };
}

const opened = (book: string, session: string, token: string) => ({ info: info(book, book === BOOK ? "Book" : "Other"), session, content_base: base(book, token), url: base(book, token) + "index.htm", locator: null });

beforeEach(() => {
  forks = 0;
  ipc = installIpc({
    resolve_open_book: () => opened(OTHER, "S2", "TOKEN_B"),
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
    resolve_page_target: resolveMock,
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
  tab = makeTab({ kind: "page", session: "S1", bookId: BOOK, title: "Book", url: B + "Dir/Page.htm", path: "/Dir/Page.htm", loadPending: true, nav: 1 });
  useTabs.getState().add(tab);
  fake = fakeConnection();
  registerConnection(tab.id, fake.conn);
});

const ready = (path = "/Dir/Page.htm", title = "  页面\n标题 ", b = bind()) => handleContentMessage({ type: "ready", payload: { path, title, headings: [] } }, b, now());
const navigate = (href: string, newTab = false, at = now(), b = bind()) => handleContentMessage({ type: "navigate", payload: { href, newTab } }, b, at);
const commands = () => ipc.calls.map((c) => c.command);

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
  it("清理标题、执行待定的 reveal；目录标题按条目身份（精确路径）", () => {
    useTabs.getState().update(tab.id, { path: "/dir/page.htm", pendingReveal: { path: "/dir/page.htm", locator: { path: "/dir/page.htm", quote: { exact: "x" } }, highlight: true } });
    ready("/dir/page.htm", "   ");
    const t = tabById(tab.id)!;
    expect(t.path).toBe("/dir/page.htm");
    expect(t.title).toBe("小写写法");
    expect(fake.sent).toEqual([{ type: "reveal", payload: { requestId: expect.any(Number), locator: { path: "/dir/page.htm", quote: { exact: "x" } }, highlight: true } }]);
  });
  it("书页自己换了文档（路径与导航目标不符）时不再走同文档快捷路径，并清空上一页的状态", () => {
    ready();
    expect(tabById(tab.id)?.docConfirmed).toBe(true);
    useTabs.getState().update(tab.id, { selection: { text: "x", locator: null } });
    ready("/other.htm", "Other");
    const t = tabById(tab.id)!;
    expect(t.docConfirmed).toBe(false);
    expect(t.query).toBeNull();
    expect(t.selection).toBeNull();
  });
  it("待定的 reveal 只在导航目标的那次加载执行；书页自己导航到别处时丢弃", () => {
    useTabs.getState().update(tab.id, { pendingReveal: { path: "/Dir/Page.htm", locator: { path: "/Dir/Page.htm", progress: 0.5 }, highlight: false } });
    ready("/elsewhere.htm");
    expect(fake.sent).toEqual([]);
  });
  it("S6：同路径重载与书页自己导航都会清空选区、滚动与位置去重记录", () => {
    const seen: unknown[] = [];
    const off = registerReaderHooks({ onPosition: (t) => seen.push(t.position) });
    ready();
    recordPosition(tab.id, { path: "/Dir/Page.htm", progress: 0.2 });
    useTabs.getState().update(tab.id, { selection: { text: "x", locator: null }, scroll: { atTop: false, atEnd: false, direction: "down" } });
    // 同路径重载（书页自己 reload）：一次新的 ready
    ready();
    expect(tabById(tab.id)).toMatchObject({ selection: null, scroll: null, position: null });
    // 重载后同一位置再次上报：去重记录已清空，仍然通知
    recordPosition(tab.id, { path: "/Dir/Page.htm", progress: 0.2 });
    off();
    expect(seen).toHaveLength(2);
  });
});

describe("navigate（授权规则）", () => {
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
  it("文档身份是（规范路径，查询）：路径大小写或查询参数不同视为不同文档", async () => {
    ready();
    navigate(B + "dir/page.htm#sec");
    await flush();
    expect(tabById(tab.id)).toMatchObject({ nav: 2, url: B + "dir/page.htm#sec", path: "/dir/page.htm", query: null });
    ready("/dir/page.htm", "x", bind({ generation: fake.conn.currentGeneration }));
    navigate(B + "dir/page.htm?x=1", false, now(), bind({ generation: fake.conn.currentGeneration }));
    await flush();
    expect(tabById(tab.id)).toMatchObject({ nav: 3, query: "x=1" });
    ready("/dir/page.htm", "x", bind({ generation: fake.conn.currentGeneration }));
    navigate(B + "dir/page.htm?x=1#a", false, now(), bind({ generation: fake.conn.currentGeneration }));
    await flush();
    expect(tabById(tab.id)?.nav).toBe(3);
  });
  it("导航时同步递增加载代次：旧文档此后发来的消息作废", async () => {
    ready();
    const before = fake.conn.currentGeneration;
    navigate(B + "next.htm");
    await flush();
    expect(fake.conn.currentGeneration).toBe(before + 1);
    handleContentMessage({ type: "selection", payload: { text: "stale", locator: null } }, bind({ generation: before }), now());
    expect(tabById(tab.id)?.selection).toBeNull();
  });
  it("书中没有这个条目：提示，不导航", async () => {
    ready();
    navigate(B + "missing.htm");
    await flush();
    expect(tabById(tab.id)?.nav).toBe(1);
    expect(useUi.getState().notice).not.toBeNull();
  });
  it("页面地址经 resolve_page_target 解析；新标签在新会话前缀下保留查询与锚点", async () => {
    ready();
    navigate(B + "dir/%E6%B3%95.htm?q=1#f", true);
    await flush();
    expect(ipc.calls.find((c) => c.command === "resolve_page_target")?.args).toEqual({ session: "S1", href: B + "dir/%E6%B3%95.htm?q=1#f" });
    const tabs = useTabs.getState().tabs;
    expect(tabs[1]).toMatchObject({ session: "F1", url: base(BOOK, "TOKEN_F1") + "dir/%E6%B3%95.htm?q=1#f", path: "/dir/法.htm", query: "q=1", fragment: "f" });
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
  it("newTab：fork_session 取得新会话，凭证不复用", async () => {
    ready();
    navigate(B + "next.htm", true);
    await flush();
    const tabs = useTabs.getState().tabs;
    expect(tabs).toHaveLength(2);
    expect(ipc.calls.find((c) => c.command === "fork_session")?.args).toEqual({ session: "S1" });
    expect(tabs[1]).toMatchObject({ session: "F1", url: base(BOOK, "TOKEN_F1") + "next.htm", path: "/next.htm" });
    expect(useTabs.getState().activeId).toBe(tabs[1]!.id);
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
    fake.conn.currentGeneration = 2;
    gate.resolve(opened(BOOK, "F9", "TOKEN_F9"));
    await flush();
    expect(useUi.getState().notice?.text).toBeTruthy();
  });
  it("S1：主界面发起的 fork（无绑定）返回时来源已换会话：丢弃并关闭新会话", async () => {
    const { newHomeTab } = await import("./actions");
    const gate = deferred<unknown>();
    ipc.handlers.fork_session = () => gate.promise;
    const pending = newHomeTab(tab.id);
    await flush();
    useTabs.getState().update(tab.id, { session: "S5" });
    gate.resolve(opened(BOOK, "F4", "TOKEN_F4"));
    expect(await pending).toBeNull();
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args)).toEqual([{ session: "F4" }]);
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
    // 关闭中的标签不接受跨书结果：目标会话立即释放，标签仍是原会话
    expect(tabById(tab.id)).toMatchObject({ session: "S1", bookId: BOOK });
    pos.resolve(null);
    await closing;
    await flush();
    expect(useTabs.getState().tabs).toHaveLength(0);
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args).sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)))).toEqual([{ session: "S1" }, { session: "S2" }]);
  });
  it("B1：跨书在原标签替换时先采集位置；采集期间标签开始关闭则不替换", async () => {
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
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args).sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)))).toEqual([{ session: "S1" }, { session: "S2" }]);
  });
  it("关闭中的标签不再接受导航与新标签", async () => {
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
  it("保留地址、其他会话与其他 scheme 在前端直接拒绝，不产生任何动作", async () => {
    for (const href of [B + "_chimera/bridge.js", B + "%5Fchimera/x.htm", base(OTHER, "TOKEN_B") + "a.htm", "javascript:alert(1)", "file:///etc/passwd", "http://ipc.localhost/library_list"]) navigate(href);
    await flush();
    expect(ipc.calls).toEqual([]);
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(tabById(tab.id)?.nav).toBe(1);
  });
  it("路径的解码与规范化交给 Rust：Rust 拒绝的写法不导航；字面 % 与 GBK 原始转义不在前端拒绝", async () => {
    for (const href of [B + "a%2f..%2fb.htm", B + "a%5cb.htm", B + "a\\b.htm"]) navigate(href);
    await flush();
    expect(tabById(tab.id)?.nav).toBe(1);
    expect(commands().every((c) => c === "resolve_page_target")).toBe(true);
    ipc.calls.length = 0;
    ipc.handlers.resolve_page_target = (a) => ({ path: "/50%.htm", query: null, fragment: null, url: (a as { href: string }).href, exists: true });
    navigate(B + "50%25.htm", false, now() + 5_000_000);
    await flush();
    expect(tabById(tab.id)).toMatchObject({ nav: 2, path: "/50%.htm" });
    ready("/50%.htm", "x", bind({ generation: fake.conn.currentGeneration }));
    ipc.handlers.resolve_page_target = (a) => ({ path: "/法术.htm", query: null, fragment: null, url: (a as { href: string }).href, exists: true });
    navigate(B + "%B7%A8%CA%F5.htm", false, now() + 5_000_000, bind({ generation: fake.conn.currentGeneration }));
    await flush();
    expect(tabById(tab.id)).toMatchObject({ nav: 3, path: "/法术.htm", url: B + "%B7%A8%CA%F5.htm" });
  });
  it("Rust 返回的结果须在本会话前缀内且不在保留目录", async () => {
    ready();
    ipc.handlers.resolve_page_target = () => ({ path: "/_chimera/bridge.js", query: null, fragment: null, url: B + "_chimera/bridge.js", exists: true });
    navigate(B + "x.htm");
    await flush();
    ipc.handlers.resolve_page_target = () => ({ path: "/x.htm", query: null, fragment: null, url: base(OTHER, "TOKEN_B") + "x.htm", exists: true });
    navigate(B + "y.htm", false, now() + 5_000_000);
    await flush();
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
        handleContentMessage({ type: "navigate", payload: { href: base(BOOK, o.tab.session === "S1" ? "TOKEN_A" : `TOKEN_${o.tab.session}`) + `n${i}.htm`, newTab: false } }, { tabId: o.tab.id, bookId: BOOK, session: o.tab.session, generation: o.fake.conn.currentGeneration, connection: o.fake.conn }, (at += 1));
        await flush();
      }
    }
    await flush();
    const navigated = useTabs.getState().tabs.filter((t) => t.nav > 1).length;
    const navs = useTabs.getState().tabs.reduce((n, t) => n + (t.nav - 1), 0);
    expect(navigated).toBeGreaterThan(0);
    expect(navs).toBe(8);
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
  it("position：补全 book，相同位置不重复调用 onPosition", () => {
    const seen: unknown[] = [];
    const off = registerReaderHooks({ onPosition: (t) => seen.push(t.position) });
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
  it("B2：书页转发的 ⌘T 与书页新标签请求共用敏感预算，并核对来源绑定", async () => {
    ready();
    const mac = /mac/i.test(navigator.platform);
    const t = { type: "key" as const, payload: { key: "t", meta: mac, ctrl: !mac, shift: false, alt: false } };
    const at = 9_000_000;
    for (let i = 0; i < 12; i += 1) handleContentMessage(t, bind(), at + i);
    await flush();
    expect(commands().filter((c) => c === "fork_session").length).toBeLessThanOrEqual(4);
    expect(commands().filter((c) => c === "fork_session").length).toBeGreaterThan(0);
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
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args)).toEqual([{ session: "F6" }]);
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
