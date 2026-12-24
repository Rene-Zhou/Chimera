import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { systemBack } from "../app/back";
import { isDesktopMac, isMobilePlatform, runtimePlatform } from "../lib/platform";
import { buildTree } from "../lib/sitemap";
import { historyFor, resetHistories } from "../reader/history";
import { savedPosition } from "../reader/positions";
import { registerReaderHooks } from "../state/readerHooks";
import { closeFind, openFind, useFind } from "../reader/find";
import { neighbors, readingOrder } from "../reader/sequence";
import { publishSurface } from "../reader/surface";
import { useV1Import } from "../reader/v1Import";
import { prepareFramesForRemount } from "../state/actions";
import { useBooks } from "../state/books";
import { useLayout } from "../state/layout";
import { useLibrary } from "../state/library";
import { liveTabPages, mergeRecent, placeRecent, RECENT_MAX, resetRecent, touchRecent, useRecent, watchRecent, type RecentPage } from "../state/recent";
import { clearResults, runSearch, useSearch, watchSearchContext } from "../state/search";
import { parseRecentPages } from "../state/settings";
import { nextShell, useShell } from "../state/shell";
import { handleKeydown, setShortcutRouter } from "../state/shortcuts";
import { makeTab, useTabs } from "../state/tabs";
import { useUi } from "../state/ui";
import { installIpc } from "../test/ipc";
import { capturePhoneCrossBookGuard, enterPhone, handlePhoneCrossBook, leavePhone, openBookHome, relocateBook, resetPhoneFlows } from "./flows";
import { backDecision, beginReading, canReaderForward, captureOrigin, contextBase, entry, inReaderContext, navUp, openSheet, phoneBack, push, readerIndex, resetPhoneNav, resetStack, topScreen, usePhoneNav } from "./nav";

const BOOK_A = "a".repeat(64);
const BOOK_B = "b".repeat(64);

function makePage(i: number, book = BOOK_A): RecentPage {
  return {
    book,
    path: `/p${i}.htm`,
    query: null,
    title: `Page ${i}`,
    section: ["Ch 1"],
    locator: { book, path: `/p${i}.htm`, progress: i / 20 },
    at: 1000 + i * 100,
  };
}

describe("runtimePlatform / isMobilePlatform / isDesktopMac", () => {
  it("按运行平台识别 iOS、iPadOS、Android 与桌面系统，不按屏幕宽度判断", () => {
    expect(runtimePlatform({ platform: "MacIntel", userAgent: "Mozilla/5.0 Macintosh", maxTouchPoints: 0 })).toBe("mac");
    expect(isDesktopMac({ platform: "MacIntel", userAgent: "Mozilla/5.0 Macintosh", maxTouchPoints: 0 })).toBe(true);
    expect(isMobilePlatform({ platform: "MacIntel", userAgent: "Mozilla/5.0 Macintosh", maxTouchPoints: 0 })).toBe(false);

    // iPadOS WebView 报告 MacIntel 但有多点触控
    const ipad = { platform: "MacIntel", userAgent: "Mozilla/5.0 Macintosh", maxTouchPoints: 5 };
    expect(runtimePlatform(ipad)).toBe("ios");
    expect(isDesktopMac(ipad)).toBe(false);
    expect(isMobilePlatform(ipad)).toBe(true);

    const iphone = { platform: "iPhone", userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0)", maxTouchPoints: 5 };
    expect(runtimePlatform(iphone)).toBe("ios");
    expect(isDesktopMac(iphone)).toBe(false);
    expect(isMobilePlatform(iphone)).toBe(true);

    const androidUa = { platform: "Linux armv8l", userAgent: "Mozilla/5.0 (Linux; Android 14)", maxTouchPoints: 5 };
    expect(runtimePlatform(androidUa)).toBe("android");
    expect(isMobilePlatform(androidUa)).toBe(true);
    expect(isDesktopMac(androidUa)).toBe(false);

    const androidHint = { platform: "Linux armv8l", userAgent: "Mozilla/5.0", maxTouchPoints: 5, userAgentData: { platform: "Android", mobile: true } };
    expect(runtimePlatform(androidHint)).toBe("android");

    const win = { platform: "Win32", userAgent: "Mozilla/5.0 Windows", maxTouchPoints: 10 };
    expect(runtimePlatform(win)).toBe("windows");
    expect(isMobilePlatform(win)).toBe(false);
    expect(isDesktopMac(win)).toBe(false);
  });
});

describe("nextShell（DESIGN §5.1 断点与软键盘冻结）", () => {
  it("宽 < 600 或高 < 480 使用手机外壳", () => {
    expect(nextShell("wide", 599, 900, false, 900)).toBe("phone");
    expect(nextShell("phone", 600, 900, false, 900)).toBe("wide");
    expect(nextShell("wide", 844, 390, false, 800)).toBe("phone");
    expect(nextShell("phone", 640, 480, false, 390)).toBe("wide");
  });

  it("编辑文字时仅高度因软键盘缩小不切换外壳，但宽度跨 600 仍切换", () => {
    expect(nextShell("wide", 1024, 380, true, 768)).toBe("wide");
    expect(nextShell("wide", 500, 380, true, 768)).toBe("phone");
    expect(nextShell("phone", 800, 600, true, 390)).toBe("wide");
  });
});

