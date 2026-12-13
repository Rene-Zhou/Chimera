/**
 * 目录同步（C8）：激活标签的当前页（路径与锚点）在目录树中高亮；设置 `toc.autoReveal` 打开时
 * 同时展开祖先并把该行滚动到可见（不抢滚动：block nearest），关闭时只高亮。
 *
 * 触发：激活标签的书、路径、锚点或就绪状态变化，目录加载完成，以及开关从关到开。
 * 当前项按条目身份判断：路径与目录项完全一致（不折叠大小写），有锚点时优先取同锚点的目录项。
 */
import { documentQuery, entryPath } from "../lib/paths";
import { nodeForPath, type TreeModel } from "../lib/sitemap";
import { tocModel, useBooks } from "../state/books";
import { useSettings } from "../state/settings";
import { activeTab, useTabs, type Tab } from "../state/tabs";
import { revealTocNode, setTocCurrent } from "../state/toc";

/**
 * 目录中与页面对应的节点：按条目身份判断——目录项路径（条目原文）与页面路径完全一致，不折叠大小写。
 * 页面路径是 Locator 写法（`%23` / `%25` 转义），先还原为条目路径（{@link entryPath}）。
 * 有锚点时优先同锚点的项，否则取该页的第一项。
 */
export function tocNodeFor(model: TreeModel, path: string, fragment: string | null, query?: string | null): number | null {
  return nodeForPath(model, entryPath(path), fragment, query);
}

/** 位置落在具体标题上时，使用 ready 的标题锚点。不同标签的 nth-of-type 无法比较先后，不能凭序号猜测。 */
export function currentFragment(tab: Tab): string | null {
  const pos = tab.position;
  if (!pos || pos.book !== tab.bookId || pos.path !== tab.path) return tab.fragment;
  if (pos.fragment) return pos.fragment;
  if (pos.css) {
    const heading = tab.headings.find(({ locator }) => locator.path === pos.path && locator.css === pos.css);
    if (heading?.locator.fragment) return heading.locator.fragment;
  } else if (pos.progress === 0) return null;
  return tab.fragment;
}

let lastKey = "";

/** 按激活标签同步一次。`force` 为 true 时即使状态未变也重新定位。 */
export function syncToc(force = false) {
  const tab = activeTab();
  if (!tab || tab.kind !== "page" || !tab.ready || !tab.path) {
    lastKey = "";
    return;
  }
  const model = tocModel(tab.bookId);
  if (!model) return;
  const auto = useSettings.getState().autoReveal;
  const fragment = currentFragment(tab);
  const query = documentQuery(tab.docUrl);
  const key = JSON.stringify([tab.id, tab.bookId, tab.path, query, fragment, auto]);
  if (!force && key === lastKey) return;
  lastKey = key;
  const node = tocNodeFor(model, tab.path, fragment, query);
  setTocCurrent(tab.bookId, node);
  if (node !== null && auto) revealTocNode(tab.bookId, node, false, false);
}

/** 订阅标签、目录与开关的变化，返回注销函数。 */
export function watchTocSync(): () => void {
  const offTabs = useTabs.subscribe((s, prev) => {
    if (s.activeId !== prev.activeId || s.tabs !== prev.tabs) syncToc();
  });
  const offBooks = useBooks.subscribe((s, prev) => {
    if (s.data !== prev.data) syncToc();
  });
  const offSettings = useSettings.subscribe((s, prev) => {
    if (s.autoReveal !== prev.autoReveal) syncToc(true);
  });
  syncToc(true);
  return () => {
    offTabs();
    offBooks();
    offSettings();
  };
}
