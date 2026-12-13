/**
 * 目录树的界面状态：每本书的展开集合（F3“记住展开状态”，经 `toc_expansion_get/set` 持久化）、
 * 当前页节点与“滚动到某行”的请求。C8 目录同步由 WP2.5（reader/tocSync.ts）调用 {@link setTocCurrent} /
 * {@link revealTocNode} 接入。
 *
 * 展开状态在第一次显示某本书的目录时读取（契约：仅在用户打开目录时调用 `toc_expansion_get`），
 * 只在用户展开、收起或“定位当前页”时写回（`toc_expansion_set` 整体替换）。C8 自动展开祖先只改界面状态，
 * 不单独写入；下一次用户操作时随整体一起保存。
 */
import { create } from "zustand";
import { invokeCommand } from "../ipc/client";
import { ancestors } from "../lib/sitemap";
import { tocModel } from "./books";

/** 契约上限：最多 100000 个先序序号（0–99999）。 */
export const TOC_EXPANSION_MAX = 100_000;

interface TocUiState {
  expanded: Record<string, ReadonlySet<number>>;
  /** 每本书当前页对应的节点（目录高亮）。 */
  current: Record<string, number | null>;
  /** 请求把某行滚动到可见（`block: nearest`），seq 变化即触发。 */
  scrollRequest: { book: string; node: number; seq: number } | null;
  /** 修改展开集合；`persist` 为 false 时只改界面状态（C8 自动展开）。 */
  setExpanded(book: string, ids: ReadonlySet<number>, persist?: boolean): void;
}

let seq = 0;
const persistTimers = new Map<string, ReturnType<typeof setTimeout>>();
/** 已发起读取的书；读取完成前界面上的修改与读取结果合并。 */
const loading = new Map<string, Promise<void>>();
/** 读取期间界面状态是否被改过（改过则与保存的集合取并集）。 */
const touched = new Set<string>();

export const useTocUi = create<TocUiState>((set) => ({
  expanded: {},
  current: {},
  scrollRequest: null,
  setExpanded(book, ids, persist = true) {
    set((s) => ({ expanded: { ...s.expanded, [book]: ids } }));
    touched.add(book);
    if (!persist) return;
    let timer = persistTimers.get(book);
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => {
      persistTimers.delete(book);
      void persistExpanded(book);
    }, 400);
    persistTimers.set(book, timer);
  },
}));

function validIds(ids: Iterable<number>): number[] {
  const out: number[] = [];
  for (const i of ids) {
    if (Number.isInteger(i) && i >= 0 && i < TOC_EXPANSION_MAX) out.push(i);
    if (out.length >= TOC_EXPANSION_MAX) break;
  }
  return out.sort((a, b) => a - b);
}

async function persistExpanded(book: string) {
  const ids = useTocUi.getState().expanded[book];
  if (!ids) return;
  try {
    await invokeCommand("toc_expansion_set", { book, ids: validIds(ids) });
  } catch {
    // 存储失败不影响当前会话；下一次展开或收起时整体重写。
  }
}

/** 立即写入尚未保存的展开状态（窗口关闭时）。 */
export function flushTocExpansion() {
  for (const [book, timer] of persistTimers) {
    clearTimeout(timer);
    void persistExpanded(book);
  }
  persistTimers.clear();
}

/** 读取保存的展开状态（每本书一次）。 */
export function loadExpansion(book: string): Promise<void> {
  const pending = loading.get(book);
  if (pending) return pending;
  const run = (async () => {
    let saved: number[] = [];
    try {
      saved = await invokeCommand("toc_expansion_get", { book });
    } catch {
      return;
    }
    const s = useTocUi.getState();
    const cur = s.expanded[book];
    const merged = new Set(validIds(saved));
    if (cur && touched.has(book)) for (const i of cur) merged.add(i);
    useTocUi.setState({ expanded: { ...s.expanded, [book]: merged } });
  })();
  loading.set(book, run);
  return run;
}

const EMPTY: ReadonlySet<number> = new Set();

/** 一本书的展开集合（首次读取时从存储恢复，恢复完成前为空集合）。 */
export function expandedFor(book: string): ReadonlySet<number> {
  const hit = useTocUi.getState().expanded[book];
  if (!loading.has(book)) void loadExpansion(book);
  return hit ?? EMPTY;
}

/** 测试用：清空读取记录。 */
export function resetTocExpansion() {
  loading.clear();
  touched.clear();
  for (const t of persistTimers.values()) clearTimeout(t);
  persistTimers.clear();
}

/** WP2.5（C8）接口：设置当前页对应的目录节点（null 表示不高亮）。 */
export function setTocCurrent(book: string, node: number | null) {
  if (useTocUi.getState().current[book] === node) return;
  useTocUi.setState((s) => ({ current: { ...s.current, [book]: node } }));
}

/**
 * 展开节点的全部祖先并滚动到它（不抢滚动：block nearest）。用于“定位当前页”与 C8。
 * `expand` 为 true 时同时展开节点自身（例如书籍首页点没有页面的章节）；
 * `persist` 为 false 时不写回存储（C8 自动定位）。
 */
export function revealTocNode(book: string, node: number, expand = false, persist = true) {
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
  if (changed) useTocUi.getState().setExpanded(book, ids, persist);
  seq += 1;
  useTocUi.setState({ scrollRequest: { book, node, seq } });
}
