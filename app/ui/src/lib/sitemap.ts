/**
 * 目录（.hhc）与索引（.hhk）的内存模型。节点按先序编号（SitemapNode.id = 下标），
 * 基准书目录 8000+ 项，所有操作都按 O(n) 或更好设计。
 */
import type { SitemapNode } from "../../../ipc/commands";

export interface TreeModel {
  readonly nodes: readonly SitemapNode[];
  readonly depth: Int32Array;
  /** 子树结束位置（不含）：先序中 `id + 1 .. end[id]` 为它的全部后代。 */
  readonly end: Int32Array;
  readonly childCount: Int32Array;
  /** 路径原文 → 第一个指向它的节点。 */
  readonly byExactPath: ReadonlyMap<string, number>;
  /** 按条目和查询区分文档，空查询与无查询互不覆盖。 */
  readonly byDocument: ReadonlyMap<string, number>;
  /** 同页锚点 → 节点；仅有锚点的文档才创建子表。 */
  readonly byFragment: ReadonlyMap<string, ReadonlyMap<string, number>>;
  /** 顶层节点。 */
  readonly roots: readonly number[];
}

/**
 * 由先序节点建立模型。节点不按先序排列或父节点缺失时，按能识别的部分建立（畸形目录不抛错）。
 */
export function buildTree(nodes: readonly SitemapNode[]): TreeModel {
  const n = nodes.length;
  const depth = new Int32Array(n);
  const end = new Int32Array(n);
  const childCount = new Int32Array(n);
  const byDocument = new Map<string, number>();
  const byFragment = new Map<string, Map<string, number>>();
  const byExactPath = new Map<string, number>();
  const roots: number[] = [];
  const valid = nodes.every((node, i) => node.id === i && (node.parent_id === null || (node.parent_id >= 0 && node.parent_id < i)));
  for (let i = 0; i < n; i += 1) {
    const node = nodes[i]!;
    const parent = valid ? node.parent_id : null;
    if (parent === null) roots.push(i);
    else {
      depth[i] = depth[parent]! + 1;
      childCount[parent] = childCount[parent]! + 1;
    }
    if (node.path) {
      if (!byExactPath.has(node.path)) byExactPath.set(node.path, i);
      const key = documentKey(node.path, node.query);
      if (!byDocument.has(key)) byDocument.set(key, i);
      if (node.fragment) {
        const fragments = byFragment.get(key) ?? new Map<string, number>();
        if (!fragments.has(node.fragment)) fragments.set(node.fragment, i);
        byFragment.set(key, fragments);
      }
    }
  }
  // 子树结束位置：自后向前累积。
  for (let i = n - 1; i >= 0; i -= 1) {
    if (end[i] === 0) end[i] = i + 1;
    const parent = valid ? nodes[i]!.parent_id : null;
    if (parent !== null && end[i]! > end[parent]!) end[parent] = end[i]!;
  }
  return { nodes, depth, end, childCount, byExactPath, byDocument, byFragment, roots };
}

/** 节点的祖先（自根向下，不含自身）。 */
export function ancestors(model: TreeModel, id: number): number[] {
  const out: number[] = [];
  let parent = model.nodes[id]?.parent_id ?? null;
  while (parent !== null && parent !== undefined && out.length < 256) {
    out.unshift(parent);
    parent = model.nodes[parent]?.parent_id ?? null;
  }
  return out;
}

/** 路径本身可以含问号，用二元组区分查询和文件名。 */
export function documentKey(path: string, query?: string | null): string {
  return JSON.stringify([path, query ?? null]);
}

/** 按实际条目和查询匹配，优先同锚点。书中没有对应查询时退回通用目录项。 */
export function nodeForPath(model: TreeModel, path: string, fragment?: string | null, query?: string | null): number | null {
  const key = documentKey(path, query);
  const doc = model.byDocument.has(key) ? key : documentKey(path);
  return (fragment ? model.byFragment.get(doc)?.get(fragment) : undefined) ?? model.byDocument.get(doc) ?? model.byExactPath.get(path) ?? null;
}

/** 当前展开状态下可见的行（先序）。 */
export function visibleRows(model: TreeModel, expanded: ReadonlySet<number>): number[] {
  const rows: number[] = [];
  let i = 0;
  while (i < model.nodes.length) {
    rows.push(i);
    if (model.childCount[i]! > 0 && !expanded.has(i)) i = model.end[i]!;
    else i += 1;
  }
  return rows;
}

/** 筛选：匹配项及其祖先，全部展开。返回可见行与匹配集合。 */
export function filterRows(model: TreeModel, query: string): { rows: number[]; matches: Set<number> } {
  const q = query.trim().toLowerCase();
  const matches = new Set<number>();
  if (!q) return { rows: [], matches };
  const keep = new Uint8Array(model.nodes.length);
  for (let i = 0; i < model.nodes.length; i += 1) {
    if (model.nodes[i]!.title.toLowerCase().includes(q)) {
      matches.add(i);
      keep[i] = 1;
      for (const a of ancestors(model, i)) keep[a] = 1;
    }
  }
  const rows: number[] = [];
  for (let i = 0; i < keep.length; i += 1) if (keep[i]) rows.push(i);
  return { rows, matches };
}

/** 章节路径（祖先标题 + 自身），用于搜索分组、书签与章节路径导航。 */
export function sectionPath(model: TreeModel, id: number): string[] {
  return [...ancestors(model, id), id].map((i) => model.nodes[i]!.title);
}

/** 节点所在的顶层章节（“当前章”范围）。 */
export function chapterOf(model: TreeModel, id: number): number {
  return ancestors(model, id)[0] ?? id;
}

export interface IndexEntry {
  /** 第一个节点的序号（用作 key）。 */
  readonly id: number;
  readonly title: string;
  readonly depth: number;
  /** 有路径的目标节点。 */
  readonly targets: readonly number[];
}

/**
 * 关键词索引：同一父节点下同名的节点合并为一个关键词（.hhk 中一个关键词常对应多个页面），
 * 顶层按 `collator` 排序，子关键词跟在父关键词之后。
 */
export function buildIndex(model: TreeModel, collator: Intl.Collator): IndexEntry[] {
  const out: IndexEntry[] = [];
  const children = new Map<number | null, number[]>();
  model.nodes.forEach((node, i) => {
    const parent = node.parent_id !== null && node.parent_id < i ? node.parent_id : null;
    const list = children.get(parent) ?? [];
    list.push(i);
    children.set(parent, list);
  });
  const walk = (parent: number | null, depth: number) => {
    const ids = children.get(parent) ?? [];
    const groups = new Map<string, number[]>();
    for (const id of ids) {
      const key = model.nodes[id]!.title.trim().toLowerCase();
      const g = groups.get(key);
      if (g) g.push(id);
      else groups.set(key, [id]);
    }
    const list = [...groups.values()];
    if (depth === 0) list.sort((a, b) => collator.compare(model.nodes[a[0]!]!.title, model.nodes[b[0]!]!.title));
    for (const ids of list) {
      const first = ids[0]!;
      out.push({ id: first, title: model.nodes[first]!.title, depth, targets: ids.filter((id) => model.nodes[id]!.path) });
      for (const id of ids) walk(id, depth + 1);
    }
  };
  walk(null, 0);
  return out;
}
