/** WP2.2 IPC 契约。只在 Chimera 的顶层应用文档中导入。 */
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
  parent_id: number | null;
  title: string;
  path: string | null;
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
    | { type: "session"; session: SessionId; toc_node?: number }
    /** 从标签发起时可绑定来源，省略时归主窗口。 */
    | { type: "library"; session?: SessionId };
  query: string;
  exact: boolean;
  /** 每本书的上限为 200，0 只计数。 */
  limit: number;
}

/** 字段结构与 CLI search.schema.json 的 hit 共用。 */
export interface SearchHit {
  book: BookId;
  path: string;
  title: string;
  section_path: string[];
  snippet: {
    text: string;
    /** 半开区间 [start, end)，以 UTF-16 code unit 计数，可直接用于 JS slice。 */
    highlights: [start: number, end: number][];
  };
  locator: Locator;
  match_count: number;
  score: number;
}

export interface BookSearchHits {
  book: BookId;
  total_pages: number;
  /** 只按本书的相关性排序、截断。不同组的分数不可比较。 */
  hits: SearchHit[];
}

export interface SearchReport {
  schema_version: 1;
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
  title: string;
  created_at: number;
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
  pick_book: { args: undefined; result: string | null };
  /** 仅由主界面的用户操作触发。禁止把 bridge 消息映射到此命令。 */
  open_book: { args: { path: string; locator?: Locator }; result: OpenedBook };
  close_session: { args: { session: SessionId }; result: null };
  /**
   * 为同一本书创建独立的新会话（新凭证、新 content_base），用于在新标签打开同书页面。
   * 来源会话已关闭时返回 session_closed。（WP2.2b 实现；合并时以 WP2.2b 为准。）
   */
  fork_session: { args: { session: SessionId }; result: OpenedBook };
  library_list: { args: undefined; result: Library };
  /** 仅由主界面的用户操作触发。禁止把 bridge 消息映射到此命令。 */
  library_add: { args: { path: string }; result: LibraryBook };
  library_remove: { args: { book: BookId }; result: null };
  book_toc: { args: { session: SessionId }; result: Sitemap };
  book_index: { args: { session: SessionId }; result: Sitemap };
  search_start: { args: { request: SearchInput }; result: SearchJobId };
  /** 终态保留至多五分钟，最多八条任务。过期、淘汰或窗口重载后返回 not_found。 */
  search_status: { args: { job: SearchJobId }; result: SearchStatus };
  /** 请求取消，终态可查询。关闭对应标签或重载主界面时自动取消。 */
  search_cancel: { args: { job: SearchJobId }; result: null };
  bookmarks_list: { args: { book: BookId }; result: Bookmark[] };
  bookmark_add: { args: { locator: Locator; title: string }; result: number };
  bookmark_remove: { args: { id: number }; result: null };
  position_get: { args: { book: BookId }; result: Locator | null };
  position_set: { args: { locator: Locator }; result: null };
  settings_get: { args: undefined; result: JsonObject };
  settings_merge: { args: { patch: JsonObject }; result: null };
  /** 仅由主界面的用户操作触发。禁止把 bridge 消息映射到此命令。 */
  import_v1: { args: { directory?: string }; result: ImportReport };
  /** 规范化来源标签请求的外链，并生成一次性凭证。 */
  prepare_external_link: { args: { session: SessionId; url: string }; result: ExternalConfirmation };
  /** 由原生对话框显示规范化地址。用户明确选择打开且凭证仍有效时才交给系统。 */
  open_external_link: { args: { token: string }; result: { opened: boolean } };
  /** 跨书跳转唯一入口。传入来源标签与保持传输层编码的完整 _chimera/open-book URL。 */
  resolve_open_book: { args: { session: SessionId; href: string }; result: OpenedBook };
  /** 取出且清空本次积累的系统打开请求。 */
  take_open_requests: { args: undefined; result: OpenRequest[] };
}

type Command = keyof Commands;
type Args<C extends Command> = Commands[C]["args"];
type Result<C extends Command> = Commands[C]["result"];

declare global {
  interface Window {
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
