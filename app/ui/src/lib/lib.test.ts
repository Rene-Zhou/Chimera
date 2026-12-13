import { describe, expect, it } from "vitest";
import type { SitemapNode } from "../../../ipc/commands";
import { decodeRelativePath, documentKey, encodeBookPath, isSafeBookPath, MAX_LINK_BYTES, pageUrl } from "./paths";
import { formatShortcut, matchShortcut } from "./platform";
import { ancestors, buildIndex, buildTree, canonicalPath, chapterOf, filterRows, nodeForPath, sectionPath, visibleRows } from "./sitemap";

const node = (id: number, parent: number | null, title: string, path: string | null = null, fragment: string | null = null): SitemapNode => ({ id, parent_id: parent, title, path, fragment, href: null });

describe("paths", () => {
  const base = "chm://localhost/b/t/";
  it("按 Rust 的 COMPONENT 编码集编码，保留 /，%23 还原为字面 # 的编码", () => {
    expect(encodeBookPath("/目录/a b(1).htm")).toBe("%E7%9B%AE%E5%BD%95/a%20b%281%29.htm");
    expect(encodeBookPath("/x%23y.htm")).toBe("x%23y.htm");
    expect(pageUrl(base, "/a.htm", "sec 1")).toBe(base + "a.htm#sec%201");
  });
  it("拒绝保留目录、超长路径与超长锚点", () => {
    expect(pageUrl(base, "/_chimera/bridge.js")).toBeNull();
    expect(pageUrl(base, "/_CHIMERA/x.htm")).toBeNull();
    expect(pageUrl(base, "a.htm")).toBeNull();
    expect(pageUrl(base, "/" + "a".repeat(MAX_LINK_BYTES + 1))).toBeNull();
    expect(pageUrl(base, "/" + "a".repeat(MAX_LINK_BYTES))).not.toBeNull();
    expect(pageUrl(base, "/" + "法".repeat(MAX_LINK_BYTES / 9 + 1))).toBeNull();
    expect(pageUrl(base, "/a.htm", "f".repeat(1025))).toBeNull();
    expect(pageUrl(base, "/a.htm", "f".repeat(1024))).not.toBeNull();
  });
  it("无法安全规范化的路径一律拒绝（与 Rust 规范化不一致的写法）", () => {
    for (const rel of ["a%2fb.htm", "a%2Fb.htm", "a%5cb.htm", "a\\b.htm", "a/%2e%2e/b.htm", "a/%2E/b.htm", "a//b.htm", "a/", "", "a%00b.htm", "a%2523b.htm"]) {
      expect(decodeRelativePath(rel), rel).toBeNull();
    }
    for (const p of ["/a\\b.htm", "/a/../b.htm", "/./a.htm", "/a//b.htm", "/a%25b.htm", "/"]) expect(isSafeBookPath(p), p).toBe(false);
    expect(pageUrl(base, "/a/../b.htm")).toBeNull();
    expect(pageUrl(base, "/a%2fb.htm")).toBeNull();
  });
  it("documentKey：路径解码后区分大小写，保留查询参数，去掉锚点", () => {
    expect(documentKey(base + "a%20(1).htm#x", base)).toBe("/a (1).htm");
    expect(documentKey(base + "a%20%281%29.htm", base)).toBe("/a (1).htm");
    expect(documentKey(base + "A.htm", base)).not.toBe(documentKey(base + "a.htm", base));
    expect(documentKey(base + "a.htm?x=1#y", base)).toBe("/a.htm?x=1");
    expect(documentKey("chm://localhost/other/t/a.htm", base)).toBeNull();
  });
  it("decodeRelativePath 与 encodeBookPath 往返", () => {
    for (const p of ["/a/b.htm", "/目录/法术.htm", "/x%23y.htm", "/a b.htm"]) expect(decodeRelativePath(encodeBookPath(p))).toBe(p);
    expect(decodeRelativePath("%E0%A4")).toBeNull();
  });
});