describe("readingOrder / neighbors（DESIGN §5.3 页末导航顺序）", () => {
  const model = buildTree([
    { id: 0, parent_id: null, title: "Part 1", path: null, query: null, fragment: null, href: null, image_number: null },
    { id: 1, parent_id: 0, title: "Intro", path: "/intro.htm", query: null, fragment: null, href: null, image_number: null },
    { id: 2, parent_id: 0, title: "Intro Anchor", path: "/intro.htm", query: null, fragment: "sec2", href: null, image_number: null },
    { id: 3, parent_id: 0, title: "Rules", path: "/rules.htm", query: null, fragment: null, href: null, image_number: null },
    { id: 4, parent_id: null, title: "Part 2", path: "/part2.htm", query: null, fragment: null, href: null, image_number: null },
    { id: 5, parent_id: 4, title: "Query Variant", path: "/part2.htm", query: "v=2", fragment: null, href: null, image_number: null },
  ]);

  it("先序遍历有页面节点、按文档去重并跨章节连续", () => {
    expect(readingOrder(model)).toEqual([1, 3, 4, 5]);
    expect(neighbors(model, "/intro.htm", null)).toEqual({ index: 0, prev: null, next: 3 });
    expect(neighbors(model, "/rules.htm", null)).toEqual({ index: 1, prev: 1, next: 4 });
    expect(neighbors(model, "/part2.htm", null)).toEqual({ index: 2, prev: 3, next: 5 });
    expect(neighbors(model, "/part2.htm", "v=2")).toEqual({ index: 3, prev: 4, next: null });
    // 未知查询串回退到无查询的同路径条目
    expect(neighbors(model, "/part2.htm", "other=1")).toEqual({ index: 2, prev: 3, next: 5 });
    // 不在目录中的页面
    expect(neighbors(model, "/unlisted.htm", null)).toEqual({ index: null, prev: null, next: null });
  });
});

describe("最近页面（上限 12 页、去重、合并标签、校验）", () => {
  beforeEach(() => resetRecent());

  it("touchRecent 自动置顶、去重并保持上限 12 页", () => {
    let list: RecentPage[] = [];
    for (let i = 1; i <= 15; i += 1) list = touchRecent(list, makePage(i));
    expect(list).toHaveLength(RECENT_MAX);
    expect(RECENT_MAX).toBe(12);
    expect(list[0]!.path).toBe("/p15.htm");
    expect(list[11]!.path).toBe("/p4.htm");
    // 再次访问旧页时去重并移到顶部，缺省元数据保留旧值
    list = touchRecent(list, { book: BOOK_A, path: "/p10.htm", query: null, title: "", section: [], locator: null, at: 9999 });
    expect(list).toHaveLength(12);
    expect(list[0]!.path).toBe("/p10.htm");
    expect(list[0]!.title).toBe("Page 10");
    expect(list[0]!.section).toEqual(["Ch 1"]);
    expect(list[0]!.locator?.progress).toBe(10 / 20);
  });

  it("placeRecent 原地更新位置不改顺序", () => {
    const list = [makePage(1), makePage(2)];
    const updated = placeRecent(list, JSON.stringify([BOOK_A, "/p2.htm", null]), { book: BOOK_A, path: "/p2.htm", progress: 0.9 });
    expect(updated.map((p) => p.path)).toEqual(["/p1.htm", "/p2.htm"]);
    expect(updated[1]!.locator?.progress).toBe(0.9);
  });

  it("mergeRecent 合并标签与记录：当前页在最前，去重，总数不超过 12", () => {
    const records = Array.from({ length: 12 }, (_, i) => makePage(i + 1));
    const tabs = [
      { tabId: "t1", page: makePage(2), activated: 5 },
      { tabId: "t2", page: makePage(99, BOOK_B), activated: 3 },
    ];
    const merged = mergeRecent(records, tabs, "t1");
    expect(merged).toHaveLength(12);
    expect(merged[0]).toMatchObject({ path: "/p2.htm", current: true, tabId: null });
    expect(merged.some((x) => x.tabId === "t2" && x.book === BOOK_B)).toBe(true);
    expect(merged.filter((x) => x.path === "/p2.htm")).toHaveLength(1);
  });

  it("parseRecentPages 丢弃非法项、重复项并截断到 12 条", () => {
    const raw = [
      makePage(1),
      makePage(1), // 重复
      { book: "short", path: "/x.htm", query: null, title: "bad", section: [], locator: null, at: 1 },
      { book: BOOK_A, path: "no-slash.htm", query: null, title: "bad", section: [], locator: null, at: 1 },
      ...Array.from({ length: 15 }, (_, i) => makePage(i + 2)),
    ];
    const parsed = parseRecentPages(raw);
    expect(parsed.length).toBeLessThanOrEqual(12);
    expect(parsed.every((p) => p.book === BOOK_A && p.path.startsWith("/"))).toBe(true);
    expect(new Set(parsed.map((p) => p.path)).size).toBe(parsed.length);
  });
});

