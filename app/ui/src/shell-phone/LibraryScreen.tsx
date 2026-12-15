/** 书库首页（DESIGN §5.3）：大标题、搜索所有书、继续阅读卡片、全部书籍；右上角添加书籍与设置。 */
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight, LibraryBig, Plus, Search, Settings } from "lucide-react";
import { Cover } from "../components/Cover";
import { Icon } from "../components/Icon";
import { relativeTime } from "../lib/time";
import { useLibrary } from "../state/library";
import { useRecent, type RecentItem } from "../state/recent";
import { useSearch } from "../state/search";
import { openSheet, push, type StackEntry } from "./nav";
import { openBookHome, resumeFromLibrary } from "./flows";
import { TopBar, useRecentItems } from "./parts";

function quoteOf(item: RecentItem | undefined): string {
  const q = item?.locator?.quote;
  return q ? q.exact.replace(/\s+/g, " ").trim() : "";
}

export function LibraryScreen({ entry }: { entry: StackEntry }) {
  const { t, i18n } = useTranslation();
  const { books, status, picking, unavailable, issue } = useLibrary();
  const recent = useRecentItems();
  const preloadedOpenedAt = useRecent((s) => s.preloadedOpenedAt);
  useEffect(() => {
    void useLibrary.getState().refresh();
  }, []);
  const inLibrary = (book: string) => books.find((b) => b.book === book);
  const openedAt = (b: (typeof books)[number]) => (preloadedOpenedAt.has(b.book) ? (preloadedOpenedAt.get(b.book) ?? null) : b.last_opened_at);
  const last = recent.find((r) => inLibrary(r.book));
  const fallbackBook = [...books]
    .filter((b) => openedAt(b) !== null)
    .sort((a, b) => (openedAt(b) ?? 0) - (openedAt(a) ?? 0))[0];
  const lastBook = last ? inLibrary(last.book) : fallbackBook;
  const lastBookOpened = lastBook ? openedAt(lastBook) : null;
  const when = (ms: number) => relativeTime(Math.floor(ms / 1000), i18n.language);

  return (
    <>
      <TopBar
        entry={entry}
        right={
          <>
            <button className="ph-tbtn" aria-label={t("phone.library.add")} aria-disabled={picking} onClick={() => void useLibrary.getState().pick()}>
              <Icon icon={Plus} />
            </button>
            <button className="ph-tbtn" aria-label={t("phone.library.settings")} onClick={() => openSheet({ kind: "quick" })}>
              <Icon icon={Settings} />
            </button>
          </>
        }
      />
      <div className="ph-body">
        <div className="ph-wrap">
          <div className="ph-lt">
            <h1>{t("phone.library.title")}</h1>
          </div>
          <button
            className="ph-field"
            onClick={() => {
              useSearch.getState().set({ scope: "library", subtree: null });
              push({ kind: "search", book: null });
            }}
          >
            <Icon icon={Search} size="sm" />
            {t("phone.library.searchAll")}
          </button>
          {issue && issue.book === null && <p className="ph-note" role="alert" style={{ paddingTop: 12 }}>{issue.text}</p>}
          {lastBook && (
            <>
              <div className="ph-sect">
                <h2>{t("phone.library.resume")}</h2>
              </div>
              <button className="ph-resume" onClick={() => void resumeFromLibrary(lastBook)} data-testid="phone-resume">
                <Cover book={lastBook.book} title={lastBook.title} />
                <span style={{ minWidth: 0 }}>
                  <span className="t">{lastBook.title}</span>
                  {last && last.book === lastBook.book ? (
                    <>
                      <span className="p">{[...last.section, last.title].filter(Boolean).join(" › ")}</span>
                      {quoteOf(last) && <span className="q">{quoteOf(last)}</span>}
                      <span className="w">{when(last.at || Date.now())}</span>
                    </>
                  ) : (
                    lastBookOpened && <span className="w">{t("phone.library.opened", { when: relativeTime(lastBookOpened, i18n.language) })}</span>
                  )}
                </span>
              </button>
            </>
          )}
          <div className="ph-sect">
            <h2>{t("phone.library.all")}</h2>
          </div>
          {status === "error" && books.length === 0 ? (
            <p className="ph-note" role="alert">{t("library.error")}</p>
          ) : books.length === 0 && status !== "loading" ? (
            <div className="ph-empty">
              <Icon icon={LibraryBig} />
              <b>{t("phone.library.empty")}</b>
              <span>{t("phone.library.emptyHint")}</span>
              <button className="ph-chip" onClick={() => void useLibrary.getState().pick()}>
                <Icon icon={Plus} size="sm" />
                {t("phone.library.add")}
              </button>
            </div>
          ) : (
            <ul className="ph-group" aria-label={t("phone.library.all")}>
              {books.map((b) => {
                const missing = unavailable.has(b.book);
                const read = recent.find((r) => r.book === b.book);
                const bookOpened = openedAt(b);
                const sub = missing
                  ? t("phone.library.unavailable")
                  : read
                    ? t("phone.library.readTo", { when: when(read.at || Date.now()), page: read.title })
                    : bookOpened
                      ? t("phone.library.opened", { when: relativeTime(bookOpened, i18n.language) })
                      : t("phone.library.notRead");
                return (
                  <li key={b.book} className="ph-row-w">
                    <button className="ph-row" onClick={() => void openBookHome(b)}>
                      <Cover book={b.book} title={b.title} />
                      <span className="tx">
                        <span className="t">{b.title}</span>
                        <span className={`s${missing ? " warn" : ""}`}>{sub}</span>
                      </span>
                      <Icon icon={ChevronRight} size="sm" />
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      </div>
    </>
  );
}
