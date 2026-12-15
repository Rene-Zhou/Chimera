import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostToContent } from "../../../bridge/protocol";
import type { FrameConnection } from "../bridge/connection";
import { buildThemePayload, readingSchemes } from "../design";
import { buildTree } from "../lib/sitemap";
import { installIpc, type IpcMock } from "../test/ipc";
import { closeTab, recordPosition, registerConnection } from "../state/actions";
import { installReader } from "./index";
import { useBooks } from "../state/books";
import { defaultSettings, parseSettings, SETTING_KEYS, useSettings } from "../state/settings";
import { makeTab, tabById, useTabs } from "../state/tabs";
import { closeFind, findStep, onFindPageReady, onFindResult, openFind, pauseFind, setFindQuery, useFind, watchFindSource } from "./find";
import { HISTORY_LIMIT, TabHistory } from "./history";
import { migrateLegacySettings } from "./migrate";
import { flushPositions, rememberPosition, resetPositions, savedPosition } from "./positions";
import { restoreTabs, snapshotTabs } from "./restore";
import { SWIPE_THRESHOLD, swipeDirection, swipeProgress, updateSwipe, useSwipe, wheelSwipe } from "./swipe";
import { pageVarsFor, themePayloadFor } from "./theme";
import { currentFragment, tocNodeFor } from "./tocSync";
import { closeV1Import, maybePromptV1Import, runV1Import, useV1Import } from "./v1Import";
import { clampZoom, stepZoom, zoomCss } from "./zoom";
import { useLibrary } from "../state/library";

const BOOK = "a".repeat(64);
const flush = async () => {
  for (let i = 0; i < 5; i += 1) await new Promise((r) => setTimeout(r, 0));
};

