/**
 * 搜索页（DESIGN §5.3）：顶部输入框 +“取消”；范围胶囊（本书 / 本章 / 书库，“本章”只在阅读页上下文出现）与精确短语；
 * 按章节分组的整页结果（书库范围先按书分组），每处命中是独立按钮，点击跳到这一处并高亮（C10）。
 *
 * 与宽屏搜索面板共用 state/search.ts：查询、范围、结果与滚动位置在宽窄切换后保持。书库范围不绑定标签会话，
 * 打开另一本书的结果后返回时结果仍在。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { FileText, Quote, Search, SearchX, X } from "lucide-react";
import { SpineDot } from "../components/Cover";
import { Snippet } from "../components/Highlight";
import { Icon } from "../components/Icon";
import { useResultAnchor } from "../components/useResultAnchor";
import type { SearchHit } from "../ipc/client";
import { sessionOf } from "../state/actions";
import { useBooks } from "../state/books";
import { useLibrary } from "../state/library";
import { useRecent } from "../state/recent";
import { groupHits, runSearch, searchInput, summarize, useSearch, type SearchScope } from "../state/search";
import { useTabs } from "../state/tabs";
import { inReaderContext, navUp, phoneBack, usePhoneNav, type StackEntry } from "./nav";
import { readLocator, readingChapter, tabForBook } from "./flows";

const DEBOUNCE_MS = 250;
/** 每页默认显示的逐处命中数（与宽屏一致）。 */
const SHOWN = 3;

export function SearchScreen({ entry, book: boundBook }: { entry: StackEntry; book?: string | null | undefined }) {
  const { t } = useTranslation();
  const s = useSearch();
  const tabs = useTabs((st) => st.tabs);
  const activeId = useTabs((st) => st.activeId);
  useRecent((st) => st.activated);
  useBooks((st) => st.sessions);
  const top = usePhoneNav((st) => st.stack.at(-1)?.id === entry.id);
  const fromReader = usePhoneNav((st) => inReaderContext(st.stack));
  const rawTab = boundBook ? tabForBook(boundBook) : boundBook === null ? null : (tabs.find((x) => x.id === activeId) ?? null);
  const tab = rawTab && !rawTab.closing && (!boundBook || rawTab.bookId === boundBook) && sessionOf(rawTab) ? rawTab : null;
  const book = tab?.bookId ?? null;
  useBooks((st) => (book ? st.data[book]?.toc : undefined));
  const chapterNode = fromReader ? (s.subtree ?? readingChapter(tab)) : null;
  const chapterTitle = useBooks((st) => {
    if (!book || chapterNode === null) return null;
    const toc = st.data[book]?.toc;
    return toc?.status === "ready" ? (toc.value.nodes[chapterNode]?.title ?? null) : null;
  });
  const revision = useLibrary((st) => st.revision);
  const scope: SearchScope = !tab ? "library" : s.scope === "chapter" && chapterNode === null ? "book" : s.scope;
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  useResultAnchor(list, s.report, 36);

  // 新打开（查询为空）时聚焦输入框；从阅读页返回时保留原来的焦点与滚动位置。手机没有“只计页数”。
  useEffect(() => {
    if (useSearch.getState().countOnly) useSearch.getState().set({ countOnly: false });
    if (!useSearch.getState().query) input.current?.focus();
  }, []);

  const run = () => {
    const state = useSearch.getState();
    const currentTabs = useTabs.getState();
    const candidate = boundBook
      ? tabForBook(boundBook)
      : boundBook === null
        ? null
        : (currentTabs.tabs.find((x) => x.id === currentTabs.activeId) ?? null);
    const validTab = candidate && !candidate.closing && (!boundBook || candidate.bookId === boundBook) && sessionOf(candidate) ? candidate : null;
    const library = scope === "library";
    if (!library) {
      if (!validTab) return;
      // 书内搜索明确同步到目标书的有效标签，确保 watchSearchContext 与 search_start 会话一致。
      if (currentTabs.activeId !== validTab.id) currentTabs.activate(validTab.id, { contextOnly: true });
    }
    const req = searchInput(state.query, scope, state.exact, { session: library ? null : (validTab?.session ?? null), chapterNode, countOnly: false });
    if (!req) return;
    if (state.scope !== scope) state.set({ scope });
    if (state.countOnly) state.set({ countOnly: false });
    void runSearch(req, library ? null : (validTab?.bookId ?? null), { detached: library });
  };

  useEffect(() => {
    if (!top) return;
    const timer = setTimeout(() => {
      if (!useSearch.getState().ran && usePhoneNav.getState().stack.at(-1)?.id === entry.id) run();
    }, DEBOUNCE_MS);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [top, s.query, scope, s.exact, s.countOnly, tab?.session, chapterNode, scope === "library" ? revision : 0]);

  const chips: [SearchScope, string, boolean][] = [
    ["book", t("search.scope.book"), Boolean(tab)],
    ...(fromReader && chapterNode !== null ? [["chapter", t("phone.search.chapter"), true] as [SearchScope, string, boolean]] : []),
    ["library", t("search.scope.library"), true],
  ];

  return (
    <>
      <header className="ph-top">
        <label className="ph-field">
          <Icon icon={Search} size="sm" />
          <span className="sr">{t("phone.search.label")}</span>
          <input
            ref={input}
            type="search"
            enterKeyHint="search"
            value={s.query}
            placeholder={scope === "library" ? t("phone.search.library") : t("phone.search.book")}
            autoComplete="off"
            spellCheck={false}
            onChange={(e) => s.set({ query: e.target.value })}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (e.key === "Enter") {
                run();
                input.current?.blur();
              } else if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                if (s.query) s.set({ query: "" });
                else phoneBack();
              }
            }}
          />
          {s.query && (
            <button className="clear" aria-label={t("common.clear")} onClick={() => { s.set({ query: "" }); input.current?.focus(); }}>
              <Icon icon={X} size="sm" />
            </button>
          )}
        </label>
        <button className="ph-txtbtn" onClick={() => navUp()}>{t("phone.search.cancel")}</button>
      </header>
      <div className="ph-chips" role="group" aria-label={t("search.scope.label")}>
        {chips.map(([k, name, enabled]) => (
          <button key={k} className="ph-chip" aria-pressed={scope === k} disabled={!enabled} onClick={() => s.set({ scope: k, ...(k !== "chapter" ? { subtree: null } : {}) })}>
            {name}
          </button>
        ))}
        <button className="ph-chip ghost" aria-pressed={s.exact} onClick={() => s.set({ exact: !s.exact })}>
          <Icon icon={Quote} size="sm" />
          {t("search.exact")}
        </button>
      </div>
      <div className="ph-body" ref={list}>
        <div className="ph-wrap">
          {scope === "chapter" && chapterTitle && <div className="ph-ssum">{t("phone.search.chapterScope", { name: chapterTitle })}</div>}
          <Results entryId={entry.id} />
        </div>
      </div>
    </>
  );
}

