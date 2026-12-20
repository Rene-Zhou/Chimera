/**
 * 书签（F9）：按书缓存，存完整 Locator（C9），字号、宽度变化后仍回到同一段落。
 * 备注随书签保存（`bookmark_update` 的 `note`，WP2.2b）；WP2.4 暂存在设置 `bookmarks.notes` 的旧备注
 * 由 reader/migrate.ts 在启动时迁移。
 *
 * 列表状态区分“加载中”“加载失败”“已加载”：失败时不能当作“没有书签”（否则 ⌘D 会重复添加）。
 */
import { isDocumentQuery } from "../lib/paths";
import { create } from "zustand";
import type { Locator } from "../../../bridge/protocol";
import { invokeCommand, type Bookmark } from "../ipc/client";
import { NOTE_MAX } from "./settings";

export type BookmarkListStatus = "loading" | "ready" | "error";

interface BookmarksState {
  byBook: Record<string, Bookmark[]>;
  status: Record<string, BookmarkListStatus>;
  /** 加载（或强制重新加载）一本书的书签；返回加载后的状态。 */
  load(book: string, force?: boolean): Promise<BookmarkListStatus>;
  add(locator: Locator, title: string, query?: string | null): Promise<number | null>;
  remove(id: number, book: string): Promise<boolean>;
  /** 修改备注（空字符串清空）。成功时更新本地列表。 */
  setNote(id: number, book: string, note: string): Promise<boolean>;
  /** 修改名称（去掉首尾空白后不能为空，至多 1024 个字符）。成功时更新本地列表。 */
  rename(id: number, book: string, title: string): Promise<boolean>;
  /** 清空缓存（v1 导入之后）。 */
  reset(): void;
}

/** 在途的列表加载：判断“当前页是否已有书签”前必须等它完成。 */
const inflight = new Map<string, Promise<BookmarkListStatus>>();

export const useBookmarks = create<BookmarksState>((set, get) => ({
  byBook: {},
  status: {},
  load(book, force = false) {
    const pending = inflight.get(book);
    if (pending && !force) return pending;
    if (!force && get().status[book] === "ready") return Promise.resolve("ready");
    set((s) => ({ status: { ...s.status, [book]: "loading" } }));
    const run: Promise<BookmarkListStatus> = (async () => {
      await Promise.resolve();
      try {
        const list = await invokeCommand("bookmarks_list", { book });
        // 只接受属于这本书的项（防御：列表由 Rust 按 BookId 过滤）。
        const own = list.filter((b) => b.locator.book === book && (b.query === undefined || isDocumentQuery(b.query)));
        if (inflight.get(book) !== run!) return "error" as const;
        set((s) => ({ byBook: { ...s.byBook, [book]: own }, status: { ...s.status, [book]: "ready" } }));
        return "ready" as const;
      } catch {
        if (inflight.get(book) === run!) set((s) => ({ status: { ...s.status, [book]: "error" } }));
        return "error" as const;
      } finally {
        if (inflight.get(book) === run!) inflight.delete(book);
      }
    })();
    inflight.set(book, run);
    return run;
  },
  async add(locator, title, query) {
    try {
      const id = await invokeCommand("bookmark_add", { locator, ...(query != null && { query }), title: [...title].slice(0, 1024).join("") });
      await get().load(locator.book, true);
      return id;
    } catch {
      return null;
    }
  },
  async remove(id, book) {
    try {
      await invokeCommand("bookmark_remove", { id });
      set((s) => ({ byBook: { ...s.byBook, [book]: (s.byBook[book] ?? []).filter((b) => b.id !== id) } }));
      return true;
    } catch {
      return false;
    }
  },
  async setNote(id, book, note) {
    const text = [...note.trim()].slice(0, NOTE_MAX).join("");
    try {
      await invokeCommand("bookmark_update", { id, patch: { note: text ? text : null } });
    } catch {
      return false;
    }
    set((s) => ({
      byBook: {
        ...s.byBook,
        [book]: (s.byBook[book] ?? []).map((b) => {
          if (b.id !== id) return b;
          const { note: _old, ...rest } = b;
          return text ? { ...rest, note: text } : rest;
        }),
      },
    }));
    return true;
  },
  async rename(id, book, title) {
    const text = [...title.trim()].slice(0, 1024).join("");
    if (!text) return false;
    try {
      await invokeCommand("bookmark_update", { id, patch: { title: text } });
    } catch {
      return false;
    }
    set((s) => ({ byBook: { ...s.byBook, [book]: (s.byBook[book] ?? []).map((b) => (b.id === id ? { ...b, title: text } : b)) } }));
    return true;
  },
  reset() {
    inflight.clear();
    set({ byBook: {}, status: {} });
  },
}));

/**
 * 当前页的书签：书签的 BookId、路径与查询串都必须与当前页完全一致（路径是条目的规范写法，不折叠大小写；
 * 删除等破坏性操作不能依据模糊匹配）。
 */
export function bookmarkForPage(list: readonly Bookmark[] | undefined, book: string, path: string | null, query: string | null = null): Bookmark | null {
  if (!list || !path) return null;
  return list.find((b) => b.locator.book === book && b.locator.path === path && (b.query ?? null) === query) ?? null;
}
