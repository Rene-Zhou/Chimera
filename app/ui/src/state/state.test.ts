import { beforeEach, describe, expect, it } from "vitest";
import { installIpc } from "../test/ipc";
import { computeDocking } from "./layout";
import { groupHits, searchInput } from "./search";
import { defaultSettings, effectiveScheme, parseSettings, SETTING_KEYS } from "./settings";
import { sortLibrary } from "./library";
import { bookmarkForPage } from "./bookmarks";
import type { LibraryBook } from "../ipc/client";

describe("computeDocking（DESIGN §5.1/§5.2）", () => {
  const base = { leftOpen: true, leftWidth: 288, rightWidth: 360, focus: false };
  it("< 840 两侧浮层", () => {
    expect(computeDocking(700, base)).toEqual({ medium: true, leftDock: false, rightDock: false });
  });
  it("文档区 ≥ 560 时问答栏停靠，默认宽度下阈值为 1252", () => {
    expect(computeDocking(1252, base).rightDock).toBe(true);
    expect(computeDocking(1251, base).rightDock).toBe(false);
    expect(computeDocking(1000, { ...base, leftOpen: false }).rightDock).toBe(true);
    expect(computeDocking(1000, base)).toEqual({ medium: false, leftDock: true, rightDock: false });
  });
  it("专注模式不计活动栏", () => {
    expect(computeDocking(1208, { ...base, focus: true }).rightDock).toBe(true);
  });
});

describe("parseSettings", () => {
  it("缺省时返回默认值", () => {
    expect(parseSettings({})).toEqual(defaultSettings);
  });
  it("逐项校验，非法值回退", () => {
    const s = parseSettings({
      [SETTING_KEYS.mode]: "dark",
      [SETTING_KEYS.scheme]: "custom:mine",
      [SETTING_KEYS.customSchemes]: [
        { id: "custom:mine", label: "Mine", base: "github", light: { accent: "#AA0000" } },
        { id: "bad id", label: "x", base: "nord" },
        { id: "custom:x", label: "x", base: "nord", dark: { text: "red" } },
      ],
      [SETTING_KEYS.pageScheme]: "sepia",
      [SETTING_KEYS.reading]: { fontSize: 99, lineHeight: 1.8, font: "comic", width: "wide", refineTypography: false },
      [SETTING_KEYS.language]: "fr",
      [SETTING_KEYS.panels]: { leftOpen: false, leftWidth: 9999, leftView: "search", rightOpen: true, rightWidth: "x" },
      [SETTING_KEYS.zoom]: 9999,
      [SETTING_KEYS.v1Import]: "maybe",
      [SETTING_KEYS.sessionTabs]: {
        tabs: [
          { file: "/b/a.chm", book: "a".repeat(64), kind: "page", locator: { book: "a".repeat(64), path: "/x.htm", progress: 0.5, css: "body>p" } },
          { file: "/b/a.chm", book: "a".repeat(64), kind: "page", locator: { book: "b".repeat(64), path: "/x.htm" } },
          { file: "", book: "a".repeat(64), kind: "page" },
          { file: "/b/c.chm", book: "short", kind: "home" },
          { file: "/b/d.chm", book: "d".repeat(64), kind: "home", locator: { book: "d".repeat(64), path: "/y.htm" } },
        ],
        active: 7,
      },
    });
    expect(s.mode).toBe("dark");
    expect(s.customSchemes).toEqual([{ id: "custom:mine", label: "Mine", base: "github", light: { accent: "#aa0000" } }]);
    expect(s.scheme).toBe("custom:mine");
    expect(s.pageScheme).toBe("sepia");
    expect(s.reading).toEqual({ fontSize: 28, lineHeight: 1.8, font: "book", width: "wide", refineTypography: false });
    expect(s.language).toBe("system");
    expect(s.panels).toEqual({ leftOpen: false, leftWidth: 480, leftView: "search", rightOpen: true, rightWidth: 360 });
    expect(s.zoom).toBe(200);
    expect(s.v1Import).toBeNull();
    expect(s.sessionTabs).toEqual({
      tabs: [
        { file: "/b/a.chm", book: "a".repeat(64), kind: "page", locator: { book: "a".repeat(64), path: "/x.htm", progress: 0.5, css: "body>p" } },
        { file: "/b/a.chm", book: "a".repeat(64), kind: "page", locator: null },
        { file: "/b/d.chm", book: "d".repeat(64), kind: "home", locator: null },
      ],
      active: 2,
    });
  });
  it("引用不存在的方案时回退 Nord；自定义方案可推导", () => {
    expect(parseSettings({ [SETTING_KEYS.scheme]: "custom:gone" }).scheme).toBe("nord");
    const s = parseSettings({ [SETTING_KEYS.scheme]: "custom:mine", [SETTING_KEYS.customSchemes]: [{ id: "custom:mine", label: "M", base: "nord", light: { accent: "#bf616a" } }] });
    expect(effectiveScheme({ ...s, draft: null }).id).toBe("custom:mine");
  });
});

