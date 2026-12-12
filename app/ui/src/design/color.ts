/**
 * 颜色计算：解析、WCAG 2.x 对比度、OKLab/OKLCH 换算、混色，以及“沿明度轴调整到目标对比度”。
 *
 * 配色方案（schemes.ts）的预置取值校验和用户自定义推导都基于这里的函数。
 * 只处理 sRGB；输入格式限定为 `#rgb`、`#rrggbb` 与 `rgb(r g b / a)`（a 为 0–1 的小数），
 * 这也是令牌文件里出现的全部写法。
 */

/** sRGB 颜色，r/g/b 为 0–255，a 为 0–1。 */
export interface Rgba {
  r: number;
  g: number;
  b: number;
  a: number;
}

/** OKLCH：l 0–1，c ≥ 0，h 为角度（0–360）。 */
export interface Oklch {
  l: number;
  c: number;
  h: number;
}

const HEX_RE = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i;
const RGB_RE =
  /^rgba?\(\s*(\d{1,3})[\s,]+(\d{1,3})[\s,]+(\d{1,3})\s*(?:[/,]\s*(\d*\.?\d+)\s*)?\)$/i;

/** 是否为 `#rrggbb`（小写或大写）。自定义方案与 bridge 的 `ContentRemap` 只接受这种写法。 */
export function isHex6(value: string): boolean {
  return /^#[0-9a-f]{6}$/i.test(value);
}

/** 解析颜色字符串；格式不支持时抛出 `RangeError`。 */
export function parseColor(input: string): Rgba {
  const s = input.trim();
  const hex = HEX_RE.exec(s);
  if (hex) {
    let h = hex[1] ?? "";
    if (h.length === 3) h = [...h].map((ch) => ch + ch).join("");
    return {
      r: parseInt(h.slice(0, 2), 16),
      g: parseInt(h.slice(2, 4), 16),
      b: parseInt(h.slice(4, 6), 16),
      a: 1,
    };
  }
  const m = RGB_RE.exec(s);
  if (m) {
    const [r, g, b] = [m[1], m[2], m[3]].map((x) => Number(x));
    const a = m[4] === undefined ? 1 : Number(m[4]);
    if ([r, g, b].every((x) => x !== undefined && x <= 255) && a >= 0 && a <= 1) {
      return { r: r ?? 0, g: g ?? 0, b: b ?? 0, a };
    }
  }
  throw new RangeError(`不支持的颜色值：${input}`);
}

const clamp255 = (x: number) => Math.min(255, Math.max(0, Math.round(x)));

/** 格式化为 `#rrggbb`（忽略透明度）。 */
export function toHex(c: Rgba): string {
  return (
    "#" +
    [c.r, c.g, c.b]
      .map((x) => clamp255(x).toString(16).padStart(2, "0"))
      .join("")
  );
}

/** 格式化为 `rgb(r g b / a)`，用于半透明令牌。 */
export function withAlpha(color: string, alpha: number): string {
  const c = parseColor(color);
  const a = Math.round(alpha * 1000) / 1000;
  return `rgb(${clamp255(c.r)} ${clamp255(c.g)} ${clamp255(c.b)} / ${a})`;
}

/** 把半透明前景合成到不透明背景上，得到实际看到的颜色。 */
export function composite(fg: string, bg: string): string {
  const f = parseColor(fg);
  const b = parseColor(bg);
  return toHex({
    r: f.r * f.a + b.r * (1 - f.a),
    g: f.g * f.a + b.g * (1 - f.a),
    b: f.b * f.a + b.b * (1 - f.a),
    a: 1,
  });
}

const toLinear = (v: number) => {
  const x = v / 255;
  return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
};
const fromLinear = (x: number) =>
  255 * (x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055);

/** WCAG 2.x 相对亮度（0–1）。半透明颜色按不透明处理，需要时先用 {@link composite}。 */
export function relativeLuminance(color: string): number {
  const c = parseColor(color);
  return 0.2126 * toLinear(c.r) + 0.7152 * toLinear(c.g) + 0.0722 * toLinear(c.b);
}

/**
 * WCAG 2.x 对比度（1–21）。`fg` 半透明时先合成到 `bg` 上；`bg` 必须不透明。
 */
export function contrastRatio(fg: string, bg: string): number {
  const f = parseColor(fg).a < 1 ? composite(fg, bg) : fg;
  const l1 = relativeLuminance(f);
  const l2 = relativeLuminance(bg);
  const [hi, lo] = l1 > l2 ? [l1, l2] : [l2, l1];
  return (hi + 0.05) / (lo + 0.05);
}

/** 对比度保留两位小数，便于在界面和文档中显示（向下取整，避免把 4.499 显示成 4.5）。 */
export function formatRatio(ratio: number): string {
  return `${(Math.floor(ratio * 100) / 100).toFixed(2)}:1`;
}

// ── OKLab / OKLCH（Björn Ottosson, 2020） ─────────────────────────────

