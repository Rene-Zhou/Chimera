/**
 * 阅读页（DESIGN §5.3）：沉浸式全屏；顶栏是“‹ 上一层”、页面标题与章节路径、当前页书签开关、最近页面数字按钮；
 * 底部工具栏是目录、搜索、书签、问答、更多；从问答点引用进来时显示“返回对话”胶囊；书页滚到底时显示“上一篇 · 目录 · 下一篇”卡片。
 *
 * 书页本身在 PhoneShell 的阅读容器中（与外壳导航分离）；这里只放压在书页上的外壳元素，并登记它们的矩形。
 * 沉浸模式：书页向下滚动隐藏界面、向上滚动或回到页首显示；隐藏时底部留一行页面标题，点按恢复界面。
 * 导航后的程序滚动（定位、恢复位置）不触发隐藏。
 */
import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ALargeSmall, Bookmark, ChevronLeft, ChevronRight, ListTree, MessageCircleQuestionMark, Search } from "lucide-react";
import { Icon } from "../components/Icon";
import { useOverlayRect } from "../components/ReadingSurface";
import { documentQuery } from "../lib/paths";
import { ancestors } from "../lib/sitemap";
import { FindBar } from "../reader/FindBar";
import { matchesFindSource, useFind } from "../reader/find";
import { peekHistory } from "../reader/history";
import { neighbors } from "../reader/sequence";
import { usePageVars } from "../reader/theme";
import { connectionFor, openPage } from "../state/actions";
import { toggleBookmark } from "../state/bookmarkActions";
import { bookmarkForPage, useBookmarks } from "../state/bookmarks";
import { useBooks } from "../state/books";
import { useReaderSignal } from "../state/readerHooks";
import { useSearch } from "../state/search";
import { tabById, useTabs, type Tab } from "../state/tabs";
import { canReaderBack, canReaderForward, chatOriginCurrent, openChat, openSheet, previousContext, push, returnToChat, setChrome, usePhoneNav, type StackEntry } from "./nav";
import { currentNode, pageTitle, tocScreenForReading } from "./flows";
import { PHONE_SWIPE_THRESHOLD, usePhoneSwipe } from "./gestures";
import { BackButton, useBelow, useRecentItems, useScreenLabel } from "./parts";

