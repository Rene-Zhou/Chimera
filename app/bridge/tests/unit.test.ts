import { expect, test } from "vitest";
import { isHello } from "../protocol";
import { pagePath, shortcut } from "../src/input";
import { matches, bestQuote } from "../src/search";
import { mapBackground } from "../src/colors";

test("握手版本与 session 长度", () => {
  const hello = { chimera: "hello", v: 1, session: "a".repeat(16) };
  expect(isHello(hello)).toBe(true);
  expect(isHello({ ...hello, v: 2 })).toBe(false);
  expect(isHello({ ...hello, session: "a".repeat(129) })).toBe(false);
});
test("按注入脚本的根路径剥离共享 origin 上的书标识，只解码一次", () => {
  expect(pagePath("/book/%E4%B9%A6/%2520.htm", "/book/_chimera/bridge.js")).toBe("/书/%20.htm");
  expect(pagePath("/book/a%23b.htm", "/_chimera/bridge.js")).toBe("/book/a%23b.htm");
  expect(pagePath("/book/a%2523b.htm", "/_chimera/bridge.js")).toBe("/book/a%2523b.htm");
  expect(pagePath("/book/a%25b.htm", "/_chimera/bridge.js")).toBe("/book/a%b.htm");
  expect(pagePath("/bad%.htm", "/_chimera/bridge.js")).toBe("/bad%.htm");
});
test("查找按字面量匹配，UTF-16 下标不受大小写扩展影响", () => {
  expect(matches("İ🎲a.b A.B aXb", "A.B")).toEqual([{ start: 3, end: 6 }, { start: 7, end: 10 }]);
  expect(matches("重重重", "重重")).toHaveLength(1);
  expect(matches("abc", "")).toEqual([]);
});
test("重复引用用前后文消歧，容忍空白变化", () => {
  const text = "第一处 法术。第二处 法 \n 术！";
  expect(bestQuote(text, { prefix: "第二处", exact: "法术", suffix: "！" })?.start).toBe(text.lastIndexOf("法"));
  expect(bestQuote("abc", { exact: "zzz" })).toBeUndefined();
});
test("白底换纸色、保留透明、深色模式压暗彩色背景", () => {
  const remap = { paper: "#112233", ink: "#ffffff", link: "#eeeeee", dark: true };
  expect(mapBackground("rgb(250, 249, 248)", remap)).toBe(remap.paper);
  expect(mapBackground("rgba(0, 0, 0, 0)", remap)).toBeUndefined();
  expect(mapBackground("rgb(255, 128, 0)", { ...remap, dark: false })).toBeUndefined();
  expect(mapBackground("rgb(255, 128, 0)", remap)).toMatch(/^rgb\(\d\d, \d\d, 0\)$/);
});
test("快捷键白名单排除系统组合及普通输入", () => {
  const key = { key: "f", metaKey: true, ctrlKey: false, altKey: false, shiftKey: false };
  expect(shortcut(key)).toBe(true);
  expect(shortcut({ ...key, key: "q" })).toBe(false);
  expect(shortcut({ ...key, metaKey: false })).toBe(false);
  expect(shortcut({ ...key, altKey: true })).toBe(false);
});

test("特殊符号按字面量查找，命中数封顶", () => {
  for (const query of ["{", "}", "\\", "{2}", "-", "/", "[]"]) {
    expect(matches("前" + query + "后", query)).toEqual([{ start: 1, end: 1 + query.length }]);
  }
  expect(matches("x".repeat(6000), "x")).toHaveLength(5000);
});
