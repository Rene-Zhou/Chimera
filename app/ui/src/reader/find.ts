/**
 * 页内查找（F6）：查询只属于发起它的标签、会话与书。换书时即使复用了标签也要同步取消查找。
 * 同一会话换页时保留查询，等新页面就绪再发。响应必须同时匹配来源与最近的请求号。
 */
import { create } from "zustand";
import { requestId } from "../bridge/connection";
import { sendToTab } from "../state/actions";
import { notifyReaderChanged, type FindResult } from "../state/readerHooks";
import { tabById, useTabs, type Tab } from "../state/tabs";

interface FindSource {
  tabId: string;
  session: string;
  bookId: string;
}

export interface FindState {
  source: FindSource | null;
  open: boolean;
  query: string;
  /** 当前项从 1 开始，0 表示无匹配或尚未查找。 */
  index: number;
  total: number;
  pending: number | null;
  /** 显式跳转优先，保留输入，等待用户再次查找。 */
  paused: boolean;
  /** 每次打开都请求聚焦并全选输入框。 */
  focusSeq: number;
}

const emptyResults = { index: 0, total: 0, pending: null, paused: false };
export const useFind = create<FindState>(() => ({ source: null, open: false, query: "", ...emptyResults, focusSeq: 0 }));

let typingTimer: ReturnType<typeof setTimeout> | null = null;

function cancelTyping() {
  if (typingTimer !== null) clearTimeout(typingTimer);
  typingTimer = null;
}

/** 标签重用时，旧书的查找条、计时器与响应均不可复用。 */
export function matchesFindSource(source: FindSource | null, tab: Tab | null): boolean {
  return !!source && !!tab && tab.kind === "page" && !tab.closing &&
    source.tabId === tab.id && source.session === tab.session && source.bookId === tab.bookId;
}

function send(source: FindSource, query: string, direction: "next" | "prev") {
  const tab = tabById(source.tabId);
  if (!tab?.ready || useFind.getState().source !== source || !matchesFindSource(source, tab)) return;
  const id = requestId();
  if (sendToTab(tab.id, { type: "find", payload: { requestId: id, query, direction } }) && query) {
    useFind.setState({ pending: id, paused: false });
  }
}

/** 打开查找条；重复调用时只重新聚焦。 */
export function openFind(tabId: string) {
  const tab = tabById(tabId);
  if (!tab || tab.kind !== "page" || tab.closing || useTabs.getState().activeId !== tabId) return;
  const { source, focusSeq } = useFind.getState();
  if (matchesFindSource(source, tab)) {
    useFind.setState({ focusSeq: focusSeq + 1 });
    return;
  }
  if (source) closeFind();
  useFind.setState({ source: { tabId, session: tab.session, bookId: tab.bookId }, open: true, focusSeq: focusSeq + 1, query: "", ...emptyResults });
  notifyReaderChanged();
}

/** 只有原来的书页仍在时才发送空查询清除高亮。 */
export function closeFind() {
  cancelTyping();
  const { source, paused } = useFind.getState();
  if (!source) return;
  if (!paused) send(source, "", "next");
  useFind.setState({ open: false, source: null, query: "", ...emptyResults });
  notifyReaderChanged();
}

/** 输入变化立即使旧响应失效，短暂防抖后从第一处开始查找。 */
export function setFindQuery(query: string, debounceMs = 120) {
  const { source } = useFind.getState();
  if (!source || !matchesFindSource(source, tabById(source.tabId))) return;
  cancelTyping();
  useFind.setState({ query, ...emptyResults });
  const run = () => {
    typingTimer = null;
    if (useFind.getState().query === query) send(source, query, "next");
  };
  if (debounceMs <= 0 || !query) run();
  else typingTimer = setTimeout(run, debounceMs);
}

/** 下一个 / 上一个。未打开查找条时先打开。 */
export function findStep(tabId: string, direction: "next" | "prev") {
  const { source, query } = useFind.getState();
  if (!source || !matchesFindSource(source, tabById(tabId))) return openFind(tabId);
  if (!query) return;
  cancelTyping();
  send(source, query, direction);
}

/** 同时核对响应来源、当前标签绑定和请求号。 */
export function onFindResult(tab: Tab, payload: FindResult) {
  const { source, pending } = useFind.getState();
  if (pending !== payload.requestId || !matchesFindSource(source, tab) || !matchesFindSource(source, tabById(tab.id))) return;
  useFind.setState({ index: payload.index, total: payload.total, pending: null });
}

/** reveal 已接管滚动与高亮。保留查找词，撤销等待中的输入与旧结果。 */
export function pauseFind(tab: Tab) {
  const { source, query } = useFind.getState();
  if (!matchesFindSource(source, tab)) return;
  cancelTyping();
  useFind.setState({ ...emptyResults, paused: Boolean(query) });
}

/** 同一会话普通换页时，取消尚未触发的防抖，等页面就绪后只下发一次。 */
export function onFindPageReady(tab: Tab) {
  const { source, query } = useFind.getState();
  if (!source || !matchesFindSource(source, tab) || !matchesFindSource(source, tabById(tab.id))) return;
  cancelTyping();
  useFind.setState(emptyResults);
  if (query) send(source, query, "next");
}

/** 同步观察标签归属，不等 React 更新 iframe 或新页面 ready。 */
export function watchFindSource(): () => void {
  return useTabs.subscribe(({ activeId }) => {
    const { source } = useFind.getState();
    if (!source) return;
    const tab = tabById(source.tabId);
    if (source.tabId !== activeId || !matchesFindSource(source, tab)) closeFind();
    else if (!tab?.ready) {
      cancelTyping();
      useFind.setState(emptyResults);
    }
  });
}
