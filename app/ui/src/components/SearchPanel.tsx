/**
 * 搜索面板（DESIGN §4.5，F5、S-4、S-5、C10）：范围（本书 / 目录子树 / 书库）、精确短语、进度、
 * 按书与章节分组的结果；点击一条结果跳到**这一处**命中并高亮（bridge `reveal`）。
 */
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, FileText, Quote, Search, SearchX, X } from "lucide-react";
import type { SearchHit, SearchReport } from "../ipc/client";
import { chapterOf } from "../lib/sitemap";
import { useBooks } from "../state/books";
import { useLibrary } from "../state/library";
import { openLocator } from "../state/openHit";
import { stopSearch, groupHits, runSearch, searchInput, summarize, useSearch, type SearchScope } from "../state/search";
import { useTabs } from "../state/tabs";
import { useUi } from "../state/ui";
import { SpineDot } from "./Cover";
import { Snippet } from "./Highlight";
import { Icon } from "./Icon";
import { Relocate } from "./LibraryPanel";
import { SubtreePicker } from "./SubtreePicker";
import { useCurrentNode } from "./TocPanel";
import { useResultAnchor } from "./useResultAnchor";

const DEBOUNCE_MS = 250;

export function SearchPanel({ book }: { book: string | null }) {
  const { t } = useTranslation();
  const s = useSearch();
  const tab = useTabs((st) => st.tabs.find((x) => x.id === st.activeId));
  const toc = useBooks((st) => (book ? st.data[book]?.toc : undefined));
  const model = toc?.status === "ready" ? toc.value : null;
  const current = useCurrentNode(book ?? "", model);
  const scope = tab ? s.scope : "library";
  const revision = useLibrary(st => scope === "library" ? st.revision : 0);
  const chapterNode = model ? s.subtree ?? (current !== null ? chapterOf(model, current) : model.roots[0] ?? null) : null;
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const focusReq = useUi((st) => st.focusRequest);
  useResultAnchor(listRef, s.report);

  useEffect(() => {
    if (focusReq?.view !== "search") return;
    if (focusReq.query !== undefined) useSearch.getState().set({ query: focusReq.query, scope: "book" });
    useUi.getState().set({ focusRequest: null });
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [focusReq]);

  const run = () => {
    const state = useSearch.getState();
    const tabs = useTabs.getState();
    const active = tabs.tabs.find(t => t.id === tabs.activeId);
    if (active?.closing || active?.session !== tab?.session) return;
    const input = searchInput(state.query, scope, state.exact, { session: tab?.session ?? null, chapterNode, countOnly: state.countOnly });
    if (!input) return;
    if (!tab) state.set({ scope: "library" });
    void runSearch(input, book);
  };

  // 已完成的相同查询在面板重新挂载时保留。Enter 与尚未到期的防抖只发一次请求。
  useEffect(() => {
    const timer = setTimeout(() => {
      if (!useSearch.getState().ran) run();
    }, DEBOUNCE_MS);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [s.query, scope, s.exact, s.countOnly, tab?.session, chapterNode, revision]);

  const focusHit = (delta: number) => {
    const hits = [...(listRef.current?.querySelectorAll<HTMLElement>("button.hit") ?? [])];
    if (!hits.length) return;
    const i = hits.indexOf(document.activeElement as HTMLElement);
    if (delta < 0 && i === 0) { inputRef.current?.focus(); return; }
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
        {s.status === "running" && <button className="link-btn" onClick={() => { stopSearch(); inputRef.current?.focus(); }}>{t("search.cancel")}</button>}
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
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter") run();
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
          <button className="ibtn" aria-label={t("common.clear")} onClick={() => { s.set({ query: "" }); inputRef.current?.focus(); }}>
            <Icon icon={X} size="sm" />
          </button>
        )}
      </label>
      <div className="sopts">
        <div className="seg" role="group" aria-label={t("search.scope.label")}>
          {scopes.map(([k, name, enabled]) => (
            <button key={k} aria-pressed={scope === k} disabled={!enabled} onClick={() => s.set({ scope: k })}>
              {name}
            </button>
          ))}
        </div>
        {scope === "chapter" && model && chapterNode !== null && <SubtreePicker key={tab?.session} model={model} node={chapterNode} />}
        <button className="chip-toggle" aria-pressed={s.exact} title={t("search.exactHint")} onClick={() => s.set({ exact: !s.exact })}>
          <Icon icon={Quote} size="sm" />
          {t("search.exact")}
        </button>
        <button className="chip-toggle" aria-pressed={s.countOnly} onClick={() => s.set({ countOnly: !s.countOnly })}>
          {t("search.countOnly")}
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
  const issue = useLibrary(st => st.issue);
  const sessions = useBooks((st) => st.sessions);
  const titles = useMemo(() => {
    const names = new Map(Object.values(sessions).map(x => [x.bookId, x.info.title]));
    for (const b of library) names.set(b.book, b.title);
    return names;
  }, [library, sessions]);
  const titleFor = (book: string) => titles.get(book) ?? book.slice(0, 8);
  const report = s.report;
  const summary = useMemo(() => (report ? summarize(report) : null), [report]);
  const total = summary?.matches ?? 0;
  const pages = summary?.pages ?? 0;
  const progress = s.progress;
  const indexing = s.status === "running" && progress && progress.pages_total > 0;
  const pct = indexing ? Math.round((progress.pages_done / Math.max(1, progress.pages_total)) * 100) : 0;

  if (!s.query.trim()) {
    return (
      <>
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
            {progress && progress.books_total > 1 && <span>{progress.books_done} / {progress.books_total}</span>}
          </div>
          {indexing && (
            <div className="progress" aria-hidden="true">
              <span style={{ width: `${pct}%` }} />
            </div>
          )}
        </>
      )}
      {s.status === "cancelled" && <p className="note" role="status">{t("search.cancelled")}</p>}
      {s.status === "error" && <p className="note" role="alert">{t(`search.error.${s.error}`, { defaultValue: t("search.error.default") })}</p>}
      {report && s.status !== "error" && (
        <>
          {pages === 0 ? (
            s.status === "done" && (
              <div className="note" style={{ display: "grid", gap: 10, justifyItems: "start" }} role="status">
                <Icon icon={SearchX} size="lg" />
                <b style={{ color: "var(--ch-fg)", fontWeight: 500 }}>{t("search.noResult", { query: s.ran?.query ?? s.query })}</b>
                {s.ran?.scope === "chapter" && (
                  <span>
                    <button className="link-btn" onClick={() => s.set({ scope: "book" })}>
                      {t("search.widen")}
                    </button>
                  </span>
                )}
              </div>
            )
          ) : (
            <div className="ssum" role="status" aria-live="polite">
              {s.countOnly
                ? t("search.pages", { count: pages })
                : !summary?.shown
                  ? t("search.pagesShown", { count: pages, shown: 0 })
                  : summary.truncated
                    ? t("search.summaryShown", { count: total, shown: summary.shown, pages })
                    : t("search.summary", { count: total, pages, pageLabel: t("search.pages", { count: pages }) })}
            </div>
          )}
          {report.unavailable_books.map(book => (
            <div key={book} className="unavailable">
              <div className="sbook">
                <span className="book-title" title={titleFor(book)}>{titleFor(book)}</span>
                <span>{t("library.unavailable")}</span>
                <Relocate book={book} title={titleFor(book)} missing />
              </div>
              {issue?.book === book && <p className="note" role="alert">{issue.text}</p>}
            </div>
          ))}
          {report.groups.map((g) => (
            <div key={g.book}>
              {(s.ran?.scope === "library" || report.groups.length > 1) && g.total_pages > 0 && (
                <div className="sbook">
                  <SpineDot book={g.book} small />
                  <span className="book-title" title={titleFor(g.book)}>{titleFor(g.book)}</span>
                  <span className="count">{!s.countOnly && g.hits.length < g.total_pages
                    ? t("search.pagesShown", { shown: g.hits.length, count: g.total_pages })
                    : t("search.pages", { count: g.total_pages })}</span>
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
                      <span className="count">{sec.hits.reduce((n, h) => n + h.matches_total, 0)}</span>
                    </button>
                    {!collapsed && sec.hits.map(hit => hit.book === g.book && <HitButton key={hit.path} hit={hit} />)}
                  </div>
                );
              })}
            </div>
          ))}
        </>
      )}
    </div>
  );
}

