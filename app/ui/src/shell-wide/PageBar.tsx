/**
 * 页面工具栏（DESIGN §4.10）：后退/前进（WP2.5 经 readerHooks 接入）、章节路径、页内查找（WP2.5）、
 * 书签开关、阅读设置（Aa 弹层，reader/ReadingPopover.tsx）、更多菜单。
 */
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { ArrowLeft, ArrowRight, Bookmark, ChevronRight, Copy, Ellipsis, LocateFixed, Plus, TextSearch } from "lucide-react";
import { documentQuery, entryPath } from "../lib/paths";
import { formatShortcut } from "../lib/platform";
import { ancestors } from "../lib/sitemap";
import { openPage } from "../state/actions";
import { addBookmark, toggleBookmark } from "../state/bookmarkActions";
import { bookmarkForPage, useBookmarks } from "../state/bookmarks";
import { useBooks } from "../state/books";
import { showLeft } from "../state/layout";
import { hasHook, hooksCanGo, useReaderSignal } from "../state/readerHooks";
import { runShortcut, shortcutFor, type ShellAction } from "../state/shortcuts";
import type { Tab } from "../state/tabs";
import { revealTocNode } from "../state/toc";
import { toast } from "../state/ui";
import { Icon } from "../components/Icon";
import { ReadingButton } from "../reader/ReadingPopover";
import { currentFragment, tocNodeFor } from "../reader/tocSync";

function tip(label: string, action: ShellAction) {
  const s = shortcutFor(action);
  return s ? `${label} ${formatShortcut(s)}` : label;
}

/** 引用链接（与 CLI 相同的 `chimera://open?loc=<base64url(JSON)>`）。 */
export function citationLink(locator: object): string {
  const bytes = new TextEncoder().encode(JSON.stringify(locator));
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return "chimera://open?loc=" + btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

export function PageBar({ tab }: { tab: Tab }) {
  const { t } = useTranslation();
  const toc = useBooks((s) => s.data[tab.bookId]?.toc);
  const model = toc?.status === "ready" ? toc.value : null;
  const bookmarks = useBookmarks((s) => s.byBook[tab.bookId]);
  const bookmarkStatus = useBookmarks((s) => s.status[tab.bookId]);
  useEffect(() => {
    // 手动导入清空缓存时，当前标签的 BookId 不会改变。
    if (!bookmarkStatus) void useBookmarks.getState().load(tab.bookId);
  }, [tab.bookId, bookmarkStatus]);
  useReaderSignal((s) => s.version);
  const isPage = tab.kind === "page";
  const node = model && tab.path ? tocNodeFor(model, tab.path, currentFragment(tab), documentQuery(tab.docUrl)) : null;
  const chain = model && node !== null ? [...ancestors(model, node), node] : [];
  const marked = isPage && Boolean(tab.docUrl && bookmarkForPage(bookmarks, tab.bookId, tab.path, documentQuery(tab.docUrl)));
  const historyReady = hasHook("canGo");
  const findReady = hasHook("onShortcut");

  return (
    <div className="pagebar">
      <button className="ibtn" data-history-button aria-label={t("pagebar.back")} data-tip={tip(t("pagebar.back"), "history.back")} disabled={!historyReady || !hooksCanGo(tab, -1)} onClick={() => runShortcut("history.back")}>
        <Icon icon={ArrowLeft} />
      </button>
      <button className="ibtn" data-history-button aria-label={t("pagebar.forward")} data-tip={tip(t("pagebar.forward"), "history.forward")} disabled={!historyReady || !hooksCanGo(tab, 1)} onClick={() => runShortcut("history.forward")}>
        <Icon icon={ArrowRight} />
      </button>
      <nav className="crumbs" aria-label={t("pagebar.crumbs")}>
        {chain.length > 0 && model
          ? chain.map((id, i) => {
              const n = model.nodes[id]!;
              return (
                <span key={id} style={{ display: "contents" }}>
                  {i > 0 && (
                    <span className="sep">
                      <Icon icon={ChevronRight} />
                    </span>
                  )}
                  <button
                    title={n.title}
                    onClick={() => {
                      if (n.path && id !== node) void openPage(tab.id, { path: n.path, query: n.query ?? null, fragment: n.fragment });
                      else {
                        showLeft("toc");
                        revealTocNode(tab.bookId, id);
                      }
                    }}
                  >
                    {n.title}
                  </button>
                </span>
              );
            })
          : <button>{tab.title}</button>}
      </nav>
      <button className="ibtn" aria-label={t("pagebar.find")} data-tip={tip(t("pagebar.find"), "find.open")} data-tip-pos="end" disabled={!isPage || !findReady} onClick={() => runShortcut("find.open")}>
        <Icon icon={TextSearch} />
      </button>
      <button
        className={`ibtn${marked ? " bm-active" : ""}`}
        aria-pressed={marked}
        aria-label={marked ? t("pagebar.removeBookmark") : t("pagebar.addBookmark")}
        data-tip={tip(marked ? t("pagebar.removeBookmark") : t("pagebar.addBookmark"), "bookmark.toggle")}
        data-tip-pos="end"
        disabled={!isPage || !tab.ready || !tab.path || !tab.docUrl || tab.closing || bookmarkStatus !== "ready"}
        onClick={() => void (marked ? toggleBookmark() : addBookmark())}
      >
        <Icon icon={Bookmark} />
      </button>
      <ReadingButton />
      <Menu.Root>
        <Menu.Trigger className="ibtn" aria-label={t("pagebar.more")}>
          <Icon icon={Ellipsis} />
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Content className="pop menu" align="end" sideOffset={6}>
            <Menu.Item
              className="mi"
              disabled={!isPage || !tab.path}
              onSelect={() => {
                const locator = tab.position && tab.path && tab.position.path === tab.path ? tab.position : { book: tab.bookId, path: tab.path ?? "/" };
                void navigator.clipboard?.writeText(citationLink(locator)).then(() => toast(t("pagebar.copied")), () => {});
              }}
            >
              <Icon icon={Copy} />
              {t("pagebar.copyLink")}
            </Menu.Item>
            <Menu.Item className="mi" disabled={!isPage || !tab.path} onSelect={() => tab.path && void openPage(tab.id, { path: entryPath(tab.path), query: documentQuery(tab.docUrl), fragment: tab.fragment, newTab: true })}>
              <Icon icon={Plus} />
              {t("pagebar.openNewTab")}
            </Menu.Item>
            <Menu.Item
              className="mi"
              disabled={node === null}
              onSelect={() => {
                if (node === null) return;
                showLeft("toc");
                revealTocNode(tab.bookId, node);
              }}
            >
              <Icon icon={LocateFixed} />
              {t("pagebar.revealInToc")}
            </Menu.Item>
          </Menu.Content>
        </Menu.Portal>
      </Menu.Root>
    </div>
  );
}