/** 程序化 reveal 落地后继续向下滚动超过该进度增量时，即使 bridge 边沿方向未变也隐藏工具栏。 */
const REVEAL_SCROLL_DELTA = 0.02;
/** 点按恢复界面后等待书页回报即时位置的时限；超时则以下一条到达的位置为基准。 */
const REBASE_TIMEOUT_MS = 500;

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
  const hadReveal = useRef(false);
  const baseProgress = useRef<number | null>(null);
  const resumedUntil = useRef(0);
  const lastScroll = useRef<Tab["scroll"]>(null);
  const scroll = page?.scroll ?? null;
  const progress = page?.position?.progress ?? null;

  // 手动恢复界面（点按底部标题行、打开查找或弹层）后，继续下滑按进度增量隐藏。但 bridge 对 position 做 400ms
  // 尾节流：点按时主界面持有的进度可能还是首个下滑的位置，点按前那段滚动的尾部位置随后才到。若以旧进度为基准，
  // 迟到的尾部会被当成“继续下滑”立即再次隐藏界面。因此向书页请求即时位置作为基准，到达前的位置只吸收、不比较。
  // 超时或连接不可用时不退回旧进度，改以下一条到达的位置为基准。
  const rebase = useRef<{ timedOut: boolean } | null>(null);
  const rebaseProgress = (tabId: string | undefined) => {
    const state = { timedOut: false };
    rebase.current = state;
    baseProgress.current = null;
    const conn = tabId ? connectionFor(tabId) : null;
    void (conn ? conn.requestPosition(REBASE_TIMEOUT_MS) : Promise.resolve(null)).then((locator) => {
      if (rebase.current !== state) return;
      if (typeof locator?.progress === "number") {
        rebase.current = null;
        baseProgress.current = locator.progress;
      } else state.timedOut = true;
    });
  };

  // 新文档或导航：先显示界面，重置本次程序化定位追踪（普通打开不做固定时长屏蔽）。
  // 切换回已加载且已向下滚动的标签时，忽略取消隐藏触发的 resize/scroll 恢复回报，直到用户继续下滑。
  useEffect(() => {
    const pos = typeof page?.position?.progress === "number" && page.position.progress > 0 ? page.position.progress : null;
    const resumedScrolled = Boolean(page?.ready && (pos !== null || (page.scroll && !page.scroll.atTop)));
    hadReveal.current = Boolean(page?.revealing || page?.revealSettledAt || page?.pendingReveal || resumedScrolled);
    rebase.current = null;
    baseProgress.current = resumedScrolled ? pos : null;
    resumedUntil.current = resumedScrolled ? performance.now() + 500 : 0;
    lastScroll.current = page?.scroll ?? null;
    setChrome(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [page?.id, page?.nav, page?.ready, page?.fragment]);

  // 触发程序化定位（含同文档锚点跳转）时记录状态，避免定位落地瞬间误隐藏界面。
  useEffect(() => {
    if (page?.revealing) {
      hadReveal.current = true;
      rebase.current = null;
      baseProgress.current = null;
      lastScroll.current = page?.scroll ?? null;
      setChrome(true);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [page?.revealing]);

  // 沉浸模式：随书页滚动方向显示或隐藏（bridge `scroll` 为边沿触发）。
  // 普通打开立即响应用户首个向下滚动；有程序化定位、返回阅读页或手动展开工具栏时保持显示，继续下滑仍可隐藏。
  useEffect(() => {
    if (!top) {
      lastScroll.current = scroll;
      if (progress !== null) baseProgress.current = progress;
      return;
    }
    if (!scroll) {
      lastScroll.current = null;
      return;
    }
    const scrollChanged = scroll !== lastScroll.current;
    lastScroll.current = scroll;
    if (scroll.atTop || scroll.direction === "up") {
      if (scrollChanged) setChrome(true);
      if (scroll.atTop) {
        hadReveal.current = false;
        rebase.current = null;
        baseProgress.current = null;
      }
      return;
    }
    if (scroll.direction !== "down" || findOpen || usePhoneNav.getState().sheet) return;
    const now = performance.now();
    const settling = Boolean(
      page?.revealing || (page?.revealSettledAt && now < page.revealSettledAt) || (resumedUntil.current > 0 && now < resumedUntil.current),
    );
    if (settling) {
      if (progress !== null) baseProgress.current = progress;
      return;
    }
    // 等待即时位置期间没有新的滚动边沿：到达的是点按前滚动的尾部，只作为基准。
    if (rebase.current && !scrollChanged) {
      if (progress !== null) baseProgress.current = progress;
      if (rebase.current.timedOut) rebase.current = null;
      return;
    }
    if (hadReveal.current) {
      if (progress === null) return;
      if (baseProgress.current === null) {
        baseProgress.current = progress;
        return;
      }
      if (progress - baseProgress.current < REVEAL_SCROLL_DELTA) return;
      hadReveal.current = false;
      baseProgress.current = null;
      setChrome(false);
      return;
    }
    if (scrollChanged) {
      baseProgress.current = null;
      setChrome(false);
    } else if (baseProgress.current !== null && progress !== null && progress - baseProgress.current >= REVEAL_SCROLL_DELTA) {
      baseProgress.current = null;
      setChrome(false);
    }
  }, [scroll, progress, top, findOpen, page?.revealing, page?.revealSettledAt]);
  useEffect(() => {
    if (findOpen || sheet) {
      rebaseProgress(page?.id);
      lastScroll.current = scroll;
      setChrome(true);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [findOpen, sheet]);

  const footRef = useRef<HTMLButtonElement>(null);
  const findRef = useRef<HTMLDivElement>(null);
  useOverlayRect(footRef, "phone.reader.foot", top && !chrome && !scroll?.atEnd);
  useOverlayRect(findRef, "phone.reader.find", top && findOpen);
  const topRef = useRef<HTMLElement>(null);
  const barRef = useRef<HTMLElement>(null);
  useOverlayRect(topRef, "phone.reader.top", top && chrome);
  useOverlayRect(barRef, "phone.reader.toolbar", top && chrome);

  return (
    <div className="ph-reader" data-chrome={chrome} data-at-end={Boolean(scroll?.atEnd)} style={pageVars}>
      <ReaderTop tab={page} below={below} innerRef={topRef} />
      {page && findOpen && (
        <div className="ph-findbar" ref={findRef}>
          <FindBar tab={page} />
        </div>
      )}
      {page && <EndNav tab={page} show={Boolean(scroll?.atEnd)} top={top} />}
      <button
        ref={footRef}
        className="ph-rfoot"
        tabIndex={chrome ? -1 : 0}
        aria-label={t("phone.reader.showChrome")}
        onClick={() => {
          rebaseProgress(page?.id);
          lastScroll.current = scroll;
          setChrome(true);
        }}
      >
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
        <button onClick={openChat}>
          <Icon icon={MessageCircleQuestionMark} />
          <span>{t("agent.title")}</span>
        </button>
        <button onClick={() => openSheet({ kind: "reading" })}>
          <Icon icon={ALargeSmall} />
          <span>{t("phone.reader.more")}</span>
        </button>
      </nav>
      <ChatReturn top={top} atEnd={Boolean(scroll?.atEnd)} />
      <SwipeHint below={below} findOpen={findOpen} />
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
function EndNav({ tab, show, top }: { tab: Tab; show: boolean; top: boolean }) {
  const { t } = useTranslation();
  const toc = useBooks((s) => s.data[tab.bookId]?.toc);
  const model = toc?.status === "ready" ? toc.value : null;
  const query = documentQuery(tab.docUrl);
  const near = useMemo(() => (model && tab.path ? neighbors(model, tab.path, query) : null), [model, tab.path, query]);
  // 目录可能在首个 atEnd 之后才返回。由实际挂载导航卡的组件登记矩形。
  const innerRef = useRef<HTMLElement>(null);
  // 硬件键盘 Tab 进入卡片时也显示它。同一布尔值经 data-focus-visible 驱动 CSS 显隐并登记遮挡区，
  // 保证原生视图让位与卡片实际可见严格同步。
  const [keyboard, setKeyboard] = useState(false);
  useOverlayRect(innerRef, "phone.reader.endnav", top && (show || keyboard) && !!model && !!tab.path);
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
    <nav
      className="ph-endnav"
      data-show={show}
      data-focus-visible={keyboard}
      aria-label={t("phone.reader.endnav")}
      ref={innerRef}
      data-testid="phone-endnav"
      onFocus={(e) => setKeyboard(e.target.matches(":focus-visible"))}
      onBlur={(e) => {
        if (!(e.relatedTarget instanceof Node && e.currentTarget.contains(e.relatedTarget))) setKeyboard(false);
      }}
    >
      {item(near?.prev ?? null, "pv")}
      <button className="mid" onClick={() => push(tocScreenForReading(tab))}>
        <Icon icon={ListTree} />
        <span>{t("phone.reader.contents")}</span>
      </button>
      {item(near?.next ?? null, "nx")}
    </nav>
  );
}

/** 从问答点引用进来后的“返回对话”。打开别的页面后消失（nav.ts watchChatOrigin）。 */
function ChatReturn({ top, atEnd }: { top: boolean; atEnd: boolean }) {
  const { t } = useTranslation();
  const show = usePhoneNav((s) => s.fromChat !== null);
  const ref = useRef<HTMLButtonElement>(null);
  useOverlayRect(ref, "phone.reader.chat", top && show);
  if (!show) return null;
  return (
    <button ref={ref} className="ph-chatback" data-at-end={atEnd} onClick={returnToChat}>
      <Icon icon={ChevronLeft} />
      {t("agent.back")}
    </button>
  );
}

/** 横滑提示胶囊（“上一页：…”“返回搜索”“返回对话”或“关闭查找”），超过阈值时高亮。 */
function SwipeHint({ below, findOpen }: { below: ReturnType<typeof useBelow>; findOpen: boolean }) {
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
      if (findOpen) {
        label = t("find.close");
      } else if (chatOriginCurrent()) {
        label = t("agent.back");
      } else if (canReaderBack() && h) {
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
