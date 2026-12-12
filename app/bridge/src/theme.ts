import { BRIDGE_DOM_ATTRIBUTES as attr, type ContentRemap } from "../protocol";
import { all, closest, computed, create, HtmlType, later, listen, nextFrame, now } from "./native";
import { mapBackground, mapInk } from "./colors";

let sheet: HTMLStyleElement | undefined;
let active = false;
let revision = 0;
const wrappers = new Map<HTMLTableElement, HTMLDivElement>();
const originals = new Map<HTMLElement, string | null>();

function unwrap(table: HTMLTableElement, wrapper: HTMLDivElement) {
  wrapper.replaceWith(...wrapper.childNodes);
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
      div.setAttribute(attr.tableWrap, "");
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
}

// 分开读写，防止继承色已被父节点改写。切换主题使旧批次立即过期。
function recolor(theme: ContentRemap, generation: number) {
  const elements = all("body, body *");
  const changes: Change[] = [];
  const backgrounds = new Map<string, string | undefined>();
  const inks = new Map<string, string | undefined>();
  let read = 0, written = 0;

  function measure(el: Element) {
    if (!(el instanceof HtmlType) || el.hasAttribute(attr.hit)) return;
    const style = computed(el);
    const fg = style.color, bg = style.backgroundColor;
    if (!backgrounds.has(bg)) backgrounds.set(bg, mapBackground(bg, theme));
    if (!inks.has(fg)) inks.set(fg, mapInk(fg, theme));
    const background = backgrounds.get(bg);
    const ink = closest.call(el, "a[href]") ? theme.link : inks.get(fg);
    const media = el.localName === "img" || el.localName === "video";
    const filter = media && theme.dark ? (theme.paper === "#000000" ? "brightness(.8)" : "brightness(.88)") : undefined;
    if (ink || background || filter) changes.push({ el, ink, background, filter });
  }

  function apply({ el, ink, background, filter }: Change) {
    originals.set(el, el.getAttribute("style"));
    if (ink) el.style.setProperty("color", ink, "important");
    if (background) el.style.setProperty("background-color", background, "important");
    if (filter) el.style.setProperty("filter", filter, "important");
  }

  function batch() {
    if (generation !== revision) return;
    const deadline = now() + 7;
    do {
      if (read < elements.length) measure(elements[read++]);
      else if (written < changes.length) apply(changes[written++]);
      else return;
    } while (now() < deadline);
    later(batch, 0);
  }
  batch();
}

/** 替换整个主题，恢复原始内联样式（包括原来没有 style 的情形）。 */
export function theme(css: string, remap: ContentRemap | null) {
  revision++;
  sheet?.remove();
  sheet = undefined;
  for (const [el, style] of originals) {
    if (style === null) {
      // 先同步浏览器延迟序列化的 CSSOM，避免下一轮切换读回空 style。
      if (el.hasAttribute("style")) el.removeAttribute("style");
    }
    else el.setAttribute("style", style);
  }
  originals.clear();
  for (const [table, wrapper] of wrappers) unwrap(table, wrapper);
  active = !!css || !!remap;
  if (css) {
    sheet = create("style");
    sheet.textContent = css;
    document.head.append(sheet);
  }
  wrapTables();
  if (remap) recolor(remap, revision);
}
