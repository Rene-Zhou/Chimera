/**
 * 标签页恢复（F11“启动复书”，v1 重开应用时回到上次的书）：打开的标签（书文件、BookId、书籍首页或书页
 * 及其阅读位置）记入设置 `session.tabs`，重启后按顺序重新打开并激活原来的标签。
 *
 * - 保存文件路径、BookId、Locator 和独立的查询串，不保存会话凭证或内容地址；
 * - 只恢复当前书库中可见的书，以最新路径按 BookId 校验并为每个标签取得独立会话。
 *   已移出书库的标签静默跳过，文件不可用或校验失败时在结束后提示一次；
 * - 恢复期间不写回部分结果，手动切换只改原快照的活动下标；关闭全部标签后保存空列表。
 * - 移动原生阅读器预检失败（{@link readerUnavailable}）的这一代主窗口不能打开任何书页，
 *   既不恢复也不保存快照，原快照留给下一代预检成功的主窗口。
 */
import type { Locator } from "../../../bridge/protocol";
import i18n from "../i18n";
import { documentQuery, queryContainsSession } from "../lib/paths";
import { restoreBookTab } from "../state/actions";
import { savedLocator } from "../state/credentials";
import { libraryFile, useLibrary } from "../state/library";
import { useRecent } from "../state/recent";
import { MAX_SAVED_TABS, useSettings, type SavedTab, type SavedTabs } from "../state/settings";
import { isPreviewTab, readingTabId, useTabs, type Tab } from "../state/tabs";
import { notify } from "../state/ui";
import { readerUnavailable } from "./surface";

const SAVE_DEBOUNCE_MS = 800;
let restoring = false;
let waitingForLibrary = false;
let timer: ReturnType<typeof setTimeout> | null = null;
let lastSaved = "";
/** 本代主窗口暂停标签快照的恢复与持久化（测试可覆盖）。 */
let suspended = readerUnavailable;

/** 仅供测试：模拟预检失败的主窗口。 */
export function suspendTabRestoreForTest(value: boolean) {
  suspended = value;
}

/** 当前标签的快照。排除关闭中、仅预览书籍主页与已移出书库的标签（保留恢复中的合法后台标签）。 */
export function snapshotTabs(): SavedTabs {
  const state = useTabs.getState();
  const { tabs } = state;
  const activeId = readingTabId(state);
  // 关闭时还要向书页采集位置。按 remove 的规则预选右邻或最后一页，
  // 即使在采集结束前退出，也不恢复正在关闭的标签。
  const current = tabs.findIndex(t => t.id === activeId);
  const selected = tabs[current]?.closing
    ? (tabs.slice(current + 1).find(t => !t.closing) ?? tabs.slice(0, current).reverse().find(t => !t.closing))?.id
    : activeId;
  const eligible: { tab: Tab; file: string }[] = [];
  for (const tab of tabs) {
    if (tab.closing || isPreviewTab(tab)) continue;
    const file = libraryFile(tab.bookId);
    if (!file) continue;
    eligible.push({ tab, file });
  }
  if (eligible.length === 0) return { tabs: [], active: 0 };
  // 活动项优先选当前选中的可恢复标签；若当前选中的是仅预览或不可恢复标签，
  // 回落到最近真实阅读（activated 序号最大）的可恢复标签。
  let chosenId: string | null = eligible.some(e => e.tab.id === selected) ? (selected ?? null) : null;
  if (!chosenId) {
    const activated = useRecent.getState().activated;
    let best = eligible[0]!.tab;
    let bestRank = activated[best.id] ?? -1;
    for (let i = 1; i < eligible.length; i += 1) {
      const candidate = eligible[i]!.tab;
      const rank = activated[candidate.id] ?? -1;
      if (rank > bestRank) {
        best = candidate;
        bestRank = rank;
      }
    }
    chosenId = best.id;
  }
  const out: SavedTab[] = [];
  let active = 0;
  for (const { tab, file } of eligible) {
    if (out.length >= MAX_SAVED_TABS && tab.id !== chosenId) continue;
    if (tab.id === chosenId) {
      if (out.length === MAX_SAVED_TABS) out.pop();
      active = out.length;
    }
    let locator: Locator | null = null;
    if (tab.kind === "page" && tab.path) {
      const pos = tab.position;
      const target = tab.pendingReveal?.locator;
      if (pos && pos.book === tab.bookId && pos.path === tab.path) locator = pos;
      else if (target?.path === tab.path) locator = { book: tab.bookId, ...target };
      else locator = { book: tab.bookId, path: tab.path, ...(tab.fragment ? { fragment: tab.fragment } : {}) };
      locator = savedLocator(locator);
    }
    const saved: SavedTab = { file, book: tab.bookId, kind: tab.kind, locator };
    const query = documentQuery(tab.docUrl);
    if (locator && query !== null && !queryContainsSession(query, tab.session)) saved.query = query;
    out.push(saved);
  }
  return { tabs: out, active };
}

