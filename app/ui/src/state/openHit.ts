/** 打开一条搜索命中、书签或索引目标：定位到这一处并高亮（C10）。 */
import type { Locator } from "../../../bridge/protocol";
import { openBookFile, openPage } from "./actions";
import i18n from "../i18n";
import { notify } from "./ui";
import { useLibrary } from "./library";
import { activeTab, useTabs } from "./tabs";
import { closeOverlay } from "../components/panelUtil";

// resolve_page_target 与离页位置采集都可能乱序完成。最后一次同标签点击取代尚未提交的定位。
const clicks = new Map<string, symbol>();

export async function openLocator(locator: Locator, opts: { newTab: boolean; highlight: boolean; query?: string | null; valid?: () => boolean }): Promise<void> {
  const { book: _book, ...page } = locator;
  const reveal = { locator: page, highlight: opts.highlight };
  const target = { path: locator.path, fragment: locator.fragment ?? null, query: opts.query ?? null, reveal, ...(opts.valid && { valid: opts.valid }) };
  const tab = activeTab();
  closeOverlay();
  if (tab && tab.bookId === locator.book) {
    if (opts.newTab || !opts.highlight) {
      await openPage(tab.id, { ...target, newTab: opts.newTab });
      return;
    }
    const click = Symbol();
    clicks.set(tab.id, click);
    const latest = () => clicks.get(tab.id) === click;
    try {
      await openPage(tab.id, { ...target, prepareHit: true, valid: () => latest() && (!opts.valid || opts.valid()) });
    } finally {
      if (latest()) clicks.delete(tab.id);
    }
    return;
  }
  // 另一本已打开的书：从它的标签 fork 一个新会话，在新标签中打开（凭证不复用）。
  const source = useTabs.getState().tabs.find((t) => t.bookId === locator.book && !t.closing);
  if (source) {
    await openPage(source.id, { ...target, newTab: true });
    return;
  }
  // 书库中的书：用户点击结果，由主界面打开。
  let book = useLibrary.getState().books.find((b) => b.book === locator.book);
  if (!book) {
    await useLibrary.getState().refresh();
    if (opts.valid && !opts.valid()) return;
    book = useLibrary.getState().books.find((b) => b.book === locator.book);
  }
  if (!book) {
    notify(i18n.t("errors.deepLinkMissing"));
    return;
  }
  await openBookFile(book.file, { locator, expectedBook: book.book, query: opts.query ?? null, ...(opts.valid && { valid: opts.valid }) });
}
