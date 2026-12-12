/** 书库（DESIGN §4.8，L1）：打开 CHM 文件、书库列表、打开、移出书库（保留阅读数据）。 */
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { FolderOpen, Search, X } from "lucide-react";
import { relativeTime } from "../lib/time";
import { openLibraryBook, pickAndOpen } from "../state/actions";
import { useLibrary } from "../state/library";
import { useTabs } from "../state/tabs";
import { toast } from "../state/ui";
import { Cover } from "./Cover";
import { Icon } from "./Icon";
import { closeOverlay } from "./panelUtil";

export function LibraryPanel() {
  const { t, i18n } = useTranslation();
  const books = useLibrary((s) => s.books);
  const status = useLibrary((s) => s.status);
  const current = useTabs((s) => s.tabs.find((x) => x.id === s.activeId)?.bookId);
  const [filter, setFilter] = useState("");
  useEffect(() => {
    void useLibrary.getState().refresh();
  }, []);
  const q = filter.trim().toLowerCase();
  const shown = q ? books.filter((b) => b.title.toLowerCase().includes(q) || b.file.toLowerCase().includes(q)) : books;

  return (
    <>
      <div className="ph">
        <h2>{t("views.library")}</h2>
      </div>
      <button className="pbtn" onClick={() => void pickAndOpen().then(closeOverlay)}>
        <Icon icon={FolderOpen} size="sm" />
        {t("library.open")}
      </button>
      <label className="field">
        <Icon icon={Search} size="sm" />
        <span className="sr">{t("library.filter")}</span>
        <input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder={t("library.filter")} autoComplete="off" spellCheck={false} />
        {filter && (
          <button className="ibtn" aria-label={t("common.clear")} onClick={() => setFilter("")}>
            <Icon icon={X} size="sm" />
          </button>
        )}
      </label>
      <div className="pbody">
        {status === "error" && <p className="note">{t("library.error")}</p>}
        {status === "ready" && books.length === 0 && <p className="note">{t("library.empty")}</p>}
        <ul role="list" style={{ listStyle: "none", margin: 0, padding: "0 0 12px" }}>
          {shown.map((b) => (
            <li key={b.book} style={{ position: "relative" }}>
              <div className="book" aria-current={b.book === current}>
                <Cover book={b.book} title={b.title} />
                <button
                  style={{ minWidth: 0, textAlign: "left" }}
                  onClick={() => {
                    void openLibraryBook(b);
                    closeOverlay();
                  }}
                >
                  <span className="t">{b.title}</span>
                  <span className="m">
                    {b.last_opened_at ? t("library.lastOpened", { when: relativeTime(b.last_opened_at, i18n.language) }) : t("library.added", { when: relativeTime(b.added_at, i18n.language) })}
                  </span>
                </button>
                <button
                  className="ibtn acts"
                  aria-label={t("library.remove", { title: b.title })}
                  title={t("library.removeHint")}
                  onClick={() => void useLibrary.getState().remove(b.book).then((ok) => ok && toast(t("library.removed")))}
                >
                  <Icon icon={X} size="sm" />
                </button>
              </div>
            </li>
          ))}
        </ul>
      </div>
    </>
  );
}
