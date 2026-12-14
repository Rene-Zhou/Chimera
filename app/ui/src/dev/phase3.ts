/** 由 tools/desktop-walkthrough/phase3.py 构建和启动。只操作脚本复制的 A 层样本。 */
import type { Locator, PageLocator } from "../../../bridge/protocol";
import { FrameConnection } from "../bridge/connection";
import { errorCode, invokeCommand, type BookSearchHits } from "../ipc/client";
import { flushPositions } from "../reader/positions";
import { saveTabsNow } from "../reader/restore";
import { closeV1Import, useV1Import } from "../reader/v1Import";
import { connectionFor } from "../state/actions";
import { tocModel } from "../state/books";
import { showLeft } from "../state/layout";
import { libraryFile, useLibrary } from "../state/library";
import { registerReaderHooks } from "../state/readerHooks";
import { useSearch, type SearchScope } from "../state/search";
import { flushSettings, parseSettings } from "../state/settings";
import { activeTab, useTabs } from "../state/tabs";
import { until } from "./walkthrough";

const STATUS = "dev.phase3.status";
const NOISE = "/noise.htm";
const report = (status: string) => invokeCommand("settings_merge", { patch: { [STATUS]: status } });
const books = async () => (await invokeCommand("library_list")).books;

function check(ok: unknown, message: string): asserts ok {
  if (!ok) throw new Error(message);
}

async function rejected(action: () => Promise<unknown>, name: string) {
  const before = await books();
  const code = await action().then(() => "accepted", errorCode);
  check(code === "invalid_input", name + " " + code);
  check(JSON.stringify(await books()) === JSON.stringify(before), name + " 改动了书库");
}

async function search(query: string, scope: SearchScope, subtree: number | null = null) {
  showLeft("search");
  useSearch.getState().set({ query, scope, subtree });
  const result = await until("搜索 " + query, () => {
    const s = useSearch.getState();
    if (s.ran?.query !== query || s.ran.scope !== scope || s.ran.chapterNode !== subtree) return null;
    check(s.status !== "error", "搜索失败 " + s.error);
    return s.status === "done" && s.report;
  });
  check(!result.unavailable_books.length, "合成书不可检索");
  return result.groups;
}

function pages(groups: BookSearchHits[], book: string, expected: string[]) {
  const group = groups.find(g => g.book === book);
  check(group && group.total_pages === expected.length, "命中页总数错误");
  check(group.hits.every(h => h.book === book && h.locator.book === book), "命中串书");
  check(group.hits.map(h => h.path).sort().join() === expected.slice().sort().join(), "命中页集合错误");
  return group.hits;
}

// 两次都从别页（或无标签）跳入，直接观察阅读器交给新文档的定位和对应标签的真实回执。
async function jump(book: string, n: 4 | 20) {
  const groups = await search("灯", n === 4 ? "library" : "book");
  const hit = pages(groups, book, ["/beacon.htm", "/lamp.htm", NOISE]).find(h => h.path === NOISE);
  check(hit && hit.matches_total === 22 && hit.matches.length === 20, "22 处命中应展示 20 处");
  const match = hit.matches[n - 1]!;
  const quote = match.locator.quote;
  check(match.locator.book === book && match.locator.path === NOISE && quote?.exact === "灯"
    && quote.prefix?.endsWith(String(n).padStart(2, "0")), "第 " + n + " 处 Locator 错误");
  const more = await until("展开逐处命中", () => document.querySelector<HTMLButtonElement>(".hit-page button.hit-more"));
  const page = more.closest(".hit-page")!;
  check(page.querySelectorAll("button.match").length === 3, "展开前应显示 3 处");
  more.click();
  const button = await until("逐处命中按钮", () => {
    const buttons = page.querySelectorAll<HTMLButtonElement>("button.match");
    return buttons.length === 20 && buttons[n - 1];
  });
  const isTarget = (locator: PageLocator) => locator.path === NOISE && locator.quote?.prefix === quote.prefix
    && locator.quote?.exact === quote.exact && locator.quote?.suffix === quote.suffix;
  let target: string | undefined;
  let request: number | undefined;
  let sent = false;
  let resolved: boolean | undefined;
  const off = useTabs.subscribe(() => {
    const tab = activeTab();
    const pending = tab?.pendingReveal;
    if (tab?.bookId === book && pending?.highlight && isTarget(pending.locator)) target = tab.id;
  });
  const unhook = registerReaderHooks({
    onReady(tab, payload, revealSent) {
      if (tab.id === target && payload.path === NOISE) sent = revealSent;
    },
    onRevealResult(tab, result) {
      if (sent && tab.id === target && tab.path === NOISE && result.requestId === request) {
        resolved = result.found && result.resolvedBy === "quote";
      }
    },
  });
  // onReady 只报告是否发送。走查期间旁听真实发送，按请求号匹配回执，不另发定位请求。
  const send = FrameConnection.prototype.send;
  try {
    FrameConnection.prototype.send = function (message) {
      const ok = send.call(this, message);
      if (ok && request === undefined && target && this === connectionFor(target)
        && message.type === "reveal" && message.payload.highlight && isTarget(message.payload.locator)) {
        request = message.payload.requestId;
      }
      return ok;
    };
    button.click();
    await until("第 " + n + " 处引用定位", () => resolved !== undefined && activeTab()?.id === target && activeTab()?.ready);
    check(resolved && request !== undefined, "第 " + n + " 处未按引用定位");
    return { locator: match.locator, request };
  } finally {
    FrameConnection.prototype.send = send;
    off();
    unhook();
  }
}

