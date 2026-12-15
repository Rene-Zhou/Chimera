import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { systemBack } from "../app/back";
import { isDesktopMac, isMobilePlatform, runtimePlatform } from "../lib/platform";
import { buildTree } from "../lib/sitemap";
import { historyFor, resetHistories } from "../reader/history";
import { neighbors, readingOrder } from "../reader/sequence";
import { useV1Import } from "../reader/v1Import";
import { prepareFramesForRemount } from "../state/actions";
import { useBooks } from "../state/books";
import { useLayout } from "../state/layout";
import { useLibrary } from "../state/library";
import { mergeRecent, placeRecent, RECENT_MAX, resetRecent, touchRecent, type RecentPage } from "../state/recent";
import { clearResults, runSearch, useSearch, watchSearchContext } from "../state/search";
import { parseRecentPages } from "../state/settings";
import { nextShell, useShell } from "../state/shell";
import { makeTab, useTabs } from "../state/tabs";
import { useUi } from "../state/ui";
import { installIpc } from "../test/ipc";
import { handlePhoneCrossBook, openBookHome } from "./flows";
import { backDecision, captureOrigin, contextBase, entry, inReaderContext, navUp, openSheet, push, readerIndex, resetPhoneNav, resetStack, topScreen, usePhoneNav } from "./nav";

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

    expect(backDecision({ stack: withReader, sheet: { kind: "reading" }, trail: [] }, true, true)).toBe("sheet");
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, true, true)).toBe("history");
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, false, true)).toBe("trail");
    expect(backDecision({ stack: withReader, sheet: null, trail: [] }, false, false)).toBe("pop");
    // 盖在阅读页上的整页直接回上一层，不退阅读历史
    expect(backDecision({ stack: overReader, sheet: null, trail: [] }, true, true)).toBe("pop");
    // 书库首页交给系统
    expect(backDecision({ stack: libOnly, sheet: null, trail: [] }, false, false)).toBe("exit");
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
    useTabs.setState({ tabs: [], activeId: null });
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
});