describe("历史（F8）", () => {
  it("新导航截断前进分支；相同项不重复入栈", () => {
    const h = new TabHistory("S1");
    h.ready("/a.htm", null);
    h.push("/b.htm", null);
    h.push("/b.htm", null);
    h.push("/b.htm", "x");
    expect(h.entries.map((e) => [e.path, e.fragment])).toEqual([["/a.htm", null], ["/b.htm", null], ["/b.htm", "x"]]);
    expect(h.go(-1)?.fragment).toBeNull();
    expect(h.go(-1)?.path).toBe("/a.htm");
    expect(h.canGo(-1)).toBe(false);
    h.push("/c.htm", null);
    expect(h.entries.map((e) => e.path)).toEqual(["/a.htm", "/c.htm"]);
    expect(h.canGo(1)).toBe(false);
  });
  it("位置写入当前项；跨文档导航前取回的位置写入正在离开的项", () => {
    const h = new TabHistory("S1");
    h.ready("/a.htm", null);
    h.recordPosition({ path: "/a.htm", progress: 0.3 });
    h.push("/b.htm", null);
    // 导航前有时限采集到的位置（属于 a）
    h.recordPosition({ path: "/a.htm", progress: 0.6 });
    h.ready("/b.htm", null);
    h.recordPosition({ path: "/b.htm", progress: 0.1 });
    expect(h.entries.map((e) => e.locator?.progress)).toEqual([0.6, 0.1]);
    // 路径按条目身份精确比较
    h.recordPosition({ path: "/B.htm", progress: 0.9 });
    expect(h.current?.locator?.progress).toBe(0.1);
  });
  it("书页自己导航（ready 路径与当前项不符）时补一项", () => {
    const h = new TabHistory("S1");
    expect(h.ready("/a.htm", null)).toBe(true);
    expect(h.ready("/a.htm", null)).toBe(false);
    expect(h.ready("/b.htm", null)).toBe(true);
    expect(h.entries.map((e) => e.path)).toEqual(["/a.htm", "/b.htm"]);
  });
  it("查询串属于历史文档身份，空查询与无查询也不同", () => {
    const h = new TabHistory("s");
    h.ready("/a.htm", null);
    h.push("/a.htm", null, "");
    h.push("/a.htm", "end", "a=1&b=%23");
    h.ready("/a.htm", "end", "a=1&b=%23");
    expect(h.entries.map((e) => e.query)).toEqual([null, "", "a=1&b=%23"]);
    expect(h.go(-1)?.query).toBe("");
  });
  it("超过上限时丢弃最早的项", () => {
    const h = new TabHistory("S1");
    for (let i = 0; i < HISTORY_LIMIT + 10; i += 1) h.push(`/p${i}.htm`, null);
    expect(h.entries).toHaveLength(HISTORY_LIMIT);
    expect(h.current?.path).toBe(`/p${HISTORY_LIMIT + 9}.htm`);
    expect(h.index).toBe(HISTORY_LIMIT - 1);
  });
  it("同页显式定位（不同搜索命中）建立历史步，重复同一命中与日常滚动不制造历史", () => {
    const h = new TabHistory("S1");
    h.ready("/index.htm", null);
    const hit1 = { path: "/many.htm", css: "body>p:nth-of-type(1)", quote: { prefix: "first ", exact: "shutter", suffix: "" } };
    const hit2 = { path: "/many.htm", css: "body>p:nth-of-type(2)", quote: { prefix: "second ", exact: "shutter", suffix: "" } };
    h.push("/many.htm", null, null, hit1);
    // 日常滚动只更新当前项位置，不新增历史。
    h.recordPosition({ path: "/many.htm", progress: 0.08 });
    h.recordPosition({ path: "/many.htm", progress: 0.12 });
    expect(h.entries).toHaveLength(2);
    // 重复点同一命中不新增历史。
    h.push("/many.htm", null, null, hit1);
    expect(h.entries).toHaveLength(2);
    // 同页不同命中建一项历史，并保留离开第 1 处时的实际位置。
    h.push("/many.htm", null, null, hit2);
    expect(h.entries).toHaveLength(3);
    expect(h.entries[1]?.locator).toEqual({ path: "/many.htm", progress: 0.12 });
    expect(h.entries[2]?.locator).toEqual(hit2);
    // 后退先回第 1 处，再退回首页；普通无 reveal 同页导航不重复入栈。
    expect(h.go(-1)?.locator).toEqual({ path: "/many.htm", progress: 0.12 });
    h.push("/many.htm", null, null);
    expect(h.entries).toHaveLength(3);
    expect(h.go(-1)?.path).toBe("/index.htm");
  });
});

describe("横滑（F8）", () => {
  afterEach(() => vi.useRealTimers());
  it("方向：负值后退，正值前进；死区内无方向", () => {
    expect(swipeDirection(-30)).toBe(-1);
    expect(swipeDirection(30)).toBe(1);
    expect(swipeDirection(5)).toBeNull();
    expect(swipeProgress(SWIPE_THRESHOLD)).toBe(1);
    expect(swipeProgress(-SWIPE_THRESHOLD * 2)).toBe(1);
    expect(swipeProgress(SWIPE_THRESHOLD / 2)).toBeGreaterThan(0);
    expect(swipeProgress(SWIPE_THRESHOLD / 2)).toBeLessThan(1);
  });
  it("滚轮达到阈值立即翻页，惯性跨文档继续上报也不重复触发", () => {
    vi.useFakeTimers();
    const wheel = wheelSwipe();
    const step = (dx: number, end: boolean, ms: number) => wheel("t1", "a", dx, end, () => true, ms);
    expect(step(-80, false, 0)).toBeNull();
    expect(step(-145, false, 20)).toBe(-1);
    for (let ms = 40; ms < 1450; ms += 16) expect(step(-200, false, ms)).toBeNull();
    expect(step(-500, true, 1580)).toBeNull();
    expect(step(170, false, 1650)).toBe(1);
    expect(wheel("t1", "b", 170, false, () => true, 1660)).toBe(1);
    wheel.ready("t1", "b", 2150);
    expect(wheel("t1", "b", 170, false, () => true, 2170)).toBeNull();
    expect(wheel("t1", "b", 170, true, () => true, 2480)).toBeNull();
    expect(wheel("t1", "b", 170, false, () => true, 2520)).toBe(1);
    vi.runAllTimers();
  });
  it("触摸越过阈值且该方向有历史时，松手才翻页；没有历史时不反馈", () => {
    vi.useFakeTimers();
    expect(updateSwipe("t1", -60, false, () => true)).toBeNull();
    expect(useSwipe.getState()).toMatchObject({ tabId: "t1", direction: -1 });
    expect(updateSwipe("t1", -60, true, () => true)).toBeNull();
    expect(updateSwipe("t1", -SWIPE_THRESHOLD - 5, true, () => true)).toBe(-1);
    expect(useSwipe.getState().committed).toBe(true);
    vi.runAllTimers();
    expect(useSwipe.getState().direction).toBeNull();
    expect(updateSwipe("t1", SWIPE_THRESHOLD + 50, false, () => false)).toBeNull();
    expect(useSwipe.getState()).toMatchObject({ direction: null, progress: 0 });
    expect(updateSwipe("t1", SWIPE_THRESHOLD + 50, true, () => false)).toBeNull();
  });
});

