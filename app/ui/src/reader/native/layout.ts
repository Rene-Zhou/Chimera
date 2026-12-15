import type { ReaderLayout, ReaderRect } from "../../../../ipc/mobile-reader";
import { surfaceInteractive, type ReadingSurfaceState } from "../surface";

function valid(r: ReaderRect) {
  return Number.isFinite(r.x + r.width) && Number.isFinite(r.y + r.height) &&
    r.x + r.width > r.x && r.y + r.height > r.y;
}

/** 保留正文完整排版尺寸。只有视口内尚有可显示和命中的部分时才放置。 */
export function measure(s: ReadingSurfaceState, viewport: ReaderRect, visible: boolean): ReaderLayout | null {
  const rect = s.rect;
  if (!surfaceInteractive(s) || !rect || !valid(rect) || !valid(viewport)) return null;
  const left = Math.max(rect.x, viewport.x), top = Math.max(rect.y, viewport.y);
  const right = Math.min(rect.x + rect.width, viewport.x + viewport.width);
  const bottom = Math.min(rect.y + rect.height, viewport.y + viewport.height);
  if (left >= right || top >= bottom) return null;
  const overlays = Object.values(s.overlays);
  if (overlays.length > 16 || overlays.some(o => !valid(o))) return null;
  // 遮挡边界划分出的每个矩形只需检查左上角。
  const xs = [left, ...overlays.map(o => o.x + o.width)];
  const ys = [top, ...overlays.map(o => o.y + o.height)];
  const available = xs.some(x => x >= left && x < right && ys.some(y => y >= top && y < bottom &&
    !overlays.some(o => x >= o.x && x < o.x + o.width && y >= o.y && y < o.y + o.height)));
  return available ? { viewport, rect, overlays, visible } : null;
}

/** 可见视口偏移与阅读矩形共用布局视口坐标。安全区已由外壳计算。 */
export function viewport(): ReaderRect {
  const v = window.visualViewport;
  return { x: v?.offsetLeft ?? 0, y: v?.offsetTop ?? 0, width: v?.width ?? window.innerWidth, height: v?.height ?? window.innerHeight };
}