function Results({ entryId }: { entryId: number }) {
  const { t } = useTranslation();
  const s = useSearch();
  const library = useLibrary((st) => st.books);
  const sessions = useBooks((st) => st.sessions);
  const titles = useMemo(() => {
    const names = new Map(Object.values(sessions).map((x) => [x.bookId, x.info.title]));
    for (const b of library) names.set(b.book, b.title);
    return names;
  }, [library, sessions]);
  const report = s.report;
  const summary = useMemo(() => (report ? summarize(report) : null), [report]);
  const progress = s.progress;
  const indexing = s.status === "running" && progress && progress.pages_total > 0;
  const pct = indexing ? Math.round((progress.pages_done / Math.max(1, progress.pages_total)) * 100) : 0;

  if (!s.query.trim()) {
    return (
      <>
        {s.recent.length > 0 && (
          <>
            <div className="ph-sect">
              <h2>{t("search.recent")}</h2>
            </div>
            <div className="ph-chips" style={{ flexWrap: "wrap", paddingTop: 0 }}>
              {s.recent.map((q) => (
                <button key={q} className="ph-chip" onClick={() => s.set({ query: q })}>{q}</button>
              ))}
            </div>
          </>
        )}
        <p className="ph-note" style={{ paddingTop: 8 }}>{t("phone.search.hint")}</p>
      </>
    );
  }
  return (
    <div aria-busy={s.status === "running"}>
      {s.status === "running" && (
        <>
          <div className="ph-ssum" role="status">
            <span>{indexing ? t("search.indexing", { percent: pct }) : t("search.running")}</span>
            {progress && progress.books_total > 1 && <span>{progress.books_done} / {progress.books_total}</span>}
          </div>
          {indexing && (
            <div className="ph-progress" aria-hidden="true">
              <span style={{ width: `${pct}%` }} />
            </div>
          )}
        </>
      )}
      {s.status === "cancelled" && <p className="ph-note" role="status">{t("search.cancelled")}</p>}
      {s.status === "error" && <p className="ph-note" role="alert">{t(`search.error.${s.error}`, { defaultValue: t("search.error.default") })}</p>}
      {report && s.status !== "error" && summary && (
        <>
          {summary.pages === 0 ? (
            s.status === "done" && (
              <div className="ph-empty" role="status">
                <Icon icon={SearchX} />
                <b>{t("search.noResult", { query: s.ran?.query ?? s.query })}</b>
                {s.ran?.scope === "chapter" && (
                  <button className="ph-chip" onClick={() => s.set({ scope: "book", subtree: null })}>{t("search.widen")}</button>
                )}
              </div>
            )
          ) : (
            <div className="ph-ssum" role="status" aria-live="polite">
              {summary.truncated
                ? t("search.summaryShown", { count: summary.matches, shown: summary.shown, pages: summary.pages })
                : t("search.summary", { count: summary.matches, pages: summary.pages, pageLabel: t("search.pages", { count: summary.pages }) })}
            </div>
          )}
          {report.unavailable_books.map((book) => (
            <div key={book} className="ph-alert" role="status">
              <span>{`${titles.get(book) ?? book.slice(0, 8)} · ${t("library.unavailable")}`}</span>
              <button className="btn" onClick={() => void useLibrary.getState().pick(book)}>
                {t("phone.book.relocate")}
              </button>
            </div>
          ))}
          {report.groups.map((g) => (
            <div key={g.book}>
              {(s.ran?.scope === "library" || report.groups.length > 1) && g.total_pages > 0 && (
                <div className="ph-sbook">
                  <SpineDot book={g.book} />
                  <span>{titles.get(g.book) ?? g.book.slice(0, 8)}</span>
                  <span className="c">{g.hits.length < g.total_pages ? t("search.pagesShown", { shown: g.hits.length, count: g.total_pages }) : t("search.pages", { count: g.total_pages })}</span>
                </div>
              )}
              {groupHits(g.hits).map((sec) => {
                const key = g.book + "\u0001" + sec.key;
                const label = sec.path.length ? sec.path.join(" › ") : t("search.rootGroup");
                return (
                  <section key={key} aria-label={label}>
                    <div className="ph-gh">
                      <span>{label}</span>
                      <span>{sec.hits.reduce((n, h) => n + h.matches_total, 0)}</span>
                    </div>
                    {sec.hits.map((hit) => hit.book === g.book && <PageResult key={hit.path} hit={hit} entryId={entryId} />)}
                  </section>
                );
              })}
            </div>
          ))}
        </>
      )}
    </div>
  );
}