describe("缩放", () => {
  it("按档位步进，越界与非法值回退", () => {
    expect(stepZoom(100, 1)).toBe(110);
    expect(stepZoom(100, -1)).toBe(90);
    expect(stepZoom(200, 1)).toBe(200);
    expect(stepZoom(50, -1)).toBe(50);
    expect(stepZoom(105, 1)).toBe(110);
    expect(stepZoom(105, -1)).toBe(100);
    expect(clampZoom("x")).toBe(100);
    expect(clampZoom(1000)).toBe(200);
  });
  it("只调整文字，关闭优化排版时按原来的继承字号缩放", () => {
    expect(zoomCss(100, 17)).toBe("");
    expect(zoomCss(110, 17)).toBe("body{font-size:18.7px!important}");
    expect(zoomCss(125, 22)).toBe("body{font-size:27.5px!important}");
    expect(zoomCss(50, null)).toBe("body{font-size:50%!important}");
  });
  it("设置中的缩放比例按范围读取", () => {
    expect(parseSettings({ [SETTING_KEYS.zoom]: 33 }).zoom).toBe(50);
    expect(parseSettings({}).zoom).toBe(100);
  });
});

describe("书页主题下发（U3）", () => {
  const state = { ...defaultSettings, draft: null };
  it("跟随界面：与 buildThemePayload 一致，缩放追加在 css 末尾", () => {
    const p = themePayloadFor(state, false);
    expect(p.remap).not.toBeNull();
    const z = themePayloadFor({ ...state, zoom: 125 }, false);
    expect(z.css.endsWith("body{font-size:21.25px!important}")).toBe(true);
    expect(z.css).not.toContain("zoom:");
    expect(z.css.startsWith(p.css)).toBe(true);
  });
  it("白纸 remap 为 null；米黄与深色需要重映射；书的原样不注入颜色", () => {
    expect(themePayloadFor({ ...state, pageScheme: "paper" }, false).remap).toBeNull();
    expect(themePayloadFor({ ...state, pageScheme: "sepia" }, false).remap).toEqual({ paper: readingSchemes.sepia.page.paper, ink: readingSchemes.sepia.page.ink, link: readingSchemes.sepia.page.link, dark: false });
    expect(themePayloadFor({ ...state, mode: "dark" }, false).remap?.dark).toBe(true);
    expect(themePayloadFor({ ...state, mode: "system" }, true).remap?.dark).toBe(true);
    const original = themePayloadFor({ ...state, pageScheme: "original" }, false);
    expect(original.remap).toBeNull();
    expect(original.css).not.toContain("--chimera-paper");
    expect(original.css).toBe(buildThemePayload({ ...defaultSettings.reading, pageScheme: "original" }, { scheme: { id: "nord" } as never, mode: "light" }).css);
  });
  it("iframe 底色跟随书页纸色；书的原样为白纸", () => {
    expect(pageVarsFor({ ...state, pageScheme: "sepia" }, false)["--ch-frame-paper"]).toBe(readingSchemes.sepia.page.paper);
    expect(pageVarsFor({ ...state, pageScheme: "black" }, false)["--ch-frame-scheme"]).toBe("dark");
    expect(pageVarsFor({ ...state, pageScheme: "original" }, true)["--ch-frame-paper"]).toBe("#ffffff");
  });
});

