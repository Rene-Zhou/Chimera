import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useBooks } from "../state/books";
import { useLibrary } from "../state/library";
import { resetRecent, useRecent } from "../state/recent";
import { flushSettings, MAX_SAVED_TABS, useSettings, type SavedTabs } from "../state/settings";
import { makeTab, useTabs } from "../state/tabs";
import { installIpc, type IpcMock } from "../test/ipc";
import { flushPositions, rememberPosition, savedPosition } from "./positions";
import { canSaveTabs, restoreTabs, saveTabsNow, snapshotTabs, suspendTabRestoreForTest, watchTabsForRestore } from "./restore";

const books = ["a", "b", "c"].map(name => ({ title: name, book: name.repeat(64), file: "/" + name + ".chm" }));
function page({ book, title }: typeof books[number]) {
  return makeTab({
    title, bookId: book, session: title, kind: "page", ready: true, path: "/p.htm",
    position: { book, path: "/p.htm", progress: 0.4 },
  });
}
const a = page(books[0]!);
const b = page(books[1]!);

let ipc: IpcMock;
let off: () => void;
let initial: SavedTabs;
const writes = () => ipc.calls.filter(c => c.command === "settings_merge")
  .map(c => (c.args as { patch: { "session.tabs"?: SavedTabs } }).patch["session.tabs"])
  .filter((s): s is SavedTabs => !!s);

function gate() {
  let release!: () => void;
  const wait = new Promise<void>(resolve => { release = resolve; });
  return { wait, release };
}

beforeEach(async () => {
  vi.useFakeTimers();
  ipc = installIpc({ settings_merge: () => null, library_list: () => ({ books }), book_toc: () => ({ nodes: [] }) });
  useLibrary.setState({ books, status: "ready" });
  useBooks.setState({ sessions: {}, data: {} });
  useTabs.setState({ tabs: [a, b], activeId: b.id });
  initial = snapshotTabs();
  useSettings.setState({ sessionTabs: initial, loaded: true });
  await restoreTabs();
  off = watchTabsForRestore();
});

afterEach(async () => {
  off();
  await flushSettings();
  vi.useRealTimers();
});

it("两个就绪标签从第二个切回第一个，无 pagehide、未推进计时器就发出含最新位置的合并", () => {
  useTabs.getState().update(b.id, { position: { ...b.position!, progress: 0.75 } });
  useTabs.getState().activate(a.id);
  expect(writes()).toEqual([snapshotTabs()]);
  expect(useSettings.getState().sessionTabs).toMatchObject({ active: 0, tabs: [{}, { locator: { progress: 0.75 } }] });
});

it("设置写入未返回时，切换不等待无关设置", async () => {
  const slow = gate();
  const selection = gate();
  ipc.handlers.settings_merge = () => writes().length ? selection.wait : slow.wait;
  useSettings.getState().set("zoom", 120);
  let done = false;
  const saving = flushSettings().then(() => { done = true; });
  try {
    useTabs.getState().activate(a.id);
    expect(writes()).toEqual([snapshotTabs()]);
    slow.release();
    await vi.advanceTimersByTimeAsync(0);
    expect(done).toBe(false);
  } finally {
    slow.release();
    selection.release();
    await saving;
  }
});

it("同一本书快速切换，继续阅读取最新位置且旧写入不能晚到覆盖", async () => {
  const slow = gate();
  const committed: unknown[] = [];
  ipc.handlers.position_set = async args => {
    if (args && (args as { locator: unknown }).locator === a.position) await slow.wait;
    committed.push(args);
  };
  const latest = { ...a.position!, progress: 0.82 };
  rememberPosition(a.position!);
  const first = flushPositions();
  rememberPosition(latest);
  const second = flushPositions();
  try {
    expect(await savedPosition(a.bookId)).toEqual(latest);
  } finally {
    slow.release();
    await Promise.all([first, second]);
  }
  expect(committed).toEqual([{ locator: a.position }, { locator: latest }]);
});

