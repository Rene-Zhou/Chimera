/** 没有打开书时的空状态（DESIGN §4.17）。 */
import { useTranslation } from "react-i18next";
import { FolderOpen, LibraryBig } from "lucide-react";
import { openLibraryBook, pickAndOpen } from "../state/actions";
import { showLeft } from "../state/layout";
import { useLibrary } from "../state/library";
import { Cover } from "./Cover";
import { Icon } from "./Icon";

export function EmptyState() {
  const { t } = useTranslation();
  const books = useLibrary((s) => s.books);
  return (
    <div className="sys">
      <h1>{t("empty.title")}</h1>
      <p>{t("empty.body")}</p>
      <div className="acts">
        <button className="btn primary" onClick={() => void pickAndOpen()}>
          <Icon icon={FolderOpen} size="sm" />
          {t("empty.open")}
        </button>
        <button className="btn" onClick={() => showLeft("library")}>
          <Icon icon={LibraryBig} size="sm" />
          {t("empty.fromLibrary")}
        </button>
      </div>
      {books.length > 0 && (
        <>
          <div className="h3" style={{ marginTop: 28 }}>
            {t("empty.recent")}
          </div>
          {books.slice(0, 3).map((b) => (
            <button key={b.book} className="book" onClick={() => void openLibraryBook(b)}>
              <Cover book={b.book} title={b.title} />
              <span style={{ minWidth: 0 }}>
                <span className="t">{b.title}</span>
                <span className="m">{b.file.split(/[\\/]/).pop()}</span>
              </span>
            </button>
          ))}
        </>
      )}
    </div>
  );
}
