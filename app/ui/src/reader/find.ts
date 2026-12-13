/**
 * 页内查找（F6，DESIGN §4.11）：查找条绑定到打开它的标签；经 bridge `find` 下发，`findResult` 回写计数。
 *
 * - 输入即查（短暂防抖），Enter 下一个、Shift+Enter 上一个，⌘G / ⌘⇧G 同样可用；
 * - Esc 或关闭按钮：关闭查找条并清除书页中的高亮（发送空查询）；
 * - 切换标签时关闭（清除原标签的高亮）；同一标签换页后，若查找条仍打开则在新页上重新查找。
 * - 只接受最近一次请求的结果（requestId），过期结果丢弃。
 */
import { create } from "zustand";
import { requestId } from "../bridge/connection";
import { sendToTab } from "../state/actions";
import { notifyReaderChanged } from "../state/readerHooks";

export interface FindState {
  tabId: string | null;
  open: boolean;
  query: string;
  /** 当前项（从 1 开始；0 表示无匹配或尚未查找）。 */
  index: number;
  total: number;
  /** 已发出、尚未返回的请求。 */
  pending: number | null;
  /** 请求聚焦输入框（seq 变化即触发）。 */
  focusSeq: number;
}

export const useFind = create<FindState>(() => ({ tabId: null, open: false, query: "", index: 0, total: 0, pending: null, focusSeq: 0 }));

let typingTimer: ReturnType<typeof setTimeout> | null = null;

function cancelTyping() {
  if (typingTimer) clearTimeout(typingTimer);
  typingTimer = null;
}

/** 发出一次查找；书页未就绪时返回 false。 */
function send(tabId: string, query: string, direction: "next" | "prev"): boolean {
  const id = requestId();
  if (!sendToTab(tabId, { type: "find", payload: { requestId: id, query, direction } })) return false;
  if (query) useFind.setState({ pending: id });
  return true;
}

/** 打开查找条（已打开时聚焦并全选输入框）。 */
export function openFind(tabId: string) {
  const s = useFind.getState();
  if (s.open && s.tabId !== tabId && s.tabId) closeFind();
  const cur = useFind.getState();
  useFind.setState({ tabId, open: true, focusSeq: cur.focusSeq + 1, ...(cur.tabId !== tabId && { query: "", index: 0, total: 0, pending: null }) });
  notifyReaderChanged();
}

/** 关闭查找条并清除高亮。 */
export function closeFind() {
  cancelTyping();
  const s = useFind.getState();
  if (s.tabId) sendToTab(s.tabId, { type: "find", payload: { requestId: requestId(), query: "", direction: "next" } });
  useFind.setState({ open: false, tabId: null, query: "", index: 0, total: 0, pending: null });
  notifyReaderChanged();
}

/** 输入变化：短暂防抖后从第一处开始查找；清空输入时清除高亮。 */
export function setFindQuery(query: string, debounceMs = 120) {
  const s = useFind.getState();
  if (!s.open || !s.tabId) return;
  const tabId = s.tabId;
  useFind.setState({ query, ...(query ? {} : { index: 0, total: 0, pending: null }) });
  cancelTyping();
  const run = () => {
    typingTimer = null;
    const now = useFind.getState();
    if (!now.open || now.tabId !== tabId || now.query !== query) return;
    send(tabId, query, "next");
  };
  if (debounceMs <= 0 || !query) run();
  else typingTimer = setTimeout(run, debounceMs);
}

/** 下一个 / 上一个。查找条未打开时先打开。 */
export function findStep(tabId: string, direction: "next" | "prev") {
  const s = useFind.getState();
  if (!s.open || s.tabId !== tabId) {
    openFind(tabId);
    return;
  }
  if (!s.query) return;
  cancelTyping();
  send(tabId, s.query, direction);
}

/** bridge `findResult`。 */
export function onFindResult(tabId: string, payload: { requestId: number; index: number; total: number }) {
  const s = useFind.getState();
  if (!s.open || s.tabId !== tabId || s.pending !== payload.requestId) return;
  useFind.setState({ index: payload.index, total: payload.total, pending: null });
}

/** 书页 ready：查找条仍打开且有查询时，在新页上重新查找。 */
export function onFindPageReady(tabId: string) {
  const s = useFind.getState();
  if (!s.open || s.tabId !== tabId) return;
  useFind.setState({ index: 0, total: 0, pending: null });
  if (s.query) send(tabId, s.query, "next");
}

/** 激活标签变化：查找条只属于原标签，关闭它。 */
export function onActiveTabChanged(activeId: string | null) {
  const s = useFind.getState();
  if (s.open && s.tabId !== activeId) closeFind();
}
