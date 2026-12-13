/**
 * 搜索面板（DESIGN §4.5，F5、S-4、S-5、C10）：范围（本书 / 当前章 / 书库）、精确短语、进度、
 * 按书与章节分组的结果；点击一条结果跳到**这一处**命中并高亮（bridge `reveal`）。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, FileText, Quote, Search, SearchX, X } from "lucide-react";
import type { SearchHit } from "../ipc/client";
import { chapterOf } from "../lib/sitemap";
import { useBooks } from "../state/books";
import { useLibrary } from "../state/library";
import { openLocator } from "../state/openHit";
import { cancelSearch, clearResults, groupHits, runSearch, searchInput, summarize, useSearch, type SearchScope } from "../state/search";
import { useTabs } from "../state/tabs";
import { useUi } from "../state/ui";
import { SpineDot } from "./Cover";
import { Snippet } from "./Highlight";
import { Icon } from "./Icon";
import { useCurrentNode } from "./TocPanel";

const DEBOUNCE_MS = 250;

export function SearchPanel({ book }: { book: string | null }) {
  const { t } = useTranslation();
  const s = useSearch();
  const tab = useTabs((st) => st.tabs.find((x) => x.id === st.activeId));
  const toc = useBooks((st) => (book ? st.data[book]?.toc : undefined));
  const model = toc?.status === "ready" ? toc.value : null;
  const current = useCurrentNode(book ?? "", model);
  const chapterNode = model && current !== null ? chapterOf(model, current) : null;
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const focusReq = useUi((st) => st.focusRequest);
  const lastRun = useRef("");

  useEffect(() => {
    if (focusReq?.view !== "search") return;
    if (focusReq.query !== undefined) useSearch.getState().set({ query: focusReq.query });
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [focusReq]);

  const run = (immediate: boolean) => {
    const state = useSearch.getState();
    const input = searchInput(state.query, state.scope, state.exact, { session: tab?.session ?? null, chapterNode });
    const key = JSON.stringify([input, book]);
    if (!input) {
      cancelSearch();
      lastRun.current = "";
      useSearch.setState({ status: "idle", report: null, progress: null });
      return;
    }
    if (!immediate && key === lastRun.current) return;
    lastRun.current = key;
    void runSearch(input, book);
  };

  // 切换书或标签：旧的书内结果不再对应当前会话，先清除（书库范围的结果与标签无关，保留）。
  const prevBook = useRef(book);
  const prevSession = useRef(tab?.session);
  useEffect(() => {
    if (prevBook.current === book && prevSession.current === tab?.session) return;
    prevBook.current = book;
    prevSession.current = tab?.session;
    if (useSearch.getState().ran?.scope !== "library") {
      lastRun.current = "";
      clearResults();
    }
  }, [book, tab?.session]);

  useEffect(() => {
    const timer = setTimeout(() => run(false), DEBOUNCE_MS);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [s.query, s.scope, s.exact, tab?.session, chapterNode]);

  const focusHit = (delta: number) => {
    const hits = [...(listRef.current?.querySelectorAll<HTMLElement>("button.hit") ?? [])];
    if (!hits.length) return;
    const i = hits.indexOf(document.activeElement as HTMLElement);
    const next = hits[Math.max(0, Math.min(hits.length - 1, i < 0 ? 0 : i + delta))];
    next?.focus();
    next?.scrollIntoView({ block: "nearest" });
  };

  const scopes: [SearchScope, string, boolean][] = [
    ["book", t("search.scope.book"), Boolean(tab)],
    ["chapter", t("search.scope.chapter"), chapterNode !== null],
    ["library", t("search.scope.library"), true],
  ];

  return (
    <>
      <div className="ph">
        <h2>{t("views.search")}</h2>
      </div>
      <label className="field">
        <Icon icon={Search} size="sm" />
        <span className="sr">{t("search.label")}</span>
        <input
          ref={inputRef}
          value={s.query}
          placeholder={t("search.placeholder")}
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => s.set({ query: e.target.value })}
          onKeyDown={(e) => {
            if (e.key === "Enter") run(true);
            else if (e.key === "ArrowDown") {
              focusHit(0);
              e.preventDefault();
            } else if (e.key === "Escape" && s.query) {
              s.set({ query: "" });
              e.stopPropagation();
            }
          }}
        />
        {s.query && (
          <button className="ibtn" aria-label={t("common.clear")} onClick={() => s.set({ query: "" })}>
            <Icon icon={X} size="sm" />
          </button>
        )}
      </label>
      <div className="sopts">
        <div className="seg" role="group" aria-label={t("search.scope.label")}>
          {scopes.map(([k, name, enabled]) => (
            <button key={k} aria-pressed={s.scope === k} disabled={!enabled} onClick={() => s.set({ scope: k })}>
              {name}
            </button>
          ))}
        </div>
        <button className="chip-toggle" aria-pressed={s.exact} title={t("search.exactHint")} onClick={() => s.set({ exact: !s.exact })}>
          <Icon icon={Quote} size="sm" />
          {t("search.exact")}
        </button>
      </div>
      <div
        className="pbody"
        ref={listRef}
        onKeyDown={(e) => {
          if (e.key === "ArrowDown") focusHit(1);
          else if (e.key === "ArrowUp") focusHit(-1);
          else return;
          e.preventDefault();
        }}
      >
        <SearchBody />
      </div>
    </>
  );
}

function SearchBody() {
  const { t } = useTranslation();
  const s = useSearch();
  const library = useLibrary((st) => st.books);
  const sessions = useBooks((st) => st.sessions);
  const titleFor = (book: string) =>
    library.find((b) => b.book === book)?.title ?? Object.values(sessions).find((x) => x.bookId === book)?.info.title ?? book.slice(0, 8);
  const report = s.report;
  const summary = useMemo(() => (report ? summarize(report) : null), [report]);
  const total = summary?.matches ?? 0;
  const pages = summary?.shown ?? 0;
  const progress = s.progress;
  const indexing = s.status === "running" && progress && progress.pages_total > 0;
  const pct = indexing ? Math.round((progress.pages_done / Math.max(1, progress.pages_total)) * 100) : 0;

  if (!s.query.trim()) {
    return (
      <>
        <p className="note">{t("search.emptyHint")}</p>
        {s.recent.length > 0 && (
          <>
            <div className="ssum">{t("search.recent")}</div>
            <div className="recent-q">
              {s.recent.map((q) => (
                <button key={q} onClick={() => s.set({ query: q })}>
                  {q}
                </button>
              ))}
            </div>
          </>
        )}
      </>
    );
  }
  return (
    <div aria-busy={s.status === "running"}>
      {s.status === "running" && (
        <>
          <div className="ssum" role="status">
            {indexing ? t("search.indexing", { percent: pct }) : t("search.running")}
          </div>
          {indexing && (
            <div className="progress" aria-hidden="true">
              <span style={{ width: `${pct}%` }} />
            </div>
          )}
        </>
      )}
      {s.status === "error" && <p className="note" role="alert">{t(`search.error.${s.error}`, { defaultValue: t("search.error.default") })}</p>}
      {report && s.status !== "error" && (
        <>
          {pages === 0 ? (
            s.status === "done" && (
              <div className="note" style={{ display: "grid", gap: 10, justifyItems: "start" }} role="status">
                <Icon icon={SearchX} size="lg" />
                <b style={{ color: "var(--ch-fg)", fontWeight: 500 }}>{t("search.noResult", { query: s.ran?.query ?? s.query })}</b>
                {s.ran?.scope === "chapter" ? (
                  <span>
                    {t("search.chapterOnly")}{" "}
                    <button className="link-btn" onClick={() => s.set({ scope: "book" })}>
                      {t("search.widen")}
                    </button>
                  </span>
                ) : (
                  <span>{t("search.noResultHint")}</span>
                )}
              </div>
            )
          ) : (
            <div className="ssum" role="status" aria-live="polite">
              <span>{t("search.summary", { count: total, pages: summary?.pages ?? pages })}</span>
              <span style={{ marginLeft: "auto" }}>{t(`search.scope.${s.ran?.scope ?? s.scope}`)}</span>
            </div>
          )}
          {summary?.truncated && <p className="note" role="status">{t("search.truncated", { shown: summary.shown, pages: summary.pages })}</p>}
          {report.groups.map((g) => (
            <div key={g.book}>
              {(s.ran?.scope === "library" || report.groups.length > 1) && g.hits.length > 0 && (
                <div className="sbook">
                  <SpineDot book={g.book} small />
                  <span>{titleFor(g.book)}</span>
                  <span className="count">{g.hits.length}</span>
                </div>
              )}
              {groupHits(g.hits).map((sec) => {
                const key = g.book + "\u0001" + sec.key;
                const collapsed = s.collapsed.has(key);
                const label = sec.path.length ? sec.path.join(" › ") : t("search.rootGroup");
                return (
                  <div className="sgroup" key={key}>
                    <button
                      className="sgh"
                      aria-expanded={!collapsed}
                      onClick={() => {
                        const next = new Set(s.collapsed);
                        if (collapsed) next.delete(key);
                        else next.add(key);
                        s.set({ collapsed: next });
                      }}
                    >
                      <Icon icon={ChevronDown} />
                      <span className="p" title={label}>
                        {label}
                      </span>
                      <span className="count">{sec.hits.reduce((n, h) => n + Math.max(1, h.match_count), 0)}</span>
                    </button>
                    {!collapsed && sec.hits.map((hit) => <HitButton key={hit.book + hit.path + (hit.locator.css ?? "")} hit={hit} />)}
                  </div>
                );
              })}
            </div>
          ))}
          {report.unavailable_books.length > 0 && <p className="note">{t("search.unavailable", { count: report.unavailable_books.length })}</p>}
        </>
      )}
    </div>
  );
}

/** 每页默认展开的逐处命中数（DESIGN §4.5）。 */
export const MATCHES_SHOWN = 3;