async function subtreeSearch(book: string) {
  const model = await until("目录", () => tocModel(book));
  check(model.nodes[1]?.title === "Beacon" && model.nodes[3]?.title === "Logbook"
    && model.nodes[4]?.path === model.nodes[1]?.path, "样本目录与预期不符");
  const first = await search("航标", "chapter", 1);
  pages(first, book, ["/beacon.htm", "/sos.htm"]);
  (await until("子树选择器", () => document.querySelector<HTMLButtonElement>("button.subtree"))).click();
  (await until("Logbook", () => document.querySelector<HTMLElement>('#scope-list [title="Signal Station › Logbook"]'))).click();
  await until("选择子树", () => useSearch.getState().subtree === 3);
  const second = await search("航标", "chapter", 3);
  pages(second, book, ["/log.htm", "/beacon.htm", "/lamp.htm"]);
  const row = await until("Logbook 命中", () => [...document.querySelectorAll<HTMLButtonElement>(".hit-page > button.hit")]
    .find(b => b.querySelector(".t")?.textContent === "Logbook"));
  row.click();
  await until("Logbook 打开", () => activeTab()?.ready && activeTab()?.path === "/log.htm");
}

async function readingData(book: string) {
  const marks = await invokeCommand("bookmarks_list", { book });
  check(marks.length === 1 && marks[0]?.note === "phase3" && marks[0].locator.book === book
    && marks[0].locator.path === NOISE && marks[0].locator.quote?.prefix?.endsWith("20"), "书签丢失");
  const position = await invokeCommand("position_get", { book });
  check(position?.book === book && position.path === NOISE, "阅读位置丢失");
  check((await invokeCommand("toc_expansion_get", { book })).join() === "0,3", "目录状态丢失");
}

async function removeWithTab(locator: Locator, control: string) {
  const book = locator.book;
  await until("正文位置上报", () => activeTab()?.position?.path === NOISE);
  await flushPositions();
  await invokeCommand("bookmark_add", { locator, title: "20", note: "phase3" });
  await invokeCommand("toc_expansion_set", { book, ids: [0, 3] });
  await readingData(book);
  showLeft("library");
  const row = (file: string) => [...document.querySelectorAll<HTMLButtonElement>(".book-name")].find(b => b.title === file);
  (await until("打开对照书", () => row(libraryFile(control)!))).click();
  await until("对照书就绪", () => activeTab()?.bookId === control && activeTab()?.ready);
  saveTabsNow();
  await flushSettings();
  const before = parseSettings(await invokeCommand("settings_get")).sessionTabs;
  check(before?.tabs.length === 2 && before.tabs[0]?.book === book && before.tabs[1]?.book === control,
    "移出前应保存两个真实标签");
  const remove = await until("书库移出按钮", () => row(libraryFile(book)!)?.closest(".book")?.querySelector<HTMLButtonElement>("button.acts"));
  remove.click();
  await until("从书库移出", () => !libraryFile(book));
  check(useTabs.getState().tabs.some(t => t.bookId === book && t.ready), "移出关闭了原标签");
  check(await useLibrary.getState().refresh() && !libraryFile(book), "刷新复活了隐藏书");
  saveTabsNow();
  await flushSettings();
}

