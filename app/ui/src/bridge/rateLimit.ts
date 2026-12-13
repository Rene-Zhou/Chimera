/** 令牌桶：容量 `capacity`，每秒补充 `perSecond` 个。用于限制书页脚本能触发的动作频率。 */
export interface RateLimiter {
  /** 尝试取一个令牌；`now` 为毫秒时间戳。 */
  take(now: number): boolean;
}

export function createRateLimiter(capacity: number, perSecond: number): RateLimiter {
  let tokens = capacity;
  let last = Number.NEGATIVE_INFINITY;
  return {
    take(now) {
      if (last !== Number.NEGATIVE_INFINITY) tokens = Math.min(capacity, tokens + ((now - last) / 1000) * perSecond);
      last = now;
      if (tokens < 1) return false;
      tokens -= 1;
      return true;
    },
  };
}

/** 每个标签的限流策略。 */
export const RATE = {
  /** navigate：允许短时连点，之后每秒 2 次。防止页面脚本刷出大量标签或确认框。 */
  navigate: { capacity: 4, perSecond: 2 },
  /** 在新标签打开、外链、跨书、klink：更严格（仍允许用户正常连续点击几个链接）。 */
  sensitive: { capacity: 4, perSecond: 1 },
  /** position / selection / scroll：bridge 节流 ≥ 400ms 且边沿触发，这里留足余量。 */
  state: { capacity: 20, perSecond: 10 },
} as const;
