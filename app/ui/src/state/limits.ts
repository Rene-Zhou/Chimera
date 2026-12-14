/**
 * 内容消息的限流（protocol.ts：对 navigate 做频率限制，防止页面脚本刷出大量标签或确认框）。
 * 每个标签各有预算，另有窗口级共享预算：多个标签（包括后台标签）累计发起时也会被拦下。
 */
import { createRateLimiter, RATE, type RateLimiter } from "../bridge/rateLimit";

export interface TabLimits {
  navigate: RateLimiter;
  sensitive: RateLimiter;
  state: RateLimiter;
  swipe: RateLimiter;
}

/** 窗口级共享预算：任何标签的 navigate 与敏感动作（新标签、外链、跨书、klink）都要同时通过它。 */
export const WINDOW_RATE = {
  navigate: { capacity: 8, perSecond: 4 },
  sensitive: { capacity: 4, perSecond: 1 },
} as const;

let windowLimits = {
  navigate: createRateLimiter(WINDOW_RATE.navigate.capacity, WINDOW_RATE.navigate.perSecond),
  sensitive: createRateLimiter(WINDOW_RATE.sensitive.capacity, WINDOW_RATE.sensitive.perSecond),
};

const perTab = new Map<string, TabLimits>();

export function limitsFor(tabId: string): TabLimits {
  let l = perTab.get(tabId);
  if (!l) {
    l = {
      navigate: createRateLimiter(RATE.navigate.capacity, RATE.navigate.perSecond),
      sensitive: createRateLimiter(RATE.sensitive.capacity, RATE.sensitive.perSecond),
      // 横滑按帧上报，不能耗尽位置、选区和快捷键的共享预算。
      swipe: createRateLimiter(24, 120),
      state: createRateLimiter(RATE.state.capacity, RATE.state.perSecond),
    };
    perTab.set(tabId, l);
  }
  return l;
}

/** 标签级与窗口级预算都有余量时才放行（两者都扣减；先查标签级，避免一个标签耗尽窗口预算后才被拦）。 */
export function takeNavigate(tabId: string, now: number): boolean {
  return limitsFor(tabId).navigate.take(now) && windowLimits.navigate.take(now);
}

export function takeSensitive(tabId: string, now: number): boolean {
  return limitsFor(tabId).sensitive.take(now) && windowLimits.sensitive.take(now);
}

/** 关闭标签时清理它的限流状态。 */
export function forgetTab(tabId: string) {
  perTab.delete(tabId);
}

export function trackedTabs(): number {
  return perTab.size;
}

/** 仅测试用：重置窗口级预算。 */
export function resetWindowLimits() {
  windowLimits = {
    navigate: createRateLimiter(WINDOW_RATE.navigate.capacity, WINDOW_RATE.navigate.perSecond),
    sensitive: createRateLimiter(WINDOW_RATE.sensitive.capacity, WINDOW_RATE.sensitive.perSecond),
  };
}
