/**
 * 触控板双指横滑翻页（F8）。bridge 的 `swipe` 消息给出累计位移（向左推内容为正，`end` 表示手势结束）：
 * 负值是“后退”（手指向右滑，与 Safari 一致），正值是“前进”。
 *
 * 视觉反馈：文档区边缘的箭头随位移淡入、移动；触控板达到阈值即翻页，触摸屏在松手时确认。
 * 该方向无历史时不显示反馈，也不翻页。
 */
import { create } from "zustand";

/** 触发翻页的累计位移（像素）。 */
export const SWIPE_THRESHOLD = 140;
/** 反馈开始显示的位移，过滤轻微的横向抖动。 */
export const SWIPE_DEADZONE = 12;

export type SwipeDirection = -1 | 1;

export function swipeDirection(deltaX: number): SwipeDirection | null {
  if (Math.abs(deltaX) < SWIPE_DEADZONE) return null;
  return deltaX < 0 ? -1 : 1;
}

/** 0..1 的进度（到阈值为 1）。 */
export function swipeProgress(deltaX: number): number {
  const d = Math.abs(deltaX);
  if (d < SWIPE_DEADZONE) return 0;
  return Math.min(1, (d - SWIPE_DEADZONE) / (SWIPE_THRESHOLD - SWIPE_DEADZONE));
}

export interface SwipeState {
  tabId: string | null;
  direction: SwipeDirection | null;
  progress: number;
  /** 松手时已超过阈值：箭头做一次完成动画后消失。 */
  committed: boolean;
}

export const useSwipe = create<SwipeState>(() => ({ tabId: null, direction: null, progress: 0, committed: false }));

/** 外壳接管正文横滑（手机外壳：右滑等同系统返回，DESIGN §5.3）。返回 true 表示已处理。 */
export type SwipeOverride = (tabId: string, deltaX: number, end: boolean, wheel: boolean) => boolean;

let swipeOverride: SwipeOverride | null = null;

/** 登记或撤销外壳的横滑处理。宽屏外壳不登记，沿用历史前进后退。 */
export function setSwipeOverride(fn: SwipeOverride | null) {
  swipeOverride = fn;
}

export function overrideSwipe(tabId: string, deltaX: number, end: boolean, wheel: boolean): boolean {
  return swipeOverride?.(tabId, deltaX, end, wheel) ?? false;
}

let clearTimer: ReturnType<typeof setTimeout> | null = null;

/**
 * 处理一次手势更新。`canGo` 判断该方向是否有历史；返回手势结束时应翻页的方向（否则 null）。
 */
export function updateSwipe(tabId: string, deltaX: number, end: boolean, canGo: (d: SwipeDirection) => boolean): SwipeDirection | null {
  if (clearTimer) {
    clearTimeout(clearTimer);
    clearTimer = null;
  }
  const dir = swipeDirection(deltaX);
  const allowed = dir !== null && canGo(dir);
  const progress = allowed ? swipeProgress(deltaX) : 0;
  if (!end) {
    useSwipe.setState({ tabId, direction: allowed ? dir : null, progress, committed: false });
    return null;
  }
  const commit = allowed && progress >= 1;
  useSwipe.setState({ tabId, direction: allowed ? dir : null, progress, committed: commit });
  clearTimer = setTimeout(() => useSwipe.setState({ tabId: null, direction: null, progress: 0, committed: false }), commit ? 260 : 120);
  return commit ? dir : null;
}

/**
 * macOS 松手后仍可持续一秒以上的惯性滚动。第一次达到阈值就切换，不等滚轮静止。
 * 滚动可能转交给新 iframe，故在外壳按标签和会话消重。离页若丢失 end，静止后自动解锁。
 */
export function wheelSwipe() {
  let lock: { tabId: string; session: string; last: number } | null = null;
  const process = (tabId: string, session: string, dx: number, end: boolean, canGo: (d: SwipeDirection) => boolean, now: number) => {
    // end 只结束手势。主线程忙时，最后一次事件可能在消重时间窗之后才送达。
    if (end) {
      if (lock?.tabId === tabId && lock.session === session) lock = null;
      else updateSwipe(tabId, 0, true, canGo);
      return null;
    }
    if (lock && lock.tabId === tabId && lock.session === session && now - lock.last < 240) {
      lock.last = now;
      return null;
    }
    lock = null;
    const direction = updateSwipe(tabId, dx, Math.abs(dx) >= SWIPE_THRESHOLD, canGo);
    if (direction) lock = { tabId, session, last: now };
    return direction;
  };
  // 跨文档加载期间可能没有任何 wheel 上报。接管页面也必须抑制同一次滑动的惯性。
  process.ready = (tabId: string, session: string, now: number) => {
    if (lock?.tabId === tabId && lock.session === session) lock.last = now;
  };
  return process;
}
