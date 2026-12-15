/**
 * 阅读功能（WP2.5）：经 `registerReaderHooks()` 接入外壳。
 *
 * - F8 历史与横滑翻页（history.ts、swipe.ts）；缩放（zoom.ts）；
 * - U3 书页配色与排版下发（theme.ts）；C8 目录同步（tocSync.ts）；
 * - F11/C9 阅读位置与标签恢复（positions.ts、restore.ts）；F6 页内查找（find.ts）；
 * - 启动：旧设置迁移（migrate.ts）、v1 导入引导（v1Import.ts）。
 */
import type { ContentShortcut } from "../bridge/keys";
import { documentQuery } from "../lib/paths";
import type { JsonObject } from "../ipc/client";
import { openPage, sendToTab } from "../state/actions";
import { notifyReaderChanged, registerReaderHooks } from "../state/readerHooks";
import { useLibrary } from "../state/library";
import { clearBookPreloaded, useRecent } from "../state/recent";
import { watchSearchContext } from "../state/search";
import { useSettings } from "../state/settings";
import { isPreviewTab, tabById, useTabs, type Tab } from "../state/tabs";
import { useReadingSurface } from "./surface";
import { findStep, onFindPageReady, onFindResult, openFind, pauseFind, watchFindSource } from "./find";
import { historyFor, peekHistory, pruneHistories } from "./history";
import { migrateLegacySettings } from "./migrate";
import { flushPositions, rememberPosition, savedPosition } from "./positions";
import { restoreTabs, saveTabsNow, watchTabsForRestore } from "./restore";
import { overrideSwipe, updateSwipe, wheelSwipe } from "./swipe";
import { sendTheme, watchTheme } from "./theme";
import { watchTocSync } from "./tocSync";
import { maybePromptV1Import } from "./v1Import";
import { stepZoom, ZOOM_DEFAULT } from "./zoom";

function canGo(tab: Tab, direction: -1 | 1): boolean {
  const h = peekHistory(tab.id);
  return Boolean(h && h.session === tab.session && h.canGo(direction));
}

/** 后退 / 前进：移动历史指针，按离开时的位置（或锚点）重新打开。 */
export function goHistory(tabId: string, direction: -1 | 1): boolean {
  const tab = tabById(tabId);
  if (!tab || tab.closing || !canGo(tab, direction)) return false;
  const history = historyFor(tab.id, tab.session);
  const entry = history.entries[history.index + direction];
  if (!entry) return false;
  // 历史项的路径是 Locator 写法：总是带上 reveal（没有离开时的位置就按锚点或页首）。
  const locator = entry.locator ?? { path: entry.path, ...(entry.fragment ? { fragment: entry.fragment } : { progress: 0 }) };
  void openPage(tab.id, { path: entry.path, query: entry.query, fragment: entry.fragment, reveal: { locator, highlight: false }, historyDirection: direction });
  return true;
}

function runShortcut(action: ContentShortcut, tab: Tab | null): boolean {
  switch (action) {
    case "history.back":
    case "history.forward":
      if (tab) goHistory(tab.id, action === "history.back" ? -1 : 1);
      return true;
    case "find.open":
      if (tab?.kind === "page") openFind(tab.id);
      return true;
    case "find.next":
    case "find.prev":
      if (tab?.kind === "page") findStep(tab.id, action === "find.next" ? "next" : "prev");
      return true;
    case "zoom.in":
    case "zoom.out":
    case "zoom.reset": {
      const s = useSettings.getState();
      const next = action === "zoom.reset" ? ZOOM_DEFAULT : stepZoom(tab?.sessionZoom ?? s.zoom, action === "zoom.in" ? 1 : -1);
      if (tab?.sessionZoom != null) {
        useTabs.getState().update(tab.id, { sessionZoom: null });
        if (next === s.zoom) sendTheme(tab.id);
      }
      if (next !== s.zoom) s.set("zoom", next);
      return true;
    }
    default:
      return false;
  }
}

