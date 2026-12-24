/**
 * 手机外壳的导航栈（PRD U2b、U6；DESIGN §5.3 页面清单与返回规则表）。
 *
 * - 栈中每一层是一整页；阅读页在栈里最多出现一次。从阅读页打开的目录、搜索、书签“盖”在阅读页上，
 *   选中一项后弹回阅读页并增加一步阅读历史（{@link enterReader}）。
 * - 两种“后退”：左上角 ‹ 直接回到上一层（{@link navUp}）；系统返回与正文右滑先退阅读历史，退到头再回上一层
 *   （{@link phoneBack}）。阅读历史只属于这一次进入阅读页：进入时记下起点（`trail`），起点之前的历史不可达。
 * - 阅读上下文切换（最近页面切到另一个标签、打开另一本书）也算一步：系统返回先回到原来的页面。
 *
 * 决策部分是纯函数（{@link backDecision}），便于单元测试；动作部分读写 Zustand 状态与标签。
 */
import { create } from "zustand";
import { goHistory } from "../reader";
import { closeFind, matchesFindSource, useFind } from "../reader/find";
import { peekHistory } from "../reader/history";
import { setAgentView, useAgent } from "../state/agent";
import { notifyReaderChanged, useReaderSignal } from "../state/readerHooks";
import { useRecent } from "../state/recent";
import { currentShell } from "../state/shell";
import { activeTab, tabById, useTabs } from "../state/tabs";

export type Screen =
  | { kind: "library" }
  | { kind: "book"; book: string }
  /** 目录层级页；node 为 null 时是全书目录。 */
  | { kind: "toc"; book: string; node: number | null }
  /** 搜索页：`book` 为书 ID 时明确绑定该书，为 null 时来自书库全库搜索，省略时跟当前标签。 */
  | { kind: "search"; book?: string | null }
  | { kind: "index"; book: string }
  | { kind: "bookmarks"; book: string }
  | { kind: "reader" }
  /** 模态整页：最近页面。 */
  | { kind: "recent" }
  /** 模态整页：问答。对话内容在 state/agent.ts，与宽屏问答栏共用。 */
  | { kind: "agent" };

export type ScreenKind = Screen["kind"];

export type Sheet =
  | { kind: "reading" }
  | { kind: "bookmark"; id: number; book: string }
  | { kind: "quick" }
  | { kind: "book"; book: string };

export interface StackEntry {
  id: number;
  screen: Screen;
}

/** 一段阅读上下文：标签、它的会话与本次进入阅读页时的历史起点。 */
export interface ReaderContext {
  tabId: string;
  session: string;
  base: number;
}

/** 本次阅读页参与过的标签与会话标识，用于离开阅读页时统一清理前进分支（含系统返回已从 trail 弹出的上下文）。 */
export interface VisitedContext {
  tabId: string;
  session: string;
}

export interface PhoneNavState {
  stack: StackEntry[];
  /** 导航栈代次：每次推栈、弹栈、替换或重置都递增，用于校验在途异步打开是否过期。 */
  epoch: number;
  sheet: Sheet | null;
  /** 本次阅读页的上下文轨迹，最后一项是当前上下文。离开阅读页时清空。 */
  trail: ReaderContext[];
  /** 本次阅读页全程涉及过的全部（标签、会话）集合。仅在离开阅读页时清空，不随系统返回裁剪。 */
  visited: VisitedContext[];
  /** 阅读页界面（顶栏、底部工具栏）显示中；false 为沉浸模式。 */
  chrome: boolean;
  /** 从问答点引用进入阅读页时的落点。仍停在这里时，返回先回到对话。 */
  fromChat: ChatOrigin | null;
}

/** 引用落点：标签、会话与当时的历史位置。 */
export interface ChatOrigin {
  tabId: string;
  session: string;
  index: number;
}

export const MODAL_SCREENS: ReadonlySet<ScreenKind> = new Set(["recent", "agent"]);

let ids = 0;
let openSeq = 0;

export function entry(screen: Screen): StackEntry {
  ids += 1;
  return { id: ids, screen };
}

