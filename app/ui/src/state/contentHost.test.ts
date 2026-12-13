import { beforeEach, describe, expect, it, vi } from "vitest";
import type { HostToContent } from "../../../bridge/protocol";
import type { FrameConnection } from "../bridge/connection";
import { installIpc, type IpcMock } from "../test/ipc";
import { registerConnection } from "./actions";
import { useBooks } from "./books";
import { handleContentMessage } from "./contentHost";
import { makeTab, tabById, useTabs, type Tab } from "./tabs";
import { useUi } from "./ui";
import { buildTree } from "../lib/sitemap";

const BOOK = "a".repeat(64);
const OTHER = "b".repeat(64);
const B = `chm://localhost/${BOOK}/TOKEN_A/`;
const info = (book: string, title: string) => ({ schema_version: 1 as const, book, file: title + ".chm", title, default_topic: "/index.htm", lcid: 2052, encoding: "gbk", entry_count: 3, keyword_count: 1 });

interface Fake {
  sent: HostToContent[];
  navigated: string[];
  conn: FrameConnection;
}

function fakeConnection(generation = 1): Fake {
  const sent: HostToContent[] = [];
  const navigated: string[] = [];
  const conn = {
    currentGeneration: generation,
    isReady: true,
    send: (m: HostToContent) => (sent.push(m), true),
    requestPosition: async () => null,
    navigate: (url: string) => navigated.push(url),
    close: () => {},
  } as unknown as FrameConnection;
  return { sent, navigated, conn };
}

let ipc: IpcMock;
let tab: Tab;
let fake: Fake;
let clock = 0;
const now = () => (clock += 10_000);
const bind = (over: Partial<{ generation: number; session: string; bookId: string }> = {}) => ({ tabId: tab.id, bookId: BOOK, session: "S1", generation: 1, ...over });
const flush = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  ipc = installIpc({
    resolve_open_book: () => ({ info: info(OTHER, "Other"), session: "S2", content_base: `chm://localhost/${OTHER}/TOKEN_B/`, url: `chm://localhost/${OTHER}/TOKEN_B/index.htm`, locator: null }),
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
  useTabs.setState({ tabs: [], activeId: null });
  useBooks.setState({ sessions: {}, data: {} });
  useUi.setState({ palette: false, klink: null, notice: null });
  useBooks.getState().addSession({ info: info(BOOK, "Book"), session: "S1", content_base: B, url: B + "index.htm", locator: null });
  useBooks.getState().setData(BOOK, "toc", {
    status: "ready",
    value: buildTree([{ id: 0, parent_id: null, title: "目录标题", path: "/Dir/Page.htm", fragment: null, href: null }]),
  });
  tab = makeTab({ kind: "page", session: "S1", bookId: BOOK, title: "Book", url: B + "index.htm", nav: 1 });
  useTabs.getState().add(tab);
  fake = fakeConnection();
  registerConnection(tab.id, fake.conn);
});

const ready = (path = "/dir/page.HTM", title = "  页面\n标题 ") => handleContentMessage({ type: "ready", payload: { path, title, headings: [] } }, bind(), now());
const navigate = (href: string, newTab = false, at = now()) => handleContentMessage({ type: "navigate", payload: { href, newTab } }, bind(), at);
const noOpen = () => expect(ipc.calls.map((c) => c.command)).not.toContain("open_book");

describe("绑定核对", () => {
  it("过期的加载代次、其他会话或其他书的消息被丢弃", () => {
    handleContentMessage({ type: "ready", payload: { path: "/a.htm", title: "x", headings: [] } }, bind({ generation: 0 }), now());
    handleContentMessage({ type: "ready", payload: { path: "/a.htm", title: "x", headings: [] } }, bind({ session: "S9" }), now());
    handleContentMessage({ type: "ready", payload: { path: "/a.htm", title: "x", headings: [] } }, bind({ bookId: OTHER }), now());
    expect(tabById(tab.id)?.ready).toBe(false);
  });
});

describe("ready", () => {
  it("规范化路径（目录写法）、清理标题并执行待定的 reveal", () => {
    useTabs.getState().update(tab.id, { pendingReveal: { path: "/DIR/page.htm", locator: { path: "/DIR/page.htm", quote: { exact: "x" } }, highlight: true } });
    ready();
    const t = tabById(tab.id)!;
    expect(t.path).toBe("/Dir/Page.htm");
    expect(t.title).toBe("页面 标题");
    expect(t.pendingReveal).toBeNull();
    expect(fake.sent).toEqual([{ type: "reveal", payload: { requestId: expect.any(Number), locator: { path: "/Dir/Page.htm", quote: { exact: "x" } }, highlight: true } }]);
  });
  it("待定 reveal 指向其他页时丢弃", () => {
    useTabs.getState().update(tab.id, { pendingReveal: { path: "/other.htm", locator: { path: "/other.htm" }, highlight: true } });
    ready();
    expect(fake.sent).toEqual([]);
  });
  it("空标题回退到目录标题", () => {
    ready("/dir/page.htm", "   ");
    expect(tabById(tab.id)?.title).toBe("目录标题");
  });
});

