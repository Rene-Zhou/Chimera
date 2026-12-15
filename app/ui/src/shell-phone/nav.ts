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
import { peekHistory } from "../reader/history";
import { activeTab, tabById, useTabs } from "../state/tabs";

export type Screen =
  | { kind: "library" }
  | { kind: "book"; book: string }
  /** 目录层级页；node 为 null 时是全书目录。 */
  | { kind: "toc"; book: string; node: number | null }
  | { kind: "search" }
  | { kind: "index"; book: string }
  | { kind: "bookmarks"; book: string }
  | { kind: "reader" }
  /** 模态整页：最近页面。 */
  | { kind: "recent" };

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

export interface PhoneNavState {
  stack: StackEntry[];
  sheet: Sheet | null;
  /** 本次阅读页的上下文轨迹，最后一项是当前上下文。离开阅读页时清空。 */
  trail: ReaderContext[];
  /** 阅读页界面（顶栏、底部工具栏）显示中；false 为沉浸模式。 */
  chrome: boolean;
  /** 手机页内查找条。 */
  find: boolean;
}

export const MODAL_SCREENS: ReadonlySet<ScreenKind> = new Set(["recent"]);

let ids = 0;
export function entry(screen: Screen): StackEntry {
  ids += 1;
  return { id: ids, screen };
}

export const usePhoneNav = create<PhoneNavState>(() => ({
  stack: [entry({ kind: "library" })],
  sheet: null,
  trail: [],
  chrome: true,
  find: false,
}));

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

export type BackDecision = "sheet" | "history" | "trail" | "pop" | "exit";

/**
 * 系统返回的决策（DESIGN §5.3 返回规则表）：
 * 有底部弹出层时先关闭弹出层；阅读页先退阅读历史，再回到上一个阅读上下文，最后回上一层；
 * 其他页面回上一层；书库首页交给系统。
 */
export function backDecision(s: Pick<PhoneNavState, "stack" | "sheet" | "trail">, canHistoryBack: boolean, canTrailBack: boolean): BackDecision {
  if (s.sheet) return "sheet";
  const top = topScreen(s.stack);
  if (top.kind === "reader") {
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

/** 离开阅读页时清空本次的阅读上下文。 */
function withStack(stack: StackEntry[]): Partial<PhoneNavState> {
  const hasReader = readerIndex(stack) >= 0;
  const s = usePhoneNav.getState();
  return {
    stack,
    sheet: null,
    ...(hasReader ? {} : { trail: [], find: false }),
    ...(s.find && topScreen(stack).kind !== "reader" ? { find: false } : {}),
  };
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
  set(withStack(s.stack.slice(0, index + 1)));
}

/** 左上角 ‹ 与“取消”“完成”：直接回到上一层，不逐页后退。 */
export function navUp(): boolean {
  const s = usePhoneNav.getState();
  if (s.stack.length <= 1) return false;
  set({ ...withStack(s.stack.slice(0, -1)), ...(topScreen(s.stack.slice(0, -1)).kind === "reader" ? { chrome: true } : {}) });
  return true;
}

/** 重置整个栈（外壳切换、打开系统请求的书）。 */
export function resetStack(screens: Screen[], trail: ReaderContext[] = []) {
  set({ stack: screens.map(entry), sheet: null, trail, chrome: true, find: false });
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
  switch (backDecision(s, canReaderBack(), prev !== null)) {
    case "sheet":
      openSheet(null);
      return true;
    case "history": {
      const tab = activeTab();
      return tab ? goHistory(tab.id, -1) : false;
    }
    case "trail":
      backToContext(prev!);
      return true;
    case "pop":
      return navUp();
    case "exit":
      return false;
  }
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

/** 以当前标签开始一段新的阅读（起点为它此刻的历史位置）。`all` 为 true 时整段历史都可达（外壳切换）。 */
export function beginReading(all = false) {
  const tab = activeTab();
  if (!tab) return;
  set({ trail: [{ tabId: tab.id, session: tab.session, base: all ? 0 : historyIndexOf(tab.id, tab.session) }] });
}

/** 前台标签换了：以它此刻的历史位置开始一个新的阅读上下文。 */
function contextAfterSwitch() {
  const tab = activeTab();
  if (!tab) return;
  const { trail } = usePhoneNav.getState();
  const top = trail.at(-1);
  if (top?.tabId === tab.id && top.session === tab.session) return;
  set({ trail: [...trail, { tabId: tab.id, session: tab.session, base: historyIndexOf(tab.id, tab.session) }] });
}

/**
 * 进入阅读页：在阅读上下文中（目录、搜索、书签盖在阅读页上）先弹回阅读页再导航，算一步阅读历史，
 * 换到另一个标签时记为新的上下文（起点为导航之后的位置）；否则先导航、再把阅读页推入栈并以导航后的位置为历史起点。
 * `navigate` 返回 false 表示没有打开（保持原页面）。
 */
export async function enterReader(navigate: () => Promise<boolean>): Promise<boolean> {
  const ri = readerIndex(usePhoneNav.getState().stack);
  if (ri >= 0) popTo(ri);
  const trailBefore = usePhoneNav.getState().trail;
  const ok = await navigate();
  const tab = activeTab();
  if (!ok || !tab) return false;
  const now = usePhoneNav.getState();
  const top = trailBefore.at(-1);
  if (ri >= 0 && readerIndex(now.stack) >= 0 && top) {
    const same = top.tabId === tab.id && top.session === tab.session;
    set({ trail: same ? trailBefore : [...trailBefore, { tabId: tab.id, session: tab.session, base: historyIndexOf(tab.id, tab.session) }], chrome: true });
    return true;
  }
  push({ kind: "reader" });
  beginReading();
  return true;
}

/**
 * 订阅标签：阅读页在栈中时，前台标签被其他途径切换（书页请求的新标签、最近页面）也记为一个新的阅读上下文；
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
  restoringContext = false;
  usePhoneNav.setState({ stack: [entry({ kind: "library" })], sheet: null, trail: [], chrome: true, find: false });
}