export const usePhoneNav = create<PhoneNavState>(() => ({
  stack: [entry({ kind: "library" })],
  epoch: 0,
  sheet: null,
  trail: [],
  visited: [],
  chrome: true,
  fromChat: null,
}));

function addVisited(list: readonly VisitedContext[], item: VisitedContext): VisitedContext[] {
  if (list.some((x) => x.tabId === item.tabId && x.session === item.session)) return list as VisitedContext[];
  return [...list, item];
}

/** 异步打开操作的来源快照：绑定来源栈项、导航栈代次与打开序号。 */
export interface NavOrigin {
  entryId: number;
  epoch: number;
  seq: number;
  valid(): boolean;
}

/** 捕获当前栈项与代次，用于校验在途打开操作是否已被导航、取消或新打开取代。 */
export function captureOrigin(entryId?: number, extraValid?: () => boolean): NavOrigin {
  const nav = usePhoneNav.getState();
  const id = entryId ?? nav.stack.at(-1)?.id ?? 0;
  const epoch = nav.epoch;
  openSeq += 1;
  const seq = openSeq;
  return {
    entryId: id,
    epoch,
    seq,
    valid() {
      const cur = usePhoneNav.getState();
      return (
        currentShell() === "phone" &&
        openSeq === seq &&
        cur.epoch === epoch &&
        cur.stack.at(-1)?.id === id &&
        (!extraValid || extraValid())
      );
    },
  };
}

// ───────────── 纯函数 ─────────────

export function readerIndex(stack: readonly StackEntry[]): number {
  return stack.findIndex((e) => e.screen.kind === "reader");
}

/** 阅读页在栈中且不在栈顶（目录、搜索、书签盖在阅读页上）。 */
export function inReaderContext(stack: readonly StackEntry[]): boolean {
  const i = readerIndex(stack);
  return i >= 0 && i < stack.length - 1;
}

export function topScreen(stack: readonly StackEntry[]): Screen {
  return stack[stack.length - 1]!.screen;
}

export type BackDecision = "sheet" | "find" | "chat" | "history" | "trail" | "pop" | "exit";

/**
 * 系统返回与正文右滑的统一决策（DESIGN §5.3 返回规则表）：
 * 底部弹出层最优先；盖在阅读页之上的整页先退回阅读页（不绕过顶层去关底下的页内查找）；
 * 阅读页在栈顶时先关页内查找；刚从问答点引用进来的先回到对话；再退阅读历史、回到上一阅读上下文，最后回上一层；
 * 书库首页交给系统。
 */
export function backDecision(
  s: Pick<PhoneNavState, "stack" | "sheet" | "trail">,
  canHistoryBack: boolean,
  canTrailBack: boolean,
  findOpen = false,
  chatBack = false,
): BackDecision {
  if (s.sheet) return "sheet";
  const top = topScreen(s.stack);
  if (top.kind === "reader") {
    if (findOpen) return "find";
    if (chatBack) return "chat";
    if (canHistoryBack) return "history";
    if (canTrailBack) return "trail";
  }
  return s.stack.length > 1 ? "pop" : "exit";
}

/** 历史起点：上下文属于标签当前会话时用记下的起点，换书后从新会话的第一项算起。 */
export function contextBase(ctx: ReaderContext | undefined, tab: { id: string; session: string }): number | null {
  if (!ctx || ctx.tabId !== tab.id) return null;
  return ctx.session === tab.session ? ctx.base : 0;
}

// ───────────── 动作 ─────────────

function set(patch: Partial<PhoneNavState>) {
  usePhoneNav.setState(patch);
}

/** 离开阅读页时清空本次的阅读上下文并截断其残留前进分支，同时递增导航栈代次。 */
function withStack(stack: StackEntry[]): Partial<PhoneNavState> {
  const s = usePhoneNav.getState();
  const hadReader = readerIndex(s.stack) >= 0;
  const hasReader = readerIndex(stack) >= 0;
  if (hadReader && !hasReader) {
    let truncated = false;
    const seen = new Set<string>();
    const clearOne = (tabId: string, session: string) => {
      const key = `${tabId}:${session}`;
      if (seen.has(key)) return;
      seen.add(key);
      const h = peekHistory(tabId);
      if (h && h.session === session && h.truncateForward()) truncated = true;
    };
    for (const ctx of s.visited) clearOne(ctx.tabId, ctx.session);
    for (const ctx of s.trail) clearOne(ctx.tabId, ctx.session);
    const active = activeTab();
    if (active) clearOne(active.id, active.session);
    if (truncated) notifyReaderChanged();
  }
  return {
    stack,
    epoch: s.epoch + 1,
    sheet: null,
    ...(hasReader ? {} : { trail: [], visited: [], fromChat: null }),
  };
}

