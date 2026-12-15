import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { HostToContent } from "../../../bridge/protocol";
import type { FrameConnection } from "../bridge/connection";
import { buildThemePayload, readingSchemes } from "../design";
import { buildTree } from "../lib/sitemap";
import { installIpc, type IpcMock } from "../test/ipc";
import { closeTab, loadIndex, loadToc, recordPosition, registerConnection } from "../state/actions";
import { installReader } from "./index";
import { useBooks } from "../state/books";
import { defaultSettings, parseSettings, SETTING_KEYS, useSettings } from "../state/settings";
import { makeTab, tabById, useTabs } from "../state/tabs";
import { closeFind, findStep, onFindPageReady, onFindResult, openFind, pauseFind, setFindQuery, useFind, watchFindSource } from "./find";
import { HISTORY_LIMIT, TabHistory } from "./history";
import { migrateLegacySettings } from "./migrate";
import { flushPositions, FIRST_READ_RETRY_MS, POSITION_CLOSE_TIMEOUT_MS, rememberPosition, resetPositions, savedPosition } from "./positions";
import { publishSurface } from "./surface";
import { recentItems, resetRecent, watchRecent } from "../state/recent";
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
      publishSurface({ shell: "wide", visible: true, tabId: front.id, rect: null });
      recordPosition(front.id, { path: "/a.htm", progress: 0.4 });
      recordPosition(back.id, { path: "/b.htm", progress: 0.8 });
      expect(useTabs.getState().tabs[1]?.position?.progress).toBe(0.8);
      await closeTab(back.id);
      expect(ipc.calls.filter((c) => c.command === "position_set").map((c) => c.args))
        .toEqual([{ locator: { book: BOOK, path: "/a.htm", progress: 0.4 } }]);
    } finally {
      off();
      publishSurface({ shell: null, visible: false, tabId: null, rect: null });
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

describe("预载会话首次阅读提交（WP4.2c）", () => {
  let off: () => void;
  let sent: HostToContent[];

  function gate() {
    let release!: () => void;
    const wait = new Promise<void>((r) => {
      release = r;
    });
    return { wait, release };
  }

  beforeEach(() => {
    installIpc({});
    vi.stubGlobal("addEventListener", vi.fn());
    vi.stubGlobal("removeEventListener", vi.fn());
    resetPositions();
    resetRecent();
    sent = [];
    useTabs.setState({ tabs: [], activeId: null });
    useBooks.setState({ sessions: {}, data: {} });
    useSettings.setState({ loaded: true, sessionTabs: { tabs: [], active: 0 }, recentPages: [] });
    useLibrary.setState({
      books: [{ book: BOOK, file: "/b/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: null }],
      status: "ready",
    });
    publishSurface({ shell: null, visible: false, tabId: null, rect: null });
    const offReader = installReader();
    const offRecent = watchRecent();
    off = () => {
      offReader();
      offRecent();
    };
  });

  afterEach(() => {
    off();
    vi.unstubAllGlobals();
    resetPositions();
    resetRecent();
    publishSurface({ shell: null, visible: false, tabId: null, rect: null });
    vi.useRealTimers();
  });

  function setupPreviewTab(session = "SP1", pos: { path: string; progress: number } | null = { path: "/p.htm", progress: 0 }) {
    const base = `chm://localhost/${BOOK}/${session}/`;
    useBooks.getState().addSession({
      info: { schema_version: 1, book: BOOK, file: "/b/a.chm", title: "A", default_topic: "/p.htm", lcid: 1033, encoding: "utf-8", entry_count: 1, keyword_count: 0 },
      session,
      content_base: base,
      url: `${base}p.htm`,
      locator: null,
    });
    const tab = makeTab({
      kind: "page",
      session,
      previewSession: session,
      bookId: BOOK,
      title: "Page",
      path: "/p.htm",
      url: `${base}p.htm`,
      docUrl: `${base}p.htm`,
      ready: true,
      position: pos ? { book: BOOK, ...pos } : null,
    });
    useTabs.getState().add(tab);
    const conn = {
      isReady: true,
      isClosed: false,
      currentGeneration: 1,
      send: (m: HostToContent) => (sent.push(m), true),
      requestPosition: () => Promise.resolve(null),
      close() {},
      invalidate() {},
    } as unknown as FrameConnection;
    registerConnection(tab.id, conn);
    return tab;
  }

  function show(tab: { id: string }) {
    useTabs.getState().activate(tab.id);
    publishSurface({ shell: "wide", visible: true, tabId: tab.id, rect: null });
  }

  function writes(handler: (attempt: number) => Promise<void> | void) {
    const calls: { firstReadSession?: string; locator: { progress: number } }[] = [];
    const ipc = installIpc({
      position_set: (args) => {
        calls.push(args as (typeof calls)[number]);
        return handler(calls.length);
      },
      library_list: () => ({ schema_version: 1, books: useLibrary.getState().books }),
      settings_merge: () => null,
      close_session: () => null,
    });
    return {
      calls,
      positions: () => calls.map(c => [c.firstReadSession ?? "plain", c.locator.progress]),
      commands: () => ipc.calls.map(c => c.command).filter(c => c === "position_set" || c === "close_session"),
    };
  }

  it("书库刷新和其他书登记不撤销预载，同址重登记撤销旧回滚定时器，只提交新会话", async () => {
    vi.useFakeTimers();
    const log = writes(n => { if (n === 1) throw { code: "storage" }; });
    const tab = setupPreviewTab("old");
    const library = useLibrary.getState();
    const entry = library.books[0]!;
    await library.refresh();
    library.registered({ ...entry, book: "b".repeat(64), file: "/other.chm" }, true);
    await library.refresh();
    expect(tabById(tab.id)?.previewSession).toBe("old");
    show(tab);
    await vi.advanceTimersByTimeAsync(0);
    library.registered(entry, true);
    expect(tabById(tab.id)).toBeNull();
    await vi.advanceTimersByTimeAsync(2 * FIRST_READ_RETRY_MS);
    expect(log.commands()).toEqual(["position_set", "close_session"]);
    show(setupPreviewTab("new", { path: "/p.htm", progress: 0.7 }));
    await flushPositions();
    expect(log.positions()).toEqual([["old", 0], ["new", 0.7]]);
    expect(snapshotTabs().tabs.map(t => t.locator?.progress)).toEqual([0.7]);
  });

  it("同址登记前发出的首次成功回执不能补写或解除新会话预载", async () => {
    const old = gate();
    const fresh = gate();
    const log = writes(n => n === 1 ? old.wait : fresh.wait);
    const tab = setupPreviewTab("old");
    show(tab);
    recordPosition(tab.id, { path: "/p.htm", progress: 0.6 });
    const library = useLibrary.getState();
    library.registered(library.books[0]!, true);
    const replacement = setupPreviewTab("new", { path: "/p.htm", progress: 0.9 });
    show(replacement);
    old.release();
    await flush();
    expect(tabById(replacement.id)?.previewSession).toBe("new");
    expect(snapshotTabs().tabs).toEqual([]);
    expect(recentItems()).toEqual([]);
    fresh.release();
    await flushPositions();
    expect(log.positions()).toEqual([["old", 0], ["new", 0.9]]);
    expect(snapshotTabs().tabs.map(t => t.locator?.progress)).toEqual([0.9]);
  });

  it("登记已撤销且旧 IPC 超过关闭期限时，新会话可以提交，迟到回执不再改变结果", async () => {
    vi.useFakeTimers();
    const held = gate();
    const log = writes(n => n === 1 ? held.wait : undefined);
    show(setupPreviewTab("old"));
    const library = useLibrary.getState();
    library.registered(library.books[0]!, true);
    show(setupPreviewTab("new", { path: "/p.htm", progress: 0.9 }));
    await vi.advanceTimersByTimeAsync(POSITION_CLOSE_TIMEOUT_MS - 1);
    expect(log.commands()).toEqual(["position_set"]);
    await vi.advanceTimersByTimeAsync(1);
    const beforeRelease = log.commands();
    held.release();
    await vi.advanceTimersByTimeAsync(0);
    expect(beforeRelease).toEqual(["position_set", "close_session", "position_set"]);
    expect(log.positions()).toEqual([["old", 0], ["new", 0.9]]);
    expect(snapshotTabs().tabs.map(t => t.locator?.progress)).toEqual([0.9]);
  });

  it("撤销预载时放弃旧目录和关键词在途结果，保留正式会话发起的读取", async () => {
    const held = gate();
    const load = async (args: unknown) => {
      const session = (args as { session: string }).session;
      if (session !== "new") await held.wait;
      if (session === "old") throw { code: "session_closed" };
      return { schema_version: 1, book: BOOK, nodes: [] };
    };
    installIpc({ book_toc: load, book_index: load, settings_merge: () => null, close_session: () => null });
    const ordinary = makeTab({ kind: "page", bookId: BOOK, session: "live", title: "Live" });
    useTabs.getState().add(ordinary);
    const tab = setupPreviewTab("old");
    const pending = Promise.all([loadToc(tab), loadIndex(ordinary)]);
    const library = useLibrary.getState();
    library.registered(library.books[0]!, true);
    const fresh = setupPreviewTab("new");
    await loadToc(fresh);
    held.release();
    await pending;
    expect(useBooks.getState().data[BOOK]).toMatchObject({ toc: { status: "ready" }, index: { status: "ready" } });
    expect(tabById(ordinary.id)?.session).toBe("live");
  });

  it("书籍主页只切换操作上下文，展开宽屏实际显示后才切换阅读选择", async () => {
    writes(() => {});
    const a = setupPreviewTab("A", { path: "/p.htm", progress: 0.2 });
    show(a);
    await flushPositions();
    const b = setupPreviewTab("B", { path: "/p.htm", progress: 0.7 });
    show(b);
    await flushPositions();
    publishSurface({ shell: "phone", visible: false, tabId: null });
    useTabs.getState().activate(a.id, { contextOnly: true });
    expect(useTabs.getState().activeId).toBe(a.id);
    expect(snapshotTabs().active).toBe(1);
    expect(recentItems()[0]?.locator?.progress).toBe(0.7);
    publishSurface({ shell: "wide", visible: true, tabId: a.id });
    expect(snapshotTabs().active).toBe(0);
    expect(recentItems()[0]?.locator?.progress).toBe(0.2);
    await flushPositions();
  });

  it("同书首次写在途时，已排队的普通位置让位于切回首读标签后的最新位置", async () => {
    const held = gate();
    const log = writes(n => n === 1 ? held.wait : undefined);
    const a = setupPreviewTab("A", { path: "/p.htm", progress: 0.1 });
    show(a);
    const b = makeTab({ kind: "page", title: "B", session: "B", bookId: BOOK, path: "/p.htm", ready: true });
    useTabs.getState().add(b);
    show(b);
    recordPosition(b.id, { path: "/p.htm", progress: 0.4 });
    const flushing = flushPositions();
    show(a);
    recordPosition(a.id, { path: "/p.htm", progress: 0.9 });
    expect(log.positions()).toEqual([["A", 0.1]]);
    held.release();
    await flushing;
    expect(log.positions()).toEqual([["A", 0.1], ["plain", 0.9]]);
  });

  it("两个同书预载各提交一次，旧标签的补写和后台采集不覆盖新标签", async () => {
    const held = gate();
    const log = writes(n => n === 1 ? held.wait : undefined);
    const a = setupPreviewTab("A", { path: "/p.htm", progress: 0.1 });
    show(a);
    recordPosition(a.id, { path: "/p.htm", progress: 0.4 });
    const b = setupPreviewTab("B", { path: "/p.htm", progress: 0.9 });
    show(b);
    recordPosition(a.id, { path: "/p.htm", progress: 0.5 });
    expect(log.calls).toHaveLength(1);
    expect(snapshotTabs().tabs).toEqual([]);
    expect(recentItems()).toEqual([]);
    held.release();
    await flushPositions();
    expect(log.positions()).toEqual([["A", 0.1], ["B", 0.9]]);
    expect(snapshotTabs().tabs.map(t => t.locator?.progress)).toEqual([0.5, 0.9]);
    expect(recentItems()[0]?.locator?.progress).toBe(0.9);
  });

  it("回滚等待期读同书其他标签，旧重试作废，重新阅读原标签仍需首次资格", async () => {
    vi.useFakeTimers();
    const log = writes(n => { if (n === 1) throw { code: "storage" }; });
    const a = setupPreviewTab("A", { path: "/p.htm", progress: 0.1 });
    show(a);
    await vi.advanceTimersByTimeAsync(0);
    show(setupPreviewTab("B", { path: "/p.htm", progress: 0.9 }));
    await vi.advanceTimersByTimeAsync(2000);
    expect(log.positions()).toEqual([["A", 0.1], ["B", 0.9]]);
    expect(tabById(a.id)?.previewSession).toBe("A");
    show(a);
    await flushPositions();
    expect(log.positions().at(-1)).toEqual(["A", 0.1]);
  });

  it.each(["session_closed", "invalid_input", "not_found", "forbidden"])(
    "%s 之后即使本地登记未变，滚动、重新显示和退出也不重发或降级",
    async code => {
      const log = writes(() => { throw { code }; });
      const a = setupPreviewTab();
      show(a);
      await flushPositions();
      recordPosition(a.id, { path: "/p.htm", progress: 0.7 });
      publishSurface({ visible: false, tabId: null });
      show(a);
      await flushPositions(true);
      expect(snapshotTabs().tabs).toEqual([]);
      expect(recentItems()).toEqual([]);
      await closeTab(a.id);
      expect(log.commands()).toEqual(["position_set", "close_session"]);
    },
  );

  it.each(["移出书库", "会话撤销"])("storage 回滚后%s，退出时也不能再试", async reason => {
    const log = writes(() => { throw { code: "storage" }; });
    const a = setupPreviewTab();
    show(a);
    await flushPositions();
    if (reason === "移出书库") useLibrary.setState({ books: [] });
    else useBooks.getState().removeSession(a.session);
    await flushPositions(true);
    await closeTab(a.id);
    expect(log.commands()).toEqual(["position_set", "close_session"]);
  });

  it("持续 storage 回滚最多尝试五次，后续滚动与退出仍排除快照、普通写和最近页面", async () => {
    vi.useFakeTimers();
    const log = writes(() => { throw { code: "storage" }; });
    const a = setupPreviewTab();
    show(a);
    await vi.advanceTimersByTimeAsync(5000);
    recordPosition(a.id, { path: "/p.htm", progress: 0.7 });
    await flushPositions(true);
    expect(log.calls.map(c => c.firstReadSession)).toEqual(Array(5).fill(a.session));
    expect(snapshotTabs().tabs).toEqual([]);
    expect(recentItems()).toEqual([]);
  });

  it("退出提前唤醒回滚重试，未获成功回执前不能发布最新位置或最近页面", async () => {
    const held = gate();
    const log = writes(n => {
      if (n === 1) throw { code: "storage" };
      return held.wait;
    });
    const a = setupPreviewTab();
    show(a);
    await flushPositions();
    recordPosition(a.id, { path: "/p.htm", progress: 0.3 });
    const exiting = flushPositions(true);
    expect(log.positions()).toEqual([["SP1", 0], ["SP1", 0.3]]);
    expect(snapshotTabs().tabs).toEqual([]);
    expect(recentItems()).toEqual([]);
    held.release();
    await exiting;
    expect(snapshotTabs().tabs[0]?.locator?.progress).toBe(0.3);
    expect(recentItems()[0]?.locator?.progress).toBe(0.3);
  });

  it("关闭时首次写回滚，立即用同一会话和更新位置再试一次，连续失败也能关闭", async () => {
    const held = gate();
    const log = writes(async n => {
      if (n === 1) await held.wait;
      throw { code: "storage" };
    });
    const a = setupPreviewTab();
    show(a);
    recordPosition(a.id, { path: "/p.htm", progress: 0.7 });
    const closing = closeTab(a.id);
    await flush();
    held.release();
    await closing;
    expect(log.positions()).toEqual([["SP1", 0], ["SP1", 0.7]]);
    expect(log.commands()).toEqual(["position_set", "position_set", "close_session"]);
    expect(recentItems()).toEqual([]);
  });

  it("关闭等待有上限，迟到的 storage 回执不能再对已关闭会话发起重试", async () => {
    vi.useFakeTimers();
    const held = gate();
    const log = writes(async () => {
      await held.wait;
      throw { code: "storage" };
    });
    const a = setupPreviewTab();
    show(a);
    const closing = closeTab(a.id);
    await vi.advanceTimersByTimeAsync(POSITION_CLOSE_TIMEOUT_MS - 1);
    expect(log.commands()).toEqual(["position_set"]);
    await vi.advanceTimersByTimeAsync(1);
    await closing;
    held.release();
    await vi.advanceTimersByTimeAsync(2000);
    expect(log.commands()).toEqual(["position_set", "close_session"]);
  });

  it("普通写在途时关掉排在后面的首次会话，必须等首次成功及最新补写完成", async () => {
    const ordinary = gate();
    const first = gate();
    const followUp = gate();
    const log = writes(n => [ordinary, first, followUp][n - 1]?.wait);
    rememberPosition({ book: BOOK, path: "/p.htm", progress: 0.1 });
    const flushing = flushPositions();
    const a = setupPreviewTab();
    show(a);
    expect(log.positions()).toEqual([["plain", 0.1]]);
    ordinary.release();
    await flush();
    recordPosition(a.id, { path: "/p.htm", progress: 0.7 });
    const closing = closeTab(a.id);
    first.release();
    await flush();
    expect(log.positions()).toEqual([["plain", 0.1], ["SP1", 0], ["plain", 0.7]]);
    expect(log.commands()).not.toContain("close_session");
    followUp.release();
    await Promise.all([flushing, closing]);
    expect(log.commands().at(-1)).toBe("close_session");
  });

  it("在途期间保留最新位置并禁止同书普通写抢跑；首次成功后刷新书库与快照，随后省略 firstReadSession 补齐最新位置", async () => {
    const hold = gate();
    const posCalls: unknown[] = [];
    const ipc = installIpc({
      position_set: async (args) => {
        posCalls.push(args);
        if ((args as { firstReadSession?: string }).firstReadSession) await hold.wait;
        return null;
      },
      library_list: () => ({
        schema_version: 1,
        books: [{ book: BOOK, file: "/b/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: 1800000010 }],
      }),
      settings_merge: () => null,
    });
    const tab = setupPreviewTab("SP1", { path: "/p.htm", progress: 0 });
    // 预览未可见：无任何写入
    expect(posCalls).toHaveLength(0);
    // 首次正文可见：立即发送带 firstReadSession 的 position_set
    publishSurface({ shell: "phone", visible: true, tabId: tab.id, rect: null });
    expect(posCalls).toEqual([{ locator: { book: BOOK, path: "/p.htm", progress: 0 }, firstReadSession: "SP1" }]);
    // 在途期间：仍是预载态，滚动更新最新位置不重复发 firstReadSession，外部普通 flushPositions 也不得抢跑
    expect(tabById(tab.id)?.previewSession).toBe("SP1");
    recordPosition(tab.id, { path: "/p.htm", progress: 0.4 });
    rememberPosition({ book: BOOK, path: "/p.htm", progress: 0.9 });
    const flushing = flushPositions();
    expect(posCalls).toHaveLength(1);
    // 释放首次提交：先完成首次写，清除预载标记、刷新书库、写快照，再按顺序写普通位置（不含 firstReadSession）
    hold.release();
    await flushing;
    await flush();
    expect(tabById(tab.id)?.previewSession).toBeNull();
    expect(posCalls[0]).toEqual({ locator: { book: BOOK, path: "/p.htm", progress: 0 }, firstReadSession: "SP1" });
    expect(posCalls.slice(1).every((c) => !("firstReadSession" in (c as object)))).toBe(true);
    expect(posCalls.at(-1)).toEqual({ locator: { book: BOOK, path: "/p.htm", progress: 0.9 } });
    expect(ipc.calls.some((c) => c.command === "library_list")).toBe(true);
    expect(ipc.calls.some((c) => c.command === "settings_merge")).toBe(true);
  });

  it("storage 失败保持原 firstReadSession 与最新位置重试，绝不静默降级；成功后仅消费一次", async () => {
    vi.useFakeTimers();
    const posCalls: unknown[] = [];
    let failOnce = true;
    installIpc({
      position_set: (args) => {
        posCalls.push(args);
        if (failOnce) {
          failOnce = false;
          throw { code: "storage" };
        }
        return null;
      },
      library_list: () => ({
        schema_version: 1,
        books: [{ book: BOOK, file: "/b/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: 1800000020 }],
      }),
      settings_merge: () => null,
    });
    const tab = setupPreviewTab("SP2", { path: "/p.htm", progress: 0.1 });
    publishSurface({ shell: "phone", visible: true, tabId: tab.id, rect: null });
    await vi.advanceTimersByTimeAsync(0);
    // 首次因 storage 失败：仍保持预载态，不发普通写降级
    expect(posCalls).toEqual([{ locator: { book: BOOK, path: "/p.htm", progress: 0.1 }, firstReadSession: "SP2" }]);
    expect(tabById(tab.id)?.previewSession).toBe("SP2");
    // 重试前滚动到更新的位置
    recordPosition(tab.id, { path: "/p.htm", progress: 0.55 });
    await vi.advanceTimersByTimeAsync(FIRST_READ_RETRY_MS + 10);
    expect(posCalls).toEqual([
      { locator: { book: BOOK, path: "/p.htm", progress: 0.1 }, firstReadSession: "SP2" },
      { locator: { book: BOOK, path: "/p.htm", progress: 0.55 }, firstReadSession: "SP2" },
    ]);
    expect(tabById(tab.id)?.previewSession).toBeNull();
    // 后续滚动走普通写（无 firstReadSession）
    recordPosition(tab.id, { path: "/p.htm", progress: 0.8 });
    await vi.advanceTimersByTimeAsync(1100);
    expect(posCalls.at(-1)).toEqual({ locator: { book: BOOK, path: "/p.htm", progress: 0.8 } });
  });

  it("归属变化（not_found）停止重试、不降级，也不清除其他会话的预载标记", async () => {
    vi.useFakeTimers();
    const posCalls: unknown[] = [];
    const ipc = installIpc({
      position_set: (args) => {
        posCalls.push(args);
        throw { code: "not_found" };
      },
      library_list: () => ({ schema_version: 1, books: [] }),
      settings_merge: () => null,
    });
    const tab1 = setupPreviewTab("SP3", { path: "/p.htm", progress: 0.1 });
    const tab2 = setupPreviewTab("SP4", { path: "/p.htm", progress: 0.2 });
    useTabs.getState().activate(tab1.id);
    publishSurface({ shell: "phone", visible: true, tabId: tab1.id, rect: null });
    await vi.advanceTimersByTimeAsync(2000);
    // 只发了一次，不重试也不降级为普通 position_set
    expect(posCalls).toEqual([{ locator: { book: BOOK, path: "/p.htm", progress: 0.1 }, firstReadSession: "SP3" }]);
    expect(tabById(tab1.id)?.previewSession).toBe("SP3");
    expect(tabById(tab2.id)?.previewSession).toBe("SP4");
    expect(ipc.calls.some((c) => c.command === "library_list")).toBe(true);
  });

  it("主动 closeTab 必须等待在途首次提交完成后再调用 close_session", async () => {
    const hold = gate();
    const order: string[] = [];
    installIpc({
      position_set: async (args) => {
        order.push(`pos:${(args as { firstReadSession?: string }).firstReadSession ?? "plain"}`);
        if ((args as { firstReadSession?: string }).firstReadSession) await hold.wait;
        return null;
      },
      close_session: (args) => {
        order.push(`close:${(args as { session: string }).session}`);
        return null;
      },
      library_list: () => ({
        schema_version: 1,
        books: [{ book: BOOK, file: "/b/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: 1800000030 }],
      }),
      settings_merge: () => null,
    });
    const tab = setupPreviewTab("SP5", { path: "/p.htm", progress: 0.2 });
    publishSurface({ shell: "wide", visible: true, tabId: tab.id, rect: null });
    const closing = closeTab(tab.id);
    await flush();
    expect(order).toEqual(["pos:SP5"]);
    hold.release();
    await closing;
    expect(order).toEqual(["pos:SP5", "close:SP5"]);
  });

  it("短页尚未上报位置时可见即主动 requestPosition，收到位置后不经节流立即提交首次阅读", async () => {
    const posCalls: unknown[] = [];
    installIpc({
      position_set: (args) => {
        posCalls.push(args);
        return null;
      },
      library_list: () => ({
        schema_version: 1,
        books: [{ book: BOOK, file: "/b/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: 1800000040 }],
      }),
      settings_merge: () => null,
    });
    const tab = setupPreviewTab("SP6", null);
    publishSurface({ shell: "phone", visible: true, tabId: tab.id, rect: null });
    expect(sent.some((m) => m.type === "requestPosition")).toBe(true);
    expect(posCalls).toHaveLength(0);
    recordPosition(tab.id, { path: "/p.htm", progress: 0 });
    await flush();
    expect(posCalls).toEqual([{ locator: { book: BOOK, path: "/p.htm", progress: 0 }, firstReadSession: "SP6" }]);
    expect(tabById(tab.id)?.previewSession).toBeNull();
  });
});