it("旧位置快照写入中快速切换，本轮只追加最新选择，防抖到期也不回滚", async () => {
  const slow = gate();
  ipc.handlers.settings_merge = () => slow.wait;
  useTabs.getState().update(a.id, { position: { ...a.position!, progress: 0.7 } });
  await vi.advanceTimersByTimeAsync(1200);
  try {
    expect(writes().map(s => s.active)).toEqual([1]);
    for (const id of [a.id, b.id, a.id]) useTabs.getState().activate(id);
    expect(useSettings.getState().sessionTabs?.active).toBe(0);
    expect(writes()).toHaveLength(1);
    await Promise.resolve();
    expect(writes().map(s => s.active)).toEqual([1, 0]);
  } finally {
    slow.release();
  }
  await vi.advanceTimersByTimeAsync(0);
  expect(writes().map(s => s.active)).toEqual([1, 0]);
  await vi.advanceTimersByTimeAsync(2000);
  expect(writes()).toHaveLength(2);
});

it("切回第二个标签后即使第一笔尚未返回，退出前宿主也已收到最终选择", async () => {
  const slow = gate();
  ipc.handlers.settings_merge = () => writes().length === 1 ? slow.wait : null;
  useTabs.getState().activate(a.id);
  useTabs.getState().activate(b.id);
  let done = false;
  try {
    // 模拟 WebView 在旧请求完成之前退出。既没有 pagehide，也没有计时器回调。
    await Promise.resolve();
    expect(writes().map(s => s.active)).toEqual([0, 1]);
    const saving = flushSettings().then(() => { done = true; });
    await vi.advanceTimersByTimeAsync(0);
    expect(done).toBe(false);
    slow.release();
    await saving;
  } finally {
    slow.release();
  }
  expect(writes().map(s => s.active)).toEqual([0, 1]);
});

it("滚动只在停止后合并一次位置快照，标题等变化不重复写库", async () => {
  for (let n = 1; n <= 10; n++) {
    useTabs.getState().update(b.id, { position: { ...b.position!, progress: n / 10 } });
    await vi.advanceTimersByTimeAsync(100);
  }
  expect(writes()).toHaveLength(0);
  await vi.advanceTimersByTimeAsync(1200);
  useTabs.getState().update(b.id, { title: "changed" });
  await vi.advanceTimersByTimeAsync(1200);
  expect(writes()).toEqual([snapshotTabs()]);
});

it("关闭采集期间即排除要关闭的标签，关闭全部时立即提交空列表", async () => {
  useTabs.getState().update(b.id, { closing: true });
  expect(writes()).toEqual([{ active: 0, tabs: [initial.tabs[0]] }]);
  useTabs.getState().remove(b.id);
  await vi.advanceTimersByTimeAsync(0);
  useTabs.getState().remove(a.id);
  expect(writes()).toEqual([{ active: 0, tabs: [initial.tabs[0]] }, { active: 0, tabs: [] }]);
});

it("移出书仍有打开的标签时，立即移出快照，切换到它也不再保存该书", async () => {
  ipc.handlers.library_remove = () => null;
  await useLibrary.getState().remove(a.bookId);
  useTabs.getState().activate(a.id);
  expect(writes()).toEqual([{ active: 0, tabs: [initial.tabs[1]] }]);
});

it.each([false, true])("恢复期间不写局部结果，并尊重用户主动选择 %s", async (choose) => {
  const { book, file } = books[2]!;
  const saved = { active: 0, tabs: [...initial.tabs, { book, file, kind: "page" as const, locator: page(books[2]!).position }] };
  off();
  useTabs.setState({ tabs: [], activeId: null });
  useSettings.setState({ sessionTabs: saved });
  off = watchTabsForRestore();
  const started = gate();
  const slow = gate();
  ipc.handlers.open_book = async args => {
    const { expectedBook, locator } = args as { expectedBook: string; locator: unknown };
    const info = books.find(book => book.book === expectedBook)!;
    if (info.book === books[2]!.book) { started.release(); await slow.wait; }
    const base = "chm://localhost/" + info.book + "/s/";
    return { info, session: info.title, content_base: base, url: base + "p.htm", locator };
  };
  const restoring = restoreTabs();
  await started.wait;
  try {
    saveTabsNow();
    await vi.advanceTimersByTimeAsync(2000);
    expect(writes()).toHaveLength(0);
    if (choose) {
      useTabs.getState().activate(useTabs.getState().tabs[1]!.id);
      expect(writes()).toEqual([{ ...saved, active: 1 }]);
    }
  } finally {
    slow.release();
    await restoring;
  }
  expect(useTabs.getState().activeId).toBe(useTabs.getState().tabs[choose ? 1 : 0]?.id);
  expect(writes()).toHaveLength(choose ? 1 : 0);
  if (!choose) useTabs.getState().activate(useTabs.getState().tabs[1]!.id);
  expect(writes().at(-1)?.tabs.slice(0, 2)).toEqual(initial.tabs);
});

