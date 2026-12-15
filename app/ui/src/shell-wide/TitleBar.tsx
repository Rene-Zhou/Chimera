/**
 * 标题栏（DESIGN §4.1）：书切换器、命令面板的可见入口（PRD U5）、界面明暗、侧栏、问答栏、专注模式。
 */
import { dragTitle } from "../app/desktop";
import { useTranslation } from "react-i18next";
import { useReaderPopup } from "../components/ReadingSurface";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { ChevronDown, LibraryBig, Monitor, Moon, PanelLeft, PanelRight, Scan, Search, Sun } from "lucide-react";
import { formatShortcut } from "../lib/platform";
import { openLibraryBook } from "../state/actions";
import { useBooks } from "../state/books";
import { leftVisible, rightVisible, setFocus, showLeft, toggleLeft, toggleRight, useLayout } from "../state/layout";
import { useLibrary } from "../state/library";
import { useSettings } from "../state/settings";
import { shortcutFor, type ShellAction } from "../state/shortcuts";
import { useTabs } from "../state/tabs";
import { useUi } from "../state/ui";
import { SpineDot } from "../components/Cover";
import { Icon } from "../components/Icon";

const tip = (label: string, action: ShellAction) => {
  const s = shortcutFor(action);
  return s ? `${label} ${formatShortcut(s)}` : label;
};

export function cycleTheme() {
  const s = useSettings.getState();
  s.set("mode", s.mode === "system" ? "light" : s.mode === "light" ? "dark" : "system");
}

export function TitleBar() {
  const { t } = useTranslation();
  const [menu, setMenu] = useReaderPopup("wide.TitleBar");
  const layout = useLayout();
  const mode = useSettings((s) => s.mode);
  const tabs = useTabs((s) => s.tabs);
  const activeId = useTabs((s) => s.activeId);
  const sessions = useBooks((s) => s.sessions);
  const library = useLibrary((s) => s.books);
  const active = tabs.find((x) => x.id === activeId);
  const activeBook = active ? sessions[active.session] : undefined;
  const openBooks = [...new Map(tabs.map((x) => [x.bookId, x])).values()];
  const themeIcon = mode === "light" ? Sun : mode === "dark" ? Moon : Monitor;
  const themeName = t(`theme.${mode}`);
  const palette = shortcutFor("palette.open");

  return (
    <header className="titlebar" data-mac={window.chimeraMacWindow === "main" || undefined} onMouseDown={dragTitle}>
      <div className="tb-left">
        <Menu.Root open={menu} onOpenChange={setMenu}>
          <Menu.Trigger className="book-switch" aria-label={t("titlebar.switchBook")}>
            {activeBook && <SpineDot book={activeBook.bookId} />}
            <span className="t">{activeBook?.info.title ?? "Chimera"}</span>
            <Icon icon={ChevronDown} size="sm" />
          </Menu.Trigger>
          <Menu.Portal>
            <Menu.Content className="pop menu" align="start" sideOffset={6}>
              {openBooks.length > 0 && <div className="lab">{t("titlebar.openBooks")}</div>}
              {openBooks.map((x) => (
                <Menu.Item key={x.bookId} className="mi" onSelect={() => useTabs.getState().activate(x.bookId === active?.bookId && active ? active.id : x.id)}>
                  <SpineDot book={x.bookId} />
                  <span className="t">{sessions[x.session]?.info.title ?? x.title}</span>
                </Menu.Item>
              ))}
              {library.filter((b) => !openBooks.some((x) => x.bookId === b.book)).length > 0 && (
                <>
                  <Menu.Separator className="sepr" />
                  <div className="lab">{t("views.library")}</div>
                  {library
                    .filter((b) => !openBooks.some((x) => x.bookId === b.book))
                    .slice(0, 12)
                    .map((b) => (
                      <Menu.Item key={b.book} className="mi" onSelect={() => void openLibraryBook(b)}>
                        <SpineDot book={b.book} />
                        <span className="t">{b.title}</span>
                      </Menu.Item>
                    ))}
                </>
              )}
              <Menu.Separator className="sepr" />
              <Menu.Item className="mi" onSelect={() => showLeft("library")}>
                <Icon icon={LibraryBig} />
                {t("titlebar.manageLibrary")}
              </Menu.Item>
            </Menu.Content>
          </Menu.Portal>
        </Menu.Root>
      </div>
      <button className="cmdk-entry" aria-label={`${t("titlebar.command")}（${palette ? formatShortcut(palette) : ""}）`} onClick={() => useUi.getState().set({ palette: true })} data-testid="palette-entry">
        <Icon icon={Search} size="sm" />
        <span className="t">{t("titlebar.command")}</span>
        {palette && <kbd>{formatShortcut(palette)}</kbd>}
      </button>
      <div className="tb-right">
        <button className="ibtn" aria-label={t("titlebar.theme", { name: themeName })} data-tip={t("titlebar.theme", { name: themeName })} data-tip-pos="end" onClick={cycleTheme}>
          <Icon icon={themeIcon} />
        </button>
        <button className="ibtn" aria-pressed={leftVisible(layout)} aria-label={t("titlebar.sidebar")} data-tip={tip(t("titlebar.sidebar"), "sidebar.toggle")} data-tip-pos="end" onClick={(e) => toggleLeft(undefined, e.currentTarget)}>
          <Icon icon={PanelLeft} />
        </button>
        <button className="ibtn" aria-pressed={rightVisible(layout)} aria-label={t("titlebar.agent")} data-tip={tip(t("titlebar.agent"), "agent.toggle")} data-tip-pos="end" onClick={(e) => toggleRight(e.currentTarget)}>
          <Icon icon={PanelRight} />
        </button>
        <button className="ibtn tb-focus" aria-pressed={layout.focus} aria-label={t("titlebar.focus")} data-tip={tip(t("titlebar.focus"), "focus.toggle")} data-tip-pos="end" onClick={() => setFocus(!layout.focus)}>
          <Icon icon={Scan} />
        </button>
      </div>
    </header>
  );
}
