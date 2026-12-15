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
import { openPage, sendToTab, sessionOf, watchPreviewRegistrations } from "../state/actions";
import { notifyReaderChanged, registerReaderHooks } from "../state/readerHooks";
import { libraryFile, useLibrary } from "../state/library";
import { useRecent } from "../state/recent";
import { watchSearchContext } from "../state/search";
import { useSettings } from "../state/settings";
import { isPreviewTab, tabById, useTabs, type Tab } from "../state/tabs";
import { nativeReader, surfaceShowing, useReadingSurface } from "./surface";
import { findStep, onFindPageReady, onFindResult, openFind, pauseFind, watchFindSource } from "./find";
import { historyFor, peekHistory, pruneHistories } from "./history";
import { migrateLegacySettings } from "./migrate";
import { commitFirstRead, flushPositions, rememberPosition, savedPosition } from "./positions";
import { restoreTabs, saveTabsNow, watchTabsForRestore } from "./restore";
import { overrideSwipe, updateSwipe, wheelSwipe } from "./swipe";
import { sendTheme, watchTheme } from "./theme";
import { watchTocSync } from "./tocSync";
import { maybePromptV1Import } from "./v1Import";
import { stepZoom, ZOOM_DEFAULT } from "./zoom";

function hasMatchingPosition(tab: Tab): tab is Tab & { position: NonNullable<Tab["position"]> } {
  return Boolean(
    tab.ready &&
      tab.kind === "page" &&
      tab.path &&
      tab.position &&
      tab.position.book === tab.bookId &&
      tab.position.path === tab.path,
  );
}

function isSurfaceShowing(tabId: string): boolean {
  const s = useReadingSurface.getState();
  return surfaceShowing(s) && s.tabId === tabId && useTabs.getState().activeId === tabId;
}

/**
 * 预载会话首次进入可见正文时，在就绪且已有当前文档匹配位置后立即提交
 * `position_set({ locator, firstReadSession })`；短页无滚动且尚未取到位置时主动请求位置。
 */
function tryCommitFirstRead(tab: Tab, requestIfMissing = false) {
  if (!isPreviewTab(tab) || tab.kind !== "page" || !tab.ready || !isSurfaceShowing(tab.id)) return;
  if (!hasMatchingPosition(tab)) {
    if (requestIfMissing && !tab.closing) {
      sendToTab(tab.id, { type: "requestPosition", payload: {} });
    }
    return;
  }
  const session = tab.session;
  const bookId = tab.bookId;
  const expectedFile = sessionOf(tab)?.info.file;
  commitFirstRead(bookId, session, tab.position, {
    canCommit() {
      const cur = tabById(tab.id);
      return !!cur && cur.session === session && cur.previewSession === session && cur.bookId === bookId &&
        !!expectedFile && sessionOf(cur)?.info.file === expectedFile && libraryFile(bookId) === expectedFile;
    },
    onCommitted() {
      const cur = tabById(tab.id);
      if (cur?.session === session && cur.previewSession === session) {
        useTabs.getState().update(cur.id, { previewSession: null });
      }
      void useLibrary.getState().refresh();
      saveTabsNow();
    },
    onRejected(code) {
      if (code === "not_found") void useLibrary.getState().refresh();
    },
  });
}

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
      if (!nativeReader) sendToTab(tab.id, { type: "requestPosition", payload: {} });
      notifyReaderChanged();
    },
    onPosition(tab) {
      const pos = tab.position;
      if (!pos) return;
      const { book: _book, ...page } = pos;
      peekHistory(tab.id)?.recordPosition(page);
      if (isPreviewTab(tab)) {
        // 隐藏标签的采集只更新自己的历史，不改变同书写入顺序。
        tryCommitFirstRead(tab);
        return;
      }
      // 后台恢复标签尚未在阅读容器可见时只更新历史，不覆盖书库的“继续阅读”。
      if (isSurfaceShowing(tab.id) && !useRecent.getState().unviewed.has(tab.id)) {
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
  const offPreviews = watchPreviewRegistrations();
  const offRestore = watchTabsForRestore();
  const offSearch = watchSearchContext();
  const offFind = watchFindSource();
  const offTabs = useTabs.subscribe((s, prev) => {
    if (s.activeId !== prev.activeId && prev.activeId) void flushPositions();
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
    if (surfaceShowing(s) && s.tabId && (!surfaceShowing(prev) || s.tabId !== prev.tabId)) {
      const active = tabById(s.tabId);
      if (active && useTabs.getState().activeId === active.id) {
        // 正文真正显示（含展开到宽屏）才把临时上下文变为阅读选择。
        if (useTabs.getState().priorReadingId) useTabs.getState().activate(active.id);
        if (isPreviewTab(active)) {
          // 首次真正进入阅读容器（含预览后切宽屏）：由 positions.ts 按书串行提交首次阅读，
          // 成功前保持预载标记、排除出快照/最近页/普通写；短页未上报位置时主动采集。
          tryCommitFirstRead(active, !nativeReader);
        } else if (hasMatchingPosition(active)) {
          rememberPosition(active.position);
          if (prev.tabId && prev.tabId !== active.id) void flushPositions();
        }
      }
    }
  });
  const onHide = () => {
    void flushPositions(true);
    saveTabsNow();
  };
  // 主文档重载可能在 pagehide 后立刻撤销会话。提前发送，成功回执前仍不保存预载标签。
  window.addEventListener("beforeunload", onHide);
  window.addEventListener("pagehide", onHide);
  return () => {
    offHooks();
    offTheme();
    offToc();
    offPreviews();
    offRestore();
    offFind();
    offSearch();
    offTabs();
    offSurface();
    window.removeEventListener("beforeunload", onHide);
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
