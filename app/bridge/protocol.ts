/**
 * 主界面 ⇄ 内容 iframe（bridge.js）之间的 postMessage 协议。见 docs/ARCHITECTURE.md §3.4。
 *
 * 契约文件：修改须经编排者同意，并递增 BRIDGE_PROTOCOL_VERSION（不兼容时）。
 * 实现归属：bridge 侧 WP2.3，主界面侧 WP2.4/2.5。
 *
 * 安全约定：
 * - 内容 iframe 与主界面跨源，只能通过 postMessage 通信。
 * - 每条消息都带会话 nonce：主界面在加载 iframe 时通过地址的 fragment 参数
 *   `#chimera-nonce=<nonce>` 传入（bridge.js 读取后立即从地址中移除），双方都必须校验。
 * - 主界面必须校验 `event.origin` 等于当前书的内容 origin；bridge 必须校验 `event.source === window.parent`。
 */

export const BRIDGE_PROTOCOL_VERSION = 1 as const;

/** 与 crates/chimera-locator/schema/locator.schema.json 保持一致。 */
export interface TextQuote {
  prefix?: string;
  exact: string;
  suffix?: string;
}

/** 与 crates/chimera-locator/schema/locator.schema.json 保持一致。 */
export interface Locator {
  /** 书文件内容的 SHA-256（小写十六进制，64 字符）。 */
  book: string;
  /** 规范化内部路径，以 / 开头，不含 fragment。 */
  path: string;
  fragment?: string;
  css?: string;
  quote?: TextQuote;
  /** 0..1 */
  progress?: number;
}

/** 页面中的一个小标题（用于目录同步与页内大纲）。 */
export interface Heading {
  level: 1 | 2 | 3 | 4 | 5 | 6;
  text: string;
  /** 指向该标题的 Locator（css 必填）。 */
  locator: Locator;
}

// ───────────────────────── 内容 → 主界面 ─────────────────────────

export type ContentToHost =
  /** 页面 DOM 就绪（DOMContentLoaded 之后）。 */
  | { type: "ready"; payload: { path: string; title: string; headings: Heading[] } }
  /**
   * 用户点击链接。bridge 拦截所有导航型点击（含 ⌘/Ctrl+点击、中键）并上报，由主界面决定
   * 在当前标签、新标签、其他书或系统浏览器中打开。`href` 为改写后的绝对地址。
   */
  | { type: "navigate"; payload: { href: string; newTab: boolean } }
  /** 阅读位置变化（滚动节流 ≥ 400ms，以及 pagehide 时的最后一次）。 */
  | { type: "position"; payload: { locator: Locator } }
  /** 选区变化（防抖）；选区为空时 text 为空字符串、locator 为 null。 */
  | { type: "selection"; payload: { text: string; locator: Locator | null } }
  /** 对 reveal 请求的回应。 */
  | { type: "revealResult"; payload: { requestId: number; found: boolean; resolvedBy: "fragment" | "quote" | "css" | "progress" | "none" } }
  /** 页内查找的状态（index 从 1 开始；无匹配时为 0）。 */
  | { type: "findResult"; payload: { requestId: number; index: number; total: number } }
  /** 页面内的键盘快捷键（iframe 获得焦点时主界面收不到按键，由 bridge 转发白名单内的组合键）。 */
  | { type: "key"; payload: { key: string; meta: boolean; ctrl: boolean; shift: boolean; alt: boolean } }
  /** 水平滑动手势（用于历史前进/后退；delta 为累计像素，end 表示手势结束）。 */
  | { type: "swipe"; payload: { deltaX: number; end: boolean } };

// ───────────────────────── 主界面 → 内容 ─────────────────────────

export type HostToContent =
  /** 定位到 locator；highlight 为 true 时闪烁高亮目标（搜索命中、AI 引用回跳）。 */
  | { type: "reveal"; payload: { requestId: number; locator: Locator; highlight: boolean } }
  /** 页内查找。query 为空字符串表示清除高亮。 */
  | { type: "find"; payload: { requestId: number; query: string; direction: "next" | "prev" } }
  /** 应用主题与排版（完整 CSS 文本，替换上一次注入的主题）。 */
  | { type: "theme"; payload: { css: string } }
  /** 请求立即上报一次 position（例如切换标签前）。 */
  | { type: "requestPosition"; payload: Record<string, never> };

/** 线上的消息信封。 */
export interface Envelope<M> {
  v: typeof BRIDGE_PROTOCOL_VERSION;
  nonce: string;
  msg: M;
}

export type ContentEnvelope = Envelope<ContentToHost>;
export type HostEnvelope = Envelope<HostToContent>;

/** 运行时校验信封的外层结构（不校验 msg 细节）。 */
export function isEnvelope(data: unknown, nonce: string): data is Envelope<unknown> {
  if (typeof data !== "object" || data === null) return false;
  const e = data as Record<string, unknown>;
  return (
    e.v === BRIDGE_PROTOCOL_VERSION &&
    e.nonce === nonce &&
    typeof e.msg === "object" &&
    e.msg !== null &&
    typeof (e.msg as Record<string, unknown>).type === "string"
  );
}
