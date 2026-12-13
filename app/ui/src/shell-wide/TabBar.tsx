/** 标签栏（DESIGN §4.9）：tablist，中键关闭，双击空白新建，多本书时显示书脊色圆点。 */
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Plus, X } from "lucide-react";
import { spineIndexForBook } from "../design";
import { formatShortcut } from "../lib/platform";
import { closeTab, newHomeTab } from "../state/actions";
import { useBooks } from "../state/books";
import { shortcutFor } from "../state/shortcuts";
import { useTabs, type Tab } from "../state/tabs";
import { Icon } from "../components/Icon";

export function tabTitle(tab: Tab, bookTitle: string | undefined): string {
  if (tab.kind === "home") return bookTitle ?? tab.title;
  return tab.title;
}

export function TabBar() {
  const { t } = useTranslation();
  const tabs = useTabs((s) => s.tabs);
  const activeId = useTabs((s) => s.activeId);
  const sessions = useBooks((s) => s.sessions);
  const scroller = useRef<HTMLDivElement>(null);
  const multiBook = new Set(tabs.map((x) => x.bookId)).size > 1;
  const newKey = shortcutFor("tab.new");

  useEffect(() => {
    const el = scroller.current?.querySelector<HTMLElement>('[aria-selected="true"]');
    el?.scrollIntoView({ block: "nearest", inline: "nearest" });
  }, [activeId]);

  const focusTab = (id: string) => {
    useTabs.getState().activate(id);
    requestAnimationFrame(() => scroller.current?.querySelector<HTMLElement>(`[data-tab="${id}"]`)?.focus());
  };

  return (
    <div className="tabs">
      <div
        className="tabs-scroll"
        ref={scroller}
        role="tablist"
        aria-label={t("tabs.label")}
        onDoubleClick={(e) => {
          if (e.target === e.currentTarget) newHomeTab();
        }}
      >
        {tabs.map((tab, i) => {
          const title = tabTitle(tab, sessions[tab.session]?.info.title);
          const selected = tab.id === activeId;
          return (
            <div
              key={tab.id}
              className="tab"
              role="tab"
              data-tab={tab.id}
              aria-selected={selected}
              tabIndex={selected ? 0 : -1}
              title={title}
              onClick={() => useTabs.getState().activate(tab.id)}
              onAuxClick={(e) => {
                if (e.button === 1) closeTab(tab.id);
              }}
              onKeyDown={(e) => {
                if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
                  const next = tabs[(i + (e.key === "ArrowRight" ? 1 : tabs.length - 1)) % tabs.length];
                  if (next) focusTab(next.id);
                  e.preventDefault();
                } else if (e.key === "Delete") closeTab(tab.id);
              }}
            >
              {multiBook && <span className="dot" style={{ background: `var(--ch-spine-${spineIndexForBook(tab.bookId)})` }} aria-hidden="true" />}
              <span className="t">{title}</span>
              <button
                className="ibtn x"
                aria-label={t("tabs.close", { title })}
                tabIndex={-1}
                onClick={(e) => {
                  e.stopPropagation();
                  closeTab(tab.id);
                }}
              >
                <Icon icon={X} size="sm" />
              </button>
            </div>
          );
        })}
      </div>
      <button
        className="tab-add"
        aria-label={t("tabs.new")}
        data-tip={`${t("tabs.new")} ${newKey ? formatShortcut(newKey) : ""}`}
        data-tip-pos="end"
        disabled={tabs.length === 0}
        onClick={() => newHomeTab()}
      >
        <Icon icon={Plus} />
      </button>
    </div>
  );
}
