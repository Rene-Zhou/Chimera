/**
 * 后端访问的唯一入口：转出 app/ipc/commands.ts 的 `invokeCommand` 与类型（契约，不在此修改）。
 * 只在主界面文档中使用；任何内容消息都不得映射到 open_book、library_add、import_v1、pick_book。
 */
export { invokeCommand } from "../../../ipc/commands";
export type {
  AlinkResult,
  BookId,
  BookInfo,
  Bookmark,
  BookmarkPatch,
  BookSearchHits,
  CommandError,
  CommandErrorCode,
  ExternalConfirmation,
  ImportReport,
  JsonObject,
  Json,
  Library,
  LibraryBook,
  OpenedBook,
  OpenRequest,
  PageTarget,
  SearchHit,
  SearchInput,
  SearchMatch,
  SearchJobId,
  SearchProgress,
  SearchReport,
  SearchStatus,
  SessionId,
  Sitemap,
  SitemapNode,
} from "../../../ipc/commands";
import type { CommandError, CommandErrorCode } from "../../../ipc/commands";

/** invokeCommand 以 CommandError 拒绝；其他异常一律视为 internal。 */
export function errorCode(error: unknown): CommandErrorCode {
  if (typeof error === "object" && error !== null && "code" in error && typeof (error as CommandError).code === "string") {
    return (error as CommandError).code;
  }
  return "internal";
}

/** 后端是否可用（主 WebView 的初始化脚本或测试注入了 chimeraInvoke）。 */
export function backendAvailable(): boolean {
  return typeof window.chimeraInvoke === "function";
}
