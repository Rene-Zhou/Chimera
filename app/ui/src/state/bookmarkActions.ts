/**
 * 当前页书签：⌘D 与页面工具栏按钮切换；书签面板的加号只添加。
 *
 * 每个操作在开始时固定来源（标签、会话、BookId、页面路径、导航代次），每个异步步骤之后重新核对：
 * 切换标签不改变来源。原标签关闭、换页或加载代次变化时作废，不会把书签加到（或删掉）别处。
 * 书签列表加载失败时提示并停止，不当作“没有书签”。
 */
import { documentQuery, isDocumentQuery, queryContainsSession } from "../lib/paths";
import i18n from "../i18n";
import { bookmarkForPage, useBookmarks } from "./bookmarks";
import { connectionFor, recordPosition } from "./actions";
import { savedTitle } from "./credentials";
import { activeTab, tabById, type Tab } from "./tabs";
import { notify, toast } from "./ui";

interface PageSource {
  tabId: string;
  session: string;
  bookId: string;
  path: string;
  query: string | null;
  nav: number;
  connection: ReturnType<typeof connectionFor>;
  generation: number | undefined;
}

function sourceOf(tab: Tab | null): PageSource | null {
  if (!tab || tab.closing || tab.kind !== "page" || !tab.ready || !tab.path || !tab.docUrl) return null;
  const query = documentQuery(tab.docUrl);
  if (query !== null && (!isDocumentQuery(query) || queryContainsSession(query, tab.session))) return null;
  const connection = connectionFor(tab.id);
  return { tabId: tab.id, session: tab.session, bookId: tab.bookId, path: tab.path, query, nav: tab.nav,
    connection, generation: connection?.currentGeneration };
}

/** 来源仍然有效：同一标签、同一会话与书、仍停在同一页（没有新的跨文档导航）。 */
function stillCurrent(src: PageSource): Tab | null {
  const tab = tabById(src.tabId);
  if (!tab || tab.closing || !tab.ready || tab.kind !== "page" || tab.session !== src.session || tab.bookId !== src.bookId || tab.nav !== src.nav || tab.path !== src.path || !tab.docUrl || documentQuery(tab.docUrl) !== src.query) return null;
  const connection = connectionFor(tab.id);
  if (connection !== src.connection || connection?.isClosed || connection?.currentGeneration !== src.generation) return null;
  return tab;
}

/** 当前页已有的书签（先等在途的列表加载完成）。加载失败时返回 "error"。 */
async function existing(src: PageSource) {
  const status = await useBookmarks.getState().load(src.bookId);
  if (status !== "ready") return "error" as const;
  return bookmarkForPage(useBookmarks.getState().byBook[src.bookId], src.bookId, src.path, src.query);
}

async function addFor(src: PageSource): Promise<void> {
  // 书签存当前阅读位置（C9）；书页未上报时用页面路径。
  const conn = connectionFor(src.tabId);
  const fresh = conn?.isReady ? await conn.requestPosition(200) : null;
  if (!stillCurrent(src)) return;
  if (fresh && fresh.path === src.path) recordPosition(src.tabId, fresh);
  const latest = stillCurrent(src);
  if (!latest) return;
  const position = latest.position;
  const locator = position && position.book === src.bookId && position.path === src.path ? position : { book: src.bookId, path: src.path };
  const id = await useBookmarks.getState().add(locator, savedTitle(latest) || src.path, src.query);
  if (!stillCurrent(src) || activeTab()?.id !== src.tabId) return;
  if (id !== null) toast(i18n.t("bookmarks.added"));
  else notify(i18n.t("bookmarks.addFailed"));
}

/** 只添加：当前页已有书签时什么也不做。 */
export async function addBookmark(): Promise<void> {
  const src = sourceOf(activeTab());
  if (!src) return;
  const found = await existing(src);
  if (!stillCurrent(src)) return;
  if (found === "error") {
    notify(i18n.t("bookmarks.error"));
    return;
  }
  if (found) return;
  await addFor(src);
}

/** 切换：已有书签时移除，否则添加。 */
export async function toggleBookmark(): Promise<void> {
  const src = sourceOf(activeTab());
  if (!src) return;
  const found = await existing(src);
  if (!stillCurrent(src)) return;
  if (found === "error") {
    notify(i18n.t("bookmarks.error"));
    return;
  }
  if (found) {
    if (await useBookmarks.getState().remove(found.id, src.bookId) && stillCurrent(src) && activeTab()?.id === src.tabId) toast(i18n.t("bookmarks.removed"));
    return;
  }
  await addFor(src);
}
