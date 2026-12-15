/**
 * 留给 WP2.5（阅读功能，`app/ui/src/reader/`）的接入点。外壳在相应时机调用这些钩子；
 * 未注册时外壳退化为最小行为（例如后退/前进按钮禁用）。
 *
 * 注册：`registerReaderHooks({ ... })`，返回注销函数。所有钩子都在主界面运行，参数中的标签状态只读。
 */
import { create } from "zustand";
import type { ContentToHost, HostToContent, Locator, PageLocator } from "../../../bridge/protocol";
import type { ContentShortcut } from "../bridge/keys";
import type { Tab } from "./tabs";

export type ReadyPayload = Extract<ContentToHost, { type: "ready" }>["payload"];
export type SwipePayload = Extract<ContentToHost, { type: "swipe" }>["payload"];
export type FindResult = Extract<ContentToHost, { type: "findResult" }>["payload"];
export type RevealResult = Extract<ContentToHost, { type: "revealResult" }>["payload"];

export interface NavigationTarget {
  path: string;
  fragment: string | null;
  query: string | null;
  /** 显式定位目标（搜索命中、书签等）：同页跳到不同目标时建立历史步。 */
  reveal?: PageLocator | null;
  /** 前进后退在导航确认后才移动指针。 */
  historyDirection?: -1 | 1;
}

export interface ReaderHooks {
  /** 书页 ready 之后（已更新标签标题与路径）：下发 theme、目录同步（C8）、恢复位置（F11）。 */
  onReady?(tab: Tab, payload: ReadyPayload, revealSent: boolean): void;
  /** 位置变化（已补全 book），F11 持久化。 */
  onPosition?(tab: Tab): void;
  /** 主界面发起导航之前（同文档锚点导航也会调用）：历史栈（F8）。 */
  beforeNavigate?(tab: Tab, target: NavigationTarget): void;
  /** 水平滑动手势（F8）。 */
  onSwipe?(tab: Tab, payload: SwipePayload): void;
  /** 页内查找结果（F6）。 */
  onFindResult?(tab: Tab, payload: FindResult): void;
  /** reveal 请求的回应（C1、C10 定位是否成功）。 */
  onRevealResult?(tab: Tab, payload: RevealResult): void;
  /** 快捷键（历史、查找、缩放）。返回 true 表示已处理。 */
  onShortcut?(action: ContentShortcut, tab: Tab | null): boolean;
  /** 后退 / 前进是否可用（页面工具栏按钮状态）。 */
  canGo?(tab: Tab, direction: -1 | 1): boolean;
  /** 用户打开一本书（未指定位置）时要恢复的阅读位置（F11）。 */
  resolveOpenLocator?(book: string): Promise<Locator | null>;
}

const registered: ReaderHooks[] = [];

export function registerReaderHooks(hooks: ReaderHooks): () => void {
  registered.push(hooks);
  return () => {
    const i = registered.indexOf(hooks);
    if (i >= 0) registered.splice(i, 1);
  };
}

/** 依次调用已注册的同名钩子。 */
export function callHooks<K extends keyof ReaderHooks>(name: K, ...args: Parameters<NonNullable<ReaderHooks[K]>>): void {
  for (const h of registered) (h[name] as ((...a: unknown[]) => unknown) | undefined)?.(...args);
}

export function handledByHooks(action: ContentShortcut, tab: Tab | null): boolean {
  return registered.some((h) => h.onShortcut?.(action, tab) === true);
}

export function hooksCanGo(tab: Tab, direction: -1 | 1): boolean {
  return registered.some((h) => h.canGo?.(tab, direction) === true);
}

/** 第一个给出结果的 `resolveOpenLocator`。 */
export async function hooksOpenLocator(book: string): Promise<Locator | null> {
  for (const h of registered) {
    if (!h.resolveOpenLocator) continue;
    try {
      const locator = await h.resolveOpenLocator(book);
      if (locator?.book === book) return locator;
    } catch {
      // 位置读取失败时按默认页打开。
    }
  }
  return null;
}

export function hasHook(name: keyof ReaderHooks): boolean {
  return registered.some((h) => h[name] !== undefined);
}

/** 供 WP2.5 经标签的 bridge 端口发消息（theme、find、reveal）。实现见 actions.ts。 */
export type SendToTab = (tabId: string, message: HostToContent) => boolean;


/** 阅读状态变化信号：WP2.5 在历史栈、查找状态等变化后调用 {@link notifyReaderChanged}，外壳据此刷新按钮状态。 */
export const useReaderSignal = create<{ version: number }>(() => ({ version: 0 }));

export function notifyReaderChanged() {
  useReaderSignal.setState((s) => ({ version: s.version + 1 }));
}
