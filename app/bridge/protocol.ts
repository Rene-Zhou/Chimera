/**
 * 主界面 ⇄ 内容 iframe（bridge.js）之间的通信协议。见 docs/ARCHITECTURE.md §3.4。
 *
 * 契约文件：修改须经编排者同意；不兼容的修改必须递增 BRIDGE_PROTOCOL_VERSION。
 * 实现归属：bridge 侧 WP2.3，主界面侧 WP2.4/2.5。
 *
 * ## 威胁模型
 * 书页自身的脚本与 bridge.js 运行在同一个页面里，书页脚本是**不可信**的：它可以伪造任何消息、
 * 调用 window.parent.postMessage，也能读到页面中的任何全局变量。在 Windows/Android 上，
 * 所有书共享同一个内容 origin（http://chm.localhost）。握手发生在 iframe 的 load 之后，此时书页脚本
 * 早已运行，可能已经改写了 MessagePort、addEventListener 等全局 API。因此：
 * - **bridge.js 与 MessagePort 都视为书页可控**。握手和端口只用于把消息归属到"某个 iframe 元素的本次加载"，
 *   以便多个标签各自对应；它**不是安全边界**，也不保证消息来自用户操作。
 * - 安全边界只有一个：主界面把每条内容消息都当作**不可信请求**，按下面的授权规则处理。
 * - bridge.js 仍应在初始化时尽早缓存需要用到的原生 API 引用（纵深防御），但任何安全判断都不能依赖它。
 *
 * ## 握手（每次 iframe 加载）
 * 1. 主界面在 iframe 的 load 事件后创建 MessageChannel，把 port2 通过
 *    `iframe.contentWindow.postMessage({chimera: "hello", v, session}, "*", [port2])` 发出。
 *    内容 iframe 使用 `sandbox="allow-scripts"`（不透明 origin，序列化为 `"null"`），无法指定目标 origin，
 *    因此 targetOrigin 为 `"*"`；前提是主界面 CSP 以 `frame-src` 把 iframe 限定为内容 origin（WP2.2/2.4 验收项）。
 *    hello 只发给**刚触发 load 的那次加载**的 `contentWindow`。`session` 是新的随机值，与 URL 中的会话凭证、
 *    IPC 授权值互相独立。
 * 2. bridge.js 作为 <head> 中第一个脚本，在页面任何脚本之前注册**捕获阶段**的 message 监听器；
 *    只接受第一条 `event.source === window.parent` 且结构正确的 hello，取出端口后调用
 *    `stopImmediatePropagation()`，之后忽略普通 hello。仅当主界面重新激活同一文档、携带上一次握手 ID 时，
 *    允许以新端口和新的随机 ID 重连。旧端口在离页时已由主界面关闭。
 * 3. 此后双方**只通过这个 MessagePort 通信**；主界面忽略 window 上的所有 message 事件。
 * 4. 主界面把会话绑定到（iframe 元素、加载代次、Rust 登记的 BookId 与会话凭证）；iframe 导航、重新加载或被移除后，
 *    旧端口立即关闭，等待新的握手。握手 session 值不出现在 URL 中，页面原有的 #anchor 不受影响。
 *    由于 hello 可能到达 iframe 导航后的文档，端口**不证明**文档地址或用户意图。
 *
 * ## 内容地址
 * 内容地址形如 `<内容 origin>/<BookId>/<会话凭证>/<path>`（见 app/src-tauri/SECURITY.md）。下文的“内容会话前缀”
 * 指 `<内容 origin>/<BookId>/<会话凭证>/`；在共享 origin 的平台上，只比较 origin 不足以区分书和会话。
 *
 * ## 主界面的授权规则（必须实现，WP2.4/2.5，评审时逐条核对）
 * - 所有消息都要做运行时结构校验（字段类型、长度上限），不合法则丢弃。
 * - `Locator.book` 一律由主界面按当前会话填写：内容侧只发送 {@link PageLocator}（没有 book 字段）。
 * - `navigate`：先把 href 解析为结构化目标，**按以下顺序**判断（顺序重要：跨书请求必须先于普通同源规则匹配，
 *   否则在共享 origin 的平台上会被当作普通页面导航放行）：
 *   1. `<内容会话前缀>_chimera/open-book?…`（跨书）→ 只能打开书库中已有的书，或与当前书同目录的文件；
 *      目标书由主界面按文件名或 BookId 查找，不信任 href 中的其他参数。
 *      参数格式（由 chimera-content 生成）：`_chimera/open-book?file=…&path=…&fragment=…`。`path` 与可选的
 *      `fragment` 是链接中的**原文**（可能含目标书编码的 `%xx` 转义），再对其 UTF-8 字节做一次查询参数百分号编码。
 *      接收端用 `URLSearchParams` 还原一次传输编码，打开目标书后，以**目标书**的路径编码分别调用
 *      `resolve_other_book_path` 与 `decode_fragment`；不得提前二次解码，也不得经由 URL hash 中转锚点；
 *   2. `<内容会话前缀>_chimera/klink?…`（HHCtrl ALink/KLink 控件的降级链接）→ 主界面只读取
 *      `keywords`（`;` 分隔，总长 ≤ 1024，最多 32 个）与 `type`（`alink`/`klink`）两个参数，
 *      其余参数一律忽略；动作**只能**是在当前书的索引（KLink）或关联主题（ALink）中查询这些关键词，
 *      并以列表让用户选择要打开的页面。不能触发跨书打开或其他任何动作；
 *   3. 其他 `_chimera/` 地址 → 拒绝（应用保留地址只能由主界面自己生成）；
 *   4. 内容 origin 内的地址 → 必须以**当前标签的内容会话前缀**开头（BookId 与凭证都相同），取出规范化路径
 *      （共享 origin 平台上不能只比较 origin），然后在当前标签或新标签打开；
 *   5. 外部链接（http/https/mailto）→ 必须由主界面弹出确认，用户同意后才交给系统打开；
 *   6. 其他一律拒绝。另外对 navigate 做频率限制（防止页面脚本刷出大量标签或确认框）。
 * - `key`：只转发白名单内的组合键（历史前进/后退、查找、缩放、关闭/新建标签、命令面板）。
 * - `position`、`selection`：只更新当前标签的状态，不触发任何其他动作。
 * - `scroll`：只影响阅读页外壳元素（页末导航卡片、沉浸模式工具栏）的显示与隐藏，不触发导航或其他动作；
 *   做结构校验，频率限制同 `position`。书页脚本可以伪造它，最坏只是让这些元素出现或消失。
 * - 内容消息永远不能触发：打开文件、访问设置或钥匙串、调用 AI、发起网络请求。
 */

