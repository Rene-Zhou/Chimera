import { BRIDGE_DOM_ATTRIBUTES as attr, type ContentRemap } from "../protocol";
import {
  all, closest, computed, create, descendants, HtmlType, later, listen, NativeMutationObserver,
  nextFrame, now, removeAttr, replaceElement, setAttr,
} from "./native";
import { mapBackground, mapInk, surface } from "./colors";

let sheet: HTMLStyleElement | undefined;
let additions: MutationObserver | undefined;
let active = false;
let revision = 0;
const wrappers = new Map<HTMLTableElement, HTMLDivElement>();
const originals = new Map<HTMLElement, string | null>();

function unwrap(table: HTMLTableElement, wrapper: HTMLDivElement) {
  replaceElement.call(wrapper, ...wrapper.childNodes);
  wrappers.delete(table);
}

function wrapTables() {
  if (!active) return;
  const changes = [];
  for (const table of all("table")) {
    const wrapper = wrappers.get(table);
    const parent = wrapper ? wrapper.parentElement : table.parentElement;
    if (!parent) continue;
    const wide = table.offsetWidth > Math.min(parent.clientWidth, innerWidth);
    if (wide && !wrapper) changes.push(() => {
      const div = create("div");
      setAttr.call(div, attr.tableWrap, "");
      div.style.cssText = "max-width:100%;overflow-x:auto";
      table.before(div);
      div.append(table);
      wrappers.set(table, div);
    });
    if (!wide && wrapper) changes.push(() => unwrap(table, wrapper));
  }
  for (const change of changes) change();
}

let pending = false;
listen("resize", () => {
  if (!active || pending) return;
  pending = true;
  nextFrame(() => { pending = false; wrapTables(); });
});

interface Change {
  el: HTMLElement;
  ink?: string;
  background?: string;
  filter?: string;
  removeImage: boolean;
}

// 分开读写，防止继承色已被父节点改写。切换主题使旧批次立即过期。
function recolor(theme: ContentRemap, generation: number, complete: () => void) {
  const backgrounds = new Map<string, string | undefined>();
  const inks = new Map<string, string | undefined>();
  const surfaces = new WeakMap<Element, string>();

  function measure(el: Element, changes: Change[]) {
    if (!(el instanceof HtmlType) || el.hasAttribute(attr.hit) || surfaces.has(el)) return;
    const style = computed(el);
    const bg = style.backgroundColor;
    if (!backgrounds.has(bg)) backgrounds.set(bg, mapBackground(bg, theme));
    const background = backgrounds.get(bg) ?? (el === document.documentElement && bg === "rgba(0, 0, 0, 0)" ? theme.paper : undefined);
    const parent = el.parentElement && surfaces.get(el.parentElement);
    const effective = surface(background ?? bg, parent || theme.paper);
    surfaces.set(el, effective);
    const link = closest.call(el, "a[href]");
    const fg = link ? theme.link : style.color;
    const key = fg + "/" + effective;
    if (!inks.has(key)) inks.set(key, mapInk(fg, theme, effective));
    const ink = inks.get(key) ?? (link ? theme.link : undefined);
    const media = el.localName === "img" || el.localName === "video";
    const filter = media && theme.dark ? (theme.paper === "#000000" ? "brightness(.8)" : "brightness(.88)") : undefined;
    // 无需读取图片像素或再次请求纹理。深色方案下隐藏与文字叠放的背景层。
    const removeImage = theme.dark && style.backgroundImage !== "none";
    if (ink || background || filter || removeImage) changes.push({ el, ink, background, filter, removeImage });
  }

  function apply({ el, ink, background, filter, removeImage }: Change) {
    originals.set(el, el.getAttribute("style"));
    if (ink) el.style.setProperty("color", ink, "important");
    if (background) el.style.setProperty("background-color", background, "important");
    if (removeImage) el.style.setProperty("background-image", "none", "important");
    if (filter) el.style.setProperty("filter", filter, "important");
  }

  function schedule(elements: ArrayLike<Element>, done?: () => void) {
    const changes: Change[] = [];
    let read = 0, written = 0;
    function batch() {
      if (generation !== revision) return;
      const deadline = now() + 7;
      do {
        if (read < elements.length) measure(elements[read++], changes);
        else if (written < changes.length) apply(changes[written++]);
        else { done?.(); return; }
      } while (now() < deadline);
      later(batch, 0);
    }
    batch();
  }

  additions = new NativeMutationObserver(records => {
    const added = new Set<Element>();
    for (const record of records) for (const node of record.addedNodes) {
      if (!(node instanceof HtmlType) || !node.isConnected || added.has(node) || node.hasAttribute(attr.hit)) continue;
      added.add(node);
      for (const child of descendants.call(node, "*")) added.add(child);
    }
    if (added.size) schedule(Array.from(added));
  });
  additions.observe(document.documentElement, { childList: true, subtree: true });
  schedule(all("html, body, body *"), complete);
}

/** 替换整个主题，恢复原始内联样式（包括原来没有 style 的情形）。 */
export function theme(css: string, remap: ContentRemap | null, complete: () => void) {
  revision++;
  additions?.disconnect();
  additions = undefined;
  sheet?.remove();
  sheet = undefined;
  for (const [el, style] of originals) {
    if (style === null) {
      // 先同步浏览器延迟序列化的 CSSOM，避免下一轮切换读回空 style。
      if (el.hasAttribute("style")) removeAttr.call(el, "style");
    }
    else setAttr.call(el, "style", style);
  }
  originals.clear();
  for (const [table, wrapper] of wrappers) unwrap(table, wrapper);
  active = !!css || !!remap;
  if (css) {
    sheet = create("style");
    sheet.textContent = css;
    document.documentElement.append(sheet);
  }
  wrapTables();
  if (remap) recolor(remap, revision, complete);
  else complete();
}
