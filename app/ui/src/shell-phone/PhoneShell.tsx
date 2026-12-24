/**
 * 手机外壳（PRD U2b、U6；DESIGN §5.3）：导航栈式的整页结构。书页在独立的阅读容器层（与界面导航分离），
 * 阅读页在栈中时它随阅读页一起推入、退出；其余整页叠在它上面。
 *
 * - 栈变化时新页从右侧推入（模态页从下方滑入），退出的页向右滑出；减少动态效果时直接切换；
 * - 被覆盖的页 `inert`，焦点移入新页，返回时回到原来的位置；
 * - 系统返回（`chimera-back`、Esc）、正文横滑、硬件键盘快捷键都按 nav.ts 的返回规则处理；
 * - 书页主题在页末预留“上一篇 · 目录 · 下一篇”卡片与底部工具栏的空白（`endSpacePx`）。
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { X } from "lucide-react";
import { Icon } from "../components/Icon";
import { ReadingSurface, useOverlayRect } from "../components/ReadingSurface";
import { nativeReader, useCanCover } from "../reader/surface";
import { setSwipeOverride } from "../reader/swipe";
import { setThemeLayout, usePageVars } from "../reader/theme";
import { onExternalOpen } from "../state/actions";
import { newConversation, setAgentShell } from "../state/agent";
import { setCrossBookHandler } from "../state/contentHost";
import { setShortcutRouter, type ShellAction } from "../state/shortcuts";
import { useSearch } from "../state/search";
import { activeTab } from "../state/tabs";
import { useUi } from "../state/ui";
import { AgentScreen } from "./AgentScreen";
import { BookmarksScreen } from "./BookmarksScreen";
import { BookScreen } from "./BookScreen";
import { capturePhoneCrossBookGuard, enterPhone, handlePhoneCrossBook, leavePhone, phoneAgentShell, showExternallyOpened, tocScreenForReading } from "./flows";
import { phoneSwipe } from "./gestures";
import { IndexScreen } from "./IndexScreen";
import { LibraryScreen } from "./LibraryScreen";
import { MODAL_SCREENS, navUp, openChat, phoneBack, phoneForward, popTo, push, topScreen, usePhoneNav, watchChatOrigin, watchReaderContext, type StackEntry } from "./nav";
import { ReaderScreen } from "./ReaderScreen";
import { RecentScreen } from "./RecentScreen";
import { SearchScreen } from "./SearchScreen";
import { SheetLayer } from "./Sheets";
import { TocScreen } from "./TocScreen";

/** 与 tokens.css `--ch-dur-slow` 一致。 */
const SLIDE_MS = 300;
/** 阅读页顶栏、底部工具栏、页末卡片与间隔（px），用于书页页末预留空白。 */
const END_SPACE = 52 + 58 + 76 + 16;

type Pos = "enter" | "top" | "under" | "under-modal" | "leave";
interface Item {
  entry: StackEntry;
  phase: "enter" | "live" | "leave";
}

