/**
 * 书签页（DESIGN §5.3）：从阅读页进入时先有“把当前页加入书签”；书签列表（名称、章节路径或备注）；
 * 每项“⋯”打开编辑弹出层（名称、备注、删除）。书签存 Locator，点按回到同一段落。
 */
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Bookmark, Ellipsis } from "lucide-react";
import { Icon } from "../components/Icon";
import { documentQuery } from "../lib/paths";
import { ancestors } from "../lib/sitemap";
import { tocNodeFor } from "../reader/tocSync";
import { toggleBookmark } from "../state/bookmarkActions";
import { bookmarkForPage, useBookmarks } from "../state/bookmarks";
import { useBooks } from "../state/books";
import { useTabs } from "../state/tabs";
import { inReaderContext, openSheet, usePhoneNav, type StackEntry } from "./nav";
import { readLocator } from "./flows";
import { TopBar } from "./parts";

export function BookmarksScreen({ entry, book }: { entry: StackEntry; book: string }) {
  const { t } = useTranslation();
  const list = useBookmarks((s) => s.byBook[book]);
  const status = useBookmarks((s) => s.status[book]);
  const toc = useBooks((s) => s.data[book]?.toc);
  const model = toc?.status === "ready" ? toc.value : null;
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId) ?? null);
  const fromReader = usePhoneNav((s) => inReaderContext(s.stack));
  useEffect(() => {
    void useBookmarks.getState().load(book);
  }, [book]);

  const sorted = [...(list ?? [])].sort((a, b) => b.created_at - a.created_at);
  const reading = fromReader && tab?.kind === "page" && tab.bookId === book && tab.ready && tab.path ? tab : null;
  const marked = reading ? bookmarkForPage(list, book, reading.path, documentQuery(reading.docUrl)) : null;

  return (
    <>
      <TopBar entry={entry} lined title={t("phone.bookmarks.title")} />
      <div className="ph-body">
        <div className="ph-wrap">
          {reading ? (
            <ul className="ph-group" style={{ margin: "12px 16px" }}>
              <li className="ph-row-w">
                <button className="ph-row" aria-pressed={Boolean(marked)} disabled={status !== "ready"} onClick={() => void toggleBookmark()}>
                  <span className="lead">
                    <Icon icon={Bookmark} />
                  </span>
                  <span className="tx">
                    <span className="t" style={{ color: "var(--ch-accent)" }}>{marked ? t("phone.bookmarks.currentAdded") : t("phone.bookmarks.addCurrent")}</span>
                    <span className="s">{reading.title}</span>
                  </span>
                </button>
              </li>
            </ul>
          ) : (
            <div style={{ height: 12 }} />
          )}
          {status === "error" && <p className="ph-note" role="alert">{t("bookmarks.error")}</p>}
          {status === "ready" && sorted.length === 0 && (
            <div className="ph-empty">
              <Icon icon={Bookmark} />
              <b>{t("phone.bookmarks.empty")}</b>
              <span>{t("phone.bookmarks.emptyHint")}</span>
            </div>
          )}
          {sorted.length > 0 && (
            <ul className="ph-group" aria-label={t("phone.bookmarks.title")}>
              {sorted.map((b) => {
                const node = model ? tocNodeFor(model, b.locator.path, b.locator.fragment ?? null, b.query) : null;
                const section = model && node !== null ? ancestors(model, node).map((i) => model.nodes[i]!.title).join(" › ") : "";
                return (
                  <li key={b.id} className="ph-row-w">
                    <button className="ph-row" onClick={() => void readLocator(b.locator, { highlight: false, query: b.query ?? null, entryId: entry.id })}>
                      <span className="tx">
                        <span className="t">{b.title}</span>
                        <span className="s">{b.note || section || t("bookmarks.root")}</span>
                      </span>
                    </button>
                    <button className="ph-tbtn" aria-label={t("phone.bookmarks.edit", { title: b.title })} onClick={() => openSheet({ kind: "bookmark", id: b.id, book })}>
                      <Icon icon={Ellipsis} />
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