/** 返回到归属某本书的整页（书籍主页、目录、关键词、书签、书内搜索）时，同步激活该书的有效标签。 */
function syncScreenBook(screen: Screen) {
  // 回到书库就结束临时操作上下文，随后展开宽屏仍显示刚才阅读的书。
  const { tabs, activeId, priorReadingId, activate } = useTabs.getState();
  if (screen.kind === "library" && priorReadingId) {
    activate(priorReadingId);
    return;
  }
  const book = "book" in screen && typeof screen.book === "string" ? screen.book : null;
  if (!book) return;
  const live = tabs.filter((t) => t.bookId === book && !t.closing);
  if (!live.length || live.some((t) => t.id === activeId)) return;
  const rank = useRecent.getState().activated;
  const best = [...live].sort((a, b) => (rank[b.id] ?? 0) - (rank[a.id] ?? 0))[0];
  if (best) activate(best.id, { contextOnly: true });
}

export function push(screen: Screen) {
  const s = usePhoneNav.getState();
  // 阅读页最多出现一次：已在栈中时弹回它。
  if (screen.kind === "reader") {
    const i = readerIndex(s.stack);
    if (i >= 0) {
      set({ ...withStack(s.stack.slice(0, i + 1)), chrome: true });
      return;
    }
  }
  set({ ...withStack([...s.stack, entry(screen)]), ...(screen.kind === "reader" ? { chrome: true } : {}) });
}

export function replaceTop(screen: Screen) {
  const s = usePhoneNav.getState();
  set(withStack([...s.stack.slice(0, -1), entry(screen)]));
}

export function popTo(index: number) {
  const s = usePhoneNav.getState();
  if (index < 0 || index >= s.stack.length - 1) return;
  const next = s.stack.slice(0, index + 1);
  set(withStack(next));
  syncScreenBook(topScreen(next));
}

/** 左上角 ‹ 与“取消”“完成”：直接回到上一层，不逐页后退。 */
export function navUp(): boolean {
  const s = usePhoneNav.getState();
  if (s.stack.length <= 1) return false;
  const next = s.stack.slice(0, -1);
  const top = topScreen(next);
  set({ ...withStack(next), ...(top.kind === "reader" ? { chrome: true } : {}) });
  syncScreenBook(top);
  return true;
}

/** 重置整个栈（外壳切换、打开系统请求的书）。 */
export function resetStack(screens: Screen[], trail: ReaderContext[] = []) {
  const s = usePhoneNav.getState();
  openSeq += 1;
  const visited = trail.map(({ tabId, session }) => ({ tabId, session }));
  set({ stack: screens.map(entry), epoch: s.epoch + 1, sheet: null, trail, visited, chrome: true, fromChat: null });
}

export function openSheet(sheet: Sheet | null) {
  set({ sheet });
}

export function setChrome(chrome: boolean) {
  if (usePhoneNav.getState().chrome !== chrome) set({ chrome });
}

// ───────────── 阅读上下文与返回 ─────────────

/** 当前标签在本次阅读中还能后退的步数是否 > 0。 */
export function canReaderBack(): boolean {
  const tab = activeTab();
  if (!tab || tab.kind !== "page") return false;
  const base = contextBase(usePhoneNav.getState().trail.at(-1), tab);
  if (base === null) return false;
  const h = peekHistory(tab.id);
  return Boolean(h && h.session === tab.session && h.index > base);
}

export function canReaderForward(): boolean {
  const tab = activeTab();
  if (!tab || tab.kind !== "page") return false;
  const h = peekHistory(tab.id);
  return Boolean(h && h.session === tab.session && h.canGo(1));
}

