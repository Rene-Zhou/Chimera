/** 添加 / 移除当前页书签（⌘D、页面工具栏书签按钮、命令面板）。 */
import i18n from "../i18n";
import { bookmarkForPath, useBookmarks } from "./bookmarks";
import { connectionFor } from "./actions";
import { activeTab, useTabs } from "./tabs";
import { toast } from "./ui";

export async function toggleBookmark(): Promise<void> {
  const tab = activeTab();
  if (!tab || tab.kind !== "page" || !tab.path) return;
  const store = useBookmarks.getState();
  await store.load(tab.bookId);
  const existing = bookmarkForPath(useBookmarks.getState().byBook[tab.bookId], tab.path);
  if (existing) {
    if (await store.remove(existing.id, tab.bookId)) toast(i18n.t("bookmarks.removed"));
    return;
  }
  // 书签存当前阅读位置（C9）；书页未上报时用页面路径。
  const conn = connectionFor(tab.id);
  const fresh = conn?.isReady ? await conn.requestPosition(200) : null;
  const latest = useTabs.getState().tabs.find((t) => t.id === tab.id) ?? tab;
  const position = fresh ? { ...fresh, book: tab.bookId } : latest.position;
  const locator = position && position.path.toLowerCase() === tab.path.toLowerCase() ? { ...position, path: tab.path } : { book: tab.bookId, path: tab.path };
  if ((await store.add(locator, latest.title || tab.path)) !== null) toast(i18n.t("bookmarks.added"));
}
