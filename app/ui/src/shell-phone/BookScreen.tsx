/**
 * 书籍主页（DESIGN §5.3）：书脊色页头（封面、书名、目录项数、关键词数）、“搜本书”大输入框、“继续阅读”主按钮、
 * 关键词与书签入口、整页一级目录（层层进入，不用抽屉）。
 */
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { BookA, BookOpen, Bookmark, ChevronRight, Ellipsis, Search } from "lucide-react";
import type { Locator } from "../../../bridge/protocol";
import { Cover } from "../components/Cover";
import { Icon } from "../components/Icon";
import { spineIndexForBook } from "../design";
import { savedPosition } from "../reader/positions";
import { useBookmarks } from "../state/bookmarks";
import { useBooks } from "../state/books";
import { useLibrary } from "../state/library";
import { useRecent } from "../state/recent";
import { useSearch } from "../state/search";
import { useTabs } from "../state/tabs";
import { openSheet, push, type StackEntry } from "./nav";
import { openInBook, pageTitle, readingChild, relocateBook, resumeBook, tabForBook } from "./flows";
import { TopBar, useBookTitle, useScrolled } from "./parts";

/** 这本书在手机上的阅读上下文（随标签与激活顺序更新）。 */
export function useBookTab(book: string) {
  useTabs((s) => s.tabs);
  useTabs((s) => s.activeId);
  useRecent((s) => s.activated);
  return tabForBook(book);
}

export function BookScreen({ entry, book }: { entry: StackEntry; book: string }) {
  const { t } = useTranslation();
  const tab = useBookTab(book);
  const session = useBooks((s) => (tab ? s.sessions[tab.session] : undefined));
  const toc = useBooks((s) => s.data[book]?.toc);
  const model = toc?.status === "ready" ? toc.value : null;
  const title = useBookTitle(book);
  const libraryEntry = useLibrary((s) => s.books.find((b) => b.book === book));
  const missing = useLibrary((s) => s.unavailable.has(book));
  const issue = useLibrary((s) => (s.issue?.book === book ? s.issue.text : null));
  const marks = useBookmarks((s) => s.byBook[book]);
  const { ref, scrolled } = useScrolled();
  const [saved, setSaved] = useState<Locator | null>(null);

  useEffect(() => {
    void useBookmarks.getState().load(book);
  }, [book]);
  useEffect(() => {
    let live = true;
    void savedPosition(book).then((loc) => {
      if (live) setSaved(loc?.book === book ? loc : null);
    });
    return () => {
      live = false;
    };
  }, [book, tab?.kind]);

  const resumeLabel = tab?.kind === "page"
    ? tab.title || (tab.path ? pageTitle(book, tab.path) : "")
    : saved ? pageTitle(book, saved.path, null, saved.fragment ?? null) : "";
  const roots = model ? [...model.roots] : [];
  const here = readingChild(book, roots);
  const keywords = session?.info.keyword_count ?? null;

  return (
    <>
      <TopBar
        entry={entry}
        solid={scrolled}
        title={title}
        right={
          libraryEntry && (
            <button className="ph-tbtn" aria-label={t("phone.book.more")} onClick={() => openSheet({ kind: "book", book })}>
              <Icon icon={Ellipsis} />
            </button>
          )
        }
      />
      <div className="ph-body" ref={ref}>
        <div className="ph-bookhead" style={{ ["--spine" as string]: `var(--ch-spine-${spineIndexForBook(book)})` }}>
          <Cover book={book} title={title} className="lg" />
          <div style={{ minWidth: 0 }}>
            <h1>{title}</h1>
            <div className="m">
              {model && <span>{t("home.tocCount", { count: model.nodes.length })}</span>}
              {keywords !== null && <span>{t("home.keywordCount", { count: keywords })}</span>}
            </div>
          </div>
        </div>
        <div className="ph-wrap">
          {!tab && (
            missing ? (
              <div className="ph-alert" role="alert">
                <span>{issue ?? t("phone.book.unavailable")}</span>
                {libraryEntry && (
                  <button className="btn" onClick={() => void relocateBook(book, entry.id)}>
                    {t("phone.book.relocate")}
                  </button>
                )}
              </div>
            ) : (
              <p className="ph-note" role="status" style={{ paddingTop: 12 }}>{t("phone.book.opening")}</p>
            )
          )}
          <button
            className="ph-field big"
            disabled={!tab}
            onClick={() => {
              const target = tabForBook(book);
              if (!target || target.closing) return;
              if (useTabs.getState().activeId !== target.id) useTabs.getState().activate(target.id);
              useSearch.getState().set({ scope: "book", subtree: null });
              push({ kind: "search", book });
            }}
          >
            <Icon icon={Search} />
            {t("phone.book.searchBook")}
          </button>
          <button className="ph-cta" disabled={!tab} onClick={() => void resumeBook(book, { entryId: entry.id })}>
            <Icon icon={BookOpen} size="sm" />
            <span className="k">{resumeLabel ? t("phone.book.resume") : t("phone.book.start")}</span>
            <span className="w">{resumeLabel}</span>
            <Icon icon={ChevronRight} size="sm" />
          </button>
          <div className="ph-tiles">
            <button className="ph-tile" disabled={!tab} onClick={() => push({ kind: "index", book })}>
              <Icon icon={BookA} />
              <span className="t">
                {t("phone.book.keywords")}
                {keywords !== null && <small>{keywords}</small>}
              </span>
            </button>
            <button className="ph-tile" onClick={() => push({ kind: "bookmarks", book })}>
              <Icon icon={Bookmark} />
              <span className="t">
                {t("phone.book.bookmarks")}
                {marks && <small>{marks.length}</small>}
              </span>
            </button>
          </div>
          <div className="ph-sect">
            <h2>{t("phone.book.contents")}</h2>
          </div>
          {toc?.status === "error" ? (
            <p className="ph-note" role="alert">{t("phone.toc.error")}</p>
          ) : model && roots.length === 0 ? (
            <p className="ph-note">{t("phone.toc.empty")}</p>
          ) : (
            model && (
              <ul className="ph-group ph-lazy" aria-label={t("phone.book.contents")}>
                {roots.slice(0, 400).map((id) => {
                  const node = model.nodes[id]!;
                  const kids = model.childCount[id] ?? 0;
                  return (
                    <li key={id} className="ph-row-w">
                      <button
                        className="ph-row"
                        aria-current={here === id && !kids ? true : undefined}
                        onClick={() => {
                          if (kids) push({ kind: "toc", book, node: id });
                          else if (node.path) void openInBook(book, { path: node.path, query: node.query ?? null, fragment: node.fragment }, entry.id);
                        }}
                      >
                        <span className="tx">
                          <span className="t">{node.title}</span>
                        </span>
                        {here === id && <span className="here">{t("phone.book.reading")}</span>}
                        {kids > 0 && <span className="n">{kids}</span>}
                        {kids > 0 && <Icon icon={ChevronRight} size="sm" />}
                      </button>
                    </li>
                  );
                })}
                {roots.length > 400 && (
                  <li className="ph-row-w">
                    <button className="ph-row" onClick={() => push({ kind: "toc", book, node: null })}>
                      <span className="tx">
                        <span className="t" style={{ color: "var(--ch-accent)" }}>{t("phone.book.allContents", { count: roots.length })}</span>
                      </span>
                      <Icon icon={ChevronRight} size="sm" />
                    </button>
                  </li>
                )}
              </ul>
            )
          )}
        </div>
      </div>
    </>
  );
}