describe("目录同步（C8）", () => {
  const model = buildTree([
    { id: 0, parent_id: null, title: "A", path: "/Dir/Page.htm", fragment: null, href: null },
    { id: 1, parent_id: 0, title: "A2", path: "/Dir/Page.htm", fragment: "two", href: null },
    { id: 2, parent_id: null, title: "lower", path: "/dir/page.htm", fragment: null, href: null },
    { id: 3, parent_id: null, title: "hash", path: "/a#b.htm", fragment: null, href: null },
  ]);
  it("按条目身份精确匹配，不折叠大小写；锚点优先", () => {
    expect(tocNodeFor(model, "/Dir/Page.htm", null)).toBe(0);
    expect(tocNodeFor(model, "/Dir/Page.htm", "two")).toBe(1);
    expect(tocNodeFor(model, "/Dir/Page.htm", "none")).toBe(0);
    expect(tocNodeFor(model, "/dir/page.htm", "two")).toBe(2);
    expect(tocNodeFor(model, "/DIR/PAGE.htm", null)).toBeNull();
  });
  it("滚动到带锚点的标题时，按同页位置与标题结构同步目录", () => {
    const path = "/Dir/Page.htm";
    const css = "body>h2:nth-of-type(2)";
    const tab = makeTab({ kind: "page", title: "", session: "S", bookId: BOOK, path, fragment: "one",
      headings: [{ text: "Heading", level: 2, locator: { path, css, fragment: "two" } }],
      position: { book: BOOK, path, css, progress: 0.1 } });
    expect(currentFragment(tab)).toBe("two");
    expect(currentFragment({ ...tab, position: { ...tab.position!, path: "/other.htm" } })).toBe("one");
    expect(currentFragment({ ...tab, position: { book: BOOK, path, progress: 0 } })).toBeNull();
  });
  it("Locator 写法的 %23 还原为条目中的 #", () => {
    expect(tocNodeFor(model, "/a%23b.htm", null)).toBe(3);
  });
});

