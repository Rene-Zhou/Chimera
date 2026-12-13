/**
 * 打开的书：内容会话（每个会话一个内容前缀与凭证）与按 BookId 缓存的目录、索引。
 *
 * 会话凭证与内容前缀只保存在主界面内存中：只写入使用该会话的标签的 iframe `src`，
 * 不写入 DOM 属性、设置、日志，也不传给其他标签。每个会话只属于一个标签，标签关闭或换书时关闭它（actions.closeSession）。
 */
import { create } from "zustand";
import type { BookId, BookInfo, OpenedBook, SessionId, Sitemap } from "../ipc/client";
import { buildTree, type TreeModel } from "../lib/sitemap";

export interface OpenSession {
  readonly session: SessionId;
  readonly bookId: BookId;
  readonly info: BookInfo;
  /** 内容会话前缀（含凭证）。 */
  readonly contentBase: string;
  /** 默认页地址（含凭证）。 */
  readonly url: string;
}

export type Load<T> = { status: "idle" } | { status: "loading" } | { status: "ready"; value: T } | { status: "error"; code: string };

export interface BookData {
  toc: Load<TreeModel>;
  index: Load<TreeModel>;
}

interface BooksState {
  sessions: Record<SessionId, OpenSession>;
  data: Record<BookId, BookData>;
  addSession(opened: OpenedBook): OpenSession;
  removeSession(session: SessionId): void;
  setData(book: BookId, key: keyof BookData, value: Load<TreeModel>): void;
}

const emptyData: BookData = { toc: { status: "idle" }, index: { status: "idle" } };

export const useBooks = create<BooksState>((set) => ({
  sessions: {},
  data: {},
  addSession(opened) {
    const s: OpenSession = {
      session: opened.session,
      bookId: opened.info.book,
      info: opened.info,
      contentBase: opened.content_base,
      url: opened.url,
    };
    set((st) => ({ sessions: { ...st.sessions, [s.session]: s } }));
    return s;
  },
  removeSession(session) {
    set((st) => {
      const { [session]: _gone, ...rest } = st.sessions;
      return { sessions: rest };
    });
  },
  setData(book, key, value) {
    set((st) => ({ data: { ...st.data, [book]: { ...(st.data[book] ?? emptyData), [key]: value } } }));
  },
}));

export function bookData(book: BookId | null | undefined): BookData {
  return (book && useBooks.getState().data[book]) || emptyData;
}

export function treeFrom(sitemap: Sitemap): TreeModel {
  return buildTree(sitemap.nodes);
}

/** 已就绪的目录模型；未加载时返回 null。 */
export function tocModel(book: BookId | null | undefined): TreeModel | null {
  const toc = bookData(book).toc;
  return toc.status === "ready" ? toc.value : null;
}
