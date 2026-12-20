/**
 * 阅读容器（reading surface）：书页显示区域与界面导航分离的唯一接入点。
 *
 * 两套外壳都只通过 `components/ReadingSurface.tsx` 放置书页，外壳本身不直接渲染 iframe。容器与外壳把
 * 下列状态发布到 {@link useReadingSurface}，作为阅读区域的唯一来源：
 * - `visible` / `tabId` / `rect`：书页区域是否对用户可见、显示哪个标签、在视口中的矩形；
 * - `occluders`：正在覆盖整个阅读区域的界面（底部弹层与遮罩、模态整页、对话框、命令面板、浮层面板、整页列表）。
 *   非空时正文不可交互，原生视图应隐藏，避免正文“穿透”到这些界面之上；
 * - `overlays`：压在正文边缘的外壳元素（顶栏、底部工具栏、页末导航卡、滑动提示等）的矩形，原生视图需裁切或让位。
 *
 * 浏览器与桌面（默认 `web` 渲染）仍是现有的 `ContentFrame`（sandbox iframe + bridge），行为不变。原生阅读视图
 * 在窗口启动时选择，按实际布局确认可见性。本模块不提供任何 IPC，
 * 原生视图的消息仍须经主界面的授权规则处理。
 */
import type { ReaderEvent } from "../../../ipc/mobile-reader";
import { create } from "zustand";

export interface SurfaceRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type SurfaceRenderer = "web" | "native";

/** 覆盖阅读区域的界面类型。 */
export type Occluder = "sheet" | "modal" | "page" | "dialog" | "palette" | "panel" | "popover";

/** 启动时只读取一次主窗口的自有数据属性，不求值 getter。 */
export function nativeMarker(host: Window): boolean {
  if (host !== host.top) return false;
  const marker = Object.getOwnPropertyDescriptor(host, "chimeraNativeReader");
  return marker?.value === 1 && marker.writable === false && marker.configurable === false;
}

// 独立调试包先等宿主的就绪回执。普通构建没有此属性，仍同步启动。
const startup = typeof window !== "undefined" && window === window.top
  ? Object.getOwnPropertyDescriptor(window, "chimeraReaderStartup") : undefined;
const handshake = startup?.writable === false && startup.configurable === false && startup.value instanceof Promise
  ? startup.value as Promise<ReaderEvent[] | null> : null;
let initialBatch = handshake ? await handshake : null;
/** 只读标记在宿主预检结束后、首次选择渲染器时读取一次。 */
export const nativeReader = typeof window !== "undefined" && nativeMarker(window);
/** 真实同级 WebView 之间切换焦点不等同于应用退到后台。 */
export const hostLifecycle = !!handshake;
export const readerUnavailable = hostLifecycle && !nativeReader;

/** 交出预检时已经取走的首批系统事件。 */
export function takeStartupEvents() {
  const events = initialBatch;
  initialBatch = null;
  return events ?? [];
}

export interface ReadingSurfaceState {
  /** 原生视图的实际呈现状态。pending 期间既不能提交阅读也不能展示遮罩。 */
  presentation: "hidden" | "pending" | "shown";
  /**
   * 注销超时后仍未确认移除。确认前不能重新挂载，普通重试无效，只能等迟到确认或重新加载主界面。
   */
  stalled: boolean;
  /** 书页区域在外壳中处于显示状态（被整页列表覆盖时为 false）。 */
  visible: boolean;
  /** 正在显示的标签（书页标签）。 */
  tabId: string | null;
  /** 书页区域在视口中的矩形（CSS px）。沉浸模式位移结束后随之更新。 */
  rect: SurfaceRect | null;
  /** 当前承载书页的外壳。 */
  shell: "wide" | "phone" | null;
  /** 渲染方式：默认 `web`（iframe）。 */
  renderer: SurfaceRenderer;
  /** 覆盖阅读区域的界面（按登记键区分，值为类型）。 */
  occluders: Readonly<Record<string, Occluder>>;
  /** 压在正文上的外壳元素矩形（按登记键区分）。 */
  overlays: Readonly<Record<string, SurfaceRect>>;
}

export const useReadingSurface = create<ReadingSurfaceState>(() => ({
  visible: false,
  tabId: null,
  rect: null,
  shell: null,
  renderer: nativeReader ? "native" : "web",
  presentation: "hidden",
  stalled: false,
  occluders: {},
  overlays: {},
}));

export function sameRect(a: SurfaceRect | null | undefined, b: SurfaceRect | null | undefined): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height;
}

/** 由容器发布状态（只在有变化时写入，避免订阅者无谓刷新）。 */
export function publishSurface(next: Partial<Pick<ReadingSurfaceState, "visible" | "tabId" | "rect" | "shell">>) {
  const s = useReadingSurface.getState();
  const patch: Partial<ReadingSurfaceState> = {};
  if (next.visible !== undefined && next.visible !== s.visible) patch.visible = next.visible;
  if (next.tabId !== undefined && next.tabId !== s.tabId) patch.tabId = next.tabId;
  if (next.shell !== undefined && next.shell !== s.shell) patch.shell = next.shell;
  if (next.rect !== undefined && !sameRect(next.rect, s.rect)) patch.rect = next.rect;
  if (Object.keys(patch).length) useReadingSurface.setState(patch);
}

/** 登记或撤销一个覆盖阅读区域的界面。 */
export function setOccluder(key: string, kind: Occluder | null) {
  const cur = useReadingSurface.getState().occluders;
  if ((cur[key] ?? null) === kind) return;
  const next = { ...cur };
  if (kind) next[key] = kind;
  else delete next[key];
  useReadingSurface.setState({ occluders: next });
}

/** 登记或撤销一个压在正文上的外壳元素矩形。 */
export function setOverlay(key: string, rect: SurfaceRect | null) {
  const cur = useReadingSurface.getState().overlays;
  if (sameRect(cur[key] ?? null, rect)) return;
  const next = { ...cur };
  if (rect) next[key] = rect;
  else delete next[key];
  useReadingSurface.setState({ overlays: next });
}

/** 可以计入阅读的实际可见状态。 */
export function surfaceShowing(s: ReadingSurfaceState): boolean {
  return s.visible && (s.renderer === "web" || (s.presentation === "shown" && surfaceInteractive(s)));
}

const popupStack = new Set<() => void>();

/** 系统返回先关闭最近申请的弹层，包括等待隐藏回执的弹层。 */
export function registerPopup(dismiss: () => void) {
  popupStack.add(dismiss);
  return () => { popupStack.delete(dismiss); };
}

/** 只消费当前最上层的一个弹层。 */
export function dismissPopup() {
  const dismiss = [...popupStack].at(-1);
  dismiss?.();
  return !!dismiss;
}

/** 遮罩只能在宿主确认隐藏或移除后呈现。 */
export function useCanCover() {
  return useReadingSurface(s => s.presentation === "hidden");
}

/** 书页是否完全可交互：显示中且没有覆盖它的界面。 */
export function surfaceInteractive(s: Pick<ReadingSurfaceState, "visible" | "occluders">): boolean {
  return s.visible && Object.keys(s.occluders).length === 0;
}

/** 由元素的可见矩形得到 {@link SurfaceRect}（取整，避免亚像素抖动）。 */
export function rectOf(el: Element): SurfaceRect {
  const r = el.getBoundingClientRect();
  return { x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height) };
}