async function prepare(root: string) {
  await until("首次启动", () => useV1Import.getState().firstRun);
  closeV1Import();
  check(!(await books()).length && !useTabs.getState().tabs.length, "需要全新测试状态");
  await report("添加、异书拒绝、重定位");
  const original = await invokeCommand("library_add", { path: root + "/p3-search.chm" });
  const book = original.book;
  const other = { path: root + "/basic-utf8.chm", expectedBook: book };
  await rejected(() => invokeCommand("library_add", other), "library_add");
  await rejected(() => invokeCommand("open_book", other), "open_book");
  await rejected(() => invokeCommand("open_book", { path: original.file, expectedBook: book,
    locator: { book: "0".repeat(64), path: "/index.htm" } }), "locator.book");
  const path = root + "/copy.chm";
  const moved = await invokeCommand("library_add", { path, expectedBook: book });
  const saved = await books();
  check(original.last_opened_at === null && moved.book === book && moved.file === path
    && saved.length === 1 && saved[0]?.file === path && saved[0].book === book
    && saved[0].added_at === original.added_at && saved[0].last_opened_at === null, "重定位改变了书籍身份或时间");
  const control = await invokeCommand("library_add", { path: other.path });
  check(await useLibrary.getState().refresh() && !useTabs.getState().tabs.length, "添加不应打开标签");
  await report("无标签全库检索");
  const groups = await search("hilltop", "library");
  check(groups.length === 2 && useSearch.getState().ran?.session === null, "全库搜索范围错误");
  for (const id of [book, control.book]) pages(groups, id, ["/index.htm", "/beacon.htm"]);
  await until("两组结果", () => document.querySelectorAll(".sbook").length === 2);
  await report("第 4 处全库跳转");
  const first = await jump(book, 4);
  await report("Beacon 和 Logbook 子树");
  await subtreeSearch(book);
  await report("第 20 处书内跳转");
  const { locator, request } = await jump(book, 20);
  check(first.request !== request, "两处定位回执的请求号重复");
  await report("保存阅读数据、带标签移出");
  await removeWithTab(locator, control.book);
  await report("prepared");
}

async function restart(root: string) {
  await report("重启恢复可见标签");
  await until("恢复对照标签", () => activeTab()?.ready);
  const visible = await books();
  check(visible.length === 1 && visible[0]?.file === root + "/basic-utf8.chm"
    && activeTab()?.bookId === visible[0].book && useTabs.getState().tabs.length === 1, "隐藏书被恢复");
  const groups = await search("hilltop", "library");
  check(groups.length === 1, "隐藏书仍参与全库检索");
  pages(groups, visible[0].book, ["/index.htm", "/beacon.htm"]);
  await report("显式重加、检查阅读数据");
  const added = await invokeCommand("library_add", { path: root + "/copy.chm" });
  check(await useLibrary.getState().refresh() && useLibrary.getState().books.length === 2
    && libraryFile(added.book) === added.file && useTabs.getState().tabs.length === 1, "重新添加失败");
  await readingData(added.book);
  await report("passed");
}

/** 先验证宿主连接到了脚本创建的临时库，未通过时不发出任何测试写入。 */
export async function runPhase3(root: string) {
  if (window.chimeraMacWindow !== "main" || location.protocol !== "tauri:") return;
  const deadline = performance.now() + 30_000;
  while (performance.now() < deadline) {
    const raw = await invokeCommand("settings_get");
    if (raw["dev.phase3.guard"] === root) {
      try {
        if (raw[STATUS] === "prepared") await restart(root);
        else if (raw[STATUS] === undefined) await prepare(root);
        else throw new Error("重复执行");
      } catch (error) {
        await report("FAIL " + (error instanceof Error ? error.message : errorCode(error)));
      }
      return;
    }
    await new Promise(resolve => setTimeout(resolve, 50));
  }
}
