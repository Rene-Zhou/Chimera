/**
 * 阅读页（DESIGN §5.3）：沉浸式全屏；顶栏是“‹ 上一层”、页面标题与章节路径、当前页书签开关、最近页面数字按钮；
 * 底部工具栏是目录、搜索、书签、更多（问答在第 5 阶段加入）；书页滚到底时显示“上一篇 · 目录 · 下一篇”卡片。
 *
 * 书页本身在 PhoneShell 的阅读容器中（与外壳导航分离）；这里只放压在书页上的外壳元素，并登记它们的矩形。
 * 沉浸模式：书页向下滚动隐藏界面、向上滚动或回到页首显示；隐藏时底部留一行页面标题，点按恢复界面。
 * 导航后的程序滚动（定位、恢复位置）不触发隐藏。
 */
import { useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import { ALargeSmall, Bookmark, ChevronLeft, ChevronRight, ListTree, Search } from "lucide-react";
import { Icon } from "../components/Icon";
import { useOverlayRect } from "../components/ReadingSurface";
import { documentQuery } from "../lib/paths";
import { ancestors } from "../lib/sitemap";
import { FindBar } from "../reader/FindBar";
import { matchesFindSource, useFind } from "../reader/find";
import { peekHistory } from "../reader/history";
import { neighbors } from "../reader/sequence";
import { usePageVars } from "../reader/theme";
import { openPage } from "../state/actions";
import { toggleBookmark } from "../state/bookmarkActions";
import { bookmarkForPage, useBookmarks } from "../state/bookmarks";
import { useBooks } from "../state/books";
import { useReaderSignal } from "../state/readerHooks";
import { useSearch } from "../state/search";
import { tabById, useTabs, type Tab } from "../state/tabs";
import { canReaderBack, canReaderForward, openSheet, previousContext, push, setChrome, usePhoneNav, type StackEntry } from "./nav";
import { currentNode, pageTitle, tocScreenForReading } from "./flows";
import { PHONE_SWIPE_THRESHOLD, usePhoneSwipe } from "./gestures";
import { BackButton, useBelow, useRecentItems, useScreenLabel } from "./parts";

/** 导航或页面就绪后这段时间内的滚动视为程序滚动，不隐藏界面。 */
const SETTLE_MS = 900;

export function ReaderScreen({ entry }: { entry: StackEntry }) {
  const { t } = useTranslation();
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId) ?? null);
  const page = tab?.kind === "page" ? tab : null;
  const chrome = usePhoneNav((s) => s.chrome);
  const sheet = usePhoneNav((s) => s.sheet);
  const top = usePhoneNav((s) => s.stack.at(-1)?.id === entry.id);
  const find = useFind();
  const findOpen = Boolean(page && find.open && matchesFindSource(find.source, page));
  const pageVars = usePageVars();
  const below = useBelow(entry.id);
  const settled = useRef(0);

  // 新文档或导航：显示界面，并忽略随后的程序滚动。
  useEffect(() => {
    settled.current = performance.now() + SETTLE_MS;
    setChrome(true);
  }, [page?.id, page?.nav, page?.ready, page?.fragment]);

  // 沉浸模式：随书页滚动方向显示或隐藏（bridge `scroll`）。
  const scroll = page?.scroll ?? null;
  useEffect(() => {
    if (!scroll || !top) return;
    if (scroll.atTop || scroll.direction === "up") setChrome(true);
    else if (scroll.direction === "down" && performance.now() > settled.current && !findOpen && !usePhoneNav.getState().sheet) setChrome(false);
  }, [scroll, top, findOpen]);
  useEffect(() => {
    if (findOpen || sheet) setChrome(true);
  }, [findOpen, sheet]);

  const topRef = useRef<HTMLElement>(null);
  const barRef = useRef<HTMLElement>(null);
  const endRef = useRef<HTMLElement>(null);
  useOverlayRect(topRef, "phone.reader.top", top && chrome);
  useOverlayRect(barRef, "phone.reader.toolbar", top && chrome);
  useOverlayRect(endRef, "phone.reader.endnav", top && Boolean(scroll?.atEnd));

  return (
    <div className="ph-reader" data-chrome={chrome} data-at-end={Boolean(scroll?.atEnd)} style={pageVars}>
      <ReaderTop tab={page} below={below} innerRef={topRef} />
      {page && findOpen && (
        <div className="ph-findbar">
          <FindBar tab={page} />
        </div>
      )}
      {page && <EndNav tab={page} show={Boolean(scroll?.atEnd)} innerRef={endRef} />}
      <button className="ph-rfoot" tabIndex={chrome ? -1 : 0} aria-label={t("phone.reader.showChrome")} onClick={() => setChrome(true)}>
        <span className="t">{page?.title ?? ""}</span>
        {typeof page?.position?.progress === "number" && (
          <span className="p">{Math.round(Math.max(0, Math.min(1, page.position.progress)) * 100)}%</span>
        )}
      </button>
      <nav className="ph-rbar" aria-label={t("phone.reader.tools")} ref={barRef}>
        <button disabled={!page} onClick={() => page && push(tocScreenForReading(page))}>
          <Icon icon={ListTree} />
          <span>{t("phone.reader.contents")}</span>
        </button>
        <button
          onClick={() => {
            const s = useSearch.getState();
            if (s.scope === "library" && !s.query) s.set({ scope: "book" });
            push({ kind: "search", book: tab?.bookId ?? null });
          }}
        >
          <Icon icon={Search} />
          <span>{t("phone.reader.search")}</span>
        </button>
        <button disabled={!tab} onClick={() => tab && push({ kind: "bookmarks", book: tab.bookId })}>
          <Icon icon={Bookmark} />
          <span>{t("phone.reader.bookmarks")}</span>
        </button>
        <button onClick={() => openSheet({ kind: "reading" })}>
          <Icon icon={ALargeSmall} />
          <span>{t("phone.reader.more")}</span>
        </button>
      </nav>
      <SwipeHint below={below} />
    </div>
  );
}

