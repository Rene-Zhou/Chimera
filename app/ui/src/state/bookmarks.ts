/**
 * 书签（F9）：按书缓存，存完整 Locator（C9），字号、宽度变化后仍回到同一段落。
 * 契约中书签只有 title，没有备注字段，也没有更新命令；备注暂存在设置 `bookmarks.notes`（按书签 ID），
 * 删除书签时一并删除。见交付报告中的契约变更建议。
 */
import { create } from "zustand";
import type { Locator } from "../../../bridge/protocol";
import { errorCode, invokeCommand, type Bookmark } from "../ipc/client";
import { NOTE_MAX, useSettings } from "./settings";

interface BookmarksState {
  byBook: Record<string, Bookmark[]>;
  status: Record<string, "loading" | "ready" | "error">;
  load(book: string, force?: boolean): Promise<void>;
  add(locator: Locator, title: string): Promise<number | null>;
  remove(id: number, book: string): Promise<boolean>;
  setNote(id: number, note: string): void;
}

/** 在途的列表加载：判断“当前页是否已有书签”前必须等它完成。 */
const inflight = new Map<string, Promise<void>>();

export const useBookmarks = create<BookmarksState>((set, get) => ({
  byBook: {},
  status: {},
  load(book, force = false) {
    const pending = inflight.get(book);
    if (pending && !force) return pending;
    if (!force && get().status[book] === "ready") return Promise.resolve();
    set((s) => ({ status: { ...s.status, [book]: "loading" } }));
    const run: Promise<void> = (async () => {
      await Promise.resolve();
      try {
        const list = await invokeCommand("bookmarks_list", { book });
        set((s) => ({ byBook: { ...s.byBook, [book]: list }, status: { ...s.status, [book]: "ready" } }));
      } catch (e) {
        void errorCode(e);
        set((s) => ({ status: { ...s.status, [book]: "error" } }));
      } finally {
        if (inflight.get(book) === run!) inflight.delete(book);
      }
    })();
    inflight.set(book, run);
    return run;
  },
  async add(locator, title) {
    try {
      const id = await invokeCommand("bookmark_add", { locator, title: title.slice(0, 512) });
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
      const notes = useSettings.getState().bookmarkNotes;
      if (String(id) in notes) {
        const { [String(id)]: _gone, ...rest } = notes;
        useSettings.getState().set("bookmarkNotes", rest);
      }
      return true;
    } catch {
      return false;
    }
  },
  setNote(id, note) {
    const notes = { ...useSettings.getState().bookmarkNotes };
    const text = note.trim().slice(0, NOTE_MAX);
    if (text) notes[String(id)] = text;
    else delete notes[String(id)];
    useSettings.getState().set("bookmarkNotes", notes);
  },
}));

/** 当前页的书签：先精确匹配路径，再大小写不敏感匹配（与 Rust `PathIndex::lookup` 一致）。 */
export function bookmarkForPath(list: readonly Bookmark[] | undefined, path: string | null): Bookmark | null {
  if (!list || !path) return null;
  const key = path.toLowerCase();
  return list.find((b) => b.locator.path === path) ?? list.find((b) => b.locator.path.toLowerCase() === key) ?? null;
}
