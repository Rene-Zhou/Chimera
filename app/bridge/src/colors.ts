import type { ContentRemap } from "../protocol";

function parse(value: string) {
  if (value.startsWith("#")) {
    const channel = (i: number) => parseInt(value.slice(i, i + 2), 16);
    return { rgb: [channel(1), channel(3), channel(5)], alpha: value.length === 9 ? channel(7) / 255 : 1 };
  }
  const channels = /^rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\)$/.exec(value);
  if (!channels) return;
  const [, red, green, blue, alpha = "1"] = channels;
  if (+alpha === 0) return;
  return { rgb: [+red, +green, +blue], alpha: +alpha };
}

function withAlpha(hex: string, alpha: number) {
  return alpha === 1 ? hex : hex + Math.round(alpha * 255).toString(16).padStart(2, "0");
}

function blend(rgb: number[], alpha: number, under: number[]) {
  return rgb.map((c, i) => Math.round(c * alpha + under[i] * (1 - alpha)));
}

/** 透明背景沿父链合成，用于判断文字实际对比度。 */
export function surface(value: string, parent: string) {
  const color = parse(value);
  if (!color) return parent;
  if (color.alpha === 1) return value;
  return "rgb(" + blend(color.rgb, color.alpha, parse(parent)!.rgb).join(", ") + ")";
}

function luminance(rgb: number[]) {
  const [r, g, b] = rgb.map(c => c / 255).map(c => c <= .04045 ? c / 12.92 : ((c + .055) / 1.055) ** 2.4);
  return .2126 * r + .7152 * g + .0722 * b;
}

/** 深色纸上等比例混入白色，保留色相并达到至少 4.5:1 的对比度。 */
export function mapInk(value: string, theme: ContentRemap, background = theme.paper) {
  const color = parse(value);
  if (!color) return;
  const base = Math.max(...color.rgb) <= 55 ? withAlpha(theme.ink, color.alpha) : undefined;
  if (!theme.dark) return base;
  const rgb = base ? parse(base)!.rgb : color.rgb;
  const paper = parse(background)!.rgb;
  const goal = 4.5 * (luminance(paper) + .05) - .05;
  if (luminance(blend(rgb, color.alpha, paper)) >= goal) return base;
  // 低透明度使纯白也无法达标时，优先保证可读性。
  const white = [255, 255, 255];
  const alpha = luminance(blend(white, color.alpha, paper)) >= goal ? color.alpha : 1;
  let low = 0, high = 255;
  while (low < high) {
    const mid = (low + high) >>> 1;
    const mixed = blend(white, mid / 255, rgb);
    if (luminance(blend(mixed, alpha, paper)) >= goal) high = mid;
    else low = mid + 1;
  }
  return "rgba(" + blend(white, high / 255, rgb).join(", ") + ", " + alpha + ")";
}

/** 线性缩放三个通道以保留色相，已暗的背景保持原样。 */
export function mapBackground(value: string, theme: ContentRemap) {
  const color = parse(value);
  if (!color) return;
  const { rgb, alpha } = color;
  if (Math.min(...rgb) >= 235) return withAlpha(theme.paper, alpha);
  if (!theme.dark) return;
  const luminance = rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
  const scale = Math.min(1, 52 / Math.max(1, luminance), 140 / Math.max(...rgb));
  if (scale === 1) return;
  const mapped = rgb.map(c => Math.round(c * scale)).join(", ");
  return alpha === 1 ? "rgb(" + mapped + ")" : "rgba(" + mapped + ", " + alpha + ")";
}
