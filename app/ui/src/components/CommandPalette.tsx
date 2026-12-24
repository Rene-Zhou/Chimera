/**
 * 命令面板（DESIGN §4.14，PRD U5）：搜书内页面、执行命令、切换标签。只是加速器，所有命令都有可见入口。
 * cmdk 自带的模糊过滤不适合 8000+ 目录项，这里关闭它（shouldFilter=false），自己按子串过滤并限量。
 */
import { useMemo, useRef, useState } from "react";
import { Command } from "cmdk";
import { useTranslation } from "react-i18next";
import type { LucideIcon } from "lucide-react";
import { BookOpen, Bookmark, FileText, FolderOpen, LibraryBig, MessageCircleQuestionMark, Monitor, PanelLeft, PanelRight, Plus, Scan, Search, Settings, SquarePen, Sun, TextSearch } from "lucide-react";
import { openSettings } from "../app/desktop";
import { presetSchemeIds } from "../design";
import { formatShortcut } from "../lib/platform";
import { ancestors } from "../lib/sitemap";
import { openPage, pickAndOpen, newHomeTab } from "../state/actions";
import { useBooks } from "../state/books";
import { showLeft } from "../state/layout";
import { schemeById, useSettings } from "../state/settings";
import { runShortcut, shortcutFor, type ShellAction } from "../state/shortcuts";
import { useTabs } from "../state/tabs";
import { requestFocus, useUi } from "../state/ui";
import { useSearch } from "../state/search";
import { cycleTheme } from "../shell-wide/TitleBar";
import { tabTitle } from "../shell-wide/TabBar";
import { Icon } from "./Icon";
import { toast } from "../state/ui";

interface Item {
  id: string;
  icon: LucideIcon;
  title: string;
  meta?: string | undefined;
  keys?: string | undefined;
  run: (newTab: boolean) => void;
}

const PAGE_LIMIT = 12;

