/** Chimera IPC 契约。只在顶层应用文档中导入。 */
import type { MobileReaderCommands } from "./mobile-reader";
import type { Locator } from "../bridge/protocol";

/** 文件内容的 SHA-256，小写十六进制。 */
export type BookId = string;
/** 由 Rust 注册，随标签关闭而撤销。只在主界面保留。 */
export type SessionId = string;
export type SearchJobId = string;
export type Json = string | number | boolean | null | Json[] | JsonObject;
export interface JsonObject { [key: string]: Json }

const errorCodes = [
  "invalid_input", "not_found", "ambiguous", "session_closed", "content_unavailable",
  "cancelled", "forbidden", "book", "storage", "search", "busy", "io", "internal",
] as const;

export type CommandErrorCode = typeof errorCodes[number];
export interface CommandError { code: CommandErrorCode }

/** 与 CLI info.schema.json 共用字段。 */
export interface BookInfo {
  schema_version: 1;
  book: BookId;
  file: string;
  title: string;
  default_topic: string | null;
  lcid: number | null;
  encoding: string;
  entry_count: number;
  keyword_count: number;
}

export interface OpenedBook {
  info: BookInfo;
  session: SessionId;
  /** 以 / 结尾，含持有者凭证。禁止传给其他书页、持久化或记录。 */
  content_base: string;
  url: string;
  /** 深链接提供的精确定位。 */
  locator: Locator | null;
}

export interface LibraryBook {
  book: BookId;
  file: string;
  title: string;
  size: number;
  mtime: number;
  added_at: number;
  last_opened_at: number | null;
}

export interface Library {
  schema_version: 1;
  books: LibraryBook[];
}

/** 同 CLI toc.schema.json。id 为从 0 开始的先序序号。 */
export interface SitemapNode {
  id: number;
  /** HTML Help 目录指定的 ImageNumber，未指定时按节点类型选图标。 */
  image_number?: number | null;
  parent_id: number | null;
  title: string;
  path: string | null;
  /** 不含问号的原始查询串。空字符串表示保留末尾的问号。 */
  query?: string | null;
  fragment: string | null;
  /** 书页数据。渲染前须依照 bridge 授权规则解析。 */
  href: string | null;
}

export interface Sitemap {
  schema_version: 1;
  book: BookId;
  nodes: SitemapNode[];
}

export interface SearchInput {
  scope:
    /** 省略 toc_node 搜本书，指定时搜该先序节点及其子树（0 是有效节点）。 */
    | { type: "session"; session: SessionId; toc_node?: number }
    /** 搜启动时的可见书库。session 仅绑定来源标签，省略时归主窗口。 */
    | { type: "library"; session?: SessionId };
  query: string;
  exact: boolean;
  /** 每本书的上限为 200，0 只计数。 */
  limit: number;
}

export interface SearchSnippet {
  text: string;
  /** 半开区间 [start, end)，以 UTF-16 code unit 计数，可直接用于 JS slice。 */
  highlights: [start: number, end: number][];
}

export interface SearchMatch {
  snippet: SearchSnippet;
  locator: Locator;
}

/** 在 CLI 页级结果字段之外，提供主界面使用的逐处定位。 */
export interface SearchHit {
  book: BookId;
  path: string;
  title: string;
  section_path: string[];
  snippet: SearchSnippet;
  locator: Locator;
  match_count: number;
  score: number;
  /** 按正文顺序返回至多 20 处。精确模式显示连续短语，相关性模式显示各匹配词。 */
  matches: SearchMatch[];
  /** 逐处匹配的总数，包含超出上限的匹配和相互重叠的匹配。 */
  matches_total: number;
}

export interface BookSearchHits {
  book: BookId;
  /** 截断前的匹配页数，非逐处命中数。 */
  total_pages: number;
  /** 只按本书的相关性排序、截断。不同组的分数不可比较。 */
  hits: SearchHit[];
}

export interface SearchReport {
  schema_version: 1;
  /** 结果达到 IPC 大小上限时，优先保留各组已计数的结果和靠前的命中。 */
  groups: BookSearchHits[];
  unavailable_books: BookId[];
}

export interface SearchProgress {
  /** 此次任务（全库或单书）已经处理的书数与总书数。 */
  books_done: number;
  books_total: number;
  /** 当前书的建索引页数。已有索引时为 0/0，切换书时重置。 */
  pages_done: number;
  pages_total: number;
}

export type SearchStatus =
  | { state: "running"; progress: SearchProgress }
  | { state: "finished"; result: SearchReport }
  | { state: "failed"; error: CommandError }
  | { state: "cancelled" };

export interface Bookmark {
  id: number;
  locator: Locator;
  /** 原始文档查询，不含问号。省略表示无查询，空字符串表示末尾有问号。 */
  query?: string;
  title: string;
  /** 至多 2000 个 Unicode 字符，未设置时省略。 */
  note?: string;
  created_at: number;
}

