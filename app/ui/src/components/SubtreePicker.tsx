/** 目录范围选择器。只渲染可见节点，按先序序号提交，同名节点也能分别选择。 */
import * as Dialog from "@radix-ui/react-dialog";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ChevronDown, Search, X } from "lucide-react";
import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { sectionPath, type TreeModel } from "../lib/sitemap";
import { useSearch } from "../state/search";
import { useReaderPopup } from "./ReadingSurface";
import { Icon } from "./Icon";
import { useRowHeight } from "./TocPanel";

export function SubtreePicker({ model, node }: { model: TreeModel; node: number }) {
  const { t } = useTranslation();
  const [open, setOpen] = useReaderPopup("wide.subtree");
  const path = sectionPath(model, node).join(" › ");
  return (
    <Dialog.Root open={open} onOpenChange={setOpen}>
      <Dialog.Trigger className="subtree" aria-label={t("search.choose") + " · " + path} title={path}>
        <span>{path}</span><Icon icon={ChevronDown} size="sm" />
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="overlay-wrap palette-overlay" />
        <Dialog.Content className="palette scope-picker" aria-describedby={undefined} onOpenAutoFocus={event => {
          event.preventDefault();
          if (event.currentTarget instanceof HTMLElement) event.currentTarget.querySelector("input")?.focus();
        }}>
          <div className="ph">
            <Dialog.Title asChild><h2>{t("search.choose")}</h2></Dialog.Title>
            <Dialog.Close className="ibtn" aria-label={t("common.close")}><Icon icon={X} /></Dialog.Close>
          </div>
          <NodeList model={model} node={node} choose={id => {
            useSearch.getState().set({ subtree: id });
            setOpen(false);
          }} />
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function NodeList({ model, node, choose }: { model: TreeModel; node: number; choose(id: number): void }) {
  const { t } = useTranslation();
  const [filter, setFilter] = useState("");
  const [index, setIndex] = useState(node);
  const scroller = useRef<HTMLDivElement>(null);
  const height = useRowHeight();
  const rows = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return model.nodes.filter(n => !q || n.title.toLowerCase().includes(q));
  }, [model, filter]);
  const list = useVirtualizer({
    count: rows.length, getScrollElement: () => scroller.current, estimateSize: () => height,
    initialOffset: Math.max(0, (node - 3) * height), overscan: 8,
  });
  const move = (next: number) => {
    if (!rows.length) return;
    const i = Math.min(rows.length - 1, Math.max(0, next));
    setIndex(i);
    list.scrollToIndex(i, { align: "auto" });
  };
  const items = list.getVirtualItems();
  return (
    <>
      <label className="field">
        <Icon icon={Search} size="sm" />
        <input role="combobox" aria-label={t("toc.filter")} aria-controls="scope-list" aria-expanded="true"
          aria-activedescendant={items.some(x => x.index === index) ? "scope-" + index : undefined}
          placeholder={t("toc.filter")} value={filter} spellCheck={false} autoComplete="off"
          onChange={e => { setFilter(e.target.value); setIndex(0); list.scrollToOffset(0); }}
          onKeyDown={e => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "ArrowDown") move(index + 1);
            else if (e.key === "ArrowUp") move(index - 1);
            else if (e.key === "Enter" && rows[index]) choose(rows[index].id);
            else return;
            e.preventDefault();
          }} />
      </label>
      <div className="pbody" id="scope-list" role="listbox" aria-label={t("search.choose")} ref={scroller}>
        {!rows.length && <p className="note">{t("toc.noMatch", { query: filter })}</p>}
        <div className="tree" style={{ height: list.getTotalSize() }}>
          {items.map(item => {
            const n = rows[item.index]!;
            const label = sectionPath(model, n.id).join(" › ");
            return (
              <div role="option" key={n.id} id={"scope-" + item.index} aria-selected={item.index === index}
                aria-posinset={item.index + 1} aria-setsize={rows.length} title={label}
                className="scope-option" onClick={() => choose(n.id)}
                style={{ top: item.start, height, paddingLeft: 12 + (filter ? 0 : Math.min(10, model.depth[n.id]!) * 14) }}>
                {filter ? label : n.title}
              </div>
            );
          })}
        </div>
      </div>
    </>
  );
}
