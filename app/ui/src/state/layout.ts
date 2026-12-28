/**
 * 宽屏外壳的面板布局（DESIGN §5.1、§5.2）。停靠与浮层的判定是纯函数 {@link computeDocking}。
 */
import { create } from "zustand";
import { breakpoints, layout } from "../design";

export type LeftView = "toc" | "search" | "index" | "bookmarks" | "library";

export const layoutLimits = {
  left: layout.leftPanel,
  right: layout.rightPanel,
} as const;

export interface Docking {
  /** 600–839：左右栏都改为浮层。 */
  medium: boolean;
  leftDock: boolean;
  rightDock: boolean;
}

/**
 * 停靠判定：宽度 < 840 时两侧都是浮层；否则左栏停靠，问答栏在
 * `宽度 − 活动栏 − 左栏（打开时） − 问答栏 ≥ contentMinW（560）` 时停靠（DESIGN §10 决定 5）。
 */
export function computeDocking(
  width: number,
  s: { leftOpen: boolean; leftWidth: number; rightWidth: number; focus: boolean },
): Docking {
  const medium = width < breakpoints.expanded;
  const avail = width - (s.focus ? 0 : layout.activitybarW);
  const leftDock = !medium;
  const rightDock = !medium && avail - (s.leftOpen ? s.leftWidth : 0) - s.rightWidth >= layout.contentMinW;
  return { medium, leftDock, rightDock };
}

export type Overlay = "left" | "right" | null;

interface LayoutState {
  width: number;
  leftOpen: boolean;
  leftView: LeftView;
  leftWidth: number;
  rightOpen: boolean;
  rightWidth: number;
  /** 中屏或放不下时，以浮层打开的面板（同一时间最多一个）。 */
  overlay: Overlay;
  focus: boolean;
  setWidth(width: number): void;
  patch(p: Partial<Omit<LayoutState, "setWidth" | "patch">>): void;
}

export const useLayout = create<LayoutState>((set, get) => ({
  width: 1200,
  leftOpen: true,
  leftView: "toc",
  leftWidth: layout.leftPanel.default,
  rightOpen: false,
  rightWidth: layout.rightPanel.default,
  overlay: null,
  focus: false,
  setWidth(width) {
    const s = get();
    const before = computeDocking(s.width, s);
    const after = computeDocking(width, s);
    const next: Partial<LayoutState> = { width };
    // 浮层打开时窗口变宽到可以停靠：转为停靠并保持打开。
    if (s.overlay === "left" && after.leftDock && !before.leftDock) Object.assign(next, { overlay: null, leftOpen: true });
    if (s.overlay === "right" && after.rightDock && !before.rightDock) Object.assign(next, { overlay: null, rightOpen: true });
    set(next);
  },
  patch(p) {
    set(p);
  },
}));

export function docking(s: Pick<LayoutState, "width" | "leftOpen" | "leftWidth" | "rightWidth" | "focus">): Docking {
  return computeDocking(s.width, s);
}

export function leftVisible(s: LayoutState): boolean {
  return !s.focus && (docking(s).leftDock ? s.leftOpen : s.overlay === "left");
}

export function rightVisible(s: LayoutState): boolean {
  return !s.focus && (docking(s).rightDock ? s.rightOpen : s.overlay === "right");
}

/** 打开浮层前的焦点，关闭浮层时归还（DESIGN §6：弹出层关闭后焦点回到触发按钮）。 */
let returnFocus: HTMLElement | null = null;

/**
 * 记住关闭浮层时要还焦点的元素。WebKit 中鼠标点击按钮不会让按钮获得焦点（activeElement 仍是 body），
 * 所以由鼠标触发时调用方直接传入触发元素。
 */
function rememberFocus(trigger?: HTMLElement | null) {
  if (trigger && trigger.isConnected) {
    returnFocus = trigger;
    return;
  }
  const el = typeof document !== "undefined" ? document.activeElement : null;
  returnFocus = el instanceof HTMLElement && el !== document.body ? el : null;
}

/** 关闭浮层面板并把焦点还给打开它的元素。 */
export function closeOverlayPanel() {
  const s = useLayout.getState();
  if (!s.overlay) return;
  s.patch({ overlay: null });
  const target = returnFocus;
  returnFocus = null;
  if (target?.isConnected) target.focus();
}

/** 点击活动栏：未激活项切换视图并展开；已激活项折叠（与 VS Code / Zed 一致）。 */
export function toggleLeft(view?: LeftView, trigger?: HTMLElement | null) {
  const s = useLayout.getState();
  const d = docking(s);
  const visible = leftVisible(s);
  if (d.leftDock) {
    if (view && (view !== s.leftView || !visible)) s.patch({ leftView: view, leftOpen: true, focus: false });
    else s.patch({ leftOpen: !s.leftOpen, focus: false });
  } else if (view && (view !== s.leftView || !visible)) {
    if (!s.overlay) rememberFocus(trigger);
    s.patch({ leftView: view, overlay: "left", focus: false });
  } else if (s.overlay === "left") closeOverlayPanel();
  else {
    if (!s.overlay) rememberFocus(trigger);
    s.patch({ overlay: "left", focus: false });
  }
}

/** 确保左栏显示指定视图（快捷键、命令面板“搜索全书”等）。 */
export function showLeft(view: LeftView, trigger?: HTMLElement | null) {
  const s = useLayout.getState();
  if (leftVisible(s) && s.leftView === view) return;
  if (docking(s).leftDock) s.patch({ leftView: view, leftOpen: true, focus: false });
  else {
    if (!s.overlay) rememberFocus(trigger);
    s.patch({ leftView: view, overlay: "left", focus: false });
  }
}

export function toggleRight(trigger?: HTMLElement | null) {
  const s = useLayout.getState();
  if (docking(s).rightDock) s.patch({ rightOpen: !s.rightOpen, focus: false });
  else if (s.overlay === "right") closeOverlayPanel();
  else {
    if (!s.overlay) rememberFocus(trigger);
    s.patch({ overlay: "right", focus: false });
  }
}

/** 确保问答栏可见（停靠或浮层）。 */
export function showRight(trigger?: HTMLElement | null) {
  const s = useLayout.getState();
  if (rightVisible(s)) return;
  if (docking({ ...s, focus: false }).rightDock) s.patch({ rightOpen: true, focus: false });
  else {
    if (!s.overlay) rememberFocus(trigger);
    s.patch({ overlay: "right", focus: false });
  }
}

export function setFocus(on: boolean) {
  useLayout.getState().patch({ focus: on, overlay: null });
}