function rgbToOklab(c: Rgba): [number, number, number] {
  const r = toLinear(c.r);
  const g = toLinear(c.g);
  const b = toLinear(c.b);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

/** OKLab → 线性 sRGB（可能超出 0–1，即超出色域）。 */
function oklabToLinear(L: number, a: number, b: number): [number, number, number] {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
}

export function toOklch(color: string): Oklch {
  const [L, a, b] = rgbToOklab(parseColor(color));
  const c = Math.hypot(a, b);
  let h = (Math.atan2(b, a) * 180) / Math.PI;
  if (h < 0) h += 360;
  return { l: L, c, h };
}

const inGamut = (lin: [number, number, number]) => lin.every((x) => x >= -1e-4 && x <= 1 + 1e-4);

/** OKLCH → `#rrggbb`。超出 sRGB 色域时保持明度与色相、降低彩度直到落入色域。 */
export function fromOklch({ l, c, h }: Oklch): string {
  const L = Math.min(1, Math.max(0, l));
  const rad = (h * Math.PI) / 180;
  const at = (chroma: number) => oklabToLinear(L, chroma * Math.cos(rad), chroma * Math.sin(rad));
  let lin = at(c);
  if (!inGamut(lin)) {
    let lo = 0;
    let hi = c;
    for (let i = 0; i < 24; i += 1) {
      const mid = (lo + hi) / 2;
      if (inGamut(at(mid))) lo = mid;
      else hi = mid;
    }
    lin = at(lo);
  }
  const [r, g, b] = lin.map((x) => fromLinear(Math.min(1, Math.max(0, x))));
  return toHex({ r: r ?? 0, g: g ?? 0, b: b ?? 0, a: 1 });
}

/** 在 OKLab 中按比例混合两色（t=0 得到 a，t=1 得到 b），结果为 `#rrggbb`。 */
export function mix(a: string, b: string, t: number): string {
  const [l1, a1, b1] = rgbToOklab(parseColor(a));
  const [l2, a2, b2] = rgbToOklab(parseColor(b));
  const lin = oklabToLinear(l1 + (l2 - l1) * t, a1 + (a2 - a1) * t, b1 + (b2 - b1) * t);
  const [r, g, bl] = lin.map((x) => fromLinear(Math.min(1, Math.max(0, x))));
  return toHex({ r: r ?? 0, g: g ?? 0, b: bl ?? 0, a: 1 });
}

/** 在 OKLCH 中把明度加减 `delta`（-1–1），保持色相。 */
export function shiftLightness(color: string, delta: number): string {
  const o = toOklch(color);
  return fromOklch({ ...o, l: o.l + delta });
}

/** OKLab 欧氏距离（ΔE_ok）。约 0.02 以下肉眼几乎分辨不出。 */
export function deltaE(a: string, b: string): number {
  const [l1, a1, b1] = rgbToOklab(parseColor(a));
  const [l2, a2, b2] = rgbToOklab(parseColor(b));
  return Math.hypot(l1 - l2, a1 - a2, b1 - b2);
}

/** 最小对比度：`color` 对 `against` 中每个背景的对比度取最小值。 */
export function minContrast(color: string, against: readonly string[]): number {
  return Math.min(...against.map((bg) => contrastRatio(color, bg)));
}

/**
 * 沿 OKLCH 明度轴调整 `color`，使它对 `against` 中**每个**背景的对比度都 ≥ `target`，
 * 色相不变、彩度只在超出色域时降低。已达标时原样返回（规范化为小写 `#rrggbb`）。
 *
 * 方向：背景整体偏亮时把颜色压暗，偏暗时提亮（按 `against` 的平均亮度判断）。
 * 用二分法找**离原色最近**的达标明度；该方向走到头（纯黑/纯白）仍不达标时，返回走到头的颜色，
 * 调用方应再用 {@link minContrast} 判断是否真的达标。
 */
export function ensureContrast(color: string, against: readonly string[], target: number): string {
  const start = toHex(parseColor(color));
  if (minContrast(start, against) >= target) return start;
  const avgLum = against.reduce((s, bg) => s + relativeLuminance(bg), 0) / against.length;
  const darken = avgLum > 0.18;
  const o = toOklch(start);
  const end = darken ? 0 : 1;
  const at = (t: number) => fromOklch({ ...o, l: o.l + (end - o.l) * t });
  if (minContrast(at(1), against) < target) return at(1);
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 28; i += 1) {
    const mid = (lo + hi) / 2;
    if (minContrast(at(mid), against) >= target) hi = mid;
    else lo = mid;
  }
  return at(hi);
}

/** 从候选色里挑一个对 `bg` 对比度最高的（用于“强调色上的文字”这类场景）。 */
export function bestOn(bg: string, candidates: readonly string[]): string {
  let best = candidates[0] ?? "#000000";
  let bestRatio = 0;
  for (const c of candidates) {
    const r = contrastRatio(c, bg);
    if (r > bestRatio) {
      best = c;
      bestRatio = r;
    }
  }
  return best;
}
