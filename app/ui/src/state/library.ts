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

/** 精确跳转时 not_found / invalid_input 也可能指页面。平台未启用内容显示与文件无关。 */
export function unavailableFile(error: unknown, exact = false): boolean {
  const code = errorCode(error);
  return code === "io" || code === "book" || (!exact && (code === "not_found" || code === "invalid_input"));
}

let refreshId = 0;

const operations = new Map<string, Promise<void>>();
const changedAt = new Map<string, number>();
let sequence = 0;
let inFlight = 0;
type ConfirmRegistration = (book: string, file: string) => Promise<LibraryBook | undefined>;

/** 同一书的 IPC 依次提交。前项失败不阻塞后项，最后一项结束时释放队列。 */
function enqueue<T>(book: string, run: () => Promise<T>): Promise<T> {
  const result = (operations.get(book) ?? Promise.resolve()).then(run);
  const done = () => { if (operations.get(book) === tail) operations.delete(book); };
  const tail = result.then(done, done);
  operations.set(book, tail);
  return result;
}

/**
 * open_book 也会写库，移出和改址须等同书在途写入结束。登记变更在排队时就作废旧打开，
 * 旧请求只能释放自己的会话。文件路径仅提示排队身份，实际身份由宿主确认。
 */
export async function withBookOperation<T>(
  book: string | undefined, kind: "open" | "change" | "file",
  run: (current: () => boolean, confirm?: ConfirmRegistration) => Promise<T>,
): Promise<T> {
  const order = ++sequence;
  const earlier = kind === "file" ? new Map(operations) : null;
  if (book && kind !== "open") changedAt.set(book, order);
  let actual = book;
  const current = () => !actual || (changedAt.get(actual) ?? 0) <= order;
  const confirm = async (id: string, file: string) => {
    actual = id;
    if (id === book || !current()) return;
    changedAt.set(id, order);
    // 在新路径认出同一本书时，之前的移出或打开可能仍在写库。只等发起前已在途的同书操作，
    // 避免两个换书请求互等。核对后仅在登记已被覆盖时按实际身份补登记，不重复打开或移出。
    const prior = earlier?.get(id);
    if (!prior) return;
    await prior;
    if (!current()) return;
    return enqueue(id, async () => {
      if (!current()) return;
      const { books } = await invokeCommand("library_list");
      const saved = books.find(b => b.book === id);
      if (!current() || saved?.file === file) return saved;
      return invokeCommand("library_add", { path: file, expectedBook: id });
    });
  };
  const start = () => run(current, earlier ? confirm : undefined);
  inFlight++;
  try {
    return await (book ? enqueue(book, start) : start());
  } finally {
    if (--inFlight === 0) changedAt.clear();
  }
}

/** 书库按身份打开前后都核对路径，避免旧文件的错误作用到新文件上。 */
export function libraryFile(book: string): string | undefined {
  return useLibrary.getState().books.find(b => b.book === book)?.file;
}

/** 仅用于把已知路径的显式打开和添加排在同一本书的移出之后。 */
export function bookAt(file: string): string | undefined {
  return useLibrary.getState().books.find(b => b.file === file)?.book;
}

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
    const previous = expectedBook && libraryFile(expectedBook);
    if (expectedBook && !previous) return;
    set({ picking: true });
    let path;
    try {
      path = await invokeCommand("pick_book");
    } catch (e) {
      if (errorCode(e) !== "cancelled") set({ issue: { book: expectedBook ?? null, text: i18n.t("library.addFailed") } });
      return;
    } finally {
      set({ picking: false });
    }
    if (!path) return;
    await withBookOperation(expectedBook ?? bookAt(path), expectedBook ? "change" : "file", async (current, confirm) => {
      const valid = () => current() && (!expectedBook || previous === libraryFile(expectedBook));
      if (!valid()) return;
      try {
        let added = await invokeCommand("library_add", expectedBook ? { path, expectedBook } : { path });
        if (confirm) added = await confirm(added.book, added.file) ?? added;
        if (!valid()) return;
        if (expectedBook && added.book !== expectedBook) throw { code: "invalid_input" };
        const prev = get();
        const books = prev.books.filter(b => b.book !== added.book && b.file !== added.file);
        const unavailable = new Set(prev.unavailable);
        unavailable.delete(added.book);
        set({ books: sortLibrary([...books, added]), unavailable, revision: prev.revision + 1, issue: null });
        toast(i18n.t(expectedBook ? "library.relocated" : "library.addedBook"));
        await get().refresh();
      } catch (e) {
        if (!valid() || errorCode(e) === "cancelled") return;
        const text = i18n.t(expectedBook && errorCode(e) === "invalid_input" ? "library.wrongBook" : "library.addFailed");
        set({ issue: { book: expectedBook ?? null, text } });
      }
    });
  },
  remove(book) {
    return withBookOperation(book, "change", async current => {
      if (!libraryFile(book)) return false;
      try {
        await invokeCommand("library_remove", { book });
        ++refreshId;
        const prev = get();
        const books = prev.books.filter(b => b.book !== book);
        set({ books, revision: prev.revision + 1, issue: null });
        get().mark(book, false);
        return current();
      } catch {
        if (current()) set({ issue: { book, text: i18n.t("library.removeFailed") } });
        return false;
      }
    });
  },
}));
