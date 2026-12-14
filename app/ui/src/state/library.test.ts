/** 书库操作的次序以宿主登记完成为准。关闭会话不会撤销已经提交的登记。 */
import { beforeEach, describe, expect, it } from "vitest";
import type { Locator } from "../../../bridge/protocol";
import i18n from "../i18n";
import type { LibraryBook } from "../ipc/client";
import { restoreTabs, snapshotTabs } from "../reader/restore";
import { installIpc, type IpcMock } from "../test/ipc";
import { openBookFile, openLibraryBook } from "./actions";
import { useBooks } from "./books";
import { useLibrary } from "./library";
import { openLocator } from "./openHit";
import { registerReaderHooks } from "./readerHooks";
import { useSettings } from "./settings";
import { activeTab, useTabs } from "./tabs";
import { useUi } from "./ui";

const a = { book: "a".repeat(64), file: "/books/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: null };
const b = { ...a, book: "b".repeat(64), file: "/books/b.chm", title: "B" };
const moved = { ...a, file: "/moved/a.chm" };
const hit = { book: a.book, path: "/PAGE.htm", quote: { exact: "fourth" } };
const options = { newTab: false, highlight: true };

function gate() {
  let release!: () => void;
  const wait = new Promise<void>(resolve => { release = resolve; });
  return { wait, release };
}

function opened(info: LibraryBook, locator: Locator | null = null, session = "new") {
  const base = "chm://localhost/" + info.book + "/" + session + "/";
  return { info, session, content_base: base, url: base + (locator?.path ?? "/index.htm").slice(1), locator };
}

let ipc: IpcMock;
let stored: Map<string, LibraryBook>;
const calls = (command: string) => ipc.calls.filter(c => c.command === command).map(c => c.args);

beforeEach(() => {
  stored = new Map([a, b].map(book => [book.book, book]));
  useTabs.setState({ tabs: [], activeId: null });
  useBooks.setState({ sessions: {}, data: {} });
  useLibrary.setState({ books: [a, b], status: "ready", unavailable: new Set(), issue: null, picking: false });
  useUi.setState({ notice: null, toast: null });
  useSettings.setState({ sessionTabs: { active: 0, tabs: [{ book: a.book, file: a.file, kind: "page", locator: hit }] } });
  ipc = installIpc({
    open_book: args => opened(a, (args as { locator?: Locator }).locator ?? null),
    close_session: () => null,
    book_toc: () => ({ nodes: [] }),
    library_list: () => ({ books: [...stored.values()] }),
    library_remove: args => { stored.delete((args as { book: string }).book); },
    pick_book: () => moved.file,
    library_add: () => { stored.set(a.book, moved); return moved; },
  });
});

describe("按 BookId 协调书库写入", () => {
  it.each(["remove", "add", "open", "relocate"])("全库命中迟到写库，后续 %s 决定最终登记，其他书可并行", async next => {
    const started = gate();
    const slow = gate();
    ipc.handlers.open_book = async args => {
      if ((args as { path: string }).path === b.file) return opened(b, null, "other");
      if (!(args as { locator?: Locator }).locator) {
        stored.set(a.book, a);
        return opened(a, null, "again");
      }
      started.release();
      await slow.wait;
      stored.set(a.book, a);
      return opened(a, hit);
    };
    const pending = openLocator(hit, options);
    await started.wait;
    const lib = useLibrary.getState();
    const change = next === "relocate" ? lib.pick(a.book) : lib.remove(a.book);
    if (next === "add") {
      ipc.handlers.pick_book = () => a.file;
      ipc.handlers.library_add = () => { stored.set(a.book, a); return a; };
    }
    const again = next === "add" ? lib.pick() : next === "open" ? openBookFile(a.file) : null;
    expect(await openLibraryBook(b)).toBe(true);
    slow.release();
    await Promise.all([pending, change, again]);
    await lib.refresh();
    const expected = next === "remove" ? undefined : next === "relocate" ? moved : a;
    expect(stored.get(a.book)).toEqual(expected);
    expect(useLibrary.getState().books.find(x => x.book === a.book)).toEqual(expected);
    expect(calls("library_remove")).toHaveLength(next === "relocate" ? 0 : 1);
    expect(calls("close_session")).toEqual([{ session: "new" }]);
    expect(useTabs.getState().tabs.map(t => t.session).sort()).toEqual(next === "open" ? ["again", "other"] : ["other"]);
  });

  it.each(["relocate", "refresh"])("旧路径迟到的 io 不污染新路径或提示（%s）", async next => {
    const started = gate();
    const slow = gate();
    ipc.handlers.open_book = async () => {
      started.release();
      await slow.wait;
      throw { code: "io" };
    };
    const pending = openLibraryBook(a);
    await started.wait;
    if (next === "refresh") stored.set(a.book, moved);
    const changed = next === "relocate" ? useLibrary.getState().pick(a.book) : useLibrary.getState().refresh();
    await Promise.resolve();
    await Promise.resolve();
    slow.release();
    await Promise.all([changed, pending]);
    expect(useLibrary.getState().books).toContainEqual(moved);
    expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
    expect(useUi.getState().notice).toBeNull();
  });

  it("等待旧位置时移出并重加到原路径，过期请求不再打开", async () => {
    const started = gate();
    const slow = gate();
    const off = registerReaderHooks({ resolveOpenLocator: async () => { started.release(); await slow.wait; return hit; } });
    try {
      const pending = openLibraryBook(a);
      await started.wait;
      const removal = useLibrary.getState().remove(a.book);
      ipc.handlers.pick_book = () => a.file;
      ipc.handlers.library_add = () => { stored.set(a.book, a); return a; };
      const added = useLibrary.getState().pick();
      slow.release();
      await Promise.all([pending, removal, added]);
      expect(calls("open_book")).toEqual([]);
      expect(stored.get(a.book)).toEqual(a);
    } finally { off(); }
  });

  it("恢复位置失败回退前已移出，不再发出会重新登记的第二次打开", async () => {
    const started = gate();
    const slow = gate();
    ipc.handlers.open_book = async () => { started.release(); await slow.wait; throw { code: "not_found" }; };
    const restoring = restoreTabs();
    await started.wait;
    const removed = useLibrary.getState().remove(a.book);
    slow.release();
    await Promise.all([removed, restoring]);
    expect(calls("open_book")).toEqual([{ path: a.file, expectedBook: a.book, locator: hit }]);
    expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
    expect(useUi.getState().notice).toBeNull();
  });

  it("移出不关闭已有会话，快照和旧设置均不能恢复隐藏书", async () => {
    await openLibraryBook(a);
    await useLibrary.getState().remove(a.book);
    expect(activeTab()?.session).toBe("new");
    expect(calls("close_session")).toEqual([]);
    expect(snapshotTabs().tabs).toEqual([]);
    useTabs.setState({ tabs: [], activeId: null });
    expect(await restoreTabs()).toBe(0);
    expect(calls("open_book")).toHaveLength(1);
    expect(useUi.getState().notice).toBeNull();
  });

  it("恢复旧快照时绑定书库中重定位后的路径和原身份", async () => {
    await useLibrary.getState().pick(a.book);
    ipc.handlers.open_book = () => opened(moved, hit);
    expect(await restoreTabs()).toBe(1);
    expect(calls("open_book")).toEqual([{ path: moved.file, expectedBook: a.book, locator: hit }]);
    expect(snapshotTabs().tabs[0]?.file).toBe(moved.file);
  });

  it.each(["add", "open"])("移出未完成时从新路径显式 %s，按实际身份保留最后登记", async next => {
    const started = gate();
    const slow = gate();
    const registered = gate();
    ipc.handlers.library_remove = async () => {
      started.release();
      await slow.wait;
      stored.delete(a.book);
    };
    ipc.handlers.library_add = () => { stored.set(a.book, moved); registered.release(); return moved; };
    ipc.handlers.open_book = () => { stored.set(a.book, moved); registered.release(); return opened(moved); };
    const removal = useLibrary.getState().remove(a.book);
    await started.wait;
    const adding = next === "add" ? useLibrary.getState().pick() : openBookFile(moved.file);
    await registered.wait;
    slow.release();
    await Promise.all([removal, adding]);
    await useLibrary.getState().refresh();
    expect(stored.get(a.book)).toEqual(moved);
    expect(useLibrary.getState().books).toContainEqual(moved);
    expect(calls("library_remove")).toHaveLength(1);
    expect(calls("library_add").at(-1)).toEqual({ path: moved.file, expectedBook: a.book });
    expect(activeTab()?.bookId).toBe(next === "open" ? a.book : undefined);
  });

  it.each([moved.file, b.file])("按路径 %s 确认身份后读取位置期间移出实际书，释放在途会话", async file => {
    const started = gate();
    const slow = gate();
    const off = registerReaderHooks({ resolveOpenLocator: async () => { started.release(); await slow.wait; return hit; } });
    ipc.handlers.open_book = () => opened({ ...a, file });
    try {
      const opening = openBookFile(file);
      await started.wait;
      const removal = useLibrary.getState().remove(a.book);
      slow.release();
      await Promise.all([opening, removal]);
      expect(calls("resolve_page_target")).toEqual([]);
      expect(calls("close_session")).toEqual([{ session: "new" }]);
      expect(activeTab()).toBeNull();
      expect(stored.has(a.book)).toBe(false);
    } finally { off(); }
  });
});

describe("精确目标与文件可用性", () => {
  it.each(["not_found", "invalid_input", "content_unavailable"])("精确打开失败 %s 不回退、不标坏整书", async code => {
    ipc.handlers.open_book = () => { throw { code }; };
    await openLocator(hit, options);
    expect(calls("open_book")).toEqual([{ path: a.file, expectedBook: a.book, locator: hit }]);
    expect(activeTab()).toBeNull();
    expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
    expect(useUi.getState().notice?.text).toBe(i18n.t(code === "content_unavailable" ? "errors.open.content_unavailable" : "errors.page.default"));
  });

  it("平台不支持内容显示时，按书打开与恢复都保留可用状态", async () => {
    ipc.handlers.open_book = () => { throw { code: "content_unavailable" }; };
    expect(await openLibraryBook(a)).toBe(false);
    expect(await restoreTabs()).toBe(0);
    expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
  });

  it("采用宿主规范路径，保留原文引用与查询串", async () => {
    const canonical = { ...hit, path: "/Page.htm" };
    ipc.handlers.open_book = () => opened(a, canonical);
    await openLocator(hit, { ...options, query: "view=2" });
    expect(activeTab()).toMatchObject({ path: canonical.path, url: expect.stringMatching(/\/Page\.htm\?view=2$/),
      pendingReveal: { path: canonical.path, locator: { path: canonical.path, quote: hit.quote }, highlight: true } });
    expect(calls("close_session")).toEqual([]);
  });

  it.each(["not_found", "invalid_input", "absent"])("已有会话的精确位置失效（%s），保留当前页面且不派生新会话", async code => {
    await openLibraryBook(a);
    const first = activeTab();
    ipc.handlers.resolve_page_target = () => {
      if (code !== "absent") throw { code };
      return { path: hit.path, url: opened(a, hit).url, fragment: null, query: null, exists: false };
    };
    await openLocator(hit, { ...options, newTab: true });
    expect(activeTab()).toEqual(first);
    expect(calls("fork_session")).toHaveLength(0);
    expect(useUi.getState().notice?.text).toBe(i18n.t("errors.page.default"));
    expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
  });

  it.each([opened(b, hit), opened(a, { ...hit, book: b.book }), opened(a), opened(a, { ...hit, path: "/../bad" })])(
    "宿主返回错书、错误或缺失的定位时释放会话 %#", async result => {
      ipc.handlers.open_book = () => result;
      await openLocator(hit, options);
      expect(activeTab()).toBeNull();
      expect(calls("close_session")).toEqual([{ session: "new" }]);
      expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
    },
  );
});
