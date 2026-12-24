import { useBooks } from "../../state/books";
import { useLibrary } from "../../state/library";

/** 书名：已打开的会话优先，其次书库记录。都没有时为空串。 */
export function useAgentBookTitle(book: string | null): string {
  const open = useBooks((s) => (book ? Object.values(s.sessions).find((x) => x.bookId === book)?.info.title : undefined));
  const listed = useLibrary((s) => (book ? s.books.find((b) => b.book === book)?.title : undefined));
  return open ?? listed ?? "";
}
