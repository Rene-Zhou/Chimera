import { describe, expect, it } from "vitest";
import { LIMITS, parseContentMessage, parsePageLocator } from "./validate";

const locator = { path: "/a/b.htm", css: "body>p:nth-of-type(2)", quote: { prefix: "x", exact: "y", suffix: "z" }, progress: 0.5, fragment: "f" };

describe("parseContentMessage", () => {
  it("ready 保留原始查询并拒绝片段、控制字符和超长值", () => {
    const ready = (query: unknown) => parseContentMessage({ type: "ready", payload: { path: "/i.htm", query, title: "", headings: [] } });
    for (const query of [null, "", "a=1&a=%23?b"]) expect(ready(query)).toMatchObject({ payload: { query } });
    for (const query of [[], 1, "q=#raw", "q=\n", "q=hello world", "q".repeat(16384)]) expect(ready(query)).toBeNull();
  });
  it("接受各类合法消息并只复制已知字段", () => {
    const ready = parseContentMessage({ type: "ready", payload: { path: "/i.htm", title: "T", headings: [{ level: 2, text: "h", locator: { path: "/i.htm", css: "body>h2" } }], extra: 1 }, evil: true });
    expect(ready).toEqual({ type: "ready", payload: { path: "/i.htm", title: "T", headings: [{ level: 2, text: "h", locator: { path: "/i.htm", css: "body>h2" } }] } });
    expect(parseContentMessage({ type: "navigate", payload: { href: "chm://x/", newTab: false } })).toEqual({ type: "navigate", payload: { href: "chm://x/", newTab: false } });
    expect(parseContentMessage({ type: "position", payload: { locator } })?.type).toBe("position");
    expect(parseContentMessage({ type: "selection", payload: { text: "", locator: null } })).toEqual({ type: "selection", payload: { text: "", locator: null } });
    expect(parseContentMessage({ type: "revealResult", payload: { requestId: 3, found: true, resolvedBy: "quote" } })?.type).toBe("revealResult");
    expect(parseContentMessage({ type: "findResult", payload: { requestId: 1, index: 0, total: 0 } })?.type).toBe("findResult");
    expect(parseContentMessage({ type: "key", payload: { key: "k", meta: true, ctrl: false, shift: false, alt: false } })?.type).toBe("key");
    expect(parseContentMessage({ type: "swipe", payload: { deltaX: -40, end: true } })?.type).toBe("swipe");
    expect(parseContentMessage({ type: "scroll", payload: { atTop: true, atEnd: false, direction: null } })?.type).toBe("scroll");
  });

  it("丢弃未知类型、缺字段与类型错误", () => {
    for (const bad of [
      null, 1, "ready", [], {}, { type: "ready" }, { type: "nope", payload: {} },
      { type: "ready", payload: { path: "i.htm", title: "", headings: [] } },
      { type: "ready", payload: { path: "/i.htm", title: 1, headings: [] } },
      { type: "ready", payload: { path: "/i.htm", title: "", headings: [{ level: 7, text: "", locator: { path: "/i.htm", css: "body" } }] } },
      { type: "ready", payload: { path: "/i.htm", title: "", headings: [{ level: 1, text: "", locator: { path: "/i.htm" } }] } },
      { type: "navigate", payload: { href: "", newTab: false } },
      { type: "navigate", payload: { href: "x", newTab: "yes" } },
      { type: "position", payload: { locator: { path: "/a", progress: 2 } } },
      { type: "position", payload: { locator: { path: "/a", progress: Number.NaN } } },
      { type: "position", payload: { locator: { path: "/a", book: "f".repeat(64) } } },
      { type: "selection", payload: { text: "x" } },
      { type: "revealResult", payload: { requestId: -1, found: true, resolvedBy: "quote" } },
      { type: "revealResult", payload: { requestId: 1, found: true, resolvedBy: "magic" } },
      { type: "findResult", payload: { requestId: 1, index: 3, total: 2 } },
      { type: "key", payload: { key: "k", meta: 1, ctrl: false, shift: false, alt: false } },
      { type: "swipe", payload: { deltaX: Number.POSITIVE_INFINITY, end: true } },
      { type: "scroll", payload: { atTop: true, atEnd: false, direction: "left" } },
    ]) {
      expect(parseContentMessage(bad), JSON.stringify(bad)).toBeNull();
    }
  });

  it("执行长度上限", () => {
    expect(parseContentMessage({ type: "ready", payload: { path: "/a", title: "t".repeat(LIMITS.title + 1), headings: [] } })).toBeNull();
    expect(parseContentMessage({ type: "navigate", payload: { href: "h".repeat(LIMITS.href + 1), newTab: false } })).toBeNull();
    expect(parseContentMessage({ type: "selection", payload: { text: "s".repeat(LIMITS.selection + 1), locator: null } })).toBeNull();
    expect(parseContentMessage({ type: "key", payload: { key: "k".repeat(LIMITS.key + 1), meta: false, ctrl: false, shift: false, alt: false } })).toBeNull();
    const many = Array.from({ length: LIMITS.headings + 1 }, () => ({ level: 1, text: "", locator: { path: "/a", css: "body" } }));
    expect(parseContentMessage({ type: "ready", payload: { path: "/a", title: "", headings: many } })).toBeNull();
    expect(parsePageLocator({ path: "/a", css: "c".repeat(LIMITS.css + 1) })).toBeNull();
    expect(parsePageLocator({ path: "/a", quote: { exact: "e".repeat(LIMITS.quote + 1) } })).toBeNull();
    expect(parsePageLocator({ path: "/" + "p".repeat(LIMITS.path) })).toBeNull();
  });

  it("路径必须以 / 开头、不含 # 与控制字符", () => {
    expect(parsePageLocator({ path: "/a#b" })).toBeNull();
    expect(parsePageLocator({ path: "/a\u0000" })).toBeNull();
    expect(parsePageLocator({ path: "/a%23b.htm" })).toEqual({ path: "/a%23b.htm" });
    expect(parsePageLocator({ path: "/a", quote: { exact: "" } })).toBeNull();
  });
});