export const BRIDGE_PROTOCOL_VERSION = 1 as const;

/** 与 crates/chimera-locator/schema/locator.schema.json 保持一致；正反例见 locator.vectors.json。 */
export interface TextQuote {
  prefix?: string;
  exact: string;
  suffix?: string;
}

/** 与 crates/chimera-locator/schema/locator.schema.json 保持一致；正反例见 locator.vectors.json。 */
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

/** 内容侧使用的位置：没有 book，由主界面按会话补全。 */
export type PageLocator = Omit<Locator, "book">;

/** 页面中的一个小标题（用于目录同步与页内大纲）。 */
export interface Heading {
  level: 1 | 2 | 3 | 4 | 5 | 6;
  text: string;
  /** 指向该标题的位置，css 必填。 */
  locator: PageLocator & { css: string };
}

/**
 * 颜色重映射所需的方案颜色（`#rrggbb`）。来自当前阅读配色方案（预置或用户自定义），
 * 主界面负责校验格式与对比度后再下发。
 */
export interface ContentRemap {
  paper: string;
  ink: string;
  link: string;
  /** 深色方案：启用有色背景压暗与图片降亮度。 */
  dark: boolean;
}

/**
 * bridge 插入书页 DOM 的标记约定（`theme.css` 依此写样式）：
 * - 页内查找与搜索命中：`<mark data-chimera-hit>`，当前项为 `data-chimera-hit="current"`；
 * - reveal 高亮闪烁：目标元素加 `data-chimera-flash`，动画结束时改为 `data-chimera-flash="done"` 触发淡出；
 * - 宽表格包裹：`<div data-chimera-table-wrap>`。
 * bridge 撤销时必须完整还原 DOM（不留下这些属性和包裹元素）。
 */
export const BRIDGE_DOM_ATTRIBUTES = {
  hit: "data-chimera-hit",
  flash: "data-chimera-flash",
  tableWrap: "data-chimera-table-wrap",
} as const;

/** 握手消息（通过 window.postMessage 发送，携带 MessagePort）。 */
export interface Hello {
  chimera: "hello";
  v: typeof BRIDGE_PROTOCOL_VERSION;
  session: string;
  /** 仅同一文档恢复时设置。不得使用书籍会话凭证。 */
  resumeOf?: string;
}

// ───────────────────────── 内容 → 主界面（经 MessagePort）─────────────────────────

