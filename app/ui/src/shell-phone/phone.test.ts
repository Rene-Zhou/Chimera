import { beforeEach, describe, expect, it } from "vitest";
import { systemBack } from "../app/back";
import { isDesktopMac, isMobilePlatform, runtimePlatform } from "../lib/platform";
import { buildTree } from "../lib/sitemap";
import { neighbors, readingOrder } from "../reader/sequence";
import { useV1Import } from "../reader/v1Import";
import { useLayout } from "../state/layout";
import { mergeRecent, placeRecent, RECENT_MAX, resetRecent, touchRecent, type RecentPage } from "../state/recent";
import { parseRecentPages } from "../state/settings";
import { nextShell, useShell } from "../state/shell";
import { useUi } from "../state/ui";
import { backDecision, contextBase, entry, inReaderContext, navUp, openSheet, push, readerIndex, resetPhoneNav, resetStack, topScreen, usePhoneNav } from "./nav";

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