describe("navigate（授权规则）", () => {
  it("同文档锚点：改用 reveal，不设置 src（端口保持连接）", async () => {
    ready();
    navigate(B + "Dir/Page.htm#sec");
    await flush();
    navigate(B + "dir/page.htm#sec2");
    await flush();
    expect(fake.navigated).toEqual([]);
    expect(tabById(tab.id)?.nav).toBe(1);
    expect(fake.sent.map((m) => m.type === "reveal" && m.payload.locator)).toEqual([
      { path: "/Dir/Page.htm", fragment: "sec" },
      { path: "/dir/page.htm", fragment: "sec2" },
    ]);
  });
  it("跨文档：取位置后更新地址并递增导航代次", async () => {
    ready();
    navigate(B + "next.htm");
    await flush();
    const t = tabById(tab.id)!;
    expect(t.url).toBe(B + "next.htm");
    expect(t.nav).toBe(2);
    expect(t.ready).toBe(false);
    noOpen();
  });
  it("newTab：在同一会话中新开标签", async () => {
    ready();
    navigate(B + "next.htm", true);
    await flush();
    const tabs = useTabs.getState().tabs;
    expect(tabs).toHaveLength(2);
    expect(tabs[1]).toMatchObject({ session: "S1", url: B + "next.htm", path: "/next.htm" });
  });
  it("open-book：只调用 resolve_open_book，在当前标签换书（新会话），旧会话随之关闭", async () => {
    ready();
    const href = B + "_chimera/open-book?file=other.chm&path=%2Findex.htm";
    navigate(href);
    await flush();
    await flush();
    expect(ipc.calls.find((c) => c.command === "resolve_open_book")?.args).toEqual({ session: "S1", href });
    noOpen();
    expect(tabById(tab.id)).toMatchObject({ session: "S2", bookId: OTHER });
    expect(ipc.calls.find((c) => c.command === "close_session")?.args).toEqual({ session: "S1" });
  });
  it("外链：prepare_external_link → open_external_link（Rust 负责确认），不自建确认框", async () => {
    navigate("https://example.com/x");
    await flush();
    await flush();
    expect(ipc.calls.map((c) => c.command)).toEqual(["prepare_external_link", "open_external_link"]);
    expect(ipc.calls[0]!.args).toEqual({ session: "S1", url: "https://example.com/x" });
    expect(ipc.calls[1]!.args).toEqual({ token: "tok-1" });
  });
  it("外链未打开时给出非阻断提示", async () => {
    ipc.handlers.open_external_link = () => ({ opened: false });
    navigate("https://example.com/x");
    await flush();
    await flush();
    expect(useUi.getState().notice?.tone).toBe("info");
  });
  it("保留地址、其他会话、其他 scheme 不产生任何动作", async () => {
    for (const href of [B + "_chimera/bridge.js", `chm://localhost/${OTHER}/TOKEN_B/a.htm`, "javascript:alert(1)", "file:///etc/passwd", "http://ipc.localhost/library_list"]) navigate(href);
    await flush();
    expect(ipc.calls).toEqual([]);
    expect(useTabs.getState().tabs).toHaveLength(1);
    expect(tabById(tab.id)?.nav).toBe(1);
  });
  it("klink：只在当前书索引中查询关键词并列出", async () => {
    navigate(B + "_chimera/klink?type=klink&keywords=fire%3Bnone&file=x.chm");
    await flush();
    await flush();
    expect(ipc.calls.map((c) => c.command)).toEqual(["book_index"]);
    expect(useUi.getState().klink).toMatchObject({ tabId: tab.id, type: "klink", keywords: ["fire", "none"], targets: [{ title: "Fire", path: "/fire.htm", fragment: null }] });
  });
  it("频率限制：短时间内大量 navigate 只处理前几次；新标签更严格", async () => {
    ready();
    for (let i = 0; i < 20; i += 1) navigate(B + `p${i}.htm`, true, 5_000_000 + i);
    await flush();
    expect(useTabs.getState().tabs.length).toBeLessThanOrEqual(5);
    for (let i = 0; i < 20; i += 1) navigate("https://example.com/" + i, false, 6_000_000 + i);
    await flush();
    expect(ipc.calls.filter((c) => c.command === "prepare_external_link").length).toBeLessThanOrEqual(1);
  });
});

describe("其他消息", () => {
  it("position / selection 补全 book，只更新状态", () => {
    handleContentMessage({ type: "position", payload: { locator: { path: "/a.htm", progress: 0.3 } } }, bind(), now());
    handleContentMessage({ type: "selection", payload: { text: "abc", locator: { path: "/a.htm", quote: { exact: "abc" } } } }, bind(), now());
    const t = tabById(tab.id)!;
    expect(t.position).toEqual({ book: BOOK, path: "/a.htm", progress: 0.3 });
    expect(t.selection).toEqual({ text: "abc", locator: { book: BOOK, path: "/a.htm", quote: { exact: "abc" } } });
    expect(ipc.calls).toEqual([]);
  });
  it("key：白名单内的组合执行，其余忽略", () => {
    const mac = /mac/i.test(navigator.platform);
    const k = (key: string, extra = {}) => ({ type: "key" as const, payload: { key, meta: mac, ctrl: !mac, shift: false, alt: false, ...extra } });
    handleContentMessage(k("o"), bind(), now());
    handleContentMessage(k(","), bind(), now());
    expect(useUi.getState().palette).toBe(false);
    expect(useUi.getState().settings ?? null).toBeNull();
    handleContentMessage(k("k"), bind(), now());
    expect(useUi.getState().palette).toBe(true);
  });
  it("scroll 只更新外壳状态", () => {
    handleContentMessage({ type: "scroll", payload: { atTop: false, atEnd: true, direction: "down" } }, bind(), now());
    expect(tabById(tab.id)?.scroll).toEqual({ atTop: false, atEnd: true, direction: "down" });
  });
});

vi.setConfig({ testTimeout: 5000 });