/** 上一个仍然打开的阅读上下文（标签已关闭的项跳过）。 */
export function previousContext(): ReaderContext | null {
  const { trail } = usePhoneNav.getState();
  for (let i = trail.length - 2; i >= 0; i -= 1) {
    const tab = tabById(trail[i]!.tabId);
    // 同一标签换书后旧会话的上下文已不存在。
    if (tab && !tab.closing && tab.session === trail[i]!.session && tab.id !== activeTab()?.id) return trail[i]!;
  }
  return null;
}

/** 正在由返回动作切换上下文：订阅不再追加轨迹。 */
let restoringContext = false;

/** 回到上一个阅读上下文（激活它的标签）。 */
function backToContext(ctx: ReaderContext) {
  const { trail } = usePhoneNav.getState();
  const i = trail.lastIndexOf(ctx);
  restoringContext = true;
  try {
    set({ trail: trail.slice(0, i + 1), chrome: true });
    useTabs.getState().activate(ctx.tabId);
  } finally {
    restoringContext = false;
  }
}

/**
 * 系统返回（Android 返回键与手势、`chimera-back` 事件、Esc、正文右滑）。返回 false 表示没有处理（书库首页），
 * 交给系统。
 */
export function phoneBack(): boolean {
  const s = usePhoneNav.getState();
  const prev = previousContext();
  const tab = activeTab();
  const find = useFind.getState();
  const findOpen = Boolean(find.open && matchesFindSource(find.source, tab));
  switch (backDecision(s, canReaderBack(), prev !== null, findOpen, chatOriginCurrent())) {
    case "sheet":
      openSheet(null);
      return true;
    case "find":
      closeFind();
      return true;
    case "chat":
      returnToChat();
      return true;
    case "history":
      return tab ? goHistory(tab.id, -1) : false;
    case "trail":
      backToContext(prev!);
      return true;
    case "pop":
      // 问答的历史列表先回到对话。
      if (topScreen(s.stack).kind === "agent" && useAgent.getState().view === "history") {
        setAgentView("chat");
        return true;
      }
      return navUp();
    case "exit":
      return false;
  }
}

// ───────────── 从问答进入阅读页 ─────────────

/** 阅读页仍停在引用落点上。 */
export function chatOriginCurrent(): boolean {
  const { fromChat } = usePhoneNav.getState();
  const tab = activeTab();
  return Boolean(fromChat && tab && tab.id === fromChat.tabId && tab.session === fromChat.session && historyIndexOf(tab.id, tab.session) === fromChat.index);
}

/** 引用已在阅读页打开：移除下面的问答页，记下落点，由“返回对话”回去。 */
export function markFromChat() {
  const s = usePhoneNav.getState();
  const tab = activeTab();
  if (!tab || topScreen(s.stack).kind !== "reader") return;
  set({
    ...withStack(s.stack.filter((e) => e.screen.kind !== "agent")),
    fromChat: { tabId: tab.id, session: tab.session, index: historyIndexOf(tab.id, tab.session) },
  });
}

/** 回到对话。引用跳转留下的阅读历史保留。 */
export function returnToChat() {
  set({ fromChat: null });
  push({ kind: "agent" });
}

/** 打开问答整页。已在最上层时不重复打开。 */
export function openChat() {
  if (topScreen(usePhoneNav.getState().stack).kind === "agent") return;
  set({ fromChat: null });
  push({ kind: "agent" });
}

/** 用户又打开了别的页面：落点作废，返回恢复平常的规则。返回注销函数。 */
export function watchChatOrigin(): () => void {
  const check = () => {
    if (usePhoneNav.getState().fromChat && !chatOriginCurrent()) set({ fromChat: null });
  };
  const offTabs = useTabs.subscribe(check);
  const offReader = useReaderSignal.subscribe(check);
  return () => {
    offTabs();
    offReader();
  };
}

/** 正文左滑：阅读历史前进。 */
export function phoneForward(): boolean {
  const tab = activeTab();
  if (!tab || !canReaderForward()) return false;
  return goHistory(tab.id, 1);
}

