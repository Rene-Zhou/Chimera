import { spineIndexForBook } from "../design";

/** 生成封面（DESIGN §3.4）：书脊色底、竖排书名取前 4 个字；拉丁书名横排。 */
export function Cover({ book, title, className }: { book: string; title: string; className?: string }) {
  const latin = !/[㐀-鿿豈-﫿]/.test(title);
  const text = latin ? title.slice(0, 24) : [...title.replace(/\s+/g, "")].slice(0, 4).join("");
  return (
    <span
      className={`cover${latin ? " latin" : ""}${className ? " " + className : ""}`}
      style={{ background: `var(--ch-spine-${spineIndexForBook(book)})` }}
      aria-hidden="true"
    >
      {text}
    </span>
  );
}

export function SpineDot({ book, small }: { book: string; small?: boolean }) {
  return (
    <span
      className="spine-dot"
      style={{ background: `var(--ch-spine-${spineIndexForBook(book)})`, ...(small ? { width: 8, height: 11 } : {}) }}
      aria-hidden="true"
    />
  );
}
