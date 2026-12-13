/** 活动栏（DESIGN §4.2）：目录、搜索、索引、书签；底部书库、设置。左栏折叠时仍可见。 */
import { openSettings } from "../app/desktop";
import { useTranslation } from "react-i18next";
import type { LucideIcon } from "lucide-react";
import { BookA, Bookmark, LibraryBig, ListTree, Search, Settings } from "lucide-react";
import { formatShortcut } from "../lib/platform";
import { leftVisible, toggleLeft, useLayout, type LeftView } from "../state/layout";
import { requestFocus } from "../state/ui";
import { shortcutFor, type ShellAction } from "../state/shortcuts";
import { Icon } from "../components/Icon";

const VIEWS: { id: LeftView; icon: LucideIcon; action: ShellAction }[] = [
  { id: "toc", icon: ListTree, action: "view.toc" },
  { id: "search", icon: Search, action: "view.search" },
  { id: "index", icon: BookA, action: "view.index" },
  { id: "bookmarks", icon: Bookmark, action: "view.bookmarks" },
];

export function ActivityBar() {
  const { t } = useTranslation();
  const layout = useLayout();
  const visible = leftVisible(layout);
  const button = (v: { id: LeftView; icon: LucideIcon; action: ShellAction }) => {
    const key = shortcutFor(v.action);
    const name = t(`views.${v.id}`);
    return (
      <button
        key={v.id}
        className="ibtn"
        aria-pressed={visible && layout.leftView === v.id}
        aria-label={name}
        data-tip={key ? `${name} ${formatShortcut(key)}` : name}
        data-tip-pos="right"
        onClick={(e) => {
          toggleLeft(v.id, e.currentTarget);
          if (v.id === "search" && leftVisible(useLayout.getState())) requestFocus("search");
        }}
      >
        <Icon icon={v.icon} size="lg" />
      </button>
    );
  };
  const settingsKey = shortcutFor("settings.open");
  return (
    <nav className="activity" aria-label={t("activity.label")}>
      {VIEWS.map(button)}
      <div className="gap" />
      {button({ id: "library", icon: LibraryBig, action: "view.library" })}
      <button
        className="ibtn"
        aria-label={t("settings.title")}
        data-tip={`${t("settings.title")} ${settingsKey ? formatShortcut(settingsKey) : ""}`}
        data-tip-pos="right"
        onClick={() => void openSettings("general")}
      >
        <Icon icon={Settings} size="lg" />
      </button>
    </nav>
  );
}
