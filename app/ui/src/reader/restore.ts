/**
 * 标签页恢复（F11“启动复书”，v1 重开应用时回到上次的书）：打开的标签（书文件、BookId、书籍首页或书页
 * 及其阅读位置）记入设置 `session.tabs`，重启后按顺序重新打开并激活原来的标签。
 *
 * - 保存文件路径、BookId、Locator 和独立的查询串，不保存会话凭证或内容地址；
 * - 只恢复当前书库中可见的书，以最新路径按 BookId 校验并为每个标签取得独立会话。
 *   已移出书库的标签静默跳过，文件不可用或校验失败时在结束后提示一次；
 * - 恢复期间不保存，避免把部分结果写回；用户关闭全部标签后保存空列表，下次启动不再恢复。
 */
import type { Locator } from "../../../bridge/protocol";
import i18n from "../i18n";
import { documentQuery, queryContainsSession } from "../lib/paths";
import { restoreBookTab } from "../state/actions";
import { libraryFile, useLibrary } from "../state/library";
import { MAX_SAVED_TABS, useSettings, type SavedTab, type SavedTabs } from "../state/settings";
import { useTabs } from "../state/tabs";
import { notify } from "../state/ui";

const SAVE_DEBOUNCE_MS = 800;
let restoring = false;
let waitingForLibrary = false;
let timer: ReturnType<typeof setTimeout> | null = null;
let lastSaved = "";

/** 当前标签的快照。 */
export function snapshotTabs(): SavedTabs {
  const { tabs, activeId } = useTabs.getState();
  const out: SavedTab[] = [];
  let active = 0;
  for (const tab of tabs) {
    if (out.length >= MAX_SAVED_TABS) break;
    const file = libraryFile(tab.bookId);
    if (!file) continue;
    if (tab.id === activeId) active = out.length;
    let locator: Locator | null = null;
    if (tab.kind === "page" && tab.path) {
      const pos = tab.position;
      locator = pos && pos.book === tab.bookId && pos.path === tab.path ? pos : { book: tab.bookId, path: tab.path, ...(tab.fragment ? { fragment: tab.fragment } : {}) };
    }
    const saved: SavedTab = { file, book: tab.bookId, kind: tab.kind, locator };
    const query = documentQuery(tab.docUrl);
    if (locator && query !== null && !queryContainsSession(query, tab.session)) saved.query = query;
    out.push(saved);
  }
  return { tabs: out, active };
}

export function saveTabsNow() {
  if (timer) clearTimeout(timer);
  timer = null;
  if (restoring || !useSettings.getState().loaded) return;
  // 启动时无法判定可见性，不能把尚未恢复的快照覆盖成空列表。
  if ((!lastSaved || waitingForLibrary) && !useTabs.getState().tabs.length) return;
  const snap = snapshotTabs();
  const key = JSON.stringify(snap);
  if (key === lastSaved) return;
  lastSaved = key;
  useSettings.getState().set("sessionTabs", snap);
}

/** 移出或重新定位不会关闭现有标签，也需要更新重启快照。 */
export function watchTabsForRestore(): () => void {
  const schedule = () => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(saveTabsNow, SAVE_DEBOUNCE_MS);
  };
  const offTabs = useTabs.subscribe((s, prev) => {
    if (s.tabs.length) waitingForLibrary = false;
    if (s.tabs !== prev.tabs || s.activeId !== prev.activeId) schedule();
  });
  const offLibrary = useLibrary.subscribe((s, prev) => {
    if (waitingForLibrary && s.status === "ready") void restoreTabs();
    if (s.revision !== prev.revision && useTabs.getState().tabs.length) schedule();
  });
  return () => { offTabs(); offLibrary(); };
}

/**
 * 重新打开上次的标签。已经有标签（例如系统打开请求先到）时什么也不做。返回恢复的标签数。
 */
export async function restoreTabs(): Promise<number> {
  if (restoring) return 0;
  waitingForLibrary = false;
  const saved = useSettings.getState().sessionTabs;
  lastSaved = JSON.stringify(saved);
  if (!saved || saved.tabs.length === 0 || useTabs.getState().tabs.length > 0) return 0;
  restoring = true;
  let failed = 0;
  let restored = 0;
  let activeId: string | null = null;
  try {
    const library = useLibrary.getState();
    if (library.status !== "ready" && !await library.refresh()) {
      waitingForLibrary = !useTabs.getState().tabs.length;
      return 0;
    }
    if (useTabs.getState().tabs.length) return 0;
    for (const [i, entry] of saved.tabs.entries()) {
      try {
        const tab = await restoreBookTab(entry);
        if (!tab) continue;
        restored += 1;
        if (i === saved.active) activeId = tab.id;
      } catch {
        failed += 1;
      }
    }
  } finally {
    restoring = false;
  }
  const tabs = useTabs.getState();
  const target = activeId ?? tabs.tabs[0]?.id;
  if (target) tabs.activate(target);
  if (failed > 0) notify(i18n.t("restore.failed", { count: failed }), "info");
  void useLibrary.getState().refresh();
  return restored;
}
