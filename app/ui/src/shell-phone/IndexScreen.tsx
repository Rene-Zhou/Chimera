/**
 * 关键词页（.hhk，DESIGN §5.3“索引页”）：筛选框 + 关键词列表（中文按拼音、英文按字母）；
 * 一个关键词有多个目标时点按展开目标列表。列表虚拟化（关键词可能有数千条）。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, ChevronRight, Search, SearchX, X } from "lucide-react";
import { HighlightText } from "../components/Highlight";
import { Icon } from "../components/Icon";
import { buildIndex } from "../lib/sitemap";
import { loadIndex } from "../state/actions";
import { useBooks } from "../state/books";
import { useSearch } from "../state/search";
import { push, type StackEntry } from "./nav";
import { openInBook, pageTitle } from "./flows";
import { useBookTab } from "./BookScreen";
import { TopBar } from "./parts";

type Row = { kind: "kw"; entry: number } | { kind: "target"; entry: number; node: number };

export function IndexScreen({ entry, book }: { entry: StackEntry; book: string }) {
  const { t, i18n } = useTranslation();
  const tab = useBookTab(book);
  const index = useBooks((s) => s.data[book]?.index);
  useBooks((s) => s.data[book]?.toc);
  const [filter, setFilter] = useState("");
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
  const scroller = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (tab) void loadIndex(tab);
  }, [tab]);

  const model = index?.status === "ready" ? index.value : null;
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
  const virtualizer = useVirtualizer({ count: rows.length, getScrollElement: () => scroller.current, estimateSize: () => 60, overscan: 12 });

  const openNode = (node: number) => {
    const n = model?.nodes[node];
    if (n?.path) void openInBook(book, { path: n.path, query: n.query ?? null, fragment: n.fragment }, entry.id);
  };

  return (
    <>
      <TopBar entry={entry} lined title={t("phone.index.title")} />
      <div style={{ padding: "10px 0 8px" }}>
        <label className="ph-field">
          <Icon icon={Search} size="sm" />
          <span className="sr">{t("index.filter")}</span>
          <input
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            placeholder={t("phone.index.filter", { count: entries.length })}
            autoComplete="off"
            spellCheck={false}
            onKeyDown={(e) => {
              if (e.key === "Escape" && filter) {
                setFilter("");
                e.stopPropagation();
              }
            }}
          />
          {filter && (
            <button className="clear" aria-label={t("common.clear")} onClick={() => setFilter("")}>
              <Icon icon={X} size="sm" />
            </button>
          )}
        </label>
      </div>
      <div className="ph-body" ref={scroller}>
        {!index || index.status === "idle" || index.status === "loading" ? (
          <p className="ph-note">{t("common.loading")}</p>
        ) : index.status === "error" ? (
          <p className="ph-note" role="alert">{t("index.error")}</p>
        ) : entries.length === 0 ? (
          <p className="ph-note">{t("index.empty")}</p>
        ) : rows.length === 0 ? (
          <div className="ph-empty">
            <Icon icon={SearchX} />
            <b>{t("phone.index.noMatch", { query: filter.trim() })}</b>
            <button
              className="ph-chip"
              onClick={() => {
                useSearch.getState().set({ query: filter.trim(), scope: "book" });
                push({ kind: "search", book });
              }}
            >
              {t("phone.index.searchBook")}
            </button>
          </div>
        ) : (
          <div className="ph-group ph-vlist" role="list" aria-label={t("phone.index.title")} style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map((v) => {
              const row = rows[v.index]!;
              const e = entries[row.entry]!;
              let body;
              if (row.kind === "target") {
                const n = model!.nodes[row.node]!;
                body = (
                  <button className="ph-row sub" onClick={() => openNode(row.node)}>
                    <span className="tx">
                      <span className="t">{n.path ? pageTitle(book, n.path, n.query ?? null, n.fragment) : n.title}</span>
                    </span>
                  </button>
                );
              } else {
                const many = e.targets.length > 1;
                const single = e.targets[0];
                const target = single !== undefined ? model!.nodes[single] : undefined;
                body = (
                  <button
                    className="ph-row"
                    style={{ paddingLeft: 16 + e.depth * 16 }}
                    aria-expanded={many ? open.has(row.entry) : undefined}
                    disabled={!many && single === undefined}
                    onClick={() => {
                      if (many) {
                        const next = new Set(open);
                        if (next.has(row.entry)) next.delete(row.entry);
                        else next.add(row.entry);
                        setOpen(next);
                      } else if (single !== undefined) openNode(single);
                    }}
                  >
                    <span className="tx">
                      <span className="t"><HighlightText text={e.title} query={q} /></span>
                      <span className="s">{many ? t("phone.index.targets", { count: e.targets.length }) : target?.path ? pageTitle(book, target.path, target.query ?? null, target.fragment) : ""}</span>
                    </span>
                    {many && <Icon icon={open.has(row.entry) ? ChevronDown : ChevronRight} size="sm" />}
                  </button>
                );
              }
              return (
                <div key={v.key} role="listitem" className="ph-vrow ph-row-w" data-index={v.index} ref={virtualizer.measureElement} style={{ transform: `translateY(${v.start}px)` }}>
                  {body}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </>
  );
}
