/**
 * 虚拟化目录树（DESIGN §4.4，F3）：TanStack Virtual，固定行高，WAI-ARIA tree 键盘模式，筛选，记住展开状态。
 * 当前页高亮：WP2.5 的 C8 经 `setTocCurrent` / `revealTocNode` 接入；未设置时按当前标签路径推断。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronRight, ChevronsDownUp, LocateFixed, Search, X } from "lucide-react";
import { density } from "../design";
import { filterRows, nodeForPath, visibleRows, ancestors, type TreeModel } from "../lib/sitemap";
import { openPage } from "../state/actions";
import { useBooks } from "../state/books";
import { closeOverlay } from "./panelUtil";
import { useTabs } from "../state/tabs";
import { expandedFor, revealTocNode, useTocUi } from "../state/toc";
import { requestFocus, useUi } from "../state/ui";
import { showLeft } from "../state/layout";
import { useSearch } from "../state/search";
import { HighlightText } from "./Highlight";
import { Icon } from "./Icon";
import { useScrollMemory } from "./useScrollMemory";

export function useRowHeight(): number {
  const [h, setH] = useState(() => (typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches ? density.touch.rowH : density.compact.rowH));
  useEffect(() => {
    if (typeof matchMedia !== "function") return;
    const mq = matchMedia("(pointer: coarse)");
    const on = () => setH(mq.matches ? density.touch.rowH : density.compact.rowH);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  return h;
}

export function TocHeader({ book, model }: { book: string; model: TreeModel | null }) {
  const { t } = useTranslation();
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId));
  const current = useCurrentNode(book, model);
  return (
    <div className="ph">
      <h2>{t("views.toc")}</h2>
      <button className="ibtn" aria-label={t("toc.reveal")} data-tip={t("toc.reveal")} disabled={current === null || !tab} onClick={() => current !== null && revealTocNode(book, current)}>
        <Icon icon={LocateFixed} />
      </button>
      <button className="ibtn" aria-label={t("toc.collapseAll")} data-tip={t("toc.collapseAll")} data-tip-pos="end" onClick={() => useTocUi.getState().setExpanded(book, new Set())}>
        <Icon icon={ChevronsDownUp} />
      </button>
    </div>
  );
}

/** 当前页对应的目录节点：WP2.5 设置的优先，否则按激活标签的路径推断。 */
export function useCurrentNode(book: string, model: TreeModel | null): number | null {
  const explicit = useTocUi((s) => s.current[book]);
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId));
  return useMemo(() => {
    if (explicit !== undefined) return explicit;
    if (!model || !tab || tab.bookId !== book || tab.kind !== "page" || !tab.path) return null;
    return nodeForPath(model, tab.path, tab.fragment);
  }, [explicit, model, tab, book]);
}

export function TocPanel({ book }: { book: string }) {
  const { t } = useTranslation();
  const toc = useBooks((s) => s.data[book]?.toc);
  const model = toc?.status === "ready" ? toc.value : null;
  const [filter, setFilter] = useState("");
  const filterRef = useRef<HTMLInputElement>(null);
  const focusReq = useUi((s) => s.focusRequest);
  useEffect(() => {
    if (focusReq?.view === "toc") filterRef.current?.focus();
  }, [focusReq]);

  return (
    <>
      <TocHeader book={book} model={model} />
      <label className="field">
        <Icon icon={Search} size="sm" />
        <span className="sr">{t("toc.filter")}</span>
        <input
          ref={filterRef}
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder={model ? t("toc.filterPlaceholder", { count: model.nodes.length }) : t("toc.filter")}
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
          <button className="ibtn" aria-label={t("common.clear")} onClick={() => setFilter("")}>
            <Icon icon={X} size="sm" />
          </button>
        )}
      </label>
      {toc?.status === "loading" || !toc || toc.status === "idle" ? (
        <p className="note">{t("common.loading")}</p>
      ) : toc.status === "error" ? (
        <p className="note">{t("toc.error")}</p>
      ) : model && model.nodes.length === 0 ? (
        <p className="note">{t("toc.empty")}</p>
      ) : model ? (
        <TocTree key={book} book={book} model={model} filter={filter} />
      ) : null}
    </>
  );
}