describe("页内查找（F6）", () => {
  let sent: HostToContent[];
  beforeEach(() => {
    sent = [];
    useTabs.setState({ tabs: [], activeId: null });
    closeFind();
    useTabs.getState().add(makeTab({ id: "t1", kind: "page", bookId: BOOK, session: "S1", title: "A", ready: true }));
    useTabs.getState().add(makeTab({ id: "t2", kind: "page", bookId: BOOK, session: "S2", title: "B", ready: true }), { activate: false });
    const conn = { isReady: true, isClosed: false, send: (m: HostToContent) => (sent.push(m), true), close() {}, invalidate() {} } as unknown as FrameConnection;
    registerConnection("t1", conn);
    registerConnection("t2", { ...conn, send: () => true } as unknown as FrameConnection);
    return watchFindSource();
  });
  const finds = () => sent.filter((m): m is Extract<HostToContent, { type: "find" }> => m.type === "find").map((m) => [m.payload.query, m.payload.direction]);
  it("输入即查，Enter/⌘G 下一个，只接受最近一次请求的结果", () => {
    openFind("t1");
    setFindQuery("brass", 0);
    findStep("t1", "next");
    findStep("t1", "prev");
    expect(finds()).toEqual([["brass", "next"], ["brass", "next"], ["brass", "prev"]]);
    const last = sent.at(-1) as Extract<HostToContent, { type: "find" }>;
    onFindResult(tabById("t1")!, { requestId: last.payload.requestId - 1, index: 9, total: 9 });
    expect(useFind.getState().total).toBe(0);
    onFindResult(tabById("t1")!, { requestId: last.payload.requestId, index: 2, total: 3 });
    expect(useFind.getState()).toMatchObject({ index: 2, total: 3, pending: null });
  });
  it("防抖期间丢弃旧查询的响应；新页面就绪后只下发一次", () => {
    vi.useFakeTimers();
    try {
      openFind("t1");
      setFindQuery("old", 0);
      const requestId = useFind.getState().pending!;
      setFindQuery("new");
      onFindResult(tabById("t1")!, { requestId, index: 1, total: 8 });
      expect(useFind.getState().total).toBe(0);
      onFindPageReady(tabById("t1")!);
      vi.runAllTimers();
      expect(finds()).toEqual([["old", "next"], ["new", "next"]]);
    } finally {
      vi.useRealTimers();
    }
  });
  it("显式定位会撤销待发查找，旧响应和关闭查找都不影响新位置与高亮", () => {
    vi.useFakeTimers();
    try {
      const tab = tabById("t1")!;
      openFind(tab.id);
      setFindQuery("first", 0);
      const requestId = useFind.getState().pending!;
      pauseFind(tab);
      onFindResult(tab, { requestId, index: 2, total: 3 });
      expect(useFind.getState()).toMatchObject({ paused: true, pending: null, total: 0 });
      setFindQuery("second");
      pauseFind(tab);
      vi.advanceTimersByTime(500);
      expect(useFind.getState()).toMatchObject({ paused: true, query: "second" });
      closeFind();
      expect(finds()).toEqual([["first", "next"]]);
    } finally {
      vi.useRealTimers();
    }
  });
  it.each([0, 120])("原标签换书同步清空查找，新端口收不到旧查询（防抖 %dms）", (delay) => {
    vi.useFakeTimers();
    try {
      const original = tabById("t1")!;
      openFind("t1");
      setFindQuery("private-query", delay);
      const requestId = useFind.getState().pending;
      expect(finds()).toHaveLength(delay ? 0 : 1);
      useTabs.getState().update("t1", { session: "new", bookId: "b".repeat(64), ready: false });
      expect(useFind.getState()).toMatchObject({ open: false, source: null, query: "", pending: null, index: 0, total: 0 });
      expect(vi.getTimerCount()).toBe(0);
      const received: HostToContent[] = [];
      registerConnection("t1", { isReady: true, send: (m: HostToContent) => (received.push(m), true), close() {} } as unknown as FrameConnection);
      useTabs.getState().update("t1", { ready: true });
      onFindPageReady(tabById("t1")!);
      vi.advanceTimersByTime(500);
      expect(received).toEqual([]);
      openFind("t1");
      setFindQuery("new-query", 0);
      const latest = useFind.getState().pending!;
      onFindResult(original, { requestId: requestId ?? latest, index: 1, total: 3 });
      onFindResult(original, { requestId: latest, index: 1, total: 7 });
      onFindPageReady(original);
      expect(useFind.getState()).toMatchObject({ query: "new-query", pending: latest, total: 0 });
      expect(received).toMatchObject([{ type: "find", payload: { query: "new-query" } }]);
    } finally {
      vi.useRealTimers();
    }
  });
  it.each([{ session: "S3" }, { bookId: "b".repeat(64) }])("会话或书标识单独变化也关闭查找 %j", (change) => {
    openFind("t1");
    setFindQuery("abc", 0);
    useTabs.getState().update("t1", change);
    expect(useFind.getState()).toMatchObject({ open: false, source: null, query: "", pending: null });
  });
  it("关闭时发送空查询清除高亮；切换标签关闭原标签的查找", () => {
    openFind("t1");
    setFindQuery("x", 0);
    useTabs.getState().activate("t2");
    expect(useFind.getState().open).toBe(false);
    expect(finds().at(-1)).toEqual(["", "next"]);
  });
  it("换页后在新页上重新查找；查找条未打开时 ⌘G 先打开", () => {
    findStep("t1", "next");
    expect(useFind.getState()).toMatchObject({ open: true, source: { tabId: "t1", bookId: BOOK, session: "S1" } });
    setFindQuery("y", 0);
    sent.length = 0;
    onFindPageReady(tabById("t1")!);
    expect(finds()).toEqual([["y", "next"]]);
    closeFind();
  });
});