function commitTabs(snap: SavedTabs) {
  if (suspended) return;
  const key = JSON.stringify(snap);
  if (key === lastSaved) return;
  lastSaved = key;
  useSettings.getState().set("sessionTabs", snap);
}

export function saveTabsNow() {
  if (timer) clearTimeout(timer);
  timer = null;
  if (suspended || restoring || !useSettings.getState().loaded) return;
  // 启动时无法判定可见性，不能把尚未恢复的快照覆盖成空列表。
  if ((!lastSaved || waitingForLibrary) && !useTabs.getState().tabs.length) return;
  commitTabs(snapshotTabs());
}

/** 正在恢复或书库未就绪时不能确认系统保存成功。 */
export function canSaveTabs(): boolean {
  return !suspended && useSettings.getState().loaded && !restoring && !waitingForLibrary;
}

/** 移出或重新定位不会关闭现有标签，也需要更新重启快照。 */
export function watchTabsForRestore(): () => void {
  const pendingFirstSave = new Set<string>();
  const schedule = () => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(saveTabsNow, SAVE_DEBOUNCE_MS);
  };
  const offTabs = useTabs.subscribe((s, prev) => {
    if (s.tabs.length) waitingForLibrary = false;
    const prevById = new Map(prev.tabs.map(t => [t.id, t]));
    const liveIds = new Set(s.tabs.map(t => t.id));
    for (const id of pendingFirstSave) if (!liveIds.has(id)) pendingFirstSave.delete(id);
    let promotedNow = false;
    for (const t of s.tabs) {
      const before = prevById.get(t.id);
      if (before && isPreviewTab(before) && !isPreviewTab(t)) {
        if (t.ready) promotedNow = true;
        else pendingFirstSave.add(t.id);
      } else if (t.ready && !before?.ready && pendingFirstSave.has(t.id)) {
        pendingFirstSave.delete(t.id);
        promotedNow = true;
      }
    }
    // 系统正常退出可能没有 pagehide。标签选择、增删及预览转真实阅读就绪时立即提交，
    // 位置等高频变化才防抖，到期时重新读取当前状态。
    if (promotedNow || readingTabId(s) !== readingTabId(prev) || s.tabs.length !== prev.tabs.length ||
        s.tabs.some((t, i) => t.closing !== prev.tabs[i]?.closing)) saveTabsNow();
    else if (s.tabs !== prev.tabs) schedule();
  });
  const offLibrary = useLibrary.subscribe((s, prev) => {
    if (waitingForLibrary && s.status === "ready") void restoreTabs();
    if (s.revision !== prev.revision && useTabs.getState().tabs.length) saveTabsNow();
  });
  return () => {
    offTabs();
    offLibrary();
    if (timer) clearTimeout(timer);
    timer = null;
  };
}

/**
 * 重新打开上次的标签。已经有标签（例如系统打开请求先到）时什么也不做。返回恢复的标签数。
 */
export async function restoreTabs(): Promise<number> {
  // 预检失败时宿主拒绝全部打开请求。逐个失败后快照会被当作已恢复，退出时再写成空列表。
  if (restoring || suspended) return 0;
  waitingForLibrary = false;
  const saved = useSettings.getState().sessionTabs;
  lastSaved = JSON.stringify(saved);
  if (!saved || saved.tabs.length === 0 || useTabs.getState().tabs.length > 0) return 0;
  restoring = true;
  let failed = 0;
  let restored = 0;
  const ids = new Map<string, number>();
  let target: string | undefined;
  let selected = false;
  // restoreBookTab 只追加后台标签。仅 activate 保持 tabs 引用不变，
  // 因此可以区分用户选择和首个恢复标签的自动激活。
  const offSelection = useTabs.subscribe((s, prev) => {
    const selectedId = readingTabId(s);
    if (s.tabs !== prev.tabs || !selectedId || !useSettings.getState().loaded) return;
    if (s.priorReadingId || (prev.priorReadingId && selectedId === prev.priorReadingId)) return;
    const index = ids.get(selectedId);
    if (index === undefined) return;
    selected = true;
    commitTabs({ ...saved, active: index });
  });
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
        ids.set(tab.id, i);
        if (i === saved.active) target = tab.id;
      } catch {
        failed += 1;
      }
    }
  } finally {
    offSelection();
    if (!selected && restored) {
      const tabs = useTabs.getState();
      target ??= tabs.tabs[0]?.id;
      if (target) tabs.activate(target);
    }
    restoring = false;
  }
  if (failed > 0) notify(i18n.t("restore.failed", { count: failed }), "info");
  void useLibrary.getState().refresh();
  return restored;
}
