import { BRIDGE_DOM_ATTRIBUTES as attr, type Heading, type PageLocator, type TextQuote } from "../protocol";
import { all, atPoint, byId, byName, ElementType, escapeCss, rect, scroll, selection, setAttr } from "./native";
import { clipped } from "./input";
import { bestQuote } from "./search";
import { block, markMatches, textIndex } from "./text";

// 生成和解析路径均使用同一组逻辑子节点，跳过宽表格的布局包裹器。
function* children(parent: Element) {
  for (const child of parent.children) {
    if (child.hasAttribute(attr.tableWrap)) yield* child.children;
    else yield child;
  }
}

function structure(element: Element, ordinals = new WeakMap<Element, number>()) {
  const parts: string[] = [];
  let length = 4;
  for (let el = element; el !== document.body;) {
    let parent = el.parentElement;
    if (parent?.hasAttribute(attr.tableWrap)) parent = parent.parentElement;
    if (!parent) return;
    if (!ordinals.has(el)) {
      const counts = new Map<string, number>();
      for (const child of children(parent)) {
        const n = (counts.get(child.localName) ?? 0) + 1;
        counts.set(child.localName, n);
        ordinals.set(child, n);
      }
    }
    const n = ordinals.get(el);
    if (!n) return;
    const part = escapeCss(el.localName) + ":nth-of-type(" + n + ")";
    length += part.length + 1;
    if (length > 1024) return;
    parts.push(part);
    el = parent;
  }
  return ["body", ...parts.reverse()].join(">");
}

/** 每个父元素只统计一次子节点。协议要求标题必须带有效的结构路径。 */
export function headings(path: string): Heading[] {
  const result: Heading[] = [];
  const ordinals = new WeakMap<Element, number>();
  for (const el of all("h1,h2,h3,h4,h5,h6")) {
    const css = structure(el, ordinals);
    if (!css) continue;
    result.push({
      level: Number(el.localName[1]) as Heading["level"],
      text: clipped(el.textContent?.trim() ?? "", 256),
      locator: { path, css, ...(el.id && el.id.length <= 1024 && { fragment: el.id }) },
    });
    if (result.length === 2000) break;
  }
  return result;
}

function ratio(value: number) {
  return Math.max(0, Math.min(1, value));
}

function pageHeight() {
  return Math.max(0, (document.scrollingElement ?? document.documentElement).scrollHeight - innerHeight);
}

/** 在视口顶部取最近正文块。progress 有结构路径时描述块内偏移。 */
export function position(path: string): PageLocator {
  for (const y of [1, 10, 24, 48]) {
    for (const x of [0.5, 0.25, 0.75]) {
      const el = atPoint(innerWidth * x, y);
      if (!el) continue;
      const target = block(el);
      if (target === document.body || target === document.documentElement) continue;
      const { height, top } = rect.call(target);
      if (!height) continue;
      const text = (target.textContent ?? "").trim();
      const exact = clipped(text, 96);
      const css = structure(target);
      return {
        path, ...(css && { css }), progress: css ? ratio(-top / height) : ratio(scrollY / Math.max(1, pageHeight())),
        ...(exact && { quote: { exact, suffix: clipped(text.slice(exact.length), 32) } }),
      };
    }
  }
  return { path, progress: ratio(scrollY / Math.max(1, pageHeight())) };
}

/** 为选区附加实际选中的引用及相邻上下文。 */
export function selected(path: string) {
  const s = selection();
  const full = s?.toString() ?? "";
  const text = clipped(full, 16384);
  if (!s || !text || !s.rangeCount) return { text: "", locator: null };
  const range = s.getRangeAt(0);
  const node = range.startContainer;
  const target = block(node instanceof ElementType ? node : node.parentElement ?? document.body ?? document.documentElement);
  const quote: TextQuote = { exact: text };
  const context = range.cloneRange();
  context.selectNodeContents(target);
  context.setEnd(node, range.startOffset);
  quote.prefix = context.toString().slice(-40).replace(/^[\uDC00-\uDFFF]/, "");
  let suffix = full.slice(text.length, text.length + 41);
  if (target.contains(range.endContainer)) {
    context.selectNodeContents(target);
    context.setStart(range.endContainer, range.endOffset);
    suffix += context.toString().slice(0, 41);
  }
  quote.suffix = clipped(suffix, 40);
  const css = structure(target);
  return { text, locator: { path, ...(css && { css }), quote } };
}

function cssTarget(css?: string) {
  if (!css || css.length > 1024 || !document.body) return null;
  const [root, ...parts] = css.split(">");
  if (root !== "body") return null;
  let target: Element = document.body;
  for (const part of parts) {
    const match = /^(.+):nth-of-type\(([1-9]\d*)\)$/.exec(part);
    if (!match) return null;
    let n = Number(match[2]);
    for (const child of children(target)) {
      if (escapeCss(child.localName) === match[1] && --n === 0) {
        target = child;
        break;
      }
    }
    if (n !== 0) return null;
  }
  return target;
}

function align(el: Element, progress = 0) {
  const { top, height } = rect.call(el);
  scroll({ top: scrollY + top + height * ratio(progress), behavior: "instant" });
}

interface Resolution {
  by: "fragment" | "quote" | "css" | "progress";
  target?: Element;
  marks?: ReturnType<typeof markMatches>;
  align: () => void;
}

/** 按契约顺序解析。阅读位置恢复段内进度，搜索或引用定位到具体命中。 */
export function resolve(locator: PageLocator, highlight: boolean): Resolution | undefined {
  const { fragment, quote, progress } = locator;
  if (fragment) {
    const target = byId(fragment) ?? Array.from(byName(fragment)).find(el => el.localName === "a");
    if (target) return { by: "fragment", target, align: () => align(target) };
  }
  const css = cssTarget(locator.css);
  if (quote?.exact) {
    // 当前位置由 position() 从块首截取。结构和原文都吻合即可恢复块内偏移，
    // 不必为一次后退遍历整个文档。带前文的检索引用仍走完整匹配。
    if (!highlight && css && progress !== undefined && !quote.prefix &&
        (css.textContent ?? "").trim().startsWith(quote.exact + (quote.suffix ?? ""))) {
      return { by: "quote", target: css, align: () => align(css, progress) };
    }
    const index = textIndex();
    const run = (offset: number) => index.runs[index.runAt(offset)].node;
    const span = bestQuote(
      index.text, quote, css ? offset => css.contains(run(offset)) : undefined, progress,
    );
    if (span) {
      const target = block(run(span.start).parentElement!);
      // 阅读位置的引用取自块首，即便请求闪烁也应保持块内偏移。
      const readingPosition = css === target && progress !== undefined;
      const marks = highlight && !readingPosition ? markMatches(index, [span]) : undefined;
      for (const mark of marks?.hits[0] ?? []) setAttr.call(mark, attr.hit, "current");
      const first = marks?.hits[0][0];
      return {
        by: "quote", target: first ?? target, marks,
        align: () => align(first ?? target, readingPosition ? progress : 0),
      };
    }
  }
  if (css) return { by: "css", target: css, align: () => align(css, progress) };
  if (progress !== undefined) {
    return { by: "progress", align: () => scroll({ top: pageHeight() * ratio(progress), behavior: "instant" }) };
  }
}
