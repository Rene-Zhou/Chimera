/**
 * 虚拟化目录树（DESIGN §4.4，F3）：TanStack Virtual，固定行高，WAI-ARIA tree 键盘模式，筛选，记住展开状态。
 * 当前页高亮：WP2.5 的 C8 经 `setTocCurrent` / `revealTocNode` 接入；未设置时按当前标签路径推断。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronRight, ChevronsDownUp, LocateFixed, Search, X } from "lucide-react";
import { density } from "../design";
import { documentQuery } from "../lib/paths";
import { filterRows, visibleRows, ancestors, type TreeModel } from "../lib/sitemap";
import { tocNodeFor } from "../reader/tocSync";
import { openPage } from "../state/actions";
import { useBooks } from "../state/books";
import { TocIcon } from "./TocIcon";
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
    return tocNodeFor(model, tab.path, tab.fragment, documentQuery(tab.docUrl));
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

/** 目录行的 DOM id（aria-activedescendant 引用）。同一时间只显示一棵目录树。 */
export const tocRowId = (id: number) => `toc-row-${id}`;

/**
 * 键盘模式：焦点留在树容器上（`role="tree"`，唯一的 Tab 停靠点），当前行用 `aria-activedescendant` 指出。
 * 虚拟列表只渲染可见行，当前行滚出视口时也额外渲染它，保证被引用的元素始终挂载。
 */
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
  const treeRef = useRef<HTMLDivElement>(null);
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
  const active = focusId !== null && indexOf.has(focusId) ? focusId : current !== null && indexOf.has(current) ? current : (rows[0] ?? null);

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

  const moveTo = (id: number) => {
    setFocusId(id);
    const i = indexOf.get(id);
    if (i !== undefined) virtualizer.scrollToIndex(i, { align: "auto" });
  };

  const open = (id: number, newTab: boolean) => {
    const node = model.nodes[id]!;
    if (!node.path || !tabId) {
      if (model.childCount[id]) setExpanded(id, !expanded.has(id));
      return;
    }
    void openPage(tabId, { path: node.path, query: node.query ?? null, fragment: node.fragment, newTab });
    closeOverlay();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (active === null) return;
    const id = active;
    const i = indexOf.get(id) ?? 0;
    const hasKids = model.childCount[id]! > 0;
    const isOpen = q ? true : expanded.has(id);
    switch (e.key) {
      case "ArrowDown":
        if (rows[i + 1] !== undefined) moveTo(rows[i + 1]!);
        break;
      case "ArrowUp":
        if (rows[i - 1] !== undefined) moveTo(rows[i - 1]!);
        break;
      case "Home":
        if (rows[0] !== undefined) moveTo(rows[0]);
        break;
      case "End":
        if (rows.length) moveTo(rows[rows.length - 1]!);
        break;
      case "PageDown":
        moveTo(rows[Math.min(rows.length - 1, i + 10)]!);
        break;
      case "PageUp":
        moveTo(rows[Math.max(0, i - 10)]!);
        break;
      case "ArrowRight":
        if (hasKids && !isOpen && !q) setExpanded(id, true);
        else if (hasKids && rows[i + 1] !== undefined) moveTo(rows[i + 1]!);
        break;
      case "ArrowLeft": {
        if (hasKids && isOpen && !q) setExpanded(id, false);
        else {
          const parent = ancestors(model, id).pop();
          if (parent !== undefined) moveTo(parent);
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

  const items = virtualizer.getVirtualItems();
  const activeIndex = active !== null ? indexOf.get(active) : undefined;
  const rendered: { index: number; start: number }[] = items.map((v) => ({ index: v.index, start: v.start }));
  if (activeIndex !== undefined && !items.some((v) => v.index === activeIndex)) rendered.push({ index: activeIndex, start: activeIndex * rowH });

  return (
    <div className="pbody" ref={scrollRef}>
      <div
        ref={treeRef}
        className="tree"
        role="tree"
        tabIndex={0}
        aria-label={t("views.toc")}
        aria-activedescendant={active !== null ? tocRowId(active) : undefined}
        style={{ height: virtualizer.getTotalSize() + 16 }}
        onKeyDown={onKeyDown}
      >
        {rendered.map((v) => {
          const id = rows[v.index]!;
          const node = model.nodes[id]!;
          const hasKids = model.childCount[id]! > 0;
          const isOpen = q ? true : expanded.has(id);
          return (
            <div
              key={id}
              id={tocRowId(id)}
              className="row"
              role="treeitem"
              data-node={id}
              data-active={id === active}
              aria-level={model.depth[id]! + 1}
              aria-expanded={hasKids ? isOpen : undefined}
              aria-selected={id === current}
              style={{ transform: `translateY(${v.start + 2}px)`, ["--d" as string]: model.depth[id] }}
              onMouseDown={(e) => {
                // 点击行时焦点交给树容器（行本身不可聚焦）。
                e.preventDefault();
                treeRef.current?.focus({ preventScroll: true });
              }}
              onClick={(e) => {
                setFocusId(id);
                open(id, e.metaKey || e.ctrlKey);
              }}
              onAuxClick={(e) => {
                if (e.button === 1 && node.path && tabId) void openPage(tabId, { path: node.path, query: node.query ?? null, fragment: node.fragment, newTab: true });
              }}
            >
              <span
                className="tw"
                onClick={(e) => {
                  if (!hasKids || q) return;
                  e.stopPropagation();
                  setFocusId(id);
                  setExpanded(id, !isOpen);
                }}
              >
                {hasKids && <Icon icon={ChevronRight} />}
              </span>
              <TocIcon image={node.image_number} open={isOpen} branch={hasKids} />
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