describe("手机导航栈与返回规则（DESIGN §5.3）", () => {
  beforeEach(() => {
    resetPhoneNav();
    useUi.setState({ settings: null, palette: false, klink: null, notice: null, toast: null, focusRequest: null });
    useV1Import.setState({ open: false });
    useLayout.setState({ overlay: null, focus: false });
    useShell.setState({ shell: "phone", width: 390, height: 844 });
  });

  it("backDecision 优先级：sheet > history > trail > pop > exit", () => {
    const libOnly = [entry({ kind: "library" })];
    const withReader = [entry({ kind: "library" }), entry({ kind: "book", book: BOOK_A }), entry({ kind: "reader" })];
    const overReader = [...withReader, entry({ kind: "search" })];

    expect(backDecision({ stack: withReader, sheet: { kind: "reading" }, trail: [] }, true, true, true)).toBe("sheet");
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, true, true, true)).toBe("find");
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, true, true, false)).toBe("history");
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, false, true, false)).toBe("trail");
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, false, false, false)).toBe("pop");
    // 刚从问答点引用进来：页内查找之后、阅读历史之前，先回到对话
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, true, true, true, true)).toBe("find");
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, true, true, false, true)).toBe("chat");
    expect(backDecision({ stack: overReader, sheet: null, trail: [] }, true, true, false, true)).toBe("pop");
    // 盖在阅读页上的整页直接回上一层，不绕过顶层关底下的页内查找
    expect(backDecision({ stack: overReader, sheet: null, trail: [] }, true, true, true)).toBe("pop");
    // 书库首页交给系统
    expect(backDecision({ stack: libOnly, sheet: null, trail: [] }, false, false, false)).toBe("exit");
  });

  it("阅读页在栈中最多出现一次；离开阅读页清空上下文；contextBase 换会话归零", () => {
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_A }, { kind: "reader" }], [{ tabId: "t1", session: "s1", base: 3 }]);
    push({ kind: "search" });
    expect(inReaderContext(usePhoneNav.getState().stack)).toBe(true);
    push({ kind: "reader" });
    expect(usePhoneNav.getState().stack.filter((e) => e.screen.kind === "reader")).toHaveLength(1);
    expect(topScreen(usePhoneNav.getState().stack).kind).toBe("reader");
    expect(navUp()).toBe(true);
    expect(readerIndex(usePhoneNav.getState().stack)).toBe(-1);
    expect(usePhoneNav.getState().trail).toEqual([]);

    expect(contextBase({ tabId: "t1", session: "s1", base: 3 }, { id: "t1", session: "s1" })).toBe(3);
    expect(contextBase({ tabId: "t1", session: "s1", base: 3 }, { id: "t1", session: "s2" })).toBe(0);
    expect(contextBase({ tabId: "t1", session: "s1", base: 3 }, { id: "t2", session: "s1" })).toBeNull();
  });

  it("systemBack 优先关闭全局弹层，再交由当前外壳处理", () => {
    openSheet({ kind: "quick" });
    useUi.setState({ palette: true, settings: "general" });
    expect(systemBack()).toBe(true);
    expect(useUi.getState().palette).toBe(false);
    expect(systemBack()).toBe(true);
    expect(useUi.getState().settings).toBeNull();
    expect(systemBack()).toBe(true);
    expect(usePhoneNav.getState().sheet).toBeNull();
    expect(systemBack()).toBe(false);

    // 宽屏外壳关闭浮层与专注模式
    useShell.setState({ shell: "wide", width: 760, height: 800 });
    useLayout.setState({ overlay: "left", focus: true });
    expect(systemBack()).toBe(true);
    expect(useLayout.getState().overlay).toBeNull();
    expect(systemBack()).toBe(true);
    expect(useLayout.getState().focus).toBe(false);
    expect(systemBack()).toBe(false);
  });
});