function reducedMotion(): boolean {
  return typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/** 栈的呈现：新页先在屏外，下一帧滑入；弹出的页滑出后再卸载。整栈替换（外壳切换）时直接显示。 */
function useStackPresence(stack: StackEntry[]): Item[] {
  const [items, setItems] = useState<Item[]>(() => stack.map((entry) => ({ entry, phase: "live" })));
  const prev = useRef(stack);
  useLayoutEffect(() => {
    const before = prev.current;
    prev.current = stack;
    if (before === stack) return;
    const ids = new Set(stack.map((e) => e.id));
    const old = new Set(before.map((e) => e.id));
    const instant = nativeReader || reducedMotion() || !stack.some((e) => old.has(e.id));
    const leaving = instant ? [] : before.filter((e) => !ids.has(e.id));
    setItems((cur) => {
      const phase = new Map(cur.map((i) => [i.entry.id, i.phase]));
      const next: Item[] = stack.map((entry) => ({ entry, phase: old.has(entry.id) ? (phase.get(entry.id) === "enter" ? "enter" : "live") : instant ? "live" : "enter" }));
      return [...next, ...leaving.map((entry): Item => ({ entry, phase: "leave" }))];
    });
    let frame2 = 0;
    const frame = requestAnimationFrame(() => {
      frame2 = requestAnimationFrame(() => setItems((cur) => cur.map((i) => (i.phase === "enter" ? { ...i, phase: "live" } : i))));
    });
    const timer = leaving.length ? setTimeout(() => setItems((cur) => cur.filter((i) => i.phase !== "leave" || ids.has(i.entry.id))), SLIDE_MS + 40) : null;
    return () => {
      cancelAnimationFrame(frame);
      cancelAnimationFrame(frame2);
      if (timer) clearTimeout(timer);
      // 被下一次变化打断：不留下停在半途的页。
      setItems((cur) => cur.filter((i) => i.phase !== "leave").map((i) => (i.phase === "enter" ? { ...i, phase: "live" } : i)));
    };
  }, [stack]);
  return items;
}

function positionOf(item: Item, stack: StackEntry[]): Pos {
  if (item.phase === "leave") return "leave";
  if (item.phase === "enter") return "enter";
  const i = stack.findIndex((e) => e.id === item.entry.id);
  if (i === stack.length - 1) return "top";
  const above = stack[i + 1]!.screen.kind;
  return i === stack.length - 2 && MODAL_SCREENS.has(above) ? "under-modal" : "under";
}

/** 页末空白 = 顶栏位移 + 底部工具栏 + 页末卡片 + 间隔 + 底部安全区。 */
function useEndSpace() {
  useLayoutEffect(() => {
    const probe = document.createElement("div");
    probe.className = "ph-probe";
    probe.setAttribute("aria-hidden", "true");
    document.body.append(probe);
    const read = () => {
      const safe = parseFloat(getComputedStyle(probe).paddingBottom) || 0;
      setThemeLayout({ endSpacePx: END_SPACE + safe });
    };
    read();
    window.addEventListener("resize", read);
    return () => {
      window.removeEventListener("resize", read);
      probe.remove();
      setThemeLayout({});
    };
  }, []);
}

/** 手机外壳处理的快捷键（硬件键盘）。视图类动作打开整页，历史动作按返回规则处理，宽屏专属动作不执行。 */
function routeShortcut(action: ShellAction): boolean {
  const tab = activeTab();
  switch (action) {
    case "escape":
      return phoneBack();
    case "history.back":
      phoneBack();
      return true;
    case "history.forward":
      phoneForward();
      return true;
    case "view.search":
      useSearch.getState().set({ scope: tab ? "book" : "library" });
      if (topScreen(usePhoneNav.getState().stack).kind !== "search") push({ kind: "search", book: tab?.bookId ?? null });
      return true;
    case "view.toc":
      if (tab) push(tab.kind === "page" ? tocScreenForReading(tab) : { kind: "toc", book: tab.bookId, node: null });
      return true;
    case "view.index":
      if (tab) push({ kind: "index", book: tab.bookId });
      return true;
    case "view.bookmarks":
      if (tab) push({ kind: "bookmarks", book: tab.bookId });
      return true;
    case "view.library":
      popTo(0);
      return true;
    case "agent.toggle":
      if (topScreen(usePhoneNav.getState().stack).kind === "agent") navUp();
      else openChat();
      return true;
    case "agent.new":
      openChat();
      newConversation();
      return true;
    case "sidebar.toggle":
    case "focus.toggle":
    case "tab.new":
    case "tab.close":
      return true;
    default:
      return false;
  }
}

export function PhoneShell() {
  const stack = usePhoneNav((s) => s.stack);
  const chrome = usePhoneNav((s) => s.chrome);
  const sheetOpen = usePhoneNav((s) => s.sheet !== null);
  const items = useStackPresence(stack);
  const pageVars = usePageVars();

  useLayoutEffect(() => {
    enterPhone();
    return () => leavePhone();
  }, []);
  useEffect(() => watchReaderContext(), []);
  useEffect(() => watchChatOrigin(), []);
  useEffect(() => {
    setAgentShell(phoneAgentShell);
    setSwipeOverride(phoneSwipe);
    setShortcutRouter(routeShortcut);
    setCrossBookHandler(handlePhoneCrossBook, capturePhoneCrossBookGuard);
    onExternalOpen(showExternallyOpened);
    return () => {
      setAgentShell(null);
      setSwipeOverride(null);
      setShortcutRouter(null);
      setCrossBookHandler(null);
      onExternalOpen(null);
    };
  }, []);
  useEndSpace();

  const readerAt = items.findIndex((i) => i.entry.screen.kind === "reader");
  const readerPos: Pos | "none" = readerAt >= 0 ? positionOf(items[readerAt]!, stack) : "none";

  // 阅读容器固定在第一个位置（移动 iframe 会让书页重新加载），用层级把它放在阅读页之下、更低的整页之上。
  return (
    <div className="phone" data-native={nativeReader || undefined} data-testid="phone-shell">
      <div
        className="ph-surface"
        data-pos={readerPos}
        data-chrome={chrome}
        style={{ ...pageVars, zIndex: readerAt >= 0 ? 9 + readerAt * 2 : 0 }}
        inert={sheetOpen || (readerPos !== "top" && readerPos !== "enter")}
      >
        <ReadingSurface shell="phone" visible={readerPos === "top"} />
      </div>
      {items.map((item, i) => (
        <ScreenHost key={item.entry.id} entry={item.entry} pos={positionOf(item, stack)} z={10 + i * 2} occluded={sheetOpen} />
      ))}
      <SheetLayer />
      <PhoneNotice />
    </div>
  );
}

function ScreenHost({ entry, pos, z, occluded }: { entry: StackEntry; pos: Pos; z: number; occluded: boolean }) {
  const ref = useRef<HTMLElement>(null);
  const saved = useRef<HTMLElement | null>(null);
  const was = useRef<Pos | null>(null);
  const s = entry.screen;
  const canCover = useCanCover();
  const waiting = !canCover && s.kind !== "reader" && (pos === "top" || pos === "enter");
  useLayoutEffect(() => {
    const el = ref.current;
    const prev = was.current;
    was.current = pos;
    if (!el || waiting) return;
    if ((pos === "under" || pos === "under-modal") && prev !== "under" && prev !== "under-modal") {
      const active = document.activeElement;
      saved.current = active instanceof HTMLElement && el.contains(active) ? active : null;
    }
    if (pos === "enter" && prev === null) {
      // 新页：焦点移入（页内的组件可能已经聚焦了输入框）。
      requestAnimationFrame(() => {
        if (!el.contains(document.activeElement)) el.focus({ preventScroll: true });
      });
    } else if (pos === "top" && (prev === "under" || prev === "under-modal")) {
      const back = saved.current;
      saved.current = null;
      if (back?.isConnected) back.focus({ preventScroll: true });
      else el.focus({ preventScroll: true });
    }
  }, [pos, waiting]);
  const live = pos === "top" || pos === "enter";
  return (
    <section
      ref={ref}
      className="ph-screen"
      data-kind={s.kind}
      data-pos={pos}
      data-modal={MODAL_SCREENS.has(s.kind) || undefined}
      inert={!live || occluded || waiting}
      tabIndex={-1}
      aria-modal={MODAL_SCREENS.has(s.kind) && live ? true : undefined}
      role={MODAL_SCREENS.has(s.kind) ? "dialog" : undefined}
      aria-labelledby={s.kind === "recent" ? "ph-recent-title" : s.kind === "agent" ? "ph-agent-title" : undefined}
      data-testid={`phone-${s.kind}`}
      style={{ zIndex: z, visibility: waiting ? "hidden" : undefined }}
    >
      {s.kind === "library" && <LibraryScreen entry={entry} />}
      {s.kind === "book" && <BookScreen entry={entry} book={s.book} />}
      {s.kind === "toc" && <TocScreen entry={entry} book={s.book} node={s.node} />}
      {s.kind === "search" && <SearchScreen entry={entry} book={s.book} />}
      {s.kind === "index" && <IndexScreen entry={entry} book={s.book} />}
      {s.kind === "bookmarks" && <BookmarksScreen entry={entry} book={s.book} />}
      {s.kind === "reader" && <ReaderScreen entry={entry} />}
      {s.kind === "recent" && <RecentScreen entry={entry} />}
      {s.kind === "agent" && <AgentScreen />}
    </section>
  );
}

/** 非阻断提示（错误、外链未打开等），叠在当前页顶部。 */
function PhoneNotice() {
  const { t } = useTranslation();
  const notice = useUi((s) => s.notice);
  const ref = useRef<HTMLDivElement>(null);
  useOverlayRect(ref, "phone.notice", Boolean(notice));
  if (!notice) return null;
  return (
    <div ref={ref} className="ph-notice" data-tone={notice.tone} role={notice.tone === "danger" ? "alert" : "status"}>
      <span className="t">{notice.text}</span>
      <button className="ph-tbtn" aria-label={t("common.dismiss")} onClick={() => useUi.getState().set({ notice: null })}>
        <Icon icon={X} />
      </button>
    </div>
  );
}