export interface BookmarkPatch {
  /** 至多 1024 个 Unicode 字符。 */
  title?: string;
  /** 至多 2000 个 Unicode 字符，传 null 清空，省略则保留原值。 */
  note?: string | null;
}

export interface AlinkResult {
  /** 缺少受支持的关联链接数据时为 false，前端可回退到关键词索引。 */
  available: boolean;
  /** 同一本书中的目标页，至多 100 项。 */
  pages: { title: string; path: string; query?: string | null; fragment: string | null }[];
}

export interface PageTarget {
  /** 条目的规范路径，保留实际大小写。找不到条目时是规范化后的请求路径。
   * Locator 写法用 %23 表示字面 #，用 %2523 / %2525 表示字面 %23 / %25。 */
  path: string;
  /** 原始查询串，不含 ?。 */
  query: string | null;
  /** 按本书编码解码的锚点，不含分隔符。 */
  fragment: string | null;
  /** 用本次会话的内容前缀重建，含查询和锚点，可直接设为 iframe src。 */
  url: string;
  exists: boolean;
}

export interface ImportReport {
  books: number;
  bookmarks: number;
  positions: number;
  settings: boolean;
  skipped: string[];
}

export type OpenRequest =
  | { type: "file"; path: string }
  | { type: "locator"; locator: Locator }
  | { type: "rejected"; error: CommandError };

export interface ExternalConfirmation {
  /** 原生对话框将显示此规范化地址。 */
  url: string;
  /** 绑定窗口加载代次和来源会话的一次性凭证，有效期两分钟。 */
  token: string;
}

export interface Commands {
  /** 仅桌面壳调用。窗口操作不接受 URL、脚本或目标窗口标识。 */
  desktop_window: { args: { action: "drag" | "zoom" | "general" | "appearance" | "agent" | "keys" | "close" | "import" }; result: null };
  pick_book: { args: undefined; result: string | null };
  /** 仅由主界面的用户操作触发。禁止把 bridge 消息映射到此命令。
   * 按 ID 打开时传 expectedBook，位置失效回退默认页时也须保留。文件或 locator.book
   * 与 expectedBook 不符时，在创建会话、登记书籍前返回 invalid_input。
   * recordOpen 省略或为 true 时照常记录最近打开。仅书籍主页预载传 false，必须带
   * expectedBook（缺失为 invalid_input），仅可打开仍在库且路径匹配的书（否则 not_found）。
   * 预载保留旧时间和位置，默认页重试也要保留 false 与 expectedBook。
   * 加入标签前按 session 标记预载，首次阅读前排除出 session.tabs 快照、最近页面和
   * 普通位置写入，包括切换外壳和退出时。丢弃迟到结果时关闭会话。 */
  open_book: { args: { path: string; locator?: Locator; expectedBook?: BookId; recordOpen?: boolean }; result: OpenedBook };
  close_session: { args: { session: SessionId }; result: null };
  /** 只能由主界面根据已授权的同书 navigate（newTab）调用，返回新标签独立会话。 */
  fork_session: { args: { session: SessionId }; result: OpenedBook };
  library_list: { args: undefined; result: Library };
  /** 仅由主界面的用户操作触发。禁止把 bridge 消息映射到此命令。
   * 重新定位用 pick_book 选路径并传原书 expectedBook。失配时写入前返回 invalid_input。
   * 只登记，不创建会话，不更新最近打开时间。 */
  library_add: { args: { path: string; expectedBook?: BookId }; result: LibraryBook };
  /** 仅由主界面的用户操作触发。 */
  library_remove: { args: { book: BookId }; result: null };
  book_toc: { args: { session: SessionId }; result: Sitemap };
  book_index: { args: { session: SessionId }; result: Sitemap };
  /** 仅由主界面响应用户选择 ALink 控件。BookId 取自当前标签。主界面须校验分号分隔原文至多 1024 个 UTF-16 单元。
   * 最多 32 个名称，每项最多 256 个 Unicode 字符。 */
  alink_lookup: { args: { book: BookId; keywords: string[] }; result: AlinkResult };
  search_start: { args: { request: SearchInput }; result: SearchJobId };
  /** 终态保留至多五分钟，最多八条任务。过期、淘汰或窗口重载后返回 not_found。 */
  search_status: { args: { job: SearchJobId }; result: SearchStatus };
  /** 请求取消，终态可查询。关闭对应标签或重载主界面时自动取消。 */
  search_cancel: { args: { job: SearchJobId }; result: null };
  bookmarks_list: { args: { book: BookId }; result: Bookmark[] };
  /** 仅由主界面的用户操作触发。标题至多 1024 个 Unicode 字符，备注至多 2000 个。 */
  bookmark_add: { args: { locator: Locator; title: string; note?: string; query?: string }; result: number };
  /** 仅由主界面的书签编辑操作触发，至少提供一个字段。 */
  bookmark_update: { args: { id: number; patch: BookmarkPatch }; result: null };
  /** 仅由主界面的用户操作触发。 */
  bookmark_remove: { args: { id: number }; result: null };
  /** 仅由主界面在用户打开目录时调用。未保存时返回空数组。 */
  toc_expansion_get: { args: { book: BookId }; result: number[] };
  /** 仅由主界面的目录展开或收起操作触发。整体替换，最多 100000 个先序序号（0–99999）。 */
  toc_expansion_set: { args: { book: BookId; ids: number[] }; result: null };
  position_get: { args: { book: BookId }; result: Locator | null };
  /** 仅预载会话首次进入正文时传 firstReadSession。阅读容器可见且已取得当前页位置后
   * 立即按书串行提交，短页主动采集，无需等滚动、节流或 pagehide。关闭会话前等待提交。
   * 同一会话只成功一次，时间与位置一起落库。成功后刷新书库和标签快照，后续滚动省略
   * 此字段，只更新位置。不要让迟到回执清除其他会话的标记或覆盖更新的位置。
   * storage 回滚后可用同一有效会话和最新位置重试。session_closed 表示关闭或重载，
   * not_found 表示书库归属已变化，invalid_input 表示位置无效、跨书、非预载或已提交。
   * 失败时不可去掉会话参数重发首次写入。 */
  position_set: { args: { locator: Locator; firstReadSession?: SessionId }; result: null };
  settings_get: { args: undefined; result: JsonObject };
  /** 按顶层键合并。macOS 主窗口和设置窗口对 reading.defaults 仅提交有改动的子字段。 */
  settings_merge: { args: { patch: JsonObject }; result: null };
  /** 仅由主界面的用户操作触发。禁止把 bridge 消息映射到此命令。 */
  import_v1: { args: { directory?: string }; result: ImportReport };
  /** 规范化来源标签请求的外链，并生成一次性凭证。 */
  prepare_external_link: { args: { session: SessionId; url: string }; result: ExternalConfirmation };
  /** 由原生对话框显示规范化地址。用户明确选择打开且凭证仍有效时才交给系统。 */
  open_external_link: { args: { token: string }; result: { opened: boolean } };
  /** 跨书跳转唯一入口。传入来源标签与保持传输层编码的完整 _chimera/open-book URL。 */
  resolve_open_book: { args: { session: SessionId; href: string }; result: OpenedBook };
  /** 仅供主界面处理已授权的同书导航、目录或书签。传入本次会话内的完整内容地址。 */
  resolve_page_target: { args: { session: SessionId; href: string }; result: PageTarget };
  /** 取出且清空本次积累的系统打开请求。 */
  take_open_requests: { args: undefined; result: OpenRequest[] };
}

