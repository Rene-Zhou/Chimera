/** 当前页书签：⌘D 与页面工具栏按钮切换；书签面板的加号只添加。 */
import i18n from "../i18n";
import { bookmarkForPath, useBookmarks } from "./bookmarks";
import { connectionFor, recordPosition } from "./actions";
import { activeTab, tabById } from "./tabs";
import { toast } from "./ui";

/** 当前页已有的书签（先等在途的列表加载完成）。 */
async function existing(bookId: string, path: string) {
  await useBookmarks.getState().load(bookId);
  return bookmarkForPath(useBookmarks.getState().byBook[bookId], path);
}

/** 只添加：当前页已有书签时什么也不做。 */
export async function addBookmark(): Promise<void> {
  const tab = activeTab();
  if (!tab || tab.kind !== "page" || !tab.path) return;
  if (await existing(tab.bookId, tab.path)) return;
  // 书签存当前阅读位置（C9）；书页未上报时用页面路径。
  const conn = connectionFor(tab.id);
  const fresh = conn?.isReady ? await conn.requestPosition(200) : null;
  if (fresh) recordPosition(tab.id, fresh);
  const latest = tabById(tab.id) ?? tab;
  if (!latest.path || latest.path !== tab.path) return;
  const position = latest.position;
  const locator = position && position.path === tab.path ? position : { book: tab.bookId, path: tab.path };
  if ((await useBookmarks.getState().add(locator, latest.title || tab.path)) !== null) toast(i18n.t("bookmarks.added"));
}

/** 切换：已有书签时移除，否则添加。 */
export async function toggleBookmark(): Promise<void> {
  const tab = activeTab();
  if (!tab || tab.kind !== "page" || !tab.path) return;
  const found = await existing(tab.bookId, tab.path);
  if (found) {
    if (await useBookmarks.getState().remove(found.id, tab.bookId)) toast(i18n.t("bookmarks.removed"));
    return;
  }
  await addBookmark();
}
