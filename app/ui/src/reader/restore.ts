/**
 * 标签页恢复（F11“启动复书”，v1 重开应用时回到上次的书）：打开的标签（书文件、BookId、书籍首页或书页
 * 及其阅读位置）记入设置 `session.tabs`，重启后按顺序重新打开并激活原来的标签。
 *
 * - 保存文件路径、BookId、Locator 和独立的查询串，不保存会话凭证或内容地址；
 * - 每个标签各自 `open_book` 取得独立会话（与新建标签相同的隔离规则）；文件已移动或校验失败的标签跳过，
 *   结束时提示一次；文件内容变了（BookId 不同）时只打开书，不恢复旧位置；
 * - 恢复期间不保存，避免把部分结果写回；用户关闭全部标签后保存空列表，下次启动不再恢复。
 */
import type { Locator } from "../../../bridge/protocol";
import i18n from "../i18n";
import { errorCode, invokeCommand } from "../ipc/client";
import { documentQuery, entryPath, pageUrl } from "../lib/paths";
import { adoptOpened } from "../state/actions";
import { useBooks } from "../state/books";
import { useLibrary } from "../state/library";
import { MAX_SAVED_TABS, useSettings, type SavedTab, type SavedTabs } from "../state/settings";
import { useTabs } from "../state/tabs";
import { notify } from "../state/ui";

const SAVE_DEBOUNCE_MS = 800;
let restoring = false;
let timer: ReturnType<typeof setTimeout> | null = null;
let lastSaved = "";

function fileFor(book: string, session: string): string | null {
  return useLibrary.getState().books.find((b) => b.book === book)?.file ?? useBooks.getState().sessions[session]?.info.file ?? null;
}

/** 当前标签的快照。 */
export function snapshotTabs(): SavedTabs {
  const { tabs, activeId } = useTabs.getState();
  const out: SavedTab[] = [];
  let active = 0;
  for (const tab of tabs) {
    if (out.length >= MAX_SAVED_TABS) break;
    const file = fileFor(tab.bookId, tab.session);
    if (!file) continue;
    if (tab.id === activeId) active = out.length;
    let locator: Locator | null = null;
    if (tab.kind === "page" && tab.path) {
      const pos = tab.position;
      locator = pos && pos.book === tab.bookId && pos.path === tab.path ? pos : { book: tab.bookId, path: tab.path, ...(tab.fragment ? { fragment: tab.fragment } : {}) };
    }
    const saved: SavedTab = { file, book: tab.bookId, kind: tab.kind, locator };
    const query = documentQuery(tab.docUrl);
    if (locator && query !== null) {
      // 书页可能把自己的凭证放入参数。仅在检查时还原转义，保留原始查询串的编码与顺序。
      const decoded = query.replace(/%([0-9a-f]{2})/gi, (_, hex: string) => String.fromCharCode(parseInt(hex, 16)));
      if (!decoded.includes(tab.session)) saved.query = query;
    }
    out.push(saved);
  }
  return { tabs: out, active };
}

export function saveTabsNow() {
  if (timer) clearTimeout(timer);
  timer = null;
  if (restoring || !useSettings.getState().loaded) return;
  const snap = snapshotTabs();
  const key = JSON.stringify(snap);
  if (key === lastSaved) return;
  lastSaved = key;
  useSettings.getState().set("sessionTabs", snap);
}

/** 订阅标签变化（防抖保存），返回注销函数。 */
export function watchTabsForRestore(): () => void {
  return useTabs.subscribe((s, prev) => {
    if (s.tabs === prev.tabs && s.activeId === prev.activeId) return;
    if (timer) clearTimeout(timer);
    timer = setTimeout(saveTabsNow, SAVE_DEBOUNCE_MS);
  });
}

/**
 * 重新打开上次的标签。已经有标签（例如系统打开请求先到）时什么也不做。返回恢复的标签数。
 */
export async function restoreTabs(): Promise<number> {
  const saved = useSettings.getState().sessionTabs;
  lastSaved = JSON.stringify(saved);
  if (!saved || saved.tabs.length === 0 || useTabs.getState().tabs.length > 0) return 0;
  restoring = true;
  let failed = 0;
  let restored = 0;
  let activeId: string | null = null;
  try {
    for (const [i, entry] of saved.tabs.entries()) {
      let opened;
      try {
        opened = await invokeCommand("open_book", entry.locator ? { path: entry.file, locator: entry.locator } : { path: entry.file });
      } catch (e) {
        // 位置失效（页面不存在等）时退回只打开书。
        // Rust 对书已替换（BookId 改变）和页面已删除均返回 not_found。
        if (entry.locator && (errorCode(e) === "not_found" || errorCode(e) === "invalid_input")) {
          try {
            opened = await invokeCommand("open_book", { path: entry.file });
          } catch {
            failed += 1;
            continue;
          }
        } else {
          failed += 1;
          continue;
        }
      }
      if (opened.info.book !== entry.book && opened.locator) {
        // 不会发生（Rust 校验 locator.book），防御性处理：内容变了就不用旧位置。
        opened = { ...opened, locator: null };
      }
      // 只在 Rust 校验并返回原书的定位时恢复查询，回退到默认页时丢弃旧参数。
      if (opened.locator && entry.query !== undefined) {
        const url = pageUrl(opened.content_base, entryPath(opened.locator.path), opened.locator.fragment, entry.query);
        if (url) opened = { ...opened, url };
      }
      const tab = adoptOpened(opened, { newTab: true, activate: false, after: useTabs.getState().tabs.at(-1)?.id ?? null, highlight: false, home: entry.kind === "home" });
      restored += 1;
      if (i === saved.active) activeId = tab.id;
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
