/** 书库（L1）。登记与重新定位只改变书库，不创建阅读会话。 */
import { create } from "zustand";
import { errorCode, invokeCommand, type LibraryBook } from "../ipc/client";
import { toast } from "./ui";
import i18n from "../i18n";

interface LibraryState {
  books: LibraryBook[];
  status: "idle" | "loading" | "ready" | "error";
  /** 可检索的书或文件改变时更新，最近打开时间不影响结果。 */
  revision: number;
  unavailable: ReadonlySet<string>;
  picking: boolean;
  issue: { book: string | null; text: string } | null;
  refresh(): Promise<void>;
  remove(book: string): Promise<boolean>;
  pick(expectedBook?: string): Promise<void>;
  mark(book: string, unavailable: boolean): void;
}

/** 最近打开的在前，其余按加入时间。 */
export function sortLibrary(books: readonly LibraryBook[]): LibraryBook[] {
  return [...books].sort((a, b) => (b.last_opened_at ?? -1) - (a.last_opened_at ?? -1) || b.added_at - a.added_at);
}

/** 书文件无法使用或身份不匹配；存储故障和繁忙不改变书籍可用性。 */
export function unavailableFile(error: unknown): boolean {
  return ["not_found", "invalid_input", "io", "book", "content_unavailable"].includes(errorCode(error));
}

let refreshId = 0;

export const useLibrary = create<LibraryState>((set, get) => ({
  books: [],
  status: "idle",
  revision: 0,
  unavailable: new Set(),
  picking: false,
  issue: null,
  mark(book, missing) {
    if (get().unavailable.has(book) === missing) return;
    const unavailable = new Set(get().unavailable);
    if (missing) unavailable.add(book);
    else unavailable.delete(book);
    set({ unavailable });
  },
  async refresh() {
    const id = ++refreshId;
    if (get().status === "idle") set({ status: "loading" });
    try {
      const { books } = await invokeCommand("library_list");
      if (id !== refreshId) return;
      const prev = get();
      const old = new Map(prev.books.map(b => [b.book, b]));
      const unchanged = (b: LibraryBook) => {
        const before = old.get(b.book);
        return before?.file === b.file && before.mtime === b.mtime && before.size === b.size;
      };
      const changed = books.length !== old.size || !books.every(unchanged);
      const unavailable = new Set(books.filter(b => prev.unavailable.has(b.book) && (!old.has(b.book) || unchanged(b))).map(b => b.book));
      set({ books: sortLibrary(books), status: "ready", unavailable, revision: prev.revision + Number(changed) });
    } catch {
      if (id === refreshId) set({ status: "error" });
    }
  },
  async pick(expectedBook) {
    if (get().picking) return;
    set({ picking: true });
    try {
      const path = await invokeCommand("pick_book");
      if (!path) return;
      const added = await invokeCommand("library_add", expectedBook ? { path, expectedBook } : { path });
      if (expectedBook && added.book !== expectedBook) throw { code: "invalid_input" };
      // 先应用已提交的变化，刷新再核对完整列表。原路径重新登记也可能恢复可用性。
      const prev = get();
      const books = prev.books.filter(b => b.book !== added.book && b.file !== added.file);
      const unavailable = new Set(prev.unavailable);
      unavailable.delete(added.book);
      set({ books: sortLibrary([...books, added]), unavailable, revision: prev.revision + 1, issue: null });
      toast(i18n.t(expectedBook ? "library.relocated" : "library.addedBook"));
      await get().refresh();
    } catch (e) {
      const code = errorCode(e);
      if (code !== "cancelled") {
        const text = i18n.t(expectedBook && code === "invalid_input" ? "library.wrongBook" : "library.addFailed");
        set({ issue: { book: expectedBook ?? null, text } });
      }
    } finally {
      set({ picking: false });
    }
  },
  async remove(book) {
    try {
      await invokeCommand("library_remove", { book });
      ++refreshId;
      const prev = get();
      const books = prev.books.filter(b => b.book !== book);
      set({ books, revision: prev.revision + 1, issue: null });
      get().mark(book, false);
      return true;
    } catch {
      set({ issue: { book, text: i18n.t("library.removeFailed") } });
      return false;
    }
  },
}));
