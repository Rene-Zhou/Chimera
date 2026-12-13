/** 书库（L1）：列表、打开、移出书库（保留阅读数据）。 */
import { create } from "zustand";
import { errorCode, invokeCommand, type LibraryBook } from "../ipc/client";

interface LibraryState {
  books: LibraryBook[];
  status: "idle" | "loading" | "ready" | "error";
  refresh(): Promise<void>;
  remove(book: string): Promise<boolean>;
}

/** 最近打开的在前，其余按加入时间。 */
export function sortLibrary(books: readonly LibraryBook[]): LibraryBook[] {
  return [...books].sort((a, b) => (b.last_opened_at ?? -1) - (a.last_opened_at ?? -1) || b.added_at - a.added_at);
}

export const useLibrary = create<LibraryState>((set, get) => ({
  books: [],
  status: "idle",
  async refresh() {
    if (get().status === "idle") set({ status: "loading" });
    try {
      const library = await invokeCommand("library_list");
      set({ books: sortLibrary(library.books), status: "ready" });
    } catch (e) {
      set({ status: errorCode(e) === "forbidden" ? "error" : "error" });
    }
  },
  async remove(book) {
    try {
      await invokeCommand("library_remove", { book });
      set({ books: get().books.filter((b) => b.book !== book) });
      return true;
    } catch {
      return false;
    }
  },
}));