/** 注册阅读钩子与订阅，返回注销函数（App 挂载时调用一次）。 */
export function installReader(): () => void {
  const wheel = wheelSwipe();
  const offHooks = registerReaderHooks({
    onReady(tab, payload, revealSent) {
      wheel.ready(tab.id, tab.session, performance.now());
      sendTheme(tab.id);
      historyFor(tab.id, tab.session).ready(payload.path, tab.fragment, documentQuery(tab.docUrl));
      if (revealSent) pauseFind(tab);
      else onFindPageReady(tab);
      // 短页可能始终没有滚动事件。定位和排版消息之后采集初始位置，避免继续阅读退回上一页。
      sendToTab(tab.id, { type: "requestPosition", payload: {} });
      notifyReaderChanged();
    },
    onPosition(tab) {
      const pos = tab.position;
      if (!pos) return;
      const { book: _book, ...page } = pos;
      peekHistory(tab.id)?.recordPosition(page);
      // 后台标签与手机书籍主页预加载（尚未在阅读容器可见）只更新历史，不覆盖书库的“继续阅读”。
      if (useTabs.getState().activeId === tab.id && !isPreviewTab(tab) && !useRecent.getState().unviewed.has(tab.id)) {
        rememberPosition(pos);
      }
    },
    beforeNavigate(tab, target) {
      // 同文档跳转不触发 ready，也要取消尚未发送的查找，避免覆盖定位。
      pauseFind(tab);
      const history = historyFor(tab.id, tab.session);
      if (target.historyDirection) history.go(target.historyDirection);
      else history.push(target.path, target.fragment, target.query, target.reveal ?? null);
      notifyReaderChanged();
    },
    onSwipe(tab, payload) {
      if (useTabs.getState().activeId !== tab.id) return;
      if (overrideSwipe(tab.id, payload.deltaX, payload.end, Boolean(payload.wheel))) return;
      const allowed = (d: -1 | 1) => canGo(tab, d);
      const dir = payload.wheel
        ? wheel(tab.id, tab.session, payload.deltaX, payload.end, allowed, performance.now())
        : updateSwipe(tab.id, payload.deltaX, payload.end, allowed);
      if (dir) goHistory(tab.id, dir);
    },
    onFindResult,
    onShortcut: runShortcut,
    canGo,
    resolveOpenLocator: savedPosition,
  });
  const offTheme = watchTheme();
  const offToc = watchTocSync();
  const offRestore = watchTabsForRestore();
  const offSearch = watchSearchContext();
  const offFind = watchFindSource();
  const offTabs = useTabs.subscribe((s, prev) => {
    if (s.activeId !== prev.activeId) {
      const active = s.tabs.find((t) => t.id === s.activeId);
      if (
        active?.ready &&
        active.position?.book === active.bookId &&
        active.position.path === active.path &&
        !isPreviewTab(active) &&
        !useRecent.getState().unviewed.has(active.id)
      ) {
        rememberPosition(active.position);
      }
      if (prev.activeId) void flushPositions();
    }
    if (s.tabs !== prev.tabs) {
      if (s.tabs.length < prev.tabs.length) {
        const live = new Set(s.tabs.map((t) => t.id));
        pruneHistories(live);
        if (s.activeId === prev.activeId) void flushPositions();
      }
      notifyReaderChanged();
    }
  });
  const offSurface = useReadingSurface.subscribe((s, prev) => {
    if (s.visible && s.tabId && (s.visible !== prev.visible || s.tabId !== prev.tabId)) {
      const active = tabById(s.tabId);
      if (active) {
        // 首次真正进入阅读容器（含切壳展开至宽屏）：将仅预览会话提升为真实阅读会话；
        // 下游接入宿主 `position_set(..., { firstReadSession })` 时可在此把原 `active.previewSession` 透传给首次位置上报。
        if (isPreviewTab(active)) {
          useTabs.getState().update(active.id, { previewSession: null });
          clearBookPreloaded(active.bookId);
        }
        const current = tabById(active.id);
        if (current?.ready && current.position?.book === current.bookId && current.position.path === current.path) {
          rememberPosition(current.position);
        }
      }
    }
  });
  const onHide = () => {
    void flushPositions();
    saveTabsNow();
  };
  window.addEventListener("pagehide", onHide);
  return () => {
    offHooks();
    offTheme();
    offToc();
    offRestore();
    offFind();
    offSearch();
    offTabs();
    offSurface();
    window.removeEventListener("pagehide", onHide);
  };
}

/**
 * 启动步骤（设置已读取之后、开始处理系统打开请求之前）：迁移旧设置、恢复上次的标签、必要时弹出 v1 导入引导。
 */
let started = false;

export async function startReader(raw: JsonObject): Promise<void> {
  // 开发模式下 StrictMode 会重复执行启动副作用：只运行一次。
  if (started) return;
  started = true;
  try {
    await migrateLegacySettings(raw);
  } catch {
    // 迁移失败不影响启动。
  }
  const restored = await restoreTabs();
  if (restored === 0) {
    await useLibrary.getState().refresh();
    maybePromptV1Import();
  }
}
