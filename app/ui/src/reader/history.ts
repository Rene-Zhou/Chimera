/**
 * 每个标签的后退 / 前进历史（F8，含同文档锚点）。
 *
 * 历史项记录页面路径、锚点与离开时的阅读位置（Locator，C9）：后退时回到离开那一刻的段落，而不只是页首。
 * - 主界面发起的导航经 `beforeNavigate` 入栈（截断前进分支）；历史自身发起的导航带移动方向，只移动指针。
 * - 书页自己换了文档（脚本导航、`openDefaultPage` 等不经过 `beforeNavigate` 的情况）：`ready` 的路径
 *   与当前项对不上时补一项。
 * - 标签换书（会话变化）时历史清空：历史项只在同一本书、同一会话内有效。
 *
 * 纯数据结构 {@link TabHistory} 便于单元测试；模块级的 Map 按标签保存，变化后调用 `notifyReaderChanged()`。
 */
import type { PageLocator } from "../../../bridge/protocol";

export interface HistoryEntry {
  path: string;
  /** Rust 返回的原始查询串。null 与空串是不同的文档。 */
  query: string | null;
  fragment: string | null;
  /** 离开（或最近一次停留）时的阅读位置；没有时按锚点或页首定位。 */
  locator: PageLocator | null;
  /** 由显式同页定位（搜索命中、书签等）建立的语义目标键，用于区分同页不同目标并避免重复同命中入栈。 */
  targetKey?: string | null;
}

/** 显式定位目标的语义去重键（不依赖易变的日常滚动 progress，除非 Locator 仅含 progress）。 */
export function locatorTargetKey(locator: PageLocator | null | undefined): string | null {
  if (!locator) return null;
  const quote = locator.quote ? [locator.quote.prefix ?? "", locator.quote.exact, locator.quote.suffix ?? ""] : null;
  if (locator.fragment || locator.css || quote) {
    return JSON.stringify([locator.path, locator.fragment ?? null, locator.css ?? null, quote]);
  }
  return typeof locator.progress === "number" ? JSON.stringify([locator.path, Math.round(locator.progress * 1000)]) : null;
}

/** 历史项上限：超过时丢弃最早的项。 */
export const HISTORY_LIMIT = 200;

export class TabHistory {
  entries: HistoryEntry[] = [];
  index = -1;
  /** 正在离开的历史项（跨文档导航时，导航前取回的位置属于它）。 */
  leaving: number | null = null;

  constructor(readonly session: string) {}

  get current(): HistoryEntry | null {
    return this.entries[this.index] ?? null;
  }

  canGo(direction: -1 | 1): boolean {
    const i = this.index + direction;
    return i >= 0 && i < this.entries.length;
  }

  /**
   * 新导航：截断前进分支并入栈。
   * 普通同页导航（无显式 reveal）与当前项路径、查询串、锚点一致时不重复入栈；
   * 显式定位跳转（搜索命中、书签等）指向同页不同目标 Locator 时建一项历史，重复同一命中不重复入栈。
   */
  push(path: string, fragment: string | null, query: string | null = null, reveal: PageLocator | null = null) {
    const targetKey = locatorTargetKey(reveal);
    const cur = this.current;
    if (cur && cur.path === path && cur.query === query && cur.fragment === fragment) {
      if (!targetKey || cur.targetKey === targetKey || (cur.targetKey == null && locatorTargetKey(cur.locator) === targetKey)) return;
    }
    this.leaving = this.index >= 0 ? this.index : null;
    this.entries = this.entries.slice(0, this.index + 1);
    this.entries.push({ path, query, fragment, locator: reveal, targetKey });
    if (this.entries.length > HISTORY_LIMIT) {
      const drop = this.entries.length - HISTORY_LIMIT;
      this.entries = this.entries.slice(drop);
      if (this.leaving !== null) this.leaving = this.leaving - drop >= 0 ? this.leaving - drop : null;
    }
    this.index = this.entries.length - 1;
  }

  /** 移动指针（历史自身发起的导航），返回目标项。 */
  go(direction: -1 | 1): HistoryEntry | null {
    if (!this.canGo(direction)) return null;
    this.leaving = this.index;
    this.index += direction;
    return this.current;
  }

  /** 截断前进分支（开启新的阅读上下文时隔离旧的前进历史）。返回是否有变化。 */
  truncateForward(): boolean {
    if (this.index < 0 || this.index >= this.entries.length - 1) return false;
    this.entries = this.entries.slice(0, this.index + 1);
    return true;
  }

  /**
   * 记录阅读位置：属于当前项时写入当前项；属于正在离开的项（跨文档导航前取回的位置）时写入那一项。
   * 当前项与离开项路径相同（同文档锚点跳转）时写入当前项。
   */
  recordPosition(locator: PageLocator) {
    const cur = this.current;
    if (cur && cur.path === locator.path) {
      cur.locator = locator;
      return;
    }
    const left = this.leaving !== null ? this.entries[this.leaving] : undefined;
    if (left && left.path === locator.path) left.locator = locator;
  }

  /**
   * 书页 ready：当前项路径对不上（书页自己导航）时入栈一项。路径按条目身份精确比较。
   * 返回 true 表示历史有变化。
   */
  ready(path: string, fragment: string | null, query: string | null = null): boolean {
    this.leaving = null;
    const cur = this.current;
    if (cur && cur.path === path && cur.query === query) return false;
    this.push(path, fragment, query);
    this.leaving = null;
    return true;
  }
}

const histories = new Map<string, TabHistory>();

/** 标签的历史；会话变化（换书）时重建。 */
export function historyFor(tabId: string, session: string): TabHistory {
  let h = histories.get(tabId);
  if (!h || h.session !== session) {
    h = new TabHistory(session);
    histories.set(tabId, h);
  }
  return h;
}

export function peekHistory(tabId: string): TabHistory | null {
  return histories.get(tabId) ?? null;
}

/** 清理已关闭标签的历史。 */
export function pruneHistories(live: ReadonlySet<string>) {
  for (const id of histories.keys()) if (!live.has(id)) histories.delete(id);
}

/** 测试用：清空全部历史。 */
export function resetHistories() {
  histories.clear();
}
