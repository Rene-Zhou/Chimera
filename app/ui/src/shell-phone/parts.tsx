/** 手机外壳的通用部件：顶栏、返回按钮、整页标签（DESIGN §4.19）。 */
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ChevronLeft } from "lucide-react";
import { Icon } from "../components/Icon";
import { useBooks } from "../state/books";
import { useLibrary } from "../state/library";
import { liveTabPages, mergeRecent, useRecent, type RecentItem } from "../state/recent";
import { readingTabId, useTabs } from "../state/tabs";
import { navUp, usePhoneNav, type Screen, type StackEntry } from "./nav";

/** 最近页面（记录与仍打开的标签合并，当前页在最前）。 */
export function useRecentItems(): RecentItem[] {
  const pages = useRecent((s) => s.pages);
  const activated = useRecent((s) => s.activated);
  const activatedAt = useRecent((s) => s.activatedAt);
  const unviewed = useRecent((s) => s.unviewed);
  const tabs = useTabs((s) => s.tabs);
  const activeId = useTabs(readingTabId);
  const data = useBooks((s) => s.data);
  return useMemo(() => {
    void data;
    return mergeRecent(pages, liveTabPages(tabs, { activated, activatedAt, unviewed }), activeId);
  }, [pages, activated, activatedAt, unviewed, tabs, activeId, data]);
}

/** 一本书的书名（已打开的会话优先，其次书库记录）。 */
export function useBookTitle(book: string | null | undefined): string {
  const fromSession = useBooks((s) => (book ? Object.values(s.sessions).find((x) => x.bookId === book)?.info.title : undefined));
  const fromLibrary = useLibrary((s) => (book ? s.books.find((b) => b.book === book)?.title : undefined));
  return fromSession ?? fromLibrary ?? "";
}

/** 整页的名称（返回按钮上写“‹ 上一层的名字”）。 */
export function useScreenLabel(screen: Screen | undefined): string {
  const { t } = useTranslation();
  const book = screen && "book" in screen ? screen.book : null;
  const title = useBookTitle(book);
  const tocTitle = useBooks((s) => {
    if (screen?.kind !== "toc" || screen.node === null) return null;
    const toc = s.data[screen.book]?.toc;
    return toc?.status === "ready" ? (toc.value.nodes[screen.node]?.title ?? null) : null;
  });
  const pageTitle = useTabs((s) => (screen?.kind === "reader" ? (s.tabs.find((x) => x.id === s.activeId)?.title ?? "") : ""));
  if (!screen) return "";
  switch (screen.kind) {
    case "library":
      return t("phone.nav.library");
    case "book":
      return title;
    case "toc":
      return tocTitle ?? t("phone.nav.contents");
    case "search":
      return t("phone.nav.search");
    case "index":
      return t("phone.index.title");
    case "bookmarks":
      return t("phone.bookmarks.title");
    case "reader":
      return pageTitle || t("phone.nav.reading");
    case "recent":
      return t("phone.recent.title");
    case "agent":
      return t("agent.title");
  }
}

/** 栈中位于 `id` 之下的那一层。 */
export function useBelow(id: number): Screen | undefined {
  return usePhoneNav((s) => {
    const i = s.stack.findIndex((e) => e.id === id);
    return i > 0 ? s.stack[i - 1]!.screen : undefined;
  });
}

/** 左上角“‹ 上一层”：直接回到上一层（DESIGN §5.3 返回规则）。 */
export function BackButton({ below }: { below: Screen | undefined }) {
  const { t } = useTranslation();
  const label = useScreenLabel(below);
  if (!below) return null;
  return (
    <button className="ph-back" onClick={() => navUp()} aria-label={t("phone.nav.back", { label })}>
      <Icon icon={ChevronLeft} />
      <span aria-hidden="true">{label}</span>
    </button>
  );
}

export function TopBar({ entry, title, right, lined, solid }: { entry: StackEntry; title?: ReactNode; right?: ReactNode; lined?: boolean; solid?: boolean }) {
  const below = useBelow(entry.id);
  return (
    <header className={`ph-top${lined ? " lined" : ""}`} data-solid={solid}>
      <div className="l">
        <BackButton below={below} />
      </div>
      <div className="ttl">{title}</div>
      <div className="r">{right}</div>
    </header>
  );
}

/** 列表滚动超过阈值（书籍主页顶栏变实底）。 */
export function useScrolled(threshold = 72) {
  const ref = useRef<HTMLDivElement>(null);
  const [scrolled, setScrolled] = useState(false);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const on = () => setScrolled(el.scrollTop > threshold);
    on();
    el.addEventListener("scroll", on, { passive: true });
    return () => el.removeEventListener("scroll", on);
  }, [threshold]);
  return { ref, scrolled };
}
