/**
 * 目录树的界面状态：每本书的展开集合（持久化到设置 `toc.expanded`，F3“记住展开状态”）、
 * 当前页节点与“滚动到某行”的请求。C8 目录同步由 WP2.5 调用 {@link setTocCurrent} / {@link revealTocNode} 接入。
 */
import { create } from "zustand";
import { ancestors } from "../lib/sitemap";
import { tocModel } from "./books";
import { TOC_EXPANDED_LIMITS, useSettings } from "./settings";

interface TocUiState {
  expanded: Record<string, ReadonlySet<number>>;
  /** 每本书当前页对应的节点（目录高亮）。 */
  current: Record<string, number | null>;
  /** 请求把某行滚动到可见（`block: nearest`），seq 变化即触发。 */
  scrollRequest: { book: string; node: number; seq: number } | null;
  setExpanded(book: string, ids: ReadonlySet<number>): void;
}

let seq = 0;

export const useTocUi = create<TocUiState>((set) => ({
  expanded: {},
  current: {},
  scrollRequest: null,
  setExpanded(book, ids) {
    set((s) => ({ expanded: { ...s.expanded, [book]: ids } }));
    let timer = persistTimers.get(book);
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => persistExpanded(book), 600);
    persistTimers.set(book, timer);
  },
}));

const persistTimers = new Map<string, ReturnType<typeof setTimeout>>();

function persistExpanded(book: string) {
  const ids = useTocUi.getState().expanded[book];
  if (!ids) return;
  const settings = useSettings.getState();
  const { [book]: _old, ...rest } = settings.tocExpanded;
  const entries = Object.entries(rest).slice(-(TOC_EXPANDED_LIMITS.books - 1));
  entries.push([book, [...ids].slice(0, TOC_EXPANDED_LIMITS.nodes)]);
  settings.set("tocExpanded", Object.fromEntries(entries));
}

/** 读取一本书的展开集合（首次读取时从设置恢复）。 */
export function expandedFor(book: string): ReadonlySet<number> {
  const s = useTocUi.getState();
  const hit = s.expanded[book];
  if (hit) return hit;
  const saved = new Set(useSettings.getState().tocExpanded[book] ?? []);
  useTocUi.setState({ expanded: { ...s.expanded, [book]: saved } });
  return saved;
}

/** WP2.5（C8）接口：设置当前页对应的目录节点（null 表示不高亮）。 */
export function setTocCurrent(book: string, node: number | null) {
  useTocUi.setState((s) => ({ current: { ...s.current, [book]: node } }));
}

/**
 * 展开节点的全部祖先并滚动到它（不抢滚动：block nearest）。用于“定位当前页”与 C8。
 * `expand` 为 true 时同时展开节点自身（例如书籍首页点没有页面的章节）。
 */
export function revealTocNode(book: string, node: number, expand = false) {
  const model = tocModel(book);
  if (!model || !model.nodes[node]) return;
  const ids = new Set(expandedFor(book));
  let changed = false;
  for (const a of expand && model.childCount[node] ? [...ancestors(model, node), node] : ancestors(model, node)) {
    if (!ids.has(a)) {
      ids.add(a);
      changed = true;
    }
  }
  if (changed) useTocUi.getState().setExpanded(book, ids);
  seq += 1;
  useTocUi.setState({ scrollRequest: { book, node, seq } });
}
