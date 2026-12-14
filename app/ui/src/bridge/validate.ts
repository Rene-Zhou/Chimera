/**
 * 内容消息的运行时结构校验（protocol.ts “主界面的授权规则”第一条）。
 *
 * 书页脚本不可信，可以经端口发送任意可结构化克隆的值。这里逐字段检查类型与长度上限，
 * **只复制已知字段**构造新对象，不合法的消息整条丢弃（返回 null）。长度按 UTF-16 码元计，
 * 与 bridge README 的上限一致，并为书页伪造的超长值留出明确的拒绝边界。
 */
import type { ContentToHost, Heading, PageLocator, TextQuote } from "../../../bridge/protocol";
import { isDocumentQuery } from "../lib/paths";

export const LIMITS = {
  path: 4096,
  title: 512,
  headings: 2000,
  headingText: 256,
  fragment: 1024,
  css: 1024,
  quote: 16384,
  selection: 16384,
  /** navigate.href：内容前缀（< 512）加上 Rust MAX_LINK（16 KiB）。 */
  href: 16 * 1024 + 512,
  key: 32,
  requestId: 2 ** 31 - 1,
  findTotal: 100_000,
  swipe: 100_000,
} as const;

type Obj = Record<string, unknown>;

function isObj(v: unknown): v is Obj {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function str(v: unknown, max: number, min = 0): v is string {
  return typeof v === "string" && v.length >= min && v.length <= max;
}

function bool(v: unknown): v is boolean {
  return typeof v === "boolean";
}

function int(v: unknown, max: number, min = 0): v is number {
  return typeof v === "number" && Number.isInteger(v) && v >= min && v <= max;
}

/** 书内路径：以 / 开头、不含 #（Locator schema `^/[^#]*$`）、无控制字符。 */
export function isBookPath(v: unknown): v is string {
  // eslint-disable-next-line no-control-regex
  return str(v, LIMITS.path, 1) && v.startsWith("/") && !v.includes("#") && !/[\u0000-\u001f\u007f]/.test(v);
}

function quote(v: unknown): TextQuote | null {
  if (!isObj(v) || !str(v.exact, LIMITS.quote, 1)) return null;
  const out: TextQuote = { exact: v.exact };
  if (v.prefix !== undefined) {
    if (!str(v.prefix, LIMITS.quote)) return null;
    out.prefix = v.prefix;
  }
  if (v.suffix !== undefined) {
    if (!str(v.suffix, LIMITS.quote)) return null;
    out.suffix = v.suffix;
  }
  return out;
}

/** 校验内容侧发来的 PageLocator（不含 book；book 由主界面按会话补全）。 */
export function parsePageLocator(v: unknown): PageLocator | null {
  if (!isObj(v) || !isBookPath(v.path) || "book" in v) return null;
  const out: PageLocator = { path: v.path };
  if (v.fragment !== undefined) {
    if (!str(v.fragment, LIMITS.fragment)) return null;
    out.fragment = v.fragment;
  }
  if (v.css !== undefined) {
    if (!str(v.css, LIMITS.css, 1)) return null;
    out.css = v.css;
  }
  if (v.quote !== undefined) {
    const q = quote(v.quote);
    if (!q) return null;
    out.quote = q;
  }
  if (v.progress !== undefined) {
    if (typeof v.progress !== "number" || !Number.isFinite(v.progress) || v.progress < 0 || v.progress > 1) return null;
    out.progress = v.progress;
  }
  return out;
}

function heading(v: unknown): Heading | null {
  if (!isObj(v) || !int(v.level, 6, 1) || !str(v.text, LIMITS.headingText)) return null;
  const locator = parsePageLocator(v.locator);
  if (!locator || locator.css === undefined) return null;
  return { level: v.level as Heading["level"], text: v.text, locator: { ...locator, css: locator.css } };
}

/** 校验一条内容 → 主界面消息。返回新构造的对象；不合法时返回 null。 */
export function parseContentMessage(data: unknown): ContentToHost | null {
  if (!isObj(data) || typeof data.type !== "string" || !isObj(data.payload)) return null;
  const p = data.payload;
  switch (data.type) {
    case "themeApplied":
      return int(p.requestId, 2 ** 31 - 1) && bool(p.large) ? { type: "themeApplied", payload: { requestId: p.requestId, large: p.large } } : null;
    case "ready": {
      if (!isBookPath(p.path) || !str(p.title, LIMITS.title) || !Array.isArray(p.headings)) return null;
      const query = p.query;
      if (query !== undefined && query !== null && !isDocumentQuery(query)) return null;
      if (p.headings.length > LIMITS.headings) return null;
      const headings: Heading[] = [];
      for (const h of p.headings) {
        const parsed = heading(h);
        if (!parsed) return null;
        headings.push(parsed);
      }
      return { type: "ready", payload: { path: p.path, ...(query !== undefined && { query }), title: p.title, headings } };
    }
    case "navigate":
      if (!str(p.href, LIMITS.href, 1) || !bool(p.newTab)) return null;
      return { type: "navigate", payload: { href: p.href, newTab: p.newTab } };
    case "position": {
      const locator = parsePageLocator(p.locator);
      return locator ? { type: "position", payload: { locator } } : null;
    }
    case "selection": {
      if (!str(p.text, LIMITS.selection)) return null;
      if (p.locator === null) return { type: "selection", payload: { text: p.text, locator: null } };
      const locator = parsePageLocator(p.locator);
      return locator ? { type: "selection", payload: { text: p.text, locator } } : null;
    }
    case "revealResult": {
      const by = p.resolvedBy;
      if (!int(p.requestId, LIMITS.requestId) || !bool(p.found)) return null;
      if (by !== "fragment" && by !== "quote" && by !== "css" && by !== "progress" && by !== "none") return null;
      return { type: "revealResult", payload: { requestId: p.requestId, found: p.found, resolvedBy: by } };
    }
    case "findResult":
      if (!int(p.requestId, LIMITS.requestId) || !int(p.total, LIMITS.findTotal) || !int(p.index, p.total as number)) return null;
      return { type: "findResult", payload: { requestId: p.requestId, index: p.index, total: p.total } };
    case "key":
      if (!str(p.key, LIMITS.key, 1) || !bool(p.meta) || !bool(p.ctrl) || !bool(p.shift) || !bool(p.alt)) return null;
      return { type: "key", payload: { key: p.key, meta: p.meta, ctrl: p.ctrl, shift: p.shift, alt: p.alt } };
    case "swipe":
      if (typeof p.deltaX !== "number" || !Number.isFinite(p.deltaX) || Math.abs(p.deltaX) > LIMITS.swipe || !bool(p.end)) return null;
      if (p.wheel !== undefined && p.wheel !== true) return null;
      return { type: "swipe", payload: { deltaX: p.deltaX, end: p.end, ...(p.wheel && { wheel: true }) } };
    case "scroll": {
      const d = p.direction;
      if (!bool(p.atTop) || !bool(p.atEnd) || (d !== "up" && d !== "down" && d !== null)) return null;
      return { type: "scroll", payload: { atTop: p.atTop, atEnd: p.atEnd, direction: d } };
    }
    default:
      return null;
  }
}