it("超过恢复数量上限时仍保留用户最后选中的标签", () => {
  const tabs = Array.from({ length: MAX_SAVED_TABS + 1 }, (_, i) => ({ ...a, id: String(i) }));
  useTabs.setState({ tabs: [...tabs, b], activeId: b.id });
  const snap = snapshotTabs();
  expect(snap.tabs).toHaveLength(MAX_SAVED_TABS);
  expect(snap.tabs[snap.active]?.book).toBe(b.bookId);
});

it("仅预览书籍主页的会话不写入快照，活动项回落到最近真实阅读标签；合法后台 unviewed 标签保留；转真实阅读就绪即写", async () => {
  resetRecent();
  const c = makeTab({
    title: books[2]!.title,
    bookId: books[2]!.book,
    session: "preview-c",
    previewSession: "preview-c",
    kind: "page",
    ready: false,
    path: "/p.htm",
    position: { book: books[2]!.book, path: "/p.htm", progress: 0 },
  });
  // a 较晚真实激活，b 在 unviewed 中模拟恢复中的合法后台标签（非 previewSession）。
  useRecent.setState({ activated: { [a.id]: 5, [b.id]: 2, [c.id]: 9 }, unviewed: new Set([b.id, c.id]) });
  useTabs.getState().add(c);
  // 激活仅预览标签 c：快照只保留 a、b（不含 c），活动项回落到最近真实阅读的 a（下标 0）。
  expect(snapshotTabs().tabs.map(t => t.book)).toEqual([a.bookId, b.bookId]);
  expect(snapshotTabs().active).toBe(0);
  expect(writes().at(-1)?.tabs.map(t => t.book)).toEqual([a.bookId, b.bookId]);
  expect(writes().at(-1)?.active).toBe(0);
  await Promise.resolve();
  // 预览转真实阅读时若尚未就绪，等 ready=true 不经防抖立即提交快照。
  const beforePromote = writes().length;
  useTabs.getState().update(c.id, { previewSession: null });
  expect(writes()).toHaveLength(beforePromote);
  useTabs.getState().update(c.id, { ready: true });
  await Promise.resolve();
  expect(writes()).toHaveLength(beforePromote + 1);
  expect(writes().at(-1)?.tabs.map(t => t.book)).toEqual([a.bookId, b.bookId, c.bookId]);
  expect(writes().at(-1)?.active).toBe(2);
});

it("无真实历史时仅预览标签的快照为空", () => {
  const c = makeTab({
    title: books[2]!.title,
    bookId: books[2]!.book,
    session: "preview-only",
    previewSession: "preview-only",
    kind: "page",
    ready: true,
    path: "/p.htm",
  });
  useTabs.setState({ tabs: [c], activeId: c.id });
  expect(snapshotTabs()).toEqual({ tabs: [], active: 0 });
});

it("预检失败的主窗口既不恢复也不保存快照，关闭全部标签和退出都保留原快照", async () => {
  suspendTabRestoreForTest(true);
  try {
    useTabs.setState({ tabs: [], activeId: null });
    expect(await restoreTabs()).toBe(0);
    expect(useTabs.getState().tabs).toEqual([]);
    expect(canSaveTabs()).toBe(false);
    saveTabsNow();
    await vi.runAllTimersAsync();
    expect(writes()).toEqual([]);
    expect(ipc.calls.some(c => c.command === "open_book")).toBe(false);
    expect(useSettings.getState().sessionTabs).toEqual(initial);
  } finally {
    suspendTabRestoreForTest(false);
  }
});

it("待定锚点含会话凭证时只保存页面路径", () => {
  const token = "Synthetic-credential_".padEnd(43, "0");
  useBooks.setState({ sessions: { a: { contentBase: `https://chm.test/${a.bookId}/${token}/` } as never } });
  const plain = { position: null, fragment: "s1", pendingReveal: null };
  useTabs.getState().update(a.id, plain);
  expect(snapshotTabs().tabs[0]?.locator).toEqual({ book: a.bookId, path: "/p.htm", fragment: "s1" });
  useTabs.getState().update(a.id, { ...plain, fragment: token });
  expect(snapshotTabs().tabs[0]?.locator).toEqual({ book: a.bookId, path: "/p.htm" });
  useTabs.getState().update(a.id, { ...plain, path: `/${token}.htm` });
  expect(JSON.stringify(snapshotTabs())).not.toContain(token);
});