/** 一页的结果：页面标题（打开摘要定位点）+ 每一处命中（默认三处，可展开到二十处）。 */
function PageResult({ hit, entryId }: { hit: SearchHit; entryId: number }) {
  const { t } = useTranslation();
  const selected = useSearch((s) => s.selected);
  const pageKey = hit.book + "\u0001" + hit.path;
  const selectedIndex = selected?.startsWith(pageKey + "\u0001") ? Number(selected.slice(pageKey.length + 1)) : -1;
  const [expanded, setExpanded] = useState(selectedIndex >= SHOWN);
  const isExpanded = expanded || selectedIndex >= SHOWN;
  const open = (locator: SearchHit["locator"], key: string) => {
    if (locator.book !== hit.book || locator.path !== hit.locator.path) return;
    const { report, set } = useSearch.getState();
    if (!report) return;
    set({ selected: key });
    const valid = () => useSearch.getState().report === report && useSearch.getState().selected === key;
    void readLocator(locator, { highlight: true, valid, entryId });
  };
  const matches = hit.matches.slice(0, 20);
  const shown = isExpanded ? matches : matches.slice(0, SHOWN);
  const more = matches.length - shown.length;
  return (
    <div className="ph-res">
      <button className="rt" data-anchor={pageKey} aria-current={selected === pageKey} onClick={() => open(hit.locator, pageKey)}>
        <Icon icon={FileText} size="sm" />
        <span>{hit.title}</span>
        {hit.matches_total > 1 && <span className="c">{t("search.matches", { count: hit.matches_total })}</span>}
      </button>
      {matches.length === 0 && (
        <button className="hit" onClick={() => open(hit.locator, pageKey)}>
          <Snippet text={hit.snippet.text} highlights={hit.snippet.highlights} />
        </button>
      )}
      {shown.map((m, i) => {
        const key = pageKey + "\u0001" + i;
        return (
          <button key={i} className="hit" data-anchor={key} aria-current={selected === key} aria-label={t("search.matchLabel", { n: i + 1, title: hit.title })} onClick={() => open(m.locator, key)}>
            <Snippet text={m.snippet.text} highlights={m.snippet.highlights} />
          </button>
        );
      })}
      {more > 0 && (
        <button className="more" onClick={() => setExpanded(true)}>
          {t("search.moreMatches", { count: more })}
        </button>
      )}
      {hit.matches_total > matches.length && <span className="more static">{t("search.moreMatchesHidden", { count: hit.matches_total - matches.length })}</span>}
    </div>
  );
}