describe("search 辅助", () => {
  it("searchInput 按范围构造契约输入", () => {
    expect(searchInput("  A A ", "chapter", true, { session: "s", chapterNode: 0, countOnly: true })).toEqual({ scope: { type: "session", session: "s", toc_node: 0 }, query: "  A A ", exact: true, limit: 0 });
    expect(searchInput("  ", "book", false, { session: "s", chapterNode: null })).toBeNull();
    expect(searchInput("火球", "book", true, { session: "s", chapterNode: 3 })).toEqual({ scope: { type: "session", session: "s" }, query: "火球", exact: true, limit: 200 });
    expect(searchInput("火球", "chapter", false, { session: "s", chapterNode: 3 })).toEqual({ scope: { type: "session", session: "s", toc_node: 3 }, query: "火球", exact: false, limit: 200 });
    expect(searchInput("火球", "library", false, { session: null, chapterNode: null })).toEqual({ scope: { type: "library" }, query: "火球", exact: false, limit: 200 });
    expect(searchInput("火球", "book", false, { session: null, chapterNode: null })).toBeNull();
  });
  it("groupHits 按父级章节分组并保持首次出现顺序", () => {
    const hits = [{ section_path: ["法术", "火球"] }, { section_path: ["怪物", "龙"] }, { section_path: ["法术", "冰锥"] }, { section_path: ["序言"] }, { section_path: [] }];
    expect(groupHits(hits).map((g) => [g.path, g.hits.length])).toEqual([[["法术"], 2], [["怪物"], 1], [[], 2]]);
  });
});

describe("书库与书签辅助", () => {
  it("最近打开的在前", () => {
    const b = (book: string, last: number | null, added: number): LibraryBook => ({ book, file: book, title: book, size: 0, mtime: 0, added_at: added, last_opened_at: last });
    expect(sortLibrary([b("a", null, 5), b("b", 10, 1), b("c", 20, 1), b("d", null, 9)]).map((x) => x.book)).toEqual(["c", "b", "d", "a"]);
  });
  it("当前页书签按条目身份判断：BookId 与路径都必须完全一致，不折叠大小写", () => {
    const list = [
      { id: 1, title: "x", created_at: 0, locator: { book: "b", path: "/A.htm" } },
      { id: 2, title: "y", created_at: 0, locator: { book: "b", path: "/a.htm" } },
      { id: 3, title: "z", created_at: 0, locator: { book: "other", path: "/c.htm" } },
    ];
    expect(bookmarkForPage(list, "b", "/a.htm")?.id).toBe(2);
    expect(bookmarkForPage(list, "b", "/A.htm")?.id).toBe(1);
    expect(bookmarkForPage(list, "b", "/a.HTM")).toBeNull();
    expect(bookmarkForPage(list, "b", "/c.htm")).toBeNull();
    expect(bookmarkForPage(list, "b", null)).toBeNull();
  });
  it("搜索概况：用 total_pages 展示页数并判断是否截断", async () => {
    const { summarize } = await import("./search");
    const hit = { match_count: 56, matches_total: 3 } as never;
    expect(summarize({ schema_version: 1, unavailable_books: [], groups: [{ book: "b", total_pages: 250, hits: [hit, hit] }] })).toEqual({ matches: 6, shown: 2, pages: 250, truncated: true });
  });
});

describe("ipc 封装", () => {
  beforeEach(() => {
    installIpc({ library_list: () => ({ schema_version: 1, books: [] }) });
  });
  it("invokeCommand 规范化错误", async () => {
    const { invokeCommand, errorCode } = await import("../ipc/client");
    await expect(invokeCommand("library_list")).resolves.toEqual({ schema_version: 1, books: [] });
    const err = await invokeCommand("pick_book").catch((e: unknown) => e);
    expect(errorCode(err)).toBe("internal");
    expect(errorCode(new Error("x"))).toBe("internal");
    expect(errorCode({ code: "not_found" })).toBe("not_found");
  });
});