describe("阅读位置（F11）", () => {
  let ipc: IpcMock;
  beforeEach(() => {
    resetPositions();
    ipc = installIpc({
      position_set: () => null,
      position_get: (a) => ((a as { book: string }).book === BOOK ? { book: BOOK, path: "/saved.htm", progress: 0.4 } : null),
      library_list: () => ({ schema_version: 1, books: [{ book: BOOK, file: "/b/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: null }] }),
    });
    useLibrary.setState({ books: [], status: "idle" });
  });
  it("节流写入：同一本书只写最后一次", async () => {
    rememberPosition({ book: BOOK, path: "/x.htm", progress: 0.1 });
    rememberPosition({ book: BOOK, path: "/x.htm", progress: 0.2 });
    await flushPositions();
    expect(ipc.calls.filter((c) => c.command === "position_set").map((c) => c.args)).toEqual([{ locator: { book: BOOK, path: "/x.htm", progress: 0.2 } }]);
  });
  it("后台页保留独立快照，关闭时最后一次采集也不覆盖前台的继续阅读位置", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("addEventListener", vi.fn());
    vi.stubGlobal("removeEventListener", vi.fn());
    const front = makeTab({ kind: "page", title: "A", session: "front", bookId: BOOK, path: "/a.htm", ready: true });
    const back = makeTab({ kind: "page", title: "B", session: "back", bookId: BOOK, path: "/b.htm", ready: true });
    useTabs.setState({ tabs: [front, back], activeId: front.id });
    ipc.handlers.close_session = () => null;
    registerConnection(back.id, {
      isReady: true, requestPosition: async () => ({ path: "/b.htm", progress: 0.9 }), close() {},
    } as unknown as FrameConnection);
    const off = installReader();
    try {
      recordPosition(front.id, { path: "/a.htm", progress: 0.4 });
      recordPosition(back.id, { path: "/b.htm", progress: 0.8 });
      expect(useTabs.getState().tabs[1]?.position?.progress).toBe(0.8);
      await closeTab(back.id);
      expect(ipc.calls.filter((c) => c.command === "position_set").map((c) => c.args))
        .toEqual([{ locator: { book: BOOK, path: "/a.htm", progress: 0.4 } }]);
    } finally {
      off();
      vi.unstubAllGlobals();
      vi.useRealTimers();
    }
  });
  it("尚未写入的位置优先，位置只按宿主确认的 BookId 读取", async () => {
    rememberPosition({ book: BOOK, path: "/pending.htm", progress: 0.7 });
    expect((await savedPosition(BOOK))?.path).toBe("/pending.htm");
    resetPositions();
    expect((await savedPosition(BOOK))?.path).toBe("/saved.htm");
    expect(await savedPosition("b".repeat(64))).toBeNull();
    expect(ipc.calls.map(c => c.command)).toEqual(["position_get", "position_get"]);
  });
});

describe("标签恢复（F11）", () => {
  it("区分空查询与无查询，保留原始转义，过滤片段、超长和非字符串参数", () => {
    const queries = ["", "x=%23&x=+&k=?", "x=#bad", "bad\n", "a".repeat(16384), 42];
    const tabs = queries.map((query) => ({ kind: "page", file: "/a.chm", book: BOOK, locator: { book: BOOK, path: "/x.htm" }, query }));
    const saved = parseSettings({ "session.tabs": { tabs, active: 0 } }).sessionTabs!;
    expect(saved.tabs.map((t) => t.query)).toEqual(["", "x=%23&x=+&k=?", undefined, undefined, undefined, undefined]);
  });
  it("快照保留空查询，拒绝把会话凭证作为查询参数保存", () => {
    const base = "chm://localhost/" + BOOK + "/TOKEN/";
    const tab = makeTab({ kind: "page", session: "TOKEN", bookId: BOOK, title: "x", path: "/p.htm", docUrl: base + "p.htm?" });
    useTabs.getState().add(tab);
    expect(snapshotTabs().tabs[0]?.query).toBe("");
    for (const value of ["TOKEN", "%54OKEN"]) {
      useTabs.getState().update(tab.id, { docUrl: base + "p.htm?id=" + value });
      expect(snapshotTabs().tabs[0]).not.toHaveProperty("query");
    }
  });
  it.each([true, false])("失效位置回退时保留原书身份，拒绝错误会话，文件替换 %s", async (replaced) => {
    const file = "/b/a.chm";
    const book = replaced ? "b".repeat(64) : BOOK;
    const locator = { book: BOOK, path: "/old.htm" };
    // 保存位置已失效，但书库中原书仍可见，允许校验同一 ID 的默认页回退。
    const visible = useLibrary.getState().books;
    useSettings.setState({ sessionTabs: { active: 0, tabs: [{ file, book: BOOK, kind: "page", locator, query: "old=1" }] } });
    const ipc = installIpc({
      open_book: (args) => {
        if ((args as { locator?: unknown }).locator) throw { code: "not_found" };
        return { info: { book, file, title: "New" }, session: "new", content_base: "chm://localhost/new/", url: "chm://localhost/new/new.htm", locator: null };
      },
      book_toc: () => ({ book, nodes: [] }),
      library_list: () => ({ books: visible }),
    });
    expect(await restoreTabs()).toBe(replaced ? 0 : 1);
    expect(ipc.calls.filter((c) => c.command === "open_book").map((c) => c.args)).toEqual([
      { path: file, locator, expectedBook: BOOK }, { path: file, expectedBook: BOOK },
    ]);
    if (replaced) {
      expect(useTabs.getState().tabs).toHaveLength(0);
      expect(ipc.calls).toContainEqual({ command: "close_session", args: { session: "new" } });
      return;
    }
    expect(useTabs.getState().tabs[0]).toMatchObject({ bookId: book, pendingReveal: null, url: "chm://localhost/new/new.htm" });
  });
  beforeEach(() => {
    useTabs.setState({ tabs: [], activeId: null });
    useBooks.setState({ sessions: {}, data: {} });
    useLibrary.setState({ books: [{ book: BOOK, file: "/b/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: null }], status: "ready" });
  });
  it("快照只含文件、BookId 与 Locator，不含会话凭证；位置不属于当前页时退回路径", () => {
    useTabs.getState().add(makeTab({ kind: "page", session: "S1", bookId: BOOK, title: "x", url: "chm://x/TOKEN/p.htm", path: "/p.htm", position: { book: BOOK, path: "/p.htm", css: "body>p", progress: 0.5 } }));
    const second = makeTab({ kind: "page", session: "S2", bookId: BOOK, title: "y", url: "chm://x/TOKEN2/q.htm", path: "/q.htm", fragment: "f", position: { book: BOOK, path: "/old.htm", progress: 0.9 } });
    useTabs.getState().add(second);
    useTabs.getState().add(makeTab({ kind: "home", session: "S3", bookId: BOOK, title: "home" }), { activate: false });
    useTabs.getState().add(makeTab({ kind: "page", session: "S4", bookId: "b".repeat(64), title: "unknown" }), { activate: false });
    const snap = snapshotTabs();
    expect(snap).toEqual({
      tabs: [
        { file: "/b/a.chm", book: BOOK, kind: "page", locator: { book: BOOK, path: "/p.htm", css: "body>p", progress: 0.5 } },
        { file: "/b/a.chm", book: BOOK, kind: "page", locator: { book: BOOK, path: "/q.htm", fragment: "f" } },
        { file: "/b/a.chm", book: BOOK, kind: "home", locator: null },
      ],
      active: 1,
    });
    expect(JSON.stringify(snap)).not.toContain("TOKEN");
  });
});

describe("旧设置迁移", () => {
  it("备注经 bookmark_update 写入，书签已不存在的丢弃；展开状态与已保存的取并集；旧键清空", async () => {
    const saved: Record<string, number[]> = { [BOOK]: [7] };
    const ipc = installIpc({
      bookmark_update: (a) => {
        if ((a as { id: number }).id === 2) throw { code: "not_found" };
        if ((a as { id: number }).id === 3) throw { code: "storage" };
        return null;
      },
      toc_expansion_get: (a) => saved[(a as { book: string }).book] ?? [],
      toc_expansion_set: (a) => {
        saved[(a as { book: string }).book] = (a as { ids: number[] }).ids;
        return null;
      },
      settings_merge: () => null,
    });
    const result = await migrateLegacySettings({
      "bookmarks.notes": { "1": " 备注 ", "2": "gone", "3": "retry", x: "bad" },
      "toc.expanded": { [BOOK]: [3, 7, -1], short: [1] },
    });
    expect(result).toEqual({ notes: 1, books: 1 });
    expect(ipc.calls.find((c) => c.command === "bookmark_update")?.args).toEqual({ id: 1, patch: { note: "备注" } });
    expect(saved[BOOK]).toEqual([3, 7]);
    const { flushSettings } = await import("../state/settings");
    await flushSettings();
    const patch = ipc.calls.filter((c) => c.command === "settings_merge").pop()?.args as { patch: Record<string, unknown> };
    expect(patch.patch).toEqual({ "bookmarks.notes": { "3": "retry" }, "toc.expanded": null });
  });
});

describe("v1 导入引导", () => {
  it("刷新导入偏好后仍标记引导完成", async () => {
    installIpc({
      import_v1: () => ({ books: 0, bookmarks: 0, positions: 0, settings: true, skipped: [] }),
      settings_get: () => ({ language: "en", fontSize: 19 }),
      settings_merge: () => null,
      library_list: () => ({ books: [] }),
    });
    await runV1Import();
    expect(useSettings.getState()).toMatchObject({ v1Import: "done", language: "en", reading: { fontSize: 19 } });
    expect(maybePromptV1Import(true)).toBe(false);
  });
  beforeEach(() => {
    useSettings.setState({ v1Import: null });
    useV1Import.setState({ open: false, phase: "ask", report: null, error: null, firstRun: false });
    useLibrary.setState({ books: [], status: "ready" });
  });
  it("首次启动、书库为空且是 macOS 时询问；已决定或非 macOS 时不问", () => {
    expect(maybePromptV1Import(false)).toBe(false);
    expect(maybePromptV1Import(true)).toBe(true);
    useV1Import.setState({ open: false });
    useSettings.setState({ v1Import: "dismissed" });
    expect(maybePromptV1Import(true)).toBe(false);
  });
  it("暂不导入记为 dismissed；导入成功记为 done 并刷新书库与书签；没有 v1 数据时说明", async () => {
    const ipc = installIpc({
      import_v1: () => ({ books: 1, bookmarks: 2, positions: 3, settings: false, skipped: [] }),
      library_list: () => ({ schema_version: 1, books: [] }),
      settings_merge: () => null,
    });
    maybePromptV1Import(true);
    closeV1Import();
    expect(useSettings.getState().v1Import).toBe("dismissed");
    await runV1Import();
    expect(useV1Import.getState()).toMatchObject({ phase: "done", report: { books: 1 } });
    expect(useSettings.getState().v1Import).toBe("done");
    expect(ipc.calls.map((c) => c.command)).toContain("library_list");
    ipc.handlers.import_v1 = () => {
      throw { code: "not_found" };
    };
    await runV1Import();
    expect(useV1Import.getState().phase).toBe("missing");
    await flush();
  });
});