/** 每页默认展开的逐处命中数（DESIGN §4.5）。 */
export const MATCHES_SHOWN = 3;

/**
 * 一页的结果：页面标题（打开摘要定位点）+ 每一处命中（最多三处，其余“还有 n 处”可展开）。
 * 每处命中是独立按钮，点击跳到**这一处**并设为当前命中（C10）。契约旧版本没有逐处定位时显示整页摘要。
 */
function HitButton({ hit }: { hit: SearchHit }) {
  const { t } = useTranslation();
  const selected = useSearch((s) => s.selected);
  const [expandedHit, setExpandedHit] = useState<SearchHit | null>(null);
  const expanded = expandedHit === hit;
  const firstExtra = useRef<HTMLButtonElement>(null);
  const focusRequest = useRef<{ from: Element | null; report: SearchReport } | null>(null);
  // 仅在本次展开提交 DOM 时交接一次焦点。下一帧用户可能已经选中了别处。
  useLayoutEffect(() => {
    const request = focusRequest.current;
    focusRequest.current = null;
    if (expanded && request && useSearch.getState().report === request.report && document.activeElement === request.from) {
      firstExtra.current?.focus();
    }
  }, [expanded, hit]);
  const pageKey = hit.book + "\u0001" + hit.path;
  const open = (locator: SearchHit["locator"], key: string, newTab: boolean) => {
    // 目录条目是原始路径，定位中的字面 %23、%25 已转义，以本页 Locator 为准。
    if (locator.book !== hit.book || locator.path !== hit.locator.path) return;
    const { report, set } = useSearch.getState();
    if (!report) return;
    set({ selected: key });
    const valid = () => useSearch.getState().report === report && useSearch.getState().selected === key;
    void openLocator(locator, { newTab, highlight: true, valid });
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
  const matches = hit.matches.slice(0, 20);
  const total = hit.matches_total;
  const selectedIndex = selected?.startsWith(pageKey + "\u0001") ? Number(selected.slice(pageKey.length + 1)) : -1;
  const shown = expanded || selectedIndex >= MATCHES_SHOWN ? matches : matches.slice(0, MATCHES_SHOWN);
  const more = matches.length - shown.length;
  return (
    <div className="hit-page">
      <button className="hit" data-anchor={pageKey} aria-current={selected === pageKey} {...handlers(hit.locator, pageKey)}>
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
          <button key={i} ref={i === MATCHES_SHOWN ? firstExtra : undefined} className="hit match" data-anchor={key} aria-current={selected === key} aria-label={t("search.matchLabel", { n: i + 1, title: hit.title })} {...handlers(m.locator, key)}>
            <span className="sn">
              <Snippet text={m.snippet.text} highlights={m.snippet.highlights} />
            </span>
          </button>
        );
      })}
      {more > 0 && (
        <button className="hit-more link-btn" onClick={e => {
          const { report } = useSearch.getState();
          if (!report) return;
          // 键盘激活后原按钮将卸载，浏览器会先把焦点退回 body。
          const from = document.activeElement === e.currentTarget ? document.body : document.activeElement;
          focusRequest.current = { from, report };
          setExpandedHit(hit);
        }}>
          {t("search.moreMatches", { count: more })}
        </button>
      )}
      {total > matches.length && <span className="hit-more">{t("search.moreMatchesHidden", { count: total - matches.length })}</span>}
    </div>
  );
}
