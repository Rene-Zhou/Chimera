/** 书库操作的次序以宿主登记完成为准。关闭会话不会撤销已经提交的登记。 */
import { beforeEach, describe, expect, it } from "vitest";
import type { Locator } from "../../../bridge/protocol";
import i18n from "../i18n";
import type { LibraryBook } from "../ipc/client";
import { restoreTabs, saveTabsNow, snapshotTabs } from "../reader/restore";
import { installIpc, type IpcMock } from "../test/ipc";
import { openBookFile, openLibraryBook } from "./actions";
import { useBooks } from "./books";
import { useLibrary } from "./library";
import { openLocator } from "./openHit";
import { registerReaderHooks } from "./readerHooks";
import { contextOf, useSearch, watchSearchContext } from "./search";
import { useSettings } from "./settings";
import { activeTab, useTabs } from "./tabs";
import { useUi } from "./ui";

const a = { book: "a".repeat(64), file: "/books/a.chm", title: "A", size: 1, mtime: 1, added_at: 1, last_opened_at: null };
const b = { ...a, book: "b".repeat(64), file: "/books/b.chm", title: "B" };
const alias = { ...a, file: "/books/sub/../a.chm" };
const moved = { ...a, file: "/moved/a.chm" };
const relocated = { ...a, file: "/third/a.chm" };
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
  it.each(["open", "restore", "search"])("从旧库别名 %s 时接纳宿主返回的规范文件路径", async source => {
    useLibrary.setState({ books: [alias, b] });
    stored.set(a.book, alias);
    ipc.handlers.open_book = args => {
      stored.set(a.book, a);
      return opened(a, (args as { locator?: Locator }).locator ?? null);
    };
    if (source === "open") expect(await openLibraryBook(alias)).toBe(true);
    else if (source === "restore") expect(await restoreTabs()).toBe(1);
    else {
      const ran = contextOf({ scope: { type: "library" }, query: "fourth", exact: false, limit: 200 }, null);
      const off = watchSearchContext();
      try {
        useSearch.setState({ ran, selected: "fourth" });
        await openLocator(hit, { ...options, valid: () => useSearch.getState().selected === "fourth" });
      } finally {
        off();
        useSearch.setState({ ran: null, selected: null });
      }
    }
    expect(calls("open_book")).toEqual([{ path: alias.file, expectedBook: a.book, ...(source !== "open" && { locator: hit }) }]);
    expect(activeTab()).toMatchObject({ bookId: a.book, session: "new" });
    expect(snapshotTabs().tabs[0]?.file).toBe(a.file);
    expect(calls("close_session")).toEqual([]);
  });

  it.each(["remove", "relocate", "canonical"])("规范路径响应到达前先刷新书库：%s", async change => {
    useLibrary.setState({ books: [alias, b] });
    ipc.handlers.open_book = async () => {
      if (change === "remove") stored.delete(a.book);
      else if (change === "relocate") stored.set(a.book, moved);
      await useLibrary.getState().refresh();
      return opened(a);
    };
    const accepted = change === "canonical";
    expect(await openLibraryBook(alias)).toBe(accepted);
    expect(useLibrary.getState().books.find(x => x.book === a.book)?.file).toBe(stored.get(a.book)?.file);
    expect(calls("close_session")).toEqual(accepted ? [] : [{ session: "new" }]);
    expect(activeTab()?.session).toBe(accepted ? "new" : undefined);
  });

  it("规范化路径仍提交登记，但不采纳已失效的搜索选择", async () => {
    useLibrary.setState({ books: [alias, b] });
    let selected = true;
    ipc.handlers.open_book = () => {
      selected = false;
      return opened(a, hit);
    };
    await openLocator(hit, { ...options, valid: () => selected });
    expect(useLibrary.getState().books.find(x => x.book === a.book)?.file).toBe(a.file);
    expect(calls("close_session")).toEqual([{ session: "new" }]);
    expect(activeTab()).toBeNull();
  });

  it.each([
    ["open", "remove"], ["open", "relocate"], ["add", "remove"], ["add", "relocate"],
  ])("移出后从 Q %s，末次 %s 与刷新都失败时仍保留 Q 的登记和错误", async (source, next) => {
    const slow = gate();
    const lib = useLibrary.getState();
    ipc.handlers.library_remove = async () => {
      await slow.wait;
      if (stored.get(a.book) !== a) throw { code: "storage" };
      stored.delete(a.book);
    };
    ipc.handlers.open_book = () => { stored.set(a.book, moved); return opened(moved); };
    ipc.handlers.library_add = args => {
      if ((args as { path: string }).path !== moved.file) throw { code: "invalid_input" };
      stored.set(a.book, moved);
      return moved;
    };
    const first = lib.remove(a.book);
    const middle = source === "open" ? openBookFile(moved.file) : lib.pick();
    await lib.refresh();
    ipc.handlers.pick_book = () => relocated.file;
    const last = next === "remove" ? lib.remove(a.book) : lib.pick(a.book);
    await lib.refresh();
    ipc.handlers.library_list = () => { throw { code: "storage" }; };
    slow.release();
    await Promise.all([first, middle, last]);
    expect(calls("library_remove")).toHaveLength(next === "remove" ? 2 : 1);
    expect(calls("library_add")).toEqual([
      ...(source === "add" ? [{ path: moved.file }] : []),
      ...(next === "relocate" ? [{ path: relocated.file, expectedBook: a.book }] : []),
    ]);
    expect(calls("close_session")).toEqual(source === "open" ? [{ session: "new" }] : []);
    expect(useUi.getState().toast).toBeNull();
    expect(activeTab()).toBeNull();
    expect(useLibrary.getState().books.find(x => x.book === a.book)?.file).toBe(moved.file);
    expect(useLibrary.getState().issue).toEqual({ book: a.book, text: i18n.t(next === "remove" ? "library.removeFailed" : "library.wrongBook") });
    expect(stored.get(a.book)).toBe(moved);
    expect(stored.get(b.book)).toBe(b);
  });

  it.each([
    ["open", "成功"], ["open", "失败"], ["add", "成功"], ["add", "失败"], ["open", "换回原路径"],
  ])("从 Q %s 后重定位 R 返回 not_found，刷新%s时只提示仍适用的错误", async (source, refresh) => {
    const started = gate();
    const slow = gate();
    const lib = useLibrary.getState();
    const register = async () => {
      started.release();
      await slow.wait;
      stored.set(a.book, moved);
      return moved;
    };
    let fileAtWrite: string | undefined;
    ipc.handlers.open_book = async () => opened(await register());
    ipc.handlers.library_add = args => {
      if (!(args as { expectedBook?: string }).expectedBook) return register();
      fileAtWrite = useLibrary.getState().books.find(x => x.book === a.book)?.file;
      // R 写入时已登记 Q。若随后又换回原路径，R 的错误也已过期。
      if (refresh === "换回原路径") stored.set(a.book, a);
      throw { code: "not_found" };
    };
    const pending = source === "open" ? openBookFile(moved.file) : lib.pick();
    await started.wait;
    ipc.handlers.pick_book = () => relocated.file;
    const change = lib.pick(a.book);
    await lib.refresh();
    if (refresh === "失败") ipc.handlers.library_list = () => { throw { code: "storage" }; };
    slow.release();
    await Promise.all([pending, change]);

    expect(calls("library_add")).toEqual([
      ...(source === "add" ? [{ path: moved.file }] : []),
      { path: relocated.file, expectedBook: a.book },
    ]);
    expect(fileAtWrite).toBe(moved.file);
    expect(calls("close_session")).toEqual(source === "open" ? [{ session: "new" }] : []);
    expect(activeTab()).toBeNull();
    const expected = refresh === "换回原路径" ? a : moved;
    expect(stored.get(a.book)).toBe(expected);
    const state = useLibrary.getState();
    expect(state.status).toBe(refresh === "失败" ? "error" : "ready");
    expect(state.books.find(x => x.book === a.book)?.file).toBe(expected.file);
    expect(state.issue).toEqual(expected === moved ? { book: a.book, text: i18n.t("library.addFailed") } : null);
  });

  it("按 ID 打开已写库，响应前刷新确认换址，旧会话不覆盖新路径", async () => {
    const started = gate();
    const slow = gate();
    ipc.handlers.open_book = async () => { started.release(); await slow.wait; return opened(a); };
    const opening = openLibraryBook(a);
    await started.wait;
    stored.set(a.book, moved);
    await useLibrary.getState().refresh();
    slow.release();
    expect(await opening).toBe(false);
    expect(calls("close_session")).toEqual([{ session: "new" }]);
    expect(useLibrary.getState().books).toContainEqual(moved);
    expect(activeTab()).toBeNull();
  });

  it("移出后添加 Q 失败，不能按旧行再次移出或恢复隐藏书", async () => {
    const slow = gate();
    const lib = useLibrary.getState();
    ipc.handlers.library_remove = async () => { await slow.wait; stored.delete(a.book); };
    ipc.handlers.library_add = () => { throw { code: "io" }; };
    const first = lib.remove(a.book);
    const adding = lib.pick();
    await lib.refresh();
    const last = lib.remove(a.book);
    slow.release();
    await Promise.all([first, adding, last]);
    expect(calls("library_add")).toEqual([{ path: moved.file }]);
    expect(calls("library_remove")).toEqual([{ book: a.book }]);
    expect(useLibrary.getState().issue?.text).toBe(i18n.t("library.addFailed"));
    await lib.refresh();
    expect(useLibrary.getState().books).toEqual([b]);
    expect(await restoreTabs()).toBe(0);
    expect(calls("open_book")).toEqual([]);
  });

  it.each(["open", "add"].flatMap(source => ["remove", "relocate"].map(next => ({ source, next }))))(
    "未登记路径上的 $source 在宿主写库前被 $next 取代，最后只提交一次新操作", async ({ source, next }) => {
      const started = gate();
      const slow = gate();
      const writes: string[] = [];
      const register = async () => {
        started.release();
        await slow.wait;
        stored.set(a.book, moved);
        writes.push(moved.file);
        return moved;
      };
      ipc.handlers.open_book = async () => opened(await register());
      ipc.handlers.library_add = args => {
        if (!(args as { expectedBook?: string }).expectedBook) return register();
        stored.set(a.book, relocated);
        writes.push(relocated.file);
        return relocated;
      };
      ipc.handlers.library_remove = () => { stored.delete(a.book); writes.push("remove"); };
      const lib = useLibrary.getState();
      const pending = source === "open" ? openBookFile(moved.file) : lib.pick();
      await started.wait;
      ipc.handlers.pick_book = () => relocated.file;
      const change = next === "remove" ? lib.remove(a.book) : lib.pick(a.book);
      await lib.refresh();
      slow.release();
      await Promise.all([pending, change]);
      await lib.refresh();
      expect(writes).toEqual([moved.file, next === "remove" ? "remove" : relocated.file]);
      expect(stored.get(a.book)).toEqual(next === "remove" ? undefined : relocated);
      expect(stored.get(b.book)).toEqual(b);
      expect(calls("close_session")).toEqual(source === "open" ? [{ session: "new" }] : []);
      expect(activeTab()).toBeNull();
      ipc.handlers.open_book = () => opened(relocated, hit, "restart");
      expect(await restoreTabs()).toBe(next === "remove" ? 0 : 1);
      expect(snapshotTabs().tabs.map(t => t.file)).toEqual(next === "remove" ? [] : [relocated.file]);
    },
  );

  it("未知路径写入失败也放行已经排队的移出", async () => {
    const started = gate();
    const slow = gate();
    ipc.handlers.open_book = async () => { started.release(); await slow.wait; throw { code: "io" }; };
    const opening = openBookFile(moved.file);
    await started.wait;
    const removal = useLibrary.getState().remove(a.book);
    slow.release();
    expect(await opening).toBe(false);
    expect(await removal).toBe(true);
    expect(calls("library_remove")).toEqual([{ book: a.book }]);
    expect(stored.has(a.book)).toBe(false);
  });

  it.each(["remove", "relocate"])("旧请求已登记 Q，后续 %s 失败时以宿主实际路径为准", async next => {
    const started = gate();
    const slow = gate();
    ipc.handlers.open_book = async () => {
      started.release();
      await slow.wait;
      stored.set(a.book, moved);
      return opened(moved);
    };
    ipc.handlers.pick_book = () => relocated.file;
    ipc.handlers.library_add = () => { throw { code: "invalid_input" }; };
    ipc.handlers.library_remove = () => { throw { code: "storage" }; };
    const lib = useLibrary.getState();
    const opening = openBookFile(moved.file);
    await started.wait;
    const change = next === "remove" ? lib.remove(a.book) : lib.pick(a.book);
    await lib.refresh();
    slow.release();
    await Promise.all([opening, change]);
    expect(useLibrary.getState().books).toContainEqual(moved);
    expect(useLibrary.getState().issue?.book).toBe(a.book);
    expect(calls("close_session")).toEqual([{ session: "new" }]);
    expect(calls("library_remove")).toHaveLength(next === "remove" ? 1 : 0);
  });

  it("旧路径上的文件已经换成 B，移出 A 不撤销 B 的打开", async () => {
    const started = gate();
    const slow = gate();
    const replacement = { ...b, file: a.file };
    ipc.handlers.open_book = async () => {
      started.release();
      await slow.wait;
      stored.delete(a.book);
      stored.set(b.book, replacement);
      return opened(replacement);
    };
    const pending = openBookFile(a.file);
    await started.wait;
    const removal = useLibrary.getState().remove(a.book);
    slow.release();
    expect(await pending).toBe(true);
    await removal;
    expect(activeTab()?.bookId).toBe(b.book);
    expect(calls("close_session")).toEqual([]);
    expect(snapshotTabs().tabs.map(t => t.book)).toEqual([b.book]);
    expect([...stored.values()]).toEqual([replacement]);
  });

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

  it.each(["add", "open"])("移出未完成时从新路径显式 %s，移出提交后才发出唯一一次登记", async next => {
    const started = gate();
    const slow = gate();
    const writes: string[] = [];
    ipc.handlers.library_remove = async () => {
      started.release();
      await slow.wait;
      stored.delete(a.book);
      writes.push("remove");
    };
    ipc.handlers.library_add = () => { stored.set(a.book, moved); writes.push("add"); return moved; };
    ipc.handlers.open_book = () => { stored.set(a.book, moved); writes.push("open"); return opened(moved); };
    const removal = useLibrary.getState().remove(a.book);
    await started.wait;
    const adding = next === "add" ? useLibrary.getState().pick() : openBookFile(moved.file);
    await useLibrary.getState().refresh();
    slow.release();
    await Promise.all([removal, adding]);
    await useLibrary.getState().refresh();
    expect(stored.get(a.book)).toEqual(moved);
    expect(useLibrary.getState().books).toContainEqual(moved);
    expect(calls("library_remove")).toHaveLength(1);
    expect(writes).toEqual(["remove", next]);
    expect(calls("library_add")).toEqual(next === "add" ? [{ path: moved.file }] : []);
    expect(calls("open_book")).toEqual(next === "open" ? [{ path: moved.file }] : []);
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

describe("书库刷新与重启快照", () => {
  it("启动列表失败时保留原快照；再次读取成功后只按最新身份恢复可见书", async () => {
    const saved = { active: 1, tabs: [a, b].map(({ book, file }) => ({ book, file, kind: "page" as const, locator: null })) };
    useSettings.setState({ loaded: true, sessionTabs: saved });
    useLibrary.setState({ books: [], status: "error" });
    stored.delete(a.book);
    const list = ipc.handlers.library_list!;
    ipc.handlers.library_list = () => { throw { code: "storage" }; };
    expect(await restoreTabs()).toBe(0);
    saveTabsNow();
    expect(useSettings.getState().sessionTabs).toEqual(saved);
    ipc.handlers.library_list = list;
    ipc.handlers.open_book = () => opened(b);
    expect(await restoreTabs()).toBe(1);
    expect(calls("open_book")).toEqual([{ path: b.file, expectedBook: b.book }]);
    expect(snapshotTabs().tabs.map(t => t.book)).toEqual([b.book]);
  });

  it.each(["late", "failure", "out-of-order"])("打开新书 B 随后移出 A，列表 %s 时也只恢复 B", async mode => {
    stored.delete(b.book);
    useLibrary.setState({ books: [a] });
    await openLibraryBook(a);
    const fresh = { ...b, size: 421, mtime: 23, last_opened_at: 42 };
    ipc.handlers.open_book = () => { stored.set(b.book, fresh); return opened(fresh, null, "reading"); };
    const slow = gate();
    const list = ipc.handlers.library_list!;
    ipc.handlers.library_list = async () => {
      const snapshot = list({});
      await slow.wait;
      if (mode === "failure") throw { code: "storage" };
      return snapshot;
    };
    // 拿到打开时实际发出的那一次后台刷新，精确等到它完成。
    const refresh = useLibrary.getState().refresh;
    let reading: Promise<boolean> | undefined;
    useLibrary.setState({ refresh() {
      useLibrary.setState({ refresh });
      return reading = refresh();
    } });
    await openBookFile(b.file);
    const initial = snapshotTabs();
    await useLibrary.getState().remove(a.book);
    const saved = snapshotTabs();
    ipc.handlers.library_list = list;
    if (mode === "out-of-order") {
      stored.set(b.book, { ...fresh, last_opened_at: 43 });
      await useLibrary.getState().refresh();
    }
    slow.release();
    expect(reading).toBeDefined();
    await reading;
    expect(initial.tabs.map(t => t.book)).toEqual([a.book, b.book]);
    expect(saved).toEqual({ active: 0, tabs: [{ book: b.book, file: b.file, kind: "page", locator: null }] });
    expect(snapshotTabs()).toEqual(saved);
    expect(useLibrary.getState().books.map(x => x.book)).toEqual([b.book]);
    if (mode !== "failure") expect(useLibrary.getState().books).toEqual([...stored.values()]);
    useTabs.setState({ tabs: [], activeId: null });
    useBooks.setState({ sessions: {}, data: {} });
    useLibrary.setState({ books: [], status: "idle" });
    useSettings.setState({ sessionTabs: saved });
    await useLibrary.getState().refresh();
    expect(await restoreTabs()).toBe(1);
    expect(calls("open_book").at(-1)).toEqual({ path: b.file, expectedBook: b.book });
    expect(activeTab()?.bookId).toBe(b.book);
    expect(stored.has(a.book)).toBe(false);
  });

  it("同路径替换后列表失败，旧列表不能用仍在阅读的 A 挤掉 B", async () => {
    stored.delete(b.book);
    useLibrary.setState({ books: [a] });
    await openLibraryBook(a);
    const slow = gate();
    ipc.handlers.library_list = async () => { await slow.wait; return { books: [a] }; };
    const stale = useLibrary.getState().refresh();
    const replacement = { ...b, file: a.file };
    ipc.handlers.open_book = () => { stored = new Map([[b.book, replacement]]); return opened(replacement, null, "replacement"); };
    ipc.handlers.library_list = () => { throw { code: "storage" }; };
    await openBookFile(a.file);
    slow.release();
    await stale;
    expect(useTabs.getState().tabs.map(t => t.bookId)).toEqual([a.book, b.book]);
    expect(useLibrary.getState().books.map(x => x.book)).toEqual([b.book]);
    expect(snapshotTabs().tabs.map(t => [t.book, t.file])).toEqual([[b.book, a.file]]);
  });

  it("A 已完成登记但仍在读取位置，同路径换成 B 后旧会话不抢回前台", async () => {
    const started = gate();
    const slow = gate();
    const off = registerReaderHooks({ resolveOpenLocator: async book => {
      if (book === a.book) { started.release(); await slow.wait; }
      return null;
    } });
    try {
      const first = openBookFile(a.file);
      await started.wait;
      const replacement = { ...b, file: a.file };
      ipc.handlers.open_book = () => {
        stored = new Map([[b.book, replacement]]);
        return opened(replacement, null, "replacement");
      };
      expect(await openBookFile(a.file)).toBe(true);
      slow.release();
      expect(await first).toBe(false);
      expect(activeTab()?.bookId).toBe(b.book);
      expect(snapshotTabs().tabs.map(t => t.book)).toEqual([b.book]);
      expect(calls("close_session")).toEqual([{ session: "new" }]);
    } finally { off(); }
  });
});

describe("精确目标与文件可用性", () => {
  it.each(["open", "restore", "hit"])("宿主拒绝过期的 %s，先核对最新书库，不重试、不标坏新路径", async source => {
    ipc.handlers.open_book = () => { stored.set(a.book, relocated); throw { code: "not_found" }; };
    if (source === "open") expect(await openLibraryBook(a)).toBe(false);
    else if (source === "restore") expect(await restoreTabs()).toBe(0);
    else await openLocator(hit, options);
    expect(calls("open_book")).toEqual([{ path: a.file, expectedBook: a.book, ...(source !== "open" && { locator: hit }) }]);
    expect(useLibrary.getState().books).toContainEqual(relocated);
    expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
    expect(useUi.getState().notice).toBeNull();
  });

  it("宿主在恢复前已隐藏 A，旧快照不触发默认页重试", async () => {
    ipc.handlers.open_book = () => { stored.delete(a.book); throw { code: "not_found" }; };
    expect(await restoreTabs()).toBe(0);
    expect(calls("open_book")).toEqual([{ path: a.file, expectedBook: a.book, locator: hit }]);
    expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
    expect(useLibrary.getState().books).toEqual([b]);
    expect(useUi.getState().notice).toBeNull();
  });

  it("not_found 后列表也失败，不用旧路径推断书不可用或回退", async () => {
    ipc.handlers.open_book = () => { throw { code: "not_found" }; };
    ipc.handlers.library_list = () => { throw { code: "storage" }; };
    expect(await restoreTabs()).toBe(0);
    expect(calls("open_book")).toEqual([{ path: a.file, expectedBook: a.book, locator: hit }]);
    expect(useLibrary.getState().unavailable.has(a.book)).toBe(false);
    expect(useLibrary.getState().status).toBe("error");
  });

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