/**
 * 一页的结果：页面标题（打开第一处命中）+ 每一处命中（最多三处，其余“还有 n 处”可展开）。
 * 每处命中是独立按钮，点击跳到**这一处**并设为当前命中（C10）。契约旧版本没有逐处定位时显示整页摘要。
 */
function HitButton({ hit }: { hit: SearchHit }) {
  const { t } = useTranslation();
  const selected = useSearch((s) => s.selected);
  const [expanded, setExpanded] = useState(false);
  const pageKey = hit.book + "\u0001" + hit.path;
  const open = (locator: SearchHit["locator"], key: string, newTab: boolean) => {
    useSearch.getState().set({ selected: key });
    void openLocator(locator, { newTab, highlight: true });
  };
  const handlers = (locator: SearchHit["locator"], key: string) => ({
    onClick: (e: React.MouseEvent) => open(locator, key, e.metaKey || e.ctrlKey),
    onAuxClick: (e: React.MouseEvent) => e.button === 1 && open(locator, key, true),
    onKeyDown: (e: React.KeyboardEvent) => {
      if (e.key === "Enter") {
        open(locator, key, e.metaKey || e.ctrlKey);
        e.preventDefault();
      }
    },
  });
  const matches = hit.matches ?? [];
  const total = Math.max(hit.matches_total ?? 0, matches.length, hit.match_count);
  const shown = expanded ? matches : matches.slice(0, MATCHES_SHOWN);
  const more = total - shown.length;
  const first = matches[0]?.locator ?? hit.locator;
  return (
    <div className="hit-page">
      <button className="hit" aria-current={selected === pageKey} {...handlers(first, pageKey)}>
        <span className="st">
          <Icon icon={FileText} size="sm" />
          <span className="t">{hit.title}</span>
          {total > 1 && <span className="count">{t("search.matches", { count: total })}</span>}
        </span>
        {matches.length === 0 && (
          <span className="sn">
            <Snippet text={hit.snippet.text} highlights={hit.snippet.highlights} />
          </span>
        )}
      </button>
      {shown.map((m, i) => {
        const key = pageKey + "\u0001" + i;
        return (
          <button key={i} className="hit match" aria-current={selected === key} aria-label={t("search.matchLabel", { n: i + 1, title: hit.title })} {...handlers(m.locator, key)}>
            <span className="sn">
              <Snippet text={m.snippet.text} highlights={m.snippet.highlights} />
            </span>
          </button>
        );
      })}
      {matches.length > 0 && more > 0 && (
        expanded || matches.length <= MATCHES_SHOWN ? (
          <span className="hit-more">{t("search.moreMatchesHidden", { count: more })}</span>
        ) : (
          <button className="hit-more link-btn" onClick={() => setExpanded(true)}>
            {t("search.moreMatches", { count: more })}
          </button>
        )
      )}
    </div>
  );
}
