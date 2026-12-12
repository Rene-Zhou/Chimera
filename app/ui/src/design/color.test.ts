import { describe, expect, it } from "vitest";
import {
  composite,
  contrastRatio,
  deltaE,
  ensureContrast,
  formatRatio,
  fromOklch,
  isHex6,
  minContrast,
  mix,
  parseColor,
  relativeLuminance,
  toOklch,
  withAlpha,
} from "./color";

describe("parseColor", () => {
  it("解析 #rgb、#rrggbb 与 rgb(r g b / a)", () => {
    expect(parseColor("#fff")).toEqual({ r: 255, g: 255, b: 255, a: 1 });
    expect(parseColor("#2E3440")).toEqual({ r: 46, g: 52, b: 64, a: 1 });
    expect(parseColor("rgb(94 129 172 / 0.22)")).toEqual({ r: 94, g: 129, b: 172, a: 0.22 });
    expect(parseColor("rgba(1, 2, 3, .5)")).toEqual({ r: 1, g: 2, b: 3, a: 0.5 });
  });

  it("不支持的写法抛出 RangeError", () => {
    for (const bad of ["red", "#12345", "rgb(300 0 0)", "hsl(0 0% 0%)", "#ggg", ""]) {
      expect(() => parseColor(bad)).toThrow(RangeError);
    }
  });

  it("isHex6 只接受六位十六进制", () => {
    expect(isHex6("#a1B2c3")).toBe(true);
    expect(isHex6("#abc")).toBe(false);
    expect(isHex6("a1b2c3")).toBe(false);
  });
});

describe("WCAG 对比度", () => {
  it("黑白为 21:1，同色为 1:1", () => {
    expect(contrastRatio("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrastRatio("#ffffff", "#000000")).toBeCloseTo(21, 5);
    expect(contrastRatio("#5e81ac", "#5e81ac")).toBeCloseTo(1, 5);
  });

  it("与已知参考值一致", () => {
    // #767676 是白底上刚好满足 4.5:1 的灰
    expect(contrastRatio("#767676", "#ffffff")).toBeCloseTo(4.54, 2);
    // Nord 官方：nord0 在 nord6 上
    expect(contrastRatio("#2e3440", "#eceff4")).toBeCloseTo(10.84, 2);
    expect(relativeLuminance("#ffffff")).toBeCloseTo(1, 6);
  });

  it("半透明前景先合成到背景上", () => {
    expect(composite("rgb(0 0 0 / 0.5)", "#ffffff")).toBe("#808080");
    expect(contrastRatio("rgb(0 0 0 / 0)", "#ffffff")).toBeCloseTo(1, 5);
  });

  it("formatRatio 向下取整，不把未达标的值显示成达标", () => {
    expect(formatRatio(4.4999)).toBe("4.49:1");
    expect(formatRatio(7)).toBe("7.00:1");
  });
});

describe("OKLCH 与混色", () => {
  it("往返换算误差在一个色阶以内", () => {
    for (const c of ["#2e3440", "#88c0d0", "#bf616a", "#ebcb8b", "#ffffff", "#000000"]) {
      expect(deltaE(fromOklch(toOklch(c)), c)).toBeLessThan(0.005);
    }
  });

  it("超出色域时降低彩度而不是报错", () => {
    const c = fromOklch({ l: 0.9, c: 0.4, h: 140 });
    expect(isHex6(c)).toBe(true);
  });

  it("mix 的端点等于输入", () => {
    expect(mix("#eceff4", "#5e81ac", 0)).toBe("#eceff4");
    expect(mix("#eceff4", "#5e81ac", 1)).toBe("#5e81ac");
  });

  it("withAlpha 生成 rgb(r g b / a)", () => {
    expect(withAlpha("#5e81ac", 0.22)).toBe("rgb(94 129 172 / 0.22)");
  });
});

describe("ensureContrast", () => {
  it("已达标时原样返回", () => {
    expect(ensureContrast("#2E3440", ["#eceff4"], 7)).toBe("#2e3440");
  });

  it("浅底上压暗、深底上提亮，并且达到目标", () => {
    const onLight = ensureContrast("#5e81ac", ["#eceff4"], 4.5);
    expect(relativeLuminance(onLight)).toBeLessThan(relativeLuminance("#5e81ac"));
    expect(contrastRatio(onLight, "#eceff4")).toBeGreaterThanOrEqual(4.5);

    const onDark = ensureContrast("#5e81ac", ["#2e3440"], 4.5);
    expect(relativeLuminance(onDark)).toBeGreaterThan(relativeLuminance("#5e81ac"));
    expect(contrastRatio(onDark, "#2e3440")).toBeGreaterThanOrEqual(4.5);
  });

  it("同时满足多个背景", () => {
    const bgs = ["#e5e9f0", "#eceff4", "#d4dde9"];
    expect(minContrast(ensureContrast("#88c0d0", bgs, 4.5), bgs)).toBeGreaterThanOrEqual(4.5);
  });

  it("保持色相（只沿明度轴移动）", () => {
    const before = toOklch("#bf616a");
    const after = toOklch(ensureContrast("#bf616a", ["#ffffff"], 7));
    expect(Math.abs(after.h - before.h)).toBeLessThan(3);
  });

  it("目标不可达时返回走到头的颜色（由调用方判断）", () => {
    const c = ensureContrast("#888888", ["#777777"], 10);
    expect(contrastRatio(c, "#777777")).toBeLessThan(10);
  });
});