describe("sitemap", () => {
  const nodes = [node(0, null, "序言", "/intro.htm"), node(1, null, "第一章"), node(2, 1, "1.1 角色", "/Ch1/Role.htm"), node(3, 2, "1.1.1 属性", "/ch1/role.htm", "attr"), node(4, 1, "1.2 装备", "/ch1/gear.htm"), node(5, null, "附录", "/app.htm")];
  const m = buildTree(nodes);
  it("建立深度、子树范围与子节点数", () => {
    expect([...m.depth]).toEqual([0, 0, 1, 2, 1, 0]);
    expect([...m.end]).toEqual([1, 5, 4, 4, 5, 6]);
    expect(m.childCount[1]).toBe(2);
    expect(m.roots).toEqual([0, 1, 5]);
  });
  it("可见行随展开状态变化", () => {
    expect(visibleRows(m, new Set())).toEqual([0, 1, 5]);
    expect(visibleRows(m, new Set([1]))).toEqual([0, 1, 2, 4, 5]);
    expect(visibleRows(m, new Set([1, 2]))).toEqual([0, 1, 2, 3, 4, 5]);
    expect(visibleRows(m, new Set([2]))).toEqual([0, 1, 5]);
  });
  it("路径查找精确匹配优先，再大小写不敏感", () => {
    const twin = buildTree([node(0, null, "A", "/Page.htm"), node(1, null, "a", "/page.htm")]);
    expect(nodeForPath(twin, "/page.htm")).toBe(1);
    expect(nodeForPath(twin, "/Page.htm")).toBe(0);
    expect(nodeForPath(twin, "/PAGE.htm")).toBe(0);
    expect(canonicalPath(twin, "/page.htm")).toBe("/page.htm");
  });
  it("路径查找大小写不敏感，锚点优先", () => {
    expect(nodeForPath(m, "/CH1/ROLE.HTM")).toBe(2);
    expect(nodeForPath(m, "/ch1/role.htm", "attr")).toBe(3);
    expect(nodeForPath(m, "/none.htm")).toBeNull();
    expect(canonicalPath(m, "/CH1/role.HTM")).toBe("/Ch1/Role.htm");
    expect(canonicalPath(m, "/missing.htm")).toBe("/missing.htm");
  });
  it("祖先、章节路径与当前章", () => {
    expect(ancestors(m, 3)).toEqual([1, 2]);
    expect(sectionPath(m, 3)).toEqual(["第一章", "1.1 角色", "1.1.1 属性"]);
    expect(chapterOf(m, 3)).toBe(1);
    expect(chapterOf(m, 0)).toBe(0);
  });
  it("筛选保留匹配项与祖先", () => {
    const r = filterRows(m, "属性");
    expect(r.rows).toEqual([1, 2, 3]);
    expect([...r.matches]).toEqual([3]);
    expect(filterRows(m, "  ").rows).toEqual([]);
  });
  it("畸形目录（父节点在后）不抛错", () => {
    const bad = buildTree([node(0, 1, "a"), node(1, null, "b")]);
    expect(bad.roots).toEqual([0, 1]);
  });
  it("8000+ 项的可见行计算足够快", () => {
    const big: SitemapNode[] = [];
    for (let i = 0; i < 9000; i += 1) big.push(node(i, i % 10 === 0 ? null : i - (i % 10), "n" + i, "/p" + i + ".htm"));
    const bm = buildTree(big);
    const t0 = performance.now();
    const rows = visibleRows(bm, new Set(Array.from({ length: 900 }, (_, i) => i * 10)));
    expect(rows.length).toBe(9000);
    expect(performance.now() - t0).toBeLessThan(50);
  });
  it("索引合并同名关键词并按拼音排序", () => {
    const idx = buildTree([node(0, null, "火球", "/a.htm"), node(1, null, "冰锥", "/b.htm"), node(2, null, "火球", "/c.htm"), node(3, 0, "范围", "/d.htm")]);
    const entries = buildIndex(idx, new Intl.Collator("zh-Hans-CN-u-co-pinyin"));
    expect(entries.map((e) => [e.title, e.depth, e.targets])).toEqual([
      ["冰锥", 0, [1]],
      ["火球", 0, [0, 2]],
      ["范围", 1, [3]],
    ]);
  });
});

describe("platform", () => {
  it("快捷键显示", () => {
    expect(formatShortcut({ mod: true, shift: true, key: "f" }, true)).toBe("⌘⇧F");
    expect(formatShortcut({ mod: true, alt: true, key: "b" }, false)).toBe("Ctrl+Alt+B");
    expect(formatShortcut({ mod: true, key: "Enter" }, true)).toBe("⌘↵");
  });
  it("修饰键必须完全一致，⌥ 改变 key 时按物理键位匹配", () => {
    const ev = (key: string, m: Partial<KeyboardEvent> = {}) => ({ key, code: "", metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, ...m }) as KeyboardEvent;
    expect(matchShortcut(ev("k", { metaKey: true }), { mod: true, key: "k" }, true)).toBe(true);
    expect(matchShortcut(ev("k", { metaKey: true, shiftKey: true }), { mod: true, key: "k" }, true)).toBe(false);
    expect(matchShortcut(ev("∫", { metaKey: true, altKey: true, code: "KeyB" }), { mod: true, alt: true, key: "b" }, true)).toBe(true);
    expect(matchShortcut(ev("k", { ctrlKey: true }), { mod: true, key: "k" }, false)).toBe(true);
    expect(matchShortcut(ev("k", { ctrlKey: true }), { mod: true, key: "k" }, true)).toBe(false);
  });
});
