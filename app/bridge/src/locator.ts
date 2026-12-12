import { BRIDGE_DOM_ATTRIBUTES as attr, type Heading, type PageLocator, type TextQuote } from "../protocol";
import { all, atPoint, byId, byName, ElementType, escapeCss, one, rect, scroll, selection } from "./native";
import { bestQuote } from "./search";
import { block, markMatches, textIndex } from "./text";

function structure(element: Element) {
  const parts: string[] = [];
  for (let el: Element | null = element; el && el !== document.body; el = el.parentElement) {
    let n = 1;
    for (let sib = el.previousElementSibling; sib; sib = sib.previousElementSibling) {
      if (sib.localName === el.localName) n++;
    }
    parts.push(escapeCss(el.localName) + ":nth-of-type(" + n + ")");
  }
  return ["body", ...parts.reverse()].join(">");
}

/** 目录同步使用书页的实际标题元素，包括没有 id 的旧书。 */
export function headings(path: string): Heading[] {
  return Array.from(all("h1,h2,h3,h4,h5,h6"), el => ({
    level: Number(el.localName[1]) as Heading["level"],
    text: el.textContent?.trim() ?? "",
    locator: { path, css: structure(el), ...(el.id && { fragment: el.id }) },
  }));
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
      const exact = text.slice(0, 96);
      return {
        path, css: structure(target), progress: ratio(-top / height),
        ...(target.id && { fragment: target.id }),
        ...(exact && { quote: { exact, suffix: text.slice(96, 128) } }),
      };
    }
  }
  return { path, progress: ratio(scrollY / Math.max(1, pageHeight())) };
}

/** 为选区附加实际选中的引用及相邻上下文。 */
export function selected(path: string) {
  const s = selection();
  const text = s?.toString() ?? "";
  if (!s || !text || !s.rangeCount) return { text: "", locator: null };
  const range = s.getRangeAt(0);
  const node = range.startContainer;
  const target = block(node instanceof ElementType ? node : node.parentElement ?? document.body);
  const quote: TextQuote = { exact: text };
  const context = range.cloneRange();
  context.selectNodeContents(target);
  context.setEnd(node, range.startOffset);
  quote.prefix = context.toString().slice(-40);
  if (target.contains(range.endContainer)) {
    context.selectNodeContents(target);
    context.setStart(range.endContainer, range.endOffset);
    quote.suffix = context.toString().slice(0, 40);
  }
  return { text, locator: { path, css: structure(target), quote } };
}

function cssTarget(css?: string) {
  try { return css ? one(css) : null; }
  catch { return null; }
}

function align(el: Element, progress = 0) {
  const { top, height } = rect.call(el);
  scroll({ top: scrollY + top + height * ratio(progress), behavior: "instant" });
}

interface Resolution {
  by: "fragment" | "quote" | "css" | "progress";
  target?: Element;
  clear?: () => void;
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
    const index = textIndex();
    const run = (offset: number) => index.runs[index.runAt(offset)].node;
    const span = bestQuote(index.text, quote, css ? offset => css.contains(run(offset)) : undefined);
    if (span) {
      const target = block(run(span.start).parentElement!);
      const marks = highlight ? markMatches(index, [span]) : undefined;
      for (const mark of marks?.hits[0] ?? []) mark.setAttribute(attr.hit, "current");
      const first = marks?.hits[0][0];
      return {
        by: "quote", target: first ?? target, clear: marks?.clear,
        align: () => align(first ?? target, !first && css === target ? progress : 0),
      };
    }
  }
  if (css) return { by: "css", target: css, align: () => align(css, progress) };
  if (progress !== undefined) {
    return { by: "progress", align: () => scroll({ top: pageHeight() * ratio(progress), behavior: "instant" }) };
  }
}
