import { BRIDGE_DOM_ATTRIBUTES as attr } from "../protocol";
import { closest, computed, create, fragment, replaceChild, setAttr, showText, textNode, walker } from "./native";
import type { Span } from "./search";

const blocks = "p,h1,h2,h3,h4,h5,h6,li,dt,dd,td,th,pre,blockquote,section,article,div,body";
const excluded = "script,style,noscript,template,textarea,select,[hidden],svg,math";

/** 生成结构路径与引用时忽略桥接插入的行内命中。 */
export function block(element: Element) {
  return closest.call(element, blocks) ?? element;
}

interface Run { node: Text; start: number; end: number }

/** 只在查找/回跳时建立索引；块之间有分隔，行内元素之间不人为插空格。 */
export function textIndex() {
  const runs: Run[] = [];
  const tree = walker(document.body ?? document.documentElement, showText);
  let text = "";
  let previous: Element | undefined;
  for (let node = tree.nextNode() as Text | null; node; node = tree.nextNode() as Text | null) {
    const parent = node.parentElement;
    if (!node.length || !parent || closest.call(parent, excluded)) continue;
    if (!parent.getClientRects().length && computed(parent).display !== "contents") continue;
    if (computed(parent).visibility !== "visible") continue;
    const current = block(parent);
    if (previous && previous !== current) text += "\n";
    previous = current;
    runs.push({ node, start: text.length, end: text.length + node.length });
    text += node.data;
  }
  function runAt(offset: number) {
    let low = 0, high = runs.length;
    while (low < high) {
      const mid = (low + high) >>> 1;
      if (runs[mid].end <= offset) low = mid + 1;
      else high = mid;
    }
    return low;
  }
  return { text, runs, runAt };
}

type Index = ReturnType<typeof textIndex>;

/** 每个逻辑命中可对应多个 mark。清除时放回原 Text 对象，不替换书页元素或事件监听器。 */
export function markMatches(index: Index, spans: Span[]) {
  const hits = spans.map(() => [] as HTMLElement[]);
  const edits: { node: Text; parts: DocumentFragment; children: ChildNode[] }[] = [];
  let i = 0;
  for (const { node, start, end } of index.runs) {
    while (i < spans.length && spans[i].end <= start) i++;
    if (i === spans.length) break;
    if (spans[i].start >= end) continue;
    const parts = fragment();
    let offset = 0;
    for (let j = i; j < spans.length && spans[j].start < end; j++) {
      const from = Math.max(start, spans[j].start) - start;
      const to = Math.min(end, spans[j].end) - start;
      if (from > offset) parts.append(textNode(node.data.slice(offset, from)));
      const mark = create("mark");
      setAttr.call(mark, attr.hit, "");
      mark.textContent = node.data.slice(from, to);
      hits[j].push(mark);
      parts.append(mark);
      offset = to;
    }
    if (offset < node.length) parts.append(textNode(node.data.slice(offset)));
    edits.push({ node, parts, children: Array.from(parts.childNodes) });
  }
  // 切换请求时先暂时移除旧标记。若新请求失败，仍可将同一组标记放回。
  function clear() {
    for (const { node, children } of edits) {
      const [first, ...rest] = children;
      if (first.parentNode) replaceChild.call(first.parentNode, node, first);
      for (const part of rest) part.remove();
    }
  }
  function apply() {
    for (const { node, parts, children } of edits) {
      if (!node.parentNode) continue;
      if (!parts.firstChild) for (const child of children) parts.append(child);
      replaceChild.call(node.parentNode, parts, node);
    }
  }
  apply();
  return { hits, clear, apply };
}