/** 当前标签此刻的历史位置（新标签还没有历史时为 0）。 */
function historyIndexOf(tabId: string, session: string): number {
  const h = peekHistory(tabId);
  return h && h.session === session ? Math.max(0, h.index) : 0;
}

/** 以当前标签开始一段新的阅读（起点为它此刻的历史位置）。`all` 为 true 时整段前后历史都保留（外壳切换），否则截断旧前进分支。 */
export function beginReading(all = false) {
  const tab = activeTab();
  if (!tab) return;
  if (!all) {
    const h = peekHistory(tab.id);
    if (h && h.session === tab.session && h.truncateForward()) notifyReaderChanged();
  }
  set({
    trail: [{ tabId: tab.id, session: tab.session, base: all ? 0 : historyIndexOf(tab.id, tab.session) }],
    visited: [{ tabId: tab.id, session: tab.session }],
  });
}

/** 前台标签换了：以它此刻的历史位置开始一个新的阅读上下文。 */
function contextAfterSwitch() {
  const tab = activeTab();
  if (!tab) return;
  const { trail, visited } = usePhoneNav.getState();
  const top = trail.at(-1);
  if (top?.tabId === tab.id && top.session === tab.session) return;
  set({
    trail: [...trail, { tabId: tab.id, session: tab.session, base: historyIndexOf(tab.id, tab.session) }],
    visited: addVisited(visited, { tabId: tab.id, session: tab.session }),
  });
}

/**
 * 进入阅读页：绑定来源栈项与导航代次，先等待 `navigate(valid)` 成功并复核仍未过期，再弹回已有阅读页或推入新阅读页。
 * 这样在途异步打开被取消、返回或新打开取代时不会提前弹栈，也不会迟到抢回阅读页。
 */
export async function enterReader(
  navigate: (valid: () => boolean) => Promise<boolean>,
  opts: { entryId?: number; valid?: () => boolean; origin?: NavOrigin } = {},
): Promise<boolean> {
  const origin = opts.origin ?? captureOrigin(opts.entryId, opts.valid);
  if (!origin.valid()) return false;
  const riBefore = readerIndex(usePhoneNav.getState().stack);
  const trailBefore = usePhoneNav.getState().trail;
  const visitedBefore = usePhoneNav.getState().visited;
  const ok = await navigate(origin.valid);
  if (!ok || !origin.valid()) return false;
  const tab = activeTab();
  if (!tab || tab.closing) return false;
  const now = usePhoneNav.getState();
  const ri = readerIndex(now.stack);
  const top = trailBefore.at(-1);
  if (riBefore >= 0 && ri >= 0 && top) {
    popTo(ri);
    const same = top.tabId === tab.id && top.session === tab.session;
    set({
      trail: same ? trailBefore : [...trailBefore, { tabId: tab.id, session: tab.session, base: historyIndexOf(tab.id, tab.session) }],
      visited: addVisited(visitedBefore, { tabId: tab.id, session: tab.session }),
      chrome: true,
    });
    return true;
  }
  push({ kind: "reader" });
  beginReading();
  return true;
}

/**
 * 订阅标签：阅读页在栈中时，前台标签被其他途径切换（书页请求的新标签、跨书链接、最近页面）也记为一个新的阅读上下文；
 * 当前标签关闭后，轨迹回到仍打开的上一个上下文。返回注销函数。
 */
export function watchReaderContext(): () => void {
  return useTabs.subscribe((s, prev) => {
    if (s.activeId === prev.activeId && s.tabs.length === prev.tabs.length) return;
    const nav = usePhoneNav.getState();
    if (readerIndex(nav.stack) < 0 || restoringContext) return;
    const live = new Set(s.tabs.map((t) => t.id));
    const trail = nav.trail.filter((c) => live.has(c.tabId));
    if (trail.length !== nav.trail.length) set({ trail });
    if (s.activeId && trail.at(-1)?.tabId !== s.activeId) contextAfterSwitch();
  });
}

/** 测试用。 */
export function resetPhoneNav() {
  ids = 0;
  openSeq = 0;
  restoringContext = false;
  usePhoneNav.setState({ stack: [entry({ kind: "library" })], epoch: 0, sheet: null, trail: [], visited: [], chrome: true, fromChat: null });
}
