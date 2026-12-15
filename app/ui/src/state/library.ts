/** 书库（L1）。登记与重新定位只改变书库，不创建阅读会话。 */
import { create } from "zustand";
import { errorCode, invokeCommand, type LibraryBook } from "../ipc/client";
import { toast } from "./ui";
import i18n from "../i18n";

// open_book 已提交登记，但只有 library_list 才返回文件属性与时间戳。
type LibraryEntry = Pick<LibraryBook, "book" | "file" | "title"> & Partial<LibraryBook>;

interface LibraryState {
  books: LibraryEntry[];
  /** 写库成功后先合并身份，列表返回时再补齐元数据。 */
  registered(entry: LibraryEntry, added?: boolean): void;
  status: "idle" | "loading" | "ready" | "error";
  /** 可检索的书或文件改变时更新，最近打开时间不影响结果。 */
  revision: number;
  /** 由主动登记或移出改变的书。即使登记文件相同，成功后也会产生新对象。 */
  registration: { book: string; file?: string } | null;
  unavailable: ReadonlySet<string>;
  picking: boolean;
  issue: { book: string | null; text: string } | null;
  /** 本次读取或更新的读取已成功，才可据此判断书籍是否仍可见。 */
  refresh(): Promise<boolean>;
  remove(book: string): Promise<boolean>;
  pick(expectedBook?: string): Promise<boolean>;
  mark(book: string, unavailable: boolean): void;
}

/** 最近打开的在前，其余按加入时间。 */
export function sortLibrary<T extends LibraryEntry>(books: readonly T[]): T[] {
  return [...books].sort((a, b) => (b.last_opened_at ?? -1) - (a.last_opened_at ?? -1) || (b.added_at ?? 0) - (a.added_at ?? 0));
}

/** 精确跳转时 not_found / invalid_input 也可能指页面。平台未启用内容显示与文件无关。 */
export function unavailableFile(error: unknown, exact = false): boolean {
  const code = errorCode(error);
  return code === "io" || code === "book" || (!exact && (code === "not_found" || code === "invalid_input"));
}

// 每次读取只保留此后本地确认过的 ID 与规范路径。移出 A 不应丢弃同一批里的 B。
let nextRead = 0;
let appliedRead = 0;
const reads = new Set<{ ids: Set<string>; files: Set<string> }>();

function protect(book: string, file?: string) {
  for (const read of reads) {
    read.ids.add(book);
    if (file) read.files.add(file);
  }
}

interface Write {
  order: number;
  book: string | undefined;
  started: boolean;
  done: Promise<void>;
}

const writes = new Set<Write>();
const changedAt = new Map<string, number>();
let sequence = 0;
let inFlight = 0;

/**
 * 按 ID 的操作只与同书串行。未绑定文件可能是任意一本书，必须等先前写入完成；
 * 后发的移出、改址和文件操作也必须等它的写入结果。按 ID 打开其他书可越过尚未
 * 开始的文件操作，但不能越过正在写的文件。只等前项或已开始的项，避免相互等待。
 * finishWrite 先合并宿主已确认的登记，再放行后续写入。current 只决定是否仍可
 * 接纳会话或提示，不能用来撤销已经提交的登记。
 */
export async function withBookOperation<T>(
  book: string | undefined, kind: "open" | "change" | "file",
  run: (current: () => boolean, finishWrite: (entry?: LibraryEntry, added?: boolean) => void) => Promise<T>,
): Promise<T> {
  const order = ++sequence;
  if (book && kind === "change") changedAt.set(book, order);
  let actual = book;
  const current = () => !actual || (changedAt.get(actual) ?? 0) <= order;
  let release!: () => void;
  const done = new Promise<void>(resolve => { release = resolve; });
  const write: Write = { order, book, started: false, done };
  const finishWrite = (entry?: LibraryEntry, added = false) => {
    if (!writes.has(write)) return;
    if (entry) {
      if (kind === "file") {
        actual = entry.book;
        if (current()) changedAt.set(actual, order);
      }
      useLibrary.getState().registered(entry, added);
    }
    writes.delete(write);
    release();
  };
  writes.add(write);
  inFlight++;
  try {
    for (;;) {
      const blocker = [...writes].find(other => {
        if (other === write || (other.book && book && other.book !== book)) return false;
        return other.started || (other.order < order && (kind !== "open" || !!other.book));
      });
      if (!blocker) break;
      await blocker.done;
    }
    write.started = true;
    return await run(current, finishWrite);
  } finally {
    finishWrite();
    if (--inFlight === 0) changedAt.clear();
  }
}

/** 书库按身份打开前后都核对路径，避免旧文件的错误作用到新文件上。 */
export function libraryFile(book: string): string | undefined {
  return useLibrary.getState().books.find(b => b.book === book)?.file;
}

