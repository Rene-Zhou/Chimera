import { describe, expect, it } from "vitest";
import { contentShortcut } from "./keys";
import { createRateLimiter } from "./rateLimit";

const key = (k: string, m: Partial<{ meta: boolean; ctrl: boolean; shift: boolean; alt: boolean }> = {}) => ({ key: k, meta: false, ctrl: false, shift: false, alt: false, ...m });

describe("contentShortcut 白名单", () => {
  it("macOS 以 ⌘ 为主修饰键", () => {
    expect(contentShortcut(key("k", { meta: true }), true)).toBe("palette.open");
    expect(contentShortcut(key("[", { meta: true }), true)).toBe("history.back");
    expect(contentShortcut(key("ArrowRight", { alt: true }), true)).toBe("history.forward");
    expect(contentShortcut(key("G", { meta: true, shift: true }), true)).toBe("find.prev");
    expect(contentShortcut(key("w", { meta: true }), true)).toBe("tab.close");
    expect(contentShortcut(key("k", { ctrl: true }), true)).toBeNull();
  });
  it("Windows/Linux 以 Ctrl 为主修饰键", () => {
    expect(contentShortcut(key("t", { ctrl: true }), false)).toBe("tab.new");
    expect(contentShortcut(key("t", { meta: true }), false)).toBeNull();
  });
  it("白名单之外一律忽略", () => {
    for (const p of [key("q", { meta: true }), key("o", { meta: true }), key(",", { meta: true }), key("d", { meta: true }), key("b", { meta: true }), key("k"), key("k", { meta: true, ctrl: true }), key("ArrowLeft", { alt: true, meta: true })]) {
      expect(contentShortcut(p, true), JSON.stringify(p)).toBeNull();
    }
  });
});

describe("createRateLimiter", () => {
  it("容量用完后按速率补充", () => {
    const l = createRateLimiter(2, 1);
    expect([l.take(0), l.take(1), l.take(2)]).toEqual([true, true, false]);
    expect(l.take(500)).toBe(false);
    expect(l.take(1100)).toBe(true);
    expect(l.take(1200)).toBe(false);
  });
});
