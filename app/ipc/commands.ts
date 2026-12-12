/** WP2.2 IPC 契约草案。只在 Chimera 的顶层应用文档中导入。 */
import type { Locator } from "../bridge/protocol";

/** 文件内容的 SHA-256，小写十六进制。 */
export type BookId = string;
/** 由 Rust 注册，随标签关闭而撤销。只在主界面保留。 */
export type SessionId = string;
export type SearchJobId = string;
export type Json = string | number | boolean | null | Json[] | JsonObject;
export interface JsonObject { [key: string]: Json }

export type CommandErrorCode =
  | "invalid_input"
  | "not_found"
  | "ambiguous"
  | "session_closed"
  | "forbidden"
  | "book"
  | "storage"
  | "search"
  | "busy"
  | "io"
  | "internal";

export interface CommandError { code: CommandErrorCode }

export interface OpenedBook {
  schema_version: 1;
  book: BookId;
  file: string;
  title: string;
  /** CHM 原始默认页元数据。用 url 加载当前页面。 */
  default_topic: string | null;
  lcid: number | null;
  encoding: string;
  entry_count: number;
  session: SessionId;
  /** 以 / 结尾，含会话凭证。禁止传给其他书页、持久化或记录。 */
  content_base: string;
  url: string;
  /** 深链接提供的精确定位，供 WP2.3 的 bridge 消费。 */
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
  scope: { type: "session"; session: SessionId; toc_node?: number } | { type: "library" };
  query: string;
  exact: boolean;
  /** 0 只计数，上限 200。 */
  limit: number;
}

export interface SearchHit {
  book: BookId;
  path: string;
  title: string;
  section_path: string[];
  snippet: { text: string; highlights: [start: number, end: number][] };
  locator: Locator;
  match_count: number;
  score: number;
}

export type SearchStatus =
  | { state: "running"; progress: { books_done: number; books_total: number; pages_done: number; pages_total: number } }
  | { state: "finished"; result: {
      schema_version: 1;
      book: BookId | null;
      total_pages: number;
      hits: SearchHit[];
      unavailable_books: BookId[];
    } }
  | { state: "failed"; error: CommandError };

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

export type OpenRequest = { type: "file"; path: string } | { type: "locator"; locator: Locator };

export interface Commands {
  pick_book: { args: undefined; result: string | null };
  open_book: { args: { path: string; locator?: Locator }; result: OpenedBook };
  close_session: { args: { session: SessionId }; result: null };
  library_list: { args: undefined; result: Library };
  library_add: { args: { path: string }; result: LibraryBook };
  library_remove: { args: { book: BookId }; result: null };
  book_toc: { args: { session: SessionId }; result: Sitemap };
  book_index: { args: { session: SessionId }; result: Sitemap };
  search_start: { args: { request: SearchInput }; result: SearchJobId };
  search_status: { args: { job: SearchJobId }; result: SearchStatus };
  bookmarks_list: { args: { book: BookId }; result: Bookmark[] };
  bookmark_add: { args: { locator: Locator; title: string }; result: number };
  bookmark_remove: { args: { id: number }; result: null };
  position_get: { args: { book: BookId }; result: Locator | null };
  position_set: { args: { locator: Locator }; result: null };
  settings_get: { args: undefined; result: JsonObject };
  settings_merge: { args: { patch: JsonObject }; result: null };
  import_v1: { args: { directory?: string }; result: ImportReport };
  /** 仅当主界面得到用户确认后调用。 */
  open_external: { args: { url: string; confirmed: true }; result: null };
  /** 传入来源标签和完整的 _chimera/open-book URL，保持传输层编码。成功时创建新会话。 */
  resolve_open_book: { args: { session: SessionId; href: string }; result: OpenedBook };
  /** 取出且清空本次积累的系统打开请求。 */
  take_open_requests: { args: undefined; result: OpenRequest[] };
  /** 仅 debug 冒烟入口。 */
  smoke_setup: { args: undefined; result: { a: OpenedBook; b: OpenedBook; benchmark: OpenedBook | null } };
  /** 仅 debug 冒烟入口。无 code 表示通过。 */
  smoke_finish: { args: { code?: string; benchmark?: boolean } | undefined; result: null };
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

/** Tauri 业务错误会以 CommandError 拒绝 Promise。 */
export function invokeCommand<C extends Command>(
  command: C,
  ...args: undefined extends Args<C> ? [args?: Args<C>] : [args: Args<C>]
): Promise<Result<C>> {
  const invoke = window.chimeraInvoke;
  if (!invoke) return Promise.reject({ code: "forbidden" } satisfies CommandError);
  return invoke(command, args[0]);
}
