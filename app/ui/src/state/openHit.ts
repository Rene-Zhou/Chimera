/** 打开一条搜索命中、书签或索引目标：定位到这一处并高亮（C10）。 */
import type { Locator } from "../../../bridge/protocol";
import { openBookFile, openPage } from "./actions";
import { useBooks } from "./books";
import { useLibrary } from "./library";
import { activeTab, makeTab, useTabs } from "./tabs";
import { pageUrl } from "../lib/paths";
import { closeOverlay } from "../components/panelUtil";

export async function openLocator(locator: Locator, opts: { newTab: boolean; highlight: boolean }): Promise<void> {
  const { book: _book, ...page } = locator;
  const reveal = { locator: page, highlight: opts.highlight };
  const tab = activeTab();
  closeOverlay();
  if (tab && tab.bookId === locator.book) {
    await openPage(tab.id, { path: locator.path, fragment: locator.fragment ?? null, reveal, newTab: opts.newTab });
    return;
  }
  // 另一本已打开的书：在它的会话中新开标签。
  const session = Object.values(useBooks.getState().sessions).find((s) => s.bookId === locator.book);
  if (session) {
    const url = pageUrl(session.contentBase, locator.path, locator.fragment ?? null);
    if (!url) return;
    const created = makeTab({
      kind: "page",
      session: session.session,
      bookId: session.bookId,
      title: session.info.title,
      url,
      nav: 1,
      path: locator.path,
      fragment: locator.fragment ?? null,
      pendingReveal: { path: locator.path, locator: page, highlight: opts.highlight },
    });
    useTabs.getState().add(created);
    return;
  }
  // 书库中的书：用户点击结果，由主界面打开。
  let book = useLibrary.getState().books.find((b) => b.book === locator.book);
  if (!book) {
    await useLibrary.getState().refresh();
    book = useLibrary.getState().books.find((b) => b.book === locator.book);
  }
  if (book) await openBookFile(book.file, locator);
}