function ReaderTop({ tab, below, innerRef }: { tab: Tab | null; below: ReturnType<typeof useBelow>; innerRef: React.RefObject<HTMLElement | null> }) {
  const { t } = useTranslation();
  const book = tab?.bookId ?? "";
  const toc = useBooks((s) => (book ? s.data[book]?.toc : undefined));
  const model = toc?.status === "ready" ? toc.value : null;
  const list = useBookmarks((s) => (book ? s.byBook[book] : undefined));
  const status = useBookmarks((s) => (book ? s.status[book] : undefined));
  const recent = useRecentItems();
  useEffect(() => {
    if (book) void useBookmarks.getState().load(book);
  }, [book]);
  const node = currentNode(tab);
  const section = model && node !== null ? ancestors(model, node).map((i) => model.nodes[i]!.title).join(" › ") : "";
  const marked = tab?.path ? bookmarkForPage(list, book, tab.path, documentQuery(tab.docUrl)) : null;
  const canMark = Boolean(tab?.ready && tab.path && status === "ready");
  return (
    <header className="ph-rtop" ref={innerRef}>
      <div className="l">
        <BackButton below={below} />
      </div>
      <div className="mid">
        <div className="t">{tab?.title || t("phone.reader.opening")}</div>
        {section && <div className="p">{section}</div>}
      </div>
      <div className="r">
        <button className="ph-tbtn" aria-pressed={Boolean(marked)} disabled={!canMark} aria-label={marked ? t("phone.reader.removeBookmark") : t("phone.reader.addBookmark")} onClick={() => void toggleBookmark()}>
          <Icon icon={Bookmark} />
        </button>
        <button className="ph-tbtn" aria-label={t("phone.reader.recent", { count: recent.length })} onClick={() => push({ kind: "recent" })}>
          <span className="ph-tabcount" aria-hidden="true">{recent.length}</span>
        </button>
      </div>
    </header>
  );
}

