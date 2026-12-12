import type { ContentRemap } from "../protocol";

function parse(value: string) {
  const channels = /^rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\)$/.exec(value);
  if (!channels) return;
  const [, red, green, blue, alpha = "1"] = channels;
  if (+alpha === 0) return;
  return { rgb: [+red, +green, +blue], alpha: +alpha };
}

function withAlpha(hex: string, alpha: number) {
  return alpha === 1 ? hex : hex + Math.round(alpha * 255).toString(16).padStart(2, "0");
}

/** 近黑文字按原透明度替换。 */
export function mapInk(value: string, theme: ContentRemap) {
  const color = parse(value);
  if (color && Math.max(...color.rgb) <= 55) return withAlpha(theme.ink, color.alpha);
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
