/**
 * 书页缩放（⌘+ / ⌘- / ⌘0，状态栏显示比例）。全局一个比例，持久化到设置 `reading.zoom`（百分比整数）。
 *
 * 只调整正文基准字号，图片、固定宽度与主界面保持原尺寸。关闭优化排版时使用相对字号。
 */

/** 可选的缩放档位（百分比），与浏览器常见档位一致。 */
export const ZOOM_STEPS = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200] as const;
export const ZOOM_DEFAULT = 100;
export const ZOOM_MIN = ZOOM_STEPS[0];
export const ZOOM_MAX = ZOOM_STEPS[ZOOM_STEPS.length - 1]!;

export function clampZoom(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return ZOOM_DEFAULT;
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(value)));
}

/** 下一档（direction 1 放大，-1 缩小）。不在档位上的值先吸附到相邻档位。 */
export function stepZoom(current: number, direction: -1 | 1): number {
  const z = clampZoom(current);
  if (direction > 0) return ZOOM_STEPS.find((s) => s > z) ?? ZOOM_MAX;
  return [...ZOOM_STEPS].reverse().find((s) => s < z) ?? ZOOM_MIN;
}

/** 追加到主题 CSS 的缩放规则；100% 时为空字符串。 */
export function zoomCss(zoom: number, baseSize: number | null): string {
  const z = clampZoom(zoom);
  if (z === ZOOM_DEFAULT) return "";
  const size = baseSize === null ? z + "%" : (Math.round(baseSize * z) / 100) + "px";
  return "body{font-size:" + size + "!important}";
}