export const useLibrary = create<LibraryState>((set, get) => ({
  books: [],
  status: "idle",
  revision: 0,
  registration: null,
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
  registered(entry, added = false) {
    const { book, file } = entry;
    const prev = get();
    const before = prev.books.find(b => b.book === book);
    protect(book, file);
    const books = prev.books.filter(b => b.book !== book && b.file !== file);
    const unavailable = new Set(prev.unavailable);
    unavailable.delete(book);
    for (const old of prev.books) {
      if (old.book !== book && old.file === file) {
        protect(old.book);
        unavailable.delete(old.book);
      }
    }
    const changed = added || before?.file !== file || books.length !== prev.books.length - 1;
    const saved = before?.file === file ? { ...before, ...entry } : entry;
    set({
      books: sortLibrary([...books, saved]), unavailable, revision: prev.revision + Number(changed),
      ...(changed && { registration: { book, file } }),
    });
  },
  async refresh() {
    const id = ++nextRead;
    const read = { ids: new Set<string>(), files: new Set<string>() };
    reads.add(read);
    if (get().status === "idle") set({ status: "loading" });
    try {
      const result = await invokeCommand("library_list");
      if (id < appliedRead) return true;
      appliedRead = id;
      const prev = get();
      const books = [
        ...result.books.filter(b => !read.ids.has(b.book) && !read.files.has(b.file)),
        ...prev.books.filter(b => read.ids.has(b.book)),
      ];
      const old = new Map(prev.books.map(b => [b.book, b]));
      const unchanged = (b: LibraryEntry) => {
        const before = old.get(b.book);
        return before?.file === b.file && (before.mtime === undefined || (before.mtime === b.mtime && before.size === b.size));
      };
      const changed = books.length !== old.size || !books.every(unchanged);
      const unavailable = new Set(books.filter(b => prev.unavailable.has(b.book) && (!old.has(b.book) || unchanged(b))).map(b => b.book));
      set({ books: sortLibrary(books), status: "ready", unavailable, revision: prev.revision + Number(changed) });
      return true;
    } catch {
      if (id === nextRead) set({ status: "error" });
      return id < appliedRead;
    } finally {
      reads.delete(read);
    }
  },
  async pick(expectedBook) {
    if (get().picking) return false;
    const previous = expectedBook && libraryFile(expectedBook);
    if (expectedBook && !previous) return false;
    set({ picking: true });
    let path;
    try {
      path = await invokeCommand("pick_book");
    } catch (e) {
      if (errorCode(e) !== "cancelled") set({ issue: { book: expectedBook ?? null, text: i18n.t("library.addFailed") } });
      return false;
    } finally {
      set({ picking: false });
    }
    if (!path || (expectedBook && previous !== libraryFile(expectedBook))) return false;
    return withBookOperation(expectedBook, expectedBook ? "change" : "file", async (current, finishWrite) => {
      const valid = () => current() && (!expectedBook || !!libraryFile(expectedBook));
      if (!valid()) return false;
      const beforeWrite = expectedBook && libraryFile(expectedBook);
      try {
        const added = await invokeCommand("library_add", expectedBook ? { path, expectedBook } : { path });
        if (expectedBook && added.book !== expectedBook) throw { code: "invalid_input" };
        finishWrite(added, true);
        if (!valid()) return false;
        set({ issue: null });
        toast(i18n.t(expectedBook ? "library.relocated" : "library.addedBook"));
        void get().refresh();
        return true;
      } catch (e) {
        finishWrite();
        if (!valid() || errorCode(e) === "cancelled") return false;
        // 被本次操作取代的旧请求可能已提交到 Q。改址失败也要展示实际登记。
        if (expectedBook || errorCode(e) === "not_found") {
          await get().refresh();
          if (!valid() || (errorCode(e) === "not_found" && expectedBook && beforeWrite !== libraryFile(expectedBook))) return false;
        }
        const text = i18n.t(expectedBook && errorCode(e) === "invalid_input" ? "library.wrongBook" : "library.addFailed");
        set({ issue: { book: expectedBook ?? null, text } });
        return false;
      }
    });
  },
  remove(book) {
    return withBookOperation(book, "change", async (current, finishWrite) => {
      if (!libraryFile(book)) return false;
      try {
        await invokeCommand("library_remove", { book });
        protect(book);
        const prev = get();
        const books = prev.books.filter(b => b.book !== book);
        set({ books, revision: prev.revision + 1, issue: null, registration: { book } });
        get().mark(book, false);
        return current();
      } catch {
        finishWrite();
        if (current()) await get().refresh();
        if (current() && libraryFile(book)) set({ issue: { book, text: i18n.t("library.removeFailed") } });
        return false;
      }
    });
  },
}));