export type ContentToHost =
  /**
   * 握手完成、页面 DOM 就绪。query 是实际加载的原始查询串（不含问号及锚点），
   * null 表示无查询，空串表示末尾的问号。旧版未报告时不能确认文档身份。
   * 只用于区分当前会话内的文档，不授予导航权限。
   */
  | { type: "ready"; payload: { path: string; query?: string | null; title: string; headings: Heading[] } }
  /** 当前主题的初次 DOM 配色已完成。仅作显示时机提示，不能授予任何权限。 */
  | { type: "themeApplied"; payload: { requestId: number; large: boolean } }
  /** 请求导航（拦截到的点击，含 ⌘/Ctrl+点击、中键）。href 为改写后的绝对地址。按授权规则处理。 */
  | { type: "navigate"; payload: { href: string; newTab: boolean } }
  /** 阅读位置变化（滚动节流 ≥ 400ms，以及 pagehide 时的最后一次）。 */
  | { type: "position"; payload: { locator: PageLocator } }
  /** 选区变化（防抖）；选区为空时 text 为空字符串、locator 为 null。 */
  | { type: "selection"; payload: { text: string; locator: PageLocator | null } }
  /** 对 reveal 请求的回应。 */
  | {
      type: "revealResult";
      payload: { requestId: number; found: boolean; resolvedBy: "fragment" | "quote" | "css" | "progress" | "none" };
    }
  /** 页内查找的状态（index 从 1 开始；无匹配时为 0）。 */
  | { type: "findResult"; payload: { requestId: number; index: number; total: number } }
  /** iframe 获得焦点时的键盘组合键（主界面只处理白名单内的）。 */
  | { type: "key"; payload: { key: string; meta: boolean; ctrl: boolean; shift: boolean; alt: boolean } }
  /** 水平滑动手势（历史前进/后退；deltaX 为累计像素。wheel 达到阈值即可切页，触摸手势等 end）。 */
  | { type: "swipe"; payload: { deltaX: number; end: boolean; wheel?: true } }
  /**
   * 滚动状态（边沿触发：任一字段变化时发送，`ready` 之后立即发一次）。供手机页末导航和沉浸模式使用。
   * `atTop`：滚动位置 ≤ 8px；`atEnd`：剩余可滚动距离 ≤ 8px 或页面不可滚动（主题注入的页末空白计入可滚动距离）；
   * `direction`：同向累计滚动 ≥ 14px 时更新，初始为 null。
   */
  | { type: "scroll"; payload: { atTop: boolean; atEnd: boolean; direction: "up" | "down" | null } };

// ───────────────────────── 主界面 → 内容（经 MessagePort）─────────────────────────

export type HostToContent =
  /** 定位到 locator；highlight 为 true 时闪烁高亮目标（搜索命中、AI 引用回跳）。 */
  | { type: "reveal"; payload: { requestId: number; locator: PageLocator; highlight: boolean } }
  /** 页内查找。query 为空字符串表示清除高亮。 */
  | { type: "find"; payload: { requestId: number; query: string; direction: "next" | "prev" } }
  /**
   * 主界面在发送时分配 requestId，themeApplied 回传对应编号。未指定时回传 0。
   * 应用主题与排版。`css` 是完整 CSS 文本，替换上一次注入的主题（含 `--chimera-*` 变量、
   * 命中与闪烁样式）。`remap` 非 null 时 bridge 做颜色重映射（DESIGN §3.6 第 2 层）：把接近白色的
   * 背景映射为 `paper`、接近黑色的文字映射为 `ink`，`dark` 为 true 时其余有色背景按亮度压暗并保留色相，
   * 图片和视频只降亮度、不反色；为 null（“书的原样”或与书原色一致的浅色方案）时撤销已做的重映射。
   * 阅读字号走 `css` 中的文本缩放，bridge 不单独处理。`css` 可能包含
   * `html{padding-bottom:var(--chimera-end-space)}`（手机页末空白），bridge 计算 `scroll.atEnd` 时无需特殊处理。
   * `remap` 为 null 的精确条件由主界面的 `remapForPage()` 决定：“书的原样”，或浅色方案且纸色与白色 ΔE_ok < 0.01。
   */
  | { type: "theme"; payload: { css: string; remap: ContentRemap | null; requestId?: number } }
  /** 请求立即上报一次 position（例如切换标签前）。 */
  | { type: "requestPosition"; payload: Record<string, never> };

/** 运行时校验握手消息的结构（bridge 侧使用）。 */
export function isHello(data: unknown): data is Hello {
  if (typeof data !== "object" || data === null) return false;
  const h = data as Record<string, unknown>;
  return (
    h.chimera === "hello" &&
    h.v === BRIDGE_PROTOCOL_VERSION &&
    typeof h.session === "string" &&
    h.session.length >= 16 &&
    h.session.length <= 128 &&
    (h.resumeOf === undefined || (typeof h.resumeOf === "string" && h.resumeOf.length >= 16 && h.resumeOf.length <= 128))
  );
}
