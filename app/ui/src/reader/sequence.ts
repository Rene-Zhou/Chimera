/**
 * 页末导航的顺序（DESIGN §5.3“上一篇 · 目录 · 下一篇”）：目录（.hhc）的先序遍历，只取有页面的条目，
 * 按文档（路径与查询串）去重、取第一次出现的位置，跨章节连续。桌面以后需要时可共用同一函数。
 */
import { entryPath } from "../lib/paths";
import { documentKey, type TreeModel } from "../lib/sitemap";

const cache = new WeakMap<TreeModel, { order: number[]; index: Map<string, number> }>();

function build(model: TreeModel) {
  let hit = cache.get(model);
  if (hit) return hit;
  const order: number[] = [];
  const index = new Map<string, number>();
  for (let i = 0; i < model.nodes.length; i += 1) {
    const node = model.nodes[i]!;
    if (!node.path) continue;
    const key = documentKey(node.path, node.query);
    if (index.has(key)) continue;
    index.set(key, order.length);
    order.push(i);
  }
  hit = { order, index };
  cache.set(model, hit);
  return hit;
}

/** 阅读顺序：目录节点序号（每个文档只出现一次）。 */
export function readingOrder(model: TreeModel): readonly number[] {
  return build(model).order;
}

export interface Neighbors {
  /** 当前页在顺序中的位置；不在目录中时为 null。 */
  index: number | null;
  prev: number | null;
  next: number | null;
}

/**
 * 当前页的上一篇、下一篇（目录节点序号）。`path` 是 Locator 写法（`%23` / `%25` 转义），先还原为条目路径；
 * 查询串不匹配时退回同路径无查询的条目。当前页不在目录中时两者都为 null。
 */
export function neighbors(model: TreeModel, path: string, query: string | null): Neighbors {
  const { order, index } = build(model);
  const entry = entryPath(path);
  const at = index.get(documentKey(entry, query)) ?? index.get(documentKey(entry));
  if (at === undefined) return { index: null, prev: null, next: null };
  return { index: at, prev: at > 0 ? order[at - 1]! : null, next: at < order.length - 1 ? order[at + 1]! : null };
}
