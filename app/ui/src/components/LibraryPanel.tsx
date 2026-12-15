/** 书库（L1）：添加与打开分开，文件移动后仍以原书身份重新定位。 */
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { FolderOpen, LocateFixed, Plus, Search, X } from "lucide-react";
import { relativeTime } from "../lib/time";
import { openLibraryBook, pickAndOpen } from "../state/actions";
import { useLibrary } from "../state/library";
import { useTabs } from "../state/tabs";
import { toast } from "../state/ui";
import { Cover } from "./Cover";
import { Icon } from "./Icon";
import { closeOverlay } from "./panelUtil";

/** 书库行和搜索中不可用书籍共用定位操作。 */
export function Relocate({ book, title, missing }: { book: string; title: string; missing: boolean }) {
  const { t } = useTranslation();
  const picking = useLibrary(s => s.picking);
  const label = t("library.relocateTitle", { title });
  return (
    <button className={missing ? "link-btn" : "ibtn"} aria-label={label} title={label}
      aria-disabled={picking} onClick={() => void useLibrary.getState().pick(book)}>
      {missing ? t("library.relocate") : <Icon icon={LocateFixed} size="sm" />}
    </button>
  );
}

export function LibraryPanel() {
  const { t, i18n } = useTranslation();
  const { books, status, picking, pick, issue, unavailable, remove } = useLibrary();
  const current = useTabs((s) => s.tabs.find((x) => x.id === s.activeId)?.bookId);
  const [filter, setFilter] = useState("");
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    void useLibrary.getState().refresh();
  }, []);
  const q = filter.trim().toLowerCase();
  const shown = q ? books.filter((b) => b.title.toLowerCase().includes(q) || b.file.toLowerCase().includes(q)) : books;

  return (
    <>
      <div className="ph">
        <h2>{t("views.library")}</h2>
        <button className="add-book" aria-disabled={picking} onClick={() => void pick()}>
          <Icon icon={Plus} size="sm" />{t("library.add")}
        </button>
      </div>
      <button className="pbtn" onClick={() => void pickAndOpen().then(ok => ok && closeOverlay())}>
        <Icon icon={FolderOpen} size="sm" />
        {t("library.open")}
      </button>
      <label className="field">
        <Icon icon={Search} size="sm" />
        <span className="sr">{t("library.filter")}</span>
        <input ref={input} value={filter} onChange={(e) => setFilter(e.target.value)} placeholder={t("library.filter")}
          onKeyDown={e => { if (e.key === "Escape") setFilter(""); }} autoComplete="off" spellCheck={false} />
        {filter && (
          <button className="ibtn" aria-label={t("common.clear")} onClick={() => { setFilter(""); input.current?.focus(); }}>
            <Icon icon={X} size="sm" />
          </button>
        )}
      </label>
      <div className="pbody">
        {status === "error" && <p className="note" role="alert">{t("library.error")}</p>}
        {issue && !issue.book && <p className="note" role="alert">{issue.text}</p>}
        {status === "ready" && !shown.length && <p className="note">{t(q ? "library.noMatch" : "library.empty")}</p>}
        <ul role="list" className="library-list">
          {shown.map((b) => {
            const missing = unavailable.has(b.book);
            return (
              <li key={b.book}>
                <div className="book" aria-current={b.book === current}>
                  <Cover book={b.book} title={b.title} />
                  <button className="book-name" title={b.file} aria-label={b.title + (missing ? " · " + t("library.unavailable") : "")} onClick={() => void openLibraryBook(b).then(ok => ok && closeOverlay())}>
                    <span className="t">{b.title}</span>
                    <span className="m">{missing ? t("library.unavailable") : b.last_opened_at
                      ? t("library.lastOpened", { when: relativeTime(b.last_opened_at, i18n.language) })
                      : b.added_at == null ? b.file : t("library.added", { when: relativeTime(b.added_at, i18n.language) })}</span>
                  </button>
                  <div className="book-actions">
                    <Relocate book={b.book} title={b.title} missing={missing} />
                    <button className="ibtn acts" aria-label={t("library.remove", { title: b.title })} title={t("library.removeHint")}
                      onClick={() => void remove(b.book).then(ok => { if (ok) { toast(t("library.removed")); input.current?.focus(); } })}>
                      <Icon icon={X} size="sm" />
                    </button>
                  </div>
                </div>
                {issue?.book === b.book && <p role="alert" className="note">{issue.text}</p>}
              </li>
            );
          })}
        </ul>
      </div>
    </>
  );
}
