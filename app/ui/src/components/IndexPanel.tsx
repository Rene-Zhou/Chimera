/**
 * 关键词索引（DESIGN §4.6，F4）：输入即时过滤，按拼音排序（中文界面）或字母（英文）；
 * 一个关键词有多个目标时显示数量，点击展开目标列表。虚拟化。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Search, X } from "lucide-react";
import { buildIndex, type TreeModel } from "../lib/sitemap";
import { documentQuery, entryPath, fileName } from "../lib/paths";
import { documentKey, nodeForPath } from "../lib/sitemap";
import { loadIndex, openPage } from "../state/actions";
import { useBooks } from "../state/books";
import { activeTab, useTabs } from "../state/tabs";
import { requestFocus, useUi } from "../state/ui";
import { showLeft } from "../state/layout";
import { useSearch } from "../state/search";
import { HighlightText } from "./Highlight";
import { Icon } from "./Icon";
import { closeOverlay } from "./panelUtil";
import { useRowHeight } from "./TocPanel";
import { useScrollMemory } from "./useScrollMemory";

type Row = { kind: "kw"; entry: number } | { kind: "target"; entry: number; node: number };

export function IndexPanel({ book }: { book: string }) {
  const { t, i18n } = useTranslation();
  const index = useBooks((s) => s.data[book]?.index);
  const toc = useBooks((s) => s.data[book]?.toc);
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId));
  const [filter, setFilter] = useState("");
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
  const inputRef = useRef<HTMLInputElement>(null);
  const focusReq = useUi((s) => s.focusRequest);

  useEffect(() => {
    const t0 = activeTab();
    if (t0 && t0.bookId === book) void loadIndex(t0);
  }, [book]);
  useEffect(() => {
    if (focusReq?.view === "index") inputRef.current?.focus();
  }, [focusReq]);

  const model = index?.status === "ready" ? index.value : null;
  const tocModel = toc?.status === "ready" ? toc.value : null;
  const collator = useMemo(() => new Intl.Collator(i18n.language.startsWith("zh") ? "zh-Hans-CN-u-co-pinyin" : "en"), [i18n.language]);
  const entries = useMemo(() => (model ? buildIndex(model, collator) : []), [model, collator]);
  const q = filter.trim().toLowerCase();
  const rows = useMemo(() => {
    const out: Row[] = [];
    entries.forEach((e, i) => {
      if (q && !e.title.toLowerCase().includes(q)) return;
      out.push({ kind: "kw", entry: i });
      if (open.has(i) && e.targets.length > 1) for (const node of e.targets) out.push({ kind: "target", entry: i, node });
    });
    return out;
  }, [entries, q, open]);
  // 当前页按条目身份判断：路径完全一致，不折叠大小写。
  const curKey = tab?.bookId === book && tab.path ? documentKey(entryPath(tab.path), documentQuery(tab.docUrl)) : null;

  return (
    <>
      <div className="ph">
        <h2>{t("views.index")}</h2>
      </div>
      <label className="field">
        <Icon icon={Search} size="sm" />
        <span className="sr">{t("index.filter")}</span>
        <input
          ref={inputRef}
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder={t("index.filterPlaceholder", { count: entries.length })}
          autoComplete="off"
          spellCheck={false}
          onKeyDown={(e) => {
            // Esc 先清空筛选（与目录、搜索的筛选框一致），空时交给外壳（关闭浮层等）。
            if (e.key === "Escape" && filter) {
              setFilter("");
              e.stopPropagation();
            }
          }}
        />
        {filter && (
          <button className="ibtn" aria-label={t("common.clear")} onClick={() => setFilter("")}>
            <Icon icon={X} size="sm" />
          </button>
        )}
      </label>
      {!index || index.status === "idle" || index.status === "loading" ? (
        <p className="note">{t("common.loading")}</p>
      ) : index.status === "error" ? (
        <p className="note">{t("index.error")}</p>
      ) : entries.length === 0 ? (
        <p className="note">{t("index.empty")}</p>
      ) : rows.length === 0 ? (
        <p className="note">
          {t("index.noMatch", { query: filter.trim() })}{" "}
          <button
            className="link-btn"
            onClick={() => {
              useSearch.getState().set({ query: filter.trim() });
              showLeft("search");
              requestFocus("search", filter.trim());
            }}
          >
            {t("toc.searchBook")}
          </button>
        </p>
      ) : (
        model && (
          <IndexList
            book={book}
            model={model}
            toc={tocModel}
            entries={entries}
            rows={rows}
            query={q}
            curKey={curKey}
            expandedEntries={open}
            onToggle={(i) => {
              const next = new Set(open);
              if (next.has(i)) next.delete(i);
              else next.add(i);
              setOpen(next);
            }}
          />
        )
      )}
    </>
  );
}

function IndexList({
  book,
  model,
  toc,
  entries,
  rows,
  query,
  curKey,
  onToggle,
  expandedEntries,
}: {
  book: string;
  model: TreeModel;
  toc: TreeModel | null;
  entries: ReturnType<typeof buildIndex>;
  rows: Row[];
  query: string;
  curKey: string | null;
  onToggle: (entry: number) => void;
  expandedEntries: ReadonlySet<number>;
}) {
  const { t } = useTranslation();
  const rowH = useRowHeight();
  const { ref, initial } = useScrollMemory(`index:${book}`);
  const virtualizer = useVirtualizer({ count: rows.length, getScrollElement: () => ref.current, estimateSize: () => rowH, overscan: 10, initialOffset: initial });
  const isCurrent = (id: number) => {
    const node = model.nodes[id]!;
    return node.path !== null && documentKey(node.path, node.query) === curKey;
  };
  const targetTitle = (node: number) => {
    const n = model.nodes[node]!;
    if (!n.path) return "";
    const id = toc ? nodeForPath(toc, n.path, n.fragment, n.query) : null;
    return id !== null && toc ? toc.nodes[id]!.title : fileName(n.path);
  };
  const openNode = (node: number, newTab: boolean) => {
    const n = model.nodes[node]!;
    const tab = activeTab();
    if (!n.path || !tab) return;
    void openPage(tab.id, { path: n.path, query: n.query ?? null, fragment: n.fragment, newTab });
    closeOverlay();
  };
  const move = (e: React.KeyboardEvent<HTMLElement>, delta: number) => {
    const list = [...(ref.current?.querySelectorAll<HTMLElement>("button.kw") ?? [])];
    const i = list.indexOf(e.currentTarget);
    list[i + delta]?.focus();
  };

  return (
    <div className="pbody" ref={ref}>
      <div role="list" aria-label={t("views.index")} style={{ position: "relative", height: virtualizer.getTotalSize() + 12 }}>
        {virtualizer.getVirtualItems().map((v) => {
          const row = rows[v.index]!;
          const entry = entries[row.entry]!;
          const style = { transform: `translateY(${v.start}px)`, ["--d" as string]: row.kind === "target" ? entry.depth + 1 : entry.depth };
          const keyDown = (e: React.KeyboardEvent<HTMLElement>) => {
            if (e.key === "ArrowDown") move(e, 1);
            else if (e.key === "ArrowUp") move(e, -1);
            else return;
            e.preventDefault();
          };
          if (row.kind === "target") {
            return (
              <div key={`t${row.node}`} role="listitem" className="kw-li" style={style}>
                <button className="kw" aria-current={isCurrent(row.node)} onClick={(e) => openNode(row.node, e.metaKey || e.ctrlKey)} onKeyDown={keyDown}>
                  <span className="t">{targetTitle(row.node)}</span>
                </button>
              </div>
            );
          }
          const multi = entry.targets.length > 1;
          const current = entry.targets.some(isCurrent);
          return (
            <div key={`k${entry.id}`} role="listitem" className="kw-li" style={style}>
            <button
              className="kw"
              aria-current={current}
              aria-expanded={multi ? expandedEntries.has(row.entry) : undefined}
              disabled={entry.targets.length === 0}
              onClick={(e) => (multi ? onToggle(row.entry) : entry.targets[0] !== undefined && openNode(entry.targets[0], e.metaKey || e.ctrlKey))}
              onKeyDown={keyDown}
            >
              <span className="t" title={entry.title}>
                <HighlightText text={entry.title} query={query} />
              </span>
              <span className="m">{multi ? t("index.targets", { count: entry.targets.length }) : entry.targets[0] !== undefined && targetTitle(entry.targets[0]) !== entry.title ? targetTitle(entry.targets[0]) : ""}</span>
            </button>
            </div>
          );
        })}
      </div>
    </div>
  );
}