describe("手机核心回归（跨书、上下文同步、异步代次、重挂查询串、全库搜索保护）", () => {
  beforeEach(() => {
    resetPhoneNav();
    resetRecent();
    resetHistories();
    clearResults();
    useBooks.setState({ sessions: {}, data: {} });
    useTabs.setState({ tabs: [], activeId: null, priorReadingId: null });
    useLibrary.setState({ books: [], status: "ready", revision: 0, unavailable: new Set(), picking: false, issue: null });
    useShell.setState({ shell: "phone", width: 390, height: 844 });
  });
  afterEach(() => {
    clearResults();
  });

  it("跨书保留来源独立会话；离开阅读页后迟到的跨书结果释放会话", () => {
    const ipc = installIpc({ close_session: () => null, book_toc: () => ({ schema_version: 1, book: BOOK_B, nodes: [] }) });
    const baseA = `https://chm.test/${BOOK_A}/TA/`;
    const baseB = `https://chm.test/${BOOK_B}/TB/`;
    const tabA = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "Links", url: `${baseA}links.htm`, docUrl: `${baseA}links.htm`, path: "/links.htm", ready: true, nav: 1 });
    useTabs.getState().add(tabA);
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_A }, { kind: "reader" }], [{ tabId: tabA.id, session: "SA", base: 0 }]);

    const openedB = {
      info: { schema_version: 1 as const, book: BOOK_B, file: "/b.chm", title: "Book B", default_topic: "/index.htm", lcid: 1033, encoding: "utf-8", entry_count: 2, keyword_count: 0 },
      session: "SB1",
      content_base: baseB,
      url: `${baseB}chapter.htm`,
      locator: null,
    };
    expect(handlePhoneCrossBook(openedB, tabA)).toBe(true);
    expect(useTabs.getState().tabs).toHaveLength(2);
    expect(useTabs.getState().tabs.some((t) => t.id === tabA.id && t.session === "SA")).toBe(true);
    expect(ipc.calls.filter((c) => c.command === "close_session")).toHaveLength(0);

    // 离开阅读页后迟到的跨书结果：直接关闭目标会话，不新增标签。
    navUp();
    const lateB = { ...openedB, session: "SB_LATE" };
    expect(handlePhoneCrossBook(lateB, tabA)).toBe(true);
    expect(useTabs.getState().tabs).toHaveLength(2);
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args)).toEqual([{ session: "SB_LATE" }]);
  });

  it("左上返回归属书籍主页时同步激活该书标签", () => {
    const tabA = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "A", path: "/a.htm", ready: true, nav: 1 });
    const tabB = makeTab({ kind: "page", session: "SB", bookId: BOOK_B, title: "B", path: "/b.htm", ready: true, nav: 1 });
    useTabs.getState().add(tabA);
    useTabs.getState().add(tabB);
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_B }, { kind: "reader" }], [{ tabId: tabB.id, session: "SB", base: 0 }, { tabId: tabA.id, session: "SA", base: 0 }]);
    useTabs.getState().activate(tabA.id);
    expect(useTabs.getState().activeId).toBe(tabA.id);
    navUp();
    expect(topScreen(usePhoneNav.getState().stack)).toEqual({ kind: "book", book: BOOK_B });
    expect(useTabs.getState().activeId).toBe(tabB.id);
  });

  it("预览已有书籍主页后返回书库，随即展开宽屏应仍是上次阅读的书", async () => {
    const a = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "A", ready: true, path: "/a.htm" });
    const b = makeTab({ kind: "page", session: "SB", bookId: BOOK_B, title: "B", ready: true, path: "/b.htm" });
    useTabs.getState().add(a);
    useTabs.getState().add(b);
    await openBookHome({ book: BOOK_A, file: "/a.chm" });
    expect(useTabs.getState().activeId).toBe(a.id);
    expect(navUp()).toBe(true);
    expect(topScreen(usePhoneNav.getState().stack).kind).toBe("library");
    expect(useTabs.getState().activeId).toBe(b.id);
    expect(useTabs.getState().priorReadingId).toBeNull();
  });

  it("异步打开绑定来源栈项与代次：离开 A 主页进入 B 后，A 迟到释放会话不覆盖 B", async () => {
    let startedA!: () => void;
    let releaseA!: () => void;
    const onStartA = new Promise<void>((r) => { startedA = r; });
    const gateA = new Promise<void>((r) => { releaseA = r; });
    const bookA = { book: BOOK_A, file: "/a.chm", title: "Book A", size: 1, mtime: 1, added_at: 1, last_opened_at: null };
    const bookB = { book: BOOK_B, file: "/b.chm", title: "Book B", size: 1, mtime: 1, added_at: 2, last_opened_at: null };
    useLibrary.setState({ books: [bookA, bookB], status: "ready" });
    const ipc = installIpc({
      open_book: async (args) => {
        const a = args as { expectedBook?: string; path: string };
        if (a.expectedBook === BOOK_A) {
          startedA();
          await gateA;
        }
        const id = a.expectedBook ?? BOOK_A;
        const session = id === BOOK_A ? "S_A_LATE" : "S_B_OK";
        const base = `https://chm.test/${id}/${session}/`;
        return {
          info: { schema_version: 1, book: id, file: a.path, title: id === BOOK_A ? "Book A" : "Book B", default_topic: "/index.htm", lcid: 1033, encoding: "utf-8", entry_count: 1, keyword_count: 0 },
          session,
          content_base: base,
          url: `${base}index.htm`,
          locator: null,
        };
      },
      position_get: () => null,
      book_toc: () => ({ schema_version: 1, book: BOOK_B, nodes: [] }),
      library_list: () => ({ schema_version: 1, books: [bookA, bookB] }),
      close_session: () => null,
    });

    const pendingA = openBookHome(bookA);
    await onStartA;
    // 在 A 的 open_book 挂起期间返回书库再打开 B。
    navUp();
    await openBookHome(bookB);
    releaseA();
    await pendingA;
    expect(useTabs.getState().tabs.map((t) => t.bookId)).toEqual([BOOK_B]);
    expect(ipc.calls.filter((c) => c.command === "close_session").map((c) => c.args)).toEqual([{ session: "S_A_LATE" }]);

    // 额外验证 captureOrigin 在导航后失效。
    const originCheck = captureOrigin();
    expect(originCheck.valid()).toBe(true);
    navUp();
    expect(originCheck.valid()).toBe(false);
  });

  it.each([
    { name: "无查询", docSuffix: "links.htm", query: null },
    { name: "空查询", docSuffix: "links.htm?", query: "" },
    { name: "转义查询", docSuffix: "links.htm?view=3&source=x%23y", query: "view=3&source=x%23y" },
  ])("prepareFramesForRemount 保留已确认文档地址（$name），不回退到旧 tab.url", ({ docSuffix, query }) => {
    const base = `https://chm.test/${BOOK_A}/SA/`;
    useBooks.getState().addSession({
      info: { schema_version: 1, book: BOOK_A, file: "/a.chm", title: "Book A", default_topic: "/index.htm", lcid: 1033, encoding: "utf-8", entry_count: 1, keyword_count: 0 },
      session: "SA",
      content_base: base,
      url: `${base}index.htm`,
      locator: null,
    });
    const tab = makeTab({
      kind: "page",
      session: "SA",
      bookId: BOOK_A,
      title: "Links",
      url: `${base}links.htm?view=2&source=a%23b#second`,
      docUrl: `${base}${docSuffix}`,
      path: "/links.htm",
      ready: true,
      nav: 2,
      position: { book: BOOK_A, path: "/links.htm", progress: 0.45 },
    });
    useTabs.getState().add(tab);
    historyFor(tab.id, "SA").push("/links.htm", null, query);
    prepareFramesForRemount();
    const updated = useTabs.getState().tabs[0]!;
    expect(updated.url).toBe(`${base}${docSuffix}`);
    expect(updated.docUrl).toBe(`${base}${docSuffix}`);
    expect(updated.pendingReveal).toEqual({ path: "/links.htm", locator: { path: "/links.htm", progress: 0.45 }, highlight: false });
  });

  it("手机外壳已完成的全库搜索允许切到他书标签，但查询变更、书库变化和来源会话关闭仍清空", async () => {
    const tabA = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "A", path: "/a.htm", ready: true, nav: 1 });
    const tabB = makeTab({ kind: "page", session: "SB", bookId: BOOK_B, title: "B", path: "/b.htm", ready: true, nav: 1 });
    useTabs.getState().add(tabA);
    useTabs.getState().add(tabB, { activate: false });
    installIpc({
      search_start: () => "job1",
      search_status: () => ({ state: "finished", result: { schema_version: 1, groups: [], unavailable_books: [] } }),
      search_cancel: () => null,
    });
    useSearch.setState({ query: "q", scope: "library", exact: false, countOnly: false });
    const off = watchSearchContext();
    try {
      await runSearch({ scope: { type: "library", session: "SA" }, query: "q", exact: false, limit: 200 }, BOOK_A);
      expect(useSearch.getState().status).toBe("done");
      // 手机上切前台到 B 查看命中：保留结果
      useTabs.getState().activate(tabB.id);
      expect(useSearch.getState().report).not.toBeNull();
      // 来源 A 会话关闭：立即清空
      useTabs.getState().update(tabA.id, { closing: true });
      expect(useSearch.getState().report).toBeNull();

      // 重跑一次：验证书库变化与查询变更仍清空
      useTabs.getState().update(tabA.id, { closing: false });
      useTabs.getState().activate(tabA.id);
      await runSearch({ scope: { type: "library", session: "SA" }, query: "q", exact: false, limit: 200 }, BOOK_A);
      expect(useSearch.getState().report).not.toBeNull();
      useLibrary.setState((s) => ({ revision: s.revision + 1 }));
      expect(useSearch.getState().report).toBeNull();
    } finally {
      off();
    }
  });

  it("① 新阅读上下文截断旧前进分支，切壳保留完整前进分支", () => {
    const tab = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "A", path: "/a.htm", ready: true, nav: 1 });
    useTabs.getState().add(tab);
    const h = historyFor(tab.id, "SA");
    h.push("/a.htm", null, null);
    h.push("/b.htm", null, null);
    h.go(-1);
    expect(canReaderForward()).toBe(true);
    // 切壳（all = true）保留前进分支
    beginReading(true);
    expect(canReaderForward()).toBe(true);
    // 全新进入阅读页（all = false）截断旧前进分支
    beginReading(false);
    expect(canReaderForward()).toBe(false);
    expect(h.entries.map((e) => e.path)).toEqual(["/a.htm"]);
  });

  it("② 页内查找被目录或底部弹层遮住时，系统返回先关顶层再关查找", () => {
    const tab = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "A", path: "/a.htm", ready: true, nav: 1 });
    useTabs.getState().add(tab);
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_A }, { kind: "reader" }], [{ tabId: tab.id, session: "SA", base: 0 }]);
    openFind(tab.id);
    expect(useFind.getState().open).toBe(true);
    // 底部弹层盖住查找条
    openSheet({ kind: "reading" });
    expect(systemBack()).toBe(true);
    expect(usePhoneNav.getState().sheet).toBeNull();
    expect(useFind.getState().open).toBe(true);
    // 目录页盖住查找条
    push({ kind: "toc", book: BOOK_A, node: null });
    expect(systemBack()).toBe(true);
    expect(topScreen(usePhoneNav.getState().stack).kind).toBe("reader");
    expect(useFind.getState().open).toBe(true);
    // 回到阅读页栈顶后先关查找条
    expect(systemBack()).toBe(true);
    expect(useFind.getState().open).toBe(false);
    closeFind();
  });

  it("③ 手机主页后台预加载的标签不进入最近页面，真正可见阅读后才纳入", () => {
    const win = globalThis as unknown as {
      window?: { addEventListener?: () => void; removeEventListener?: () => void } | undefined;
    };
    const prevWin = win.window;
    win.window = { ...prevWin, addEventListener: () => {}, removeEventListener: () => {} };
    publishSurface({ shell: "phone", visible: false, tabId: null, rect: null });
    const off = watchRecent(() => 2000);
    try {
      const tabA = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "A", path: "/a.htm", ready: true, nav: 1 });
      useTabs.getState().add(tabA);
      // 模拟真正进入阅读页可见
      publishSurface({ shell: "phone", visible: true, tabId: tabA.id, rect: { x: 0, y: 0, width: 390, height: 800 } });
      expect(useRecent.getState().unviewed.has(tabA.id)).toBe(false);
      // 退出阅读页，查看 B 主页在后台预加载 B
      publishSurface({ shell: "phone", visible: false, tabId: null, rect: null });
      const tabB = makeTab({ kind: "page", session: "SB", bookId: BOOK_B, title: "B", path: "/b.htm", ready: true, nav: 1 });
      useTabs.getState().add(tabB);
      expect(useRecent.getState().unviewed.has(tabB.id)).toBe(true);
      const live = liveTabPages(useTabs.getState().tabs, useRecent.getState());
      expect(live.map((x) => x.tabId)).toEqual([tabA.id]);
    } finally {
      off();
      if (prevWin === undefined) {
        delete win.window;
      } else {
        win.window = prevWin;
      }
      publishSurface({ shell: null, visible: false, tabId: null, rect: null });
    }
  });

  it("④ 主页重定位成功后仍在同页按 expectedBook 重试打开，离开则不打开", async () => {
    const bookA = { book: BOOK_A, file: "/old/a.chm", title: "Book A", size: 1, mtime: 1, added_at: 1, last_opened_at: null };
    useLibrary.setState({ books: [bookA], status: "ready", unavailable: new Set([BOOK_A]) });
    const ipc = installIpc({
      pick_book: () => "/moved/a.chm",
      library_add: () => ({ ...bookA, file: "/moved/a.chm" }),
      library_list: () => ({ schema_version: 1, books: [{ ...bookA, file: "/moved/a.chm" }] }),
      position_get: () => null,
      open_book: (args) => {
        const a = args as { path: string; expectedBook?: string };
        const base = `https://chm.test/${BOOK_A}/S_RELOC/`;
        return {
          info: { schema_version: 1, book: a.expectedBook ?? BOOK_A, file: a.path, title: "Book A", default_topic: "/index.htm", lcid: 1033, encoding: "utf-8", entry_count: 1, keyword_count: 0 },
          session: "S_RELOC",
          content_base: base,
          url: `${base}index.htm`,
          locator: null,
        };
      },
      book_toc: () => ({ schema_version: 1, book: BOOK_A, nodes: [] }),
    });
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_A }]);
    await relocateBook(BOOK_A);
    expect(ipc.calls.filter((c) => c.command === "open_book").map((c) => c.args)).toEqual([
      { path: "/moved/a.chm", expectedBook: BOOK_A, recordOpen: false },
    ]);
    expect(useTabs.getState().tabs.map((t) => t.bookId)).toEqual([BOOK_A]);
  });

  it("⑤ 手机 Esc 路由：对话框与非空输入框优先，其余交给手机返回", () => {
    class FakeElement { closest() { return null; } }
    class FakeInput extends FakeElement { value = ""; }
    class FakeTextarea extends FakeElement { value = ""; }
    const g = globalThis as unknown as Record<string, unknown>;
    const saved = { Element: g.Element, HTMLInputElement: g.HTMLInputElement, HTMLTextAreaElement: g.HTMLTextAreaElement };
    g.Element = FakeElement;
    g.HTMLInputElement = FakeInput;
    g.HTMLTextAreaElement = FakeTextarea;
    setShortcutRouter((action) => (action === "escape" ? phoneBack() : false));
    try {
      resetStack([{ kind: "library" }, { kind: "book", book: BOOK_A }]);
      const esc = (target: unknown = null) =>
        ({ key: "Escape", code: "Escape", isComposing: false, metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, target }) as unknown as KeyboardEvent;

      // 全局对话框优先
      useUi.setState({ settings: "general" });
      expect(handleKeydown(esc())).toBe(false);
      useUi.setState({ settings: null });
      useV1Import.setState({ open: true });
      expect(handleKeydown(esc())).toBe(false);
      useV1Import.setState({ open: false });

      // 非空输入框优先
      const input = new FakeInput();
      input.value = "shutter";
      expect(handleKeydown(esc(input))).toBe(false);
      const area = new FakeTextarea();
      area.value = "note";
      expect(handleKeydown(esc(area))).toBe(false);
      // 空输入框交由手机返回
      input.value = "";
      expect(handleKeydown(esc(input))).toBe(true);
      expect(topScreen(usePhoneNav.getState().stack).kind).toBe("library");
    } finally {
      setShortcutRouter(null);
      g.Element = saved.Element;
      g.HTMLInputElement = saved.HTMLInputElement;
      g.HTMLTextAreaElement = saved.HTMLTextAreaElement;
    }
  });

  it("二轮 1：延迟跨书期间退出阅读再重进同一标签，发起期阅读代次校验失效", () => {
    const tabA = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "Links", path: "/links.htm", ready: true, nav: 1 });
    useTabs.getState().add(tabA);
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_A }, { kind: "toc", book: BOOK_A, node: 3 }, { kind: "reader" }]);
    beginReading();
    const valid = capturePhoneCrossBookGuard();
    expect(valid()).toBe(true);
    // 退出阅读至目录 → 主页，再重进阅读页（仍为同一标签 tabA）。
    navUp();
    navUp();
    push({ kind: "reader" });
    beginReading();
    expect(valid()).toBe(false);
  });

  it("二轮 2：手机退至书籍主页后，宽屏在同书同会话导航至新页，折回手机重建阅读栈不复用旧栈", () => {
    resetPhoneFlows();
    const tabA = makeTab({
      kind: "page",
      session: "SA",
      bookId: BOOK_A,
      title: "Signal Station",
      path: "/index.htm",
      docUrl: `https://chm.test/${BOOK_A}/SA/index.htm`,
      ready: true,
      nav: 1,
    });
    useTabs.getState().add(tabA);
    historyFor(tabA.id, "SA").ready("/index.htm", null, null);
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_A }]);
    leavePhone();
    // 宽屏未导航直接折回：保留书籍主页栈。
    enterPhone();
    expect(topScreen(usePhoneNav.getState().stack).kind).toBe("book");
    leavePhone();
    // 宽屏在同书同会话导航到 Beacon：折回手机必须显示新阅读页。
    useTabs.getState().update(tabA.id, {
      nav: 2,
      path: "/beacon.htm",
      docUrl: `https://chm.test/${BOOK_A}/SA/beacon.htm`,
      title: "Beacon",
    });
    historyFor(tabA.id, "SA").push("/beacon.htm", null, null);
    enterPhone();
    expect(topScreen(usePhoneNav.getState().stack).kind).toBe("reader");
    resetPhoneFlows();
  });

  it.each([null, "/index.htm"])("恢复首个文档的 ready 不算导航（初始路径 %s），同文档跳转则算", path => {
    resetPhoneFlows();
    const tab = makeTab({
      kind: "page", session: "SA", bookId: BOOK_A, title: "A", path,
      docUrl: "https://chm.test/index.htm", nav: 1, ready: false,
    });
    useTabs.getState().add(tab);
    resetStack([{ kind: "library" }]);
    leavePhone();
    useTabs.getState().update(tab.id, { ready: true, path: "/index.htm" });
    const history = historyFor(tab.id, tab.session);
    history.ready("/index.htm", null);
    enterPhone();
    expect(topScreen(usePhoneNav.getState().stack).kind).toBe("library");
    leavePhone();
    history.push("/index.htm", null, null, { path: "/index.htm", progress: 0.7 });
    enterPhone();
    expect(topScreen(usePhoneNav.getState().stack).kind).toBe("reader");
    resetPhoneFlows();
  });

  it("二轮 4：退出阅读页时截断残留前进分支，后续经最近页面切回 A 不得恢复旧前进", () => {
    const tabA = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "A", path: "/index.htm", ready: true, nav: 1 });
    const tabB = makeTab({ kind: "page", session: "SB", bookId: BOOK_B, title: "B", path: "/index.htm", ready: true, nav: 1 });
    useTabs.getState().add(tabA);
    useTabs.getState().add(tabB, { activate: false });
    const hA = historyFor(tabA.id, "SA");
    hA.ready("/index.htm", null);
    hA.push("/beacon.htm", null);
    hA.go(-1);
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_A }, { kind: "reader" }]);
    beginReading(true);
    expect(canReaderForward()).toBe(true);
    // 离开阅读页回到书籍主页：旧前进分支立刻截断。
    navUp();
    expect(hA.canGo(1)).toBe(false);
    // 进入 B 阅读再切回 A：A 前进仍禁用。
    useTabs.getState().activate(tabB.id);
    push({ kind: "reader" });
    beginReading();
    useTabs.getState().activate(tabA.id);
    expect(canReaderForward()).toBe(false);
  });

  it("WP4.2c：主页预载与默认页重试均保留 expectedBook 与 recordOpen:false，并按实际会话标记预载", async () => {
    const base = `https://chm.test/${BOOK_B}/SP1/`;
    const openCalls: unknown[] = [];
    installIpc({
      position_get: () => ({ book: BOOK_B, path: "/stale.htm", progress: 0.5 }),
      open_book: (args) => {
        openCalls.push(args);
        const a = args as { locator?: { path: string } };
        if (a.locator?.path === "/stale.htm") throw { code: "not_found" };
        return {
          info: { schema_version: 1, book: BOOK_B, file: "/b.chm", title: "Book B", default_topic: "/index.htm", lcid: 1033, encoding: "utf-8", entry_count: 1, keyword_count: 0 },
          session: "SP1",
          content_base: base,
          url: `${base}index.htm`,
          locator: null,
        };
      },
      book_toc: () => ({ schema_version: 1, book: BOOK_B, nodes: [] }),
      library_list: () => ({ schema_version: 1, books: [{ book: BOOK_B, file: "/b.chm", title: "Book B", size: 1, mtime: 1, added_at: 1, last_opened_at: null }] }),
    });
    useLibrary.setState({
      books: [{ book: BOOK_B, file: "/b.chm", title: "Book B", size: 1, mtime: 1, added_at: 1, last_opened_at: null }],
      status: "ready",
    });
    const seenPreviewOnAdd: Array<string | null> = [];
    const offHooks = registerReaderHooks({ resolveOpenLocator: savedPosition });
    const off = useTabs.subscribe((s, prev) => {
      if (s.tabs.length > prev.tabs.length) {
        const added = s.tabs[s.tabs.length - 1]!;
        seenPreviewOnAdd.push(added.previewSession);
      }
    });
    try {
      await openBookHome({ book: BOOK_B, file: "/b.chm" });
    } finally {
      off();
      offHooks();
    }
    expect(openCalls).toEqual([
      { path: "/b.chm", expectedBook: BOOK_B, recordOpen: false, locator: { book: BOOK_B, path: "/stale.htm", progress: 0.5 } },
      { path: "/b.chm", expectedBook: BOOK_B, recordOpen: false },
    ]);
    expect(seenPreviewOnAdd).toEqual(["SP1"]);
    expect(useTabs.getState().tabs[0]?.previewSession).toBe("SP1");
  });

  it("三轮 2：跨书连续系统返回裁掉 trail 后退出阅读，仍清空全程参与过标签的旧前进，不误清未参与标签", () => {
    const BOOK_C = "c".repeat(64);
    const tabA = makeTab({ kind: "page", session: "SA", bookId: BOOK_A, title: "A", path: "/index.htm", ready: true, nav: 1 });
    const tabB = makeTab({ kind: "page", session: "SB", bookId: BOOK_B, title: "B", path: "/index.htm", ready: true, nav: 1 });
    const tabC = makeTab({ kind: "page", session: "SC", bookId: BOOK_C, title: "C", path: "/index.htm", ready: true, nav: 1 });
    useTabs.getState().add(tabA);
    useTabs.getState().add(tabB);
    useTabs.getState().add(tabC, { activate: false });
    // 未参与本次阅读的 tabC 保留自己的前进历史。
    const hC = historyFor(tabC.id, "SC");
    hC.ready("/index.htm", null);
    hC.push("/c2.htm", null);
    hC.go(-1);
    const hB = historyFor(tabB.id, "SB");
    hB.ready("/index.htm", null);
    const hA = historyFor(tabA.id, "SA");
    hA.ready("/index.htm", null);
    // 从 B 进入阅读，再切到 A 导航 Beacon 后退回 A 首页，再系统返回裁掉 trail 回到 B。
    resetStack([{ kind: "library" }, { kind: "book", book: BOOK_B }, { kind: "reader" }]);
    beginReading();
    useTabs.getState().activate(tabA.id);
    usePhoneNav.setState((s) => ({
      trail: [...s.trail, { tabId: tabA.id, session: "SA", base: 0 }],
      visited: [...s.visited, { tabId: tabA.id, session: "SA" }],
    }));
    hA.push("/beacon.htm", null);
    hA.go(-1);
    expect(hA.canGo(1)).toBe(true);
    // 系统返回把 A 从 trail 弹出回到 B（A 留在 visited 中）。
    expect(phoneBack()).toBe(true);
    expect(useTabs.getState().activeId).toBe(tabB.id);
    expect(usePhoneNav.getState().trail.map((x) => x.tabId)).toEqual([tabB.id]);
    // 退出阅读页：A 的旧前进被清空，未参与的 C 保持原样。
    navUp();
    expect(hA.canGo(1)).toBe(false);
    expect(hC.canGo(1)).toBe(true);
  });
});