export function CommandPalette() {
  const { t } = useTranslation();
  const open = useUi((s) => s.palette);
  const [query, setQuery] = useState("");
  const newTabRef = useRef(false);
  const tabs = useTabs((s) => s.tabs);
  const activeId = useTabs((s) => s.activeId);
  const sessions = useBooks((s) => s.sessions);
  const active = tabs.find((x) => x.id === activeId);
  const toc = useBooks((s) => (active ? s.data[active.bookId]?.toc : undefined));
  const model = toc?.status === "ready" ? toc.value : null;
  const settings = useSettings();
  const close = () => {
    useUi.getState().set({ palette: false });
    setQuery("");
  };
  const q = query.trim().toLowerCase();
  const key = (a: ShellAction) => {
    const s = shortcutFor(a);
    return s ? formatShortcut(s) : undefined;
  };

  const groups = useMemo(() => {
    const out: [string, Item[]][] = [];
    if (q) {
      const tabItems = tabs
        .filter((x) => tabTitle(x, sessions[x.session]?.info.title).toLowerCase().includes(q))
        .map<Item>((x) => ({ id: "tab:" + x.id, icon: BookOpen, title: tabTitle(x, sessions[x.session]?.info.title), meta: t("palette.openTab"), run: () => useTabs.getState().activate(x.id) }));
      if (tabItems.length) out.push([t("palette.tabs"), tabItems]);
    }
    if (model && active) {
      const pages: Item[] = [];
      const limit = q ? PAGE_LIMIT : 6;
      for (let i = 0; i < model.nodes.length && pages.length < limit; i += 1) {
        const n = model.nodes[i]!;
        if (!n.path || (q && !n.title.toLowerCase().includes(q))) continue;
        pages.push({
          id: "page:" + i,
          icon: FileText,
          title: n.title,
          meta: ancestors(model, i).map((a) => model.nodes[a]!.title).join(" › "),
          run: (newTab) => void openPage(active.id, { path: n.path!, query: n.query ?? null, fragment: n.fragment, newTab }),
        });
      }
      if (pages.length) out.push([t("palette.pages"), pages]);
    }
    const cmds: Item[] = [
      { id: "cmd:theme", icon: Sun, title: t("palette.cmd.theme"), run: cycleTheme },
      ...[...presetSchemeIds, ...settings.customSchemes.map((c) => c.id)].map<Item>((id) => {
        const scheme = schemeById(settings, id);
        const label = id in { nord: 1, github: 1, solarized: 1 } ? t(`schemes.${id}.name`) : scheme.label;
        return { id: "cmd:scheme:" + id, icon: Monitor, title: t("palette.cmd.scheme", { name: label }), run: () => { useSettings.getState().set("scheme", id); toast(t("palette.cmd.scheme", { name: label })); } };
      }),
      { id: "cmd:focus", icon: Scan, title: t("palette.cmd.focus"), keys: key("focus.toggle"), run: () => runShortcut("focus.toggle") },
      { id: "cmd:sidebar", icon: PanelLeft, title: t("palette.cmd.sidebar"), keys: key("sidebar.toggle"), run: () => runShortcut("sidebar.toggle") },
      { id: "cmd:agent", icon: PanelRight, title: t("palette.cmd.agent"), keys: key("agent.toggle"), run: () => runShortcut("agent.toggle") },
      { id: "cmd:agent-new", icon: SquarePen, title: t("palette.cmd.agentNew"), keys: key("agent.new"), run: () => runShortcut("agent.new") },
      { id: "cmd:agent-settings", icon: MessageCircleQuestionMark, title: t("palette.cmd.agentSettings"), run: () => void openSettings("agent") },
      { id: "cmd:bookmark", icon: Bookmark, title: t("palette.cmd.bookmark"), keys: key("bookmark.toggle"), run: () => runShortcut("bookmark.toggle") },
      { id: "cmd:find", icon: TextSearch, title: t("palette.cmd.find"), keys: key("find.open"), run: () => runShortcut("find.open") },
      { id: "cmd:search", icon: Search, title: t("palette.cmd.search"), keys: key("view.search"), run: () => runShortcut("view.search") },
      { id: "cmd:new-tab", icon: Plus, title: t("palette.cmd.newTab"), keys: key("tab.new"), run: () => newHomeTab() },
      { id: "cmd:open", icon: FolderOpen, title: t("palette.cmd.open"), run: () => void pickAndOpen() },
      { id: "cmd:library", icon: LibraryBig, title: t("palette.cmd.library"), keys: key("view.library"), run: () => showLeft("library") },
      { id: "cmd:settings", icon: Settings, title: t("palette.cmd.settings"), keys: key("settings.open"), run: () => runShortcut("settings.open") },
    ].filter((c) => !q || c.title.toLowerCase().includes(q));
    if (cmds.length) out.push([t("palette.commands"), cmds]);
    if (q) {
      out.push([
        t("palette.search"),
        [{
          id: "search:" + q,
          icon: Search,
          title: t("palette.searchFor", { query: query.trim() }),
          run: () => {
            useSearch.getState().set({ query: query.trim() });
            showLeft("search");
            requestFocus("search", query.trim());
          },
        }],
      ]);
    }
    return out;
  }, [q, query, tabs, sessions, model, active, settings, t]);

  return (
    <Command.Dialog
      open={open}
      onOpenChange={(o) => (o ? useUi.getState().set({ palette: true }) : close())}
      label={t("palette.label")}
      shouldFilter={false}
      loop
      overlayClassName="overlay-wrap palette-overlay"
      contentClassName="palette"
      onKeyDown={(e) => {
        newTabRef.current = e.key === "Enter" && (e.metaKey || e.ctrlKey);
      }}
    >
      <div className="pin">
        <Icon icon={Search} />
        <Command.Input value={query} onValueChange={setQuery} placeholder={t("palette.placeholder")} />
      </div>
      <Command.List>
        <Command.Empty>{t("palette.empty")}</Command.Empty>
        {groups.map(([name, items]) => (
          <Command.Group key={name} heading={name}>
            {items.map((it) => (
              <Command.Item
                key={it.id}
                value={it.id}
                onSelect={() => {
                  const newTab = newTabRef.current;
                  newTabRef.current = false;
                  close();
                  it.run(newTab);
                }}
              >
                <Icon icon={it.icon} />
                <span className="t">{it.title}</span>
                {it.meta && <span className="m">{it.meta}</span>}
                {it.keys && <kbd>{it.keys}</kbd>}
              </Command.Item>
            ))}
          </Command.Group>
        ))}
      </Command.List>
      <div className="pfoot">
        <span><kbd>↑</kbd> <kbd>↓</kbd> {t("palette.footSelect")}</span>
        <span><kbd>↵</kbd> {t("palette.footOpen")}</span>
        <span><kbd>{formatShortcut({ mod: true, key: "Enter" })}</kbd> {t("palette.footNewTab")}</span>
        <span><kbd>esc</kbd> {t("palette.footClose")}</span>
      </div>
    </Command.Dialog>
  );
}