// 只扩展调用方类型。候选移动命令由宿主单独授权。
type InvokeCommands = Commands & MobileReaderCommands;
type Command = keyof InvokeCommands;
type Args<C extends Command> = InvokeCommands[C]["args"];
type Result<C extends Command> = InvokeCommands[C]["result"];

declare global {
  interface Window {
    /** 仅由已接入阅读视图的主窗口在顶层文档启动前定义。 */
    readonly chimeraNativeReader?: 1;
    /** macOS 原生窗口类型，由宿主在本地顶层文档中注入。 */
    chimeraMacWindow?: "main" | "preferences";
    /** 由本地主 WebView 的初始化脚本提供。 */
    chimeraInvoke?: <C extends Command>(command: C, args?: Args<C>) => Promise<Result<C>>;
  }
}

function normalizeError(error: unknown): CommandError {
  if (typeof error === "object" && error !== null && "code" in error) {
    const candidate = error.code;
    const code = errorCodes.find(code => code === candidate);
    if (code) return { code };
  }
  const message = typeof error === "string" ? error : error instanceof Error ? error.message : "";
  if (/^invalid args `[^`]+` for command `[^`]+`:/i.test(message)) {
    return { code: "invalid_input" };
  }
  if (/not allowed|explicitly denied|denied by ACL/i.test(message)) {
    return { code: "forbidden" };
  }
  return { code: "internal" };
}

/** Tauri 业务及传输错误统一以 CommandError 拒绝 Promise。 */
export async function invokeCommand<C extends Command>(
  command: C,
  ...args: undefined extends Args<C> ? [args?: Args<C>] : [args: Args<C>]
): Promise<Result<C>> {
  const invoke = window.chimeraInvoke;
  if (!invoke) throw { code: "forbidden" } satisfies CommandError;
  try {
    return await invoke(command, args[0]);
  } catch (error) {
    throw normalizeError(error);
  }
}