function TocTree({ book, model, filter }: { book: string; model: TreeModel; filter: string }) {
  const { t } = useTranslation();
  const expanded = useTocUi((s) => s.expanded[book]) ?? expandedFor(book);
  const scrollRequest = useTocUi((s) => s.scrollRequest);
  const current = useCurrentNode(book, model);
  const tabId = useTabs((s) => s.activeId);
  const q = filter.trim();
  const { rows, matches } = useMemo(() => {
    if (q) return filterRows(model, q);
    return { rows: visibleRows(model, expanded), matches: new Set<number>() };
  }, [model, expanded, q]);
  const rowH = useRowHeight();
  const { ref: scrollRef, initial } = useScrollMemory(`toc:${book}`);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowH,
    overscan: 10,
    initialOffset: initial,
  });
  const [focusId, setFocusId] = useState<number | null>(null);
  const indexOf = useMemo(() => {
    const m = new Map<number, number>();
    rows.forEach((id, i) => m.set(id, i));
    return m;
  }, [rows]);
  const tabStop = focusId !== null && indexOf.has(focusId) ? focusId : current !== null && indexOf.has(current) ? current : (rows[0] ?? null);

  useEffect(() => {
    if (!scrollRequest || scrollRequest.book !== book) return;
    const i = indexOf.get(scrollRequest.node);
    if (i !== undefined) virtualizer.scrollToIndex(i, { align: "auto" });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [scrollRequest]);

  const setExpanded = (id: number, open: boolean) => {
    const next = new Set(expandedFor(book));
    if (open) next.add(id);
    else next.delete(id);
    useTocUi.getState().setExpanded(book, next);
  };

  const focusRow = (id: number) => {
    setFocusId(id);
    const i = indexOf.get(id);
    if (i === undefined) return;
    virtualizer.scrollToIndex(i, { align: "auto" });
    // 相邻行通常已渲染：立即聚焦，保证紧接着的 Enter 作用在新行上；否则等虚拟列表渲染后再聚焦。
    const el = scrollRef.current?.querySelector<HTMLElement>(`[data-node="${id}"]`);
    if (el) el.focus();
    else requestAnimationFrame(() => scrollRef.current?.querySelector<HTMLElement>(`[data-node="${id}"]`)?.focus());
  };

  const open = (id: number, newTab: boolean) => {
    const node = model.nodes[id]!;
    if (!node.path || !tabId) {
      if (model.childCount[id]) setExpanded(id, !expanded.has(id));
      return;
    }
    void openPage(tabId, { path: node.path, fragment: node.fragment, newTab });
    closeOverlay();
  };

  const onKeyDown = (e: React.KeyboardEvent, id: number) => {
    const i = indexOf.get(id) ?? 0;
    const hasKids = model.childCount[id]! > 0;
    const isOpen = q ? true : expanded.has(id);
    switch (e.key) {
      case "ArrowDown":
        if (rows[i + 1] !== undefined) focusRow(rows[i + 1]!);
        break;
      case "ArrowUp":
        if (rows[i - 1] !== undefined) focusRow(rows[i - 1]!);
        break;
      case "Home":
        if (rows[0] !== undefined) focusRow(rows[0]);
        break;
      case "End":
        if (rows.length) focusRow(rows[rows.length - 1]!);
        break;
      case "ArrowRight":
        if (hasKids && !isOpen && !q) setExpanded(id, true);
        else if (hasKids && rows[i + 1] !== undefined) focusRow(rows[i + 1]!);
        break;
      case "ArrowLeft": {
        if (hasKids && isOpen && !q) setExpanded(id, false);
        else {
          const parent = ancestors(model, id).pop();
          if (parent !== undefined) focusRow(parent);
        }
        break;
      }
      case "Enter":
      case " ":
        open(id, e.metaKey || e.ctrlKey);
        break;
      default:
        return;
    }
    e.preventDefault();
  };

  if (q && rows.length === 0) {
    return (
      <p className="note">
        {t("toc.noMatch", { query: q })}{" "}
        <button
          className="link-btn"
          onClick={() => {
            useSearch.getState().set({ query: q });
            showLeft("search");
            requestFocus("search", q);
          }}
        >
          {t("toc.searchBook")}
        </button>
      </p>
    );
  }

  return (
    <div className="pbody" ref={scrollRef}>
      <div className="tree" role="tree" aria-label={t("views.toc")} style={{ height: virtualizer.getTotalSize() + 16 }}>
        {virtualizer.getVirtualItems().map((v) => {
          const id = rows[v.index]!;
          const node = model.nodes[id]!;
          const hasKids = model.childCount[id]! > 0;
          const isOpen = q ? true : expanded.has(id);
          return (
            <div
              key={id}
              className="row"
              role="treeitem"
              data-node={id}
              aria-level={model.depth[id]! + 1}
              aria-expanded={hasKids ? isOpen : undefined}
              aria-selected={id === current}
              tabIndex={id === tabStop ? 0 : -1}
              style={{ transform: `translateY(${v.start + 2}px)`, ["--d" as string]: model.depth[id] }}
              onClick={(e) => {
                setFocusId(id);
                open(id, e.metaKey || e.ctrlKey);
              }}
              onAuxClick={(e) => {
                if (e.button === 1 && node.path && tabId) void openPage(tabId, { path: node.path, fragment: node.fragment, newTab: true });
              }}
              onKeyDown={(e) => onKeyDown(e, id)}
              onFocus={() => setFocusId(id)}
            >
              <span
                className="tw"
                onClick={(e) => {
                  if (!hasKids || q) return;
                  e.stopPropagation();
                  setExpanded(id, !isOpen);
                }}
              >
                {hasKids && <Icon icon={ChevronRight} />}
              </span>
              <span className="lbl" title={node.title}>
                {matches.has(id) ? <HighlightText text={node.title} query={q} /> : node.title}
              </span>
            </div>
          );
        })}
      </div>
    </div>
  );
}