/** 页末导航卡：上一篇 · 目录 · 下一篇（按目录顺序跨章节；首末页与不在目录中的页面置灰）。 */
function EndNav({ tab, show, innerRef }: { tab: Tab; show: boolean; innerRef: React.RefObject<HTMLElement | null> }) {
  const { t } = useTranslation();
  const toc = useBooks((s) => s.data[tab.bookId]?.toc);
  const model = toc?.status === "ready" ? toc.value : null;
  const query = documentQuery(tab.docUrl);
  const near = useMemo(() => (model && tab.path ? neighbors(model, tab.path, query) : null), [model, tab.path, query]);
  if (!model || !tab.path) return null;
  const outside = near?.index === null;
  const go = (node: number | null) => {
    const n = node !== null ? model.nodes[node] : null;
    if (!n?.path) return;
    setChrome(true);
    void openPage(tab.id, { path: n.path, query: n.query ?? null, fragment: n.fragment });
  };
  const item = (node: number | null, side: "pv" | "nx") => {
    const key = side === "pv" ? t("phone.reader.prev") : t("phone.reader.next");
    const empty = outside ? t("phone.reader.notInToc") : side === "pv" ? t("phone.reader.first") : t("phone.reader.last");
    const title = node !== null ? model.nodes[node]!.title : empty;
    return (
      <button
        className={side}
        aria-disabled={node === null || undefined}
        tabIndex={node === null ? -1 : 0}
        aria-label={node !== null ? t("phone.reader.navLabel", { key, title }) : t("phone.reader.navEmpty", { key, reason: empty })}
        onClick={() => go(node)}
      >
        <span className="k">
          {side === "pv" && <Icon icon={ChevronLeft} size="sm" />}
          {key}
          {side === "nx" && <Icon icon={ChevronRight} size="sm" />}
        </span>
        <span className="t">{title}</span>
      </button>
    );
  };
  return (
    <nav className="ph-endnav" data-show={show} aria-label={t("phone.reader.endnav")} ref={innerRef} data-testid="phone-endnav">
      {item(near?.prev ?? null, "pv")}
      <button className="mid" onClick={() => push(tocScreenForReading(tab))}>
        <Icon icon={ListTree} />
        <span>{t("phone.reader.contents")}</span>
      </button>
      {item(near?.next ?? null, "nx")}
    </nav>
  );
}

/** 横滑提示胶囊（“上一页：…”“返回搜索”），超过阈值时高亮。 */
function SwipeHint({ below }: { below: ReturnType<typeof useBelow> }) {
  const { t } = useTranslation();
  const { dx, active } = usePhoneSwipe();
  useReaderSignal((s) => s.version);
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId) ?? null);
  const belowLabel = useScreenLabel(below);
  const ref = useRef<HTMLDivElement>(null);
  let label: string | null = null;
  if (active && tab && Math.abs(dx) >= 12) {
    const h = peekHistory(tab.id);
    if (dx < 0) {
      if (canReaderBack() && h) {
        const e = h.entries[h.index - 1];
        label = e ? t("phone.reader.swipeBack", { title: pageTitle(tab.bookId, e.path, e.query, e.fragment) }) : null;
      } else {
        const prev = previousContext();
        const prevTab = prev ? tabById(prev.tabId) : null;
        label = t("phone.reader.swipeReturn", { label: prevTab?.title || belowLabel });
      }
    } else if (canReaderForward() && h) {
      const e = h.entries[h.index + 1];
      label = e ? t("phone.reader.swipeForward", { title: pageTitle(tab.bookId, e.path, e.query, e.fragment) }) : null;
    }
  }
  useOverlayRect(ref, "phone.reader.swipe", Boolean(label));
  if (!label) return null;
  return (
    <div ref={ref} className="ph-hint" data-side={dx < 0 ? "left" : "right"} data-ready={Math.abs(dx) >= PHONE_SWIPE_THRESHOLD} role="status">
      {dx < 0 && <Icon icon={ChevronLeft} size="sm" />}
      <span>{label}</span>
      {dx > 0 && <Icon icon={ChevronRight} size="sm" />}
    </div>
  );
}
