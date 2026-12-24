/** 最近页面与书签保存书页上报的标题之前去除会话凭证。 */
import { beforeEach, describe, expect, it } from "vitest";
import { installIpc, type IpcMock } from "../test/ipc";
import { recordPosition } from "./actions";
import { addBookmark } from "./bookmarkActions";
import { useBookmarks } from "./bookmarks";
import { treeFrom, useBooks, type OpenSession } from "./books";
import { pageOfTab } from "./recent";
import { makeTab, useTabs, type Tab } from "./tabs";

const A = "a".repeat(64);
const SESSION = "Synthetic-session_".padEnd(43, "0"), TOKEN = "Synthetic-credential_".padEnd(43, "0");
const page = (title: string): Tab => ({ ...makeTab({ kind: "page", session: SESSION, bookId: A, title }), ready: true, path: "/dir/a.htm", docUrl: `https://chm.test/${A}/${TOKEN}/dir/a.htm` });
const toc = () => useBooks.getState().setData(A, "toc", { status: "ready", value: treeFrom({ schema_version: 1, book: A, nodes: [{ id: 0, parent_id: null, title: "目录标题", path: "/dir/a.htm", fragment: null, href: null, query: null, image_number: null }] }) });
let ipc: IpcMock;

beforeEach(() => {
  useBooks.setState({ sessions: { [SESSION]: { session: SESSION, bookId: A, contentBase: `https://chm.test/${A}/${TOKEN}/` } as unknown as OpenSession }, data: {} });
  useBookmarks.setState(useBookmarks.getInitialState());
  ipc = installIpc({ bookmarks_list: () => [], bookmark_add: () => 1 });
});

const recent = async (title: string) => pageOfTab(page(title), 1)?.title;
const bookmark = async (title: string) => {
  const tab = page(title);
  useTabs.setState({ tabs: [tab], activeId: tab.id });
  await addBookmark();
  return (ipc.calls.filter((c) => c.command === "bookmark_add").at(-1)?.args as { title: string } | undefined)?.title;
};

describe.each([["最近页面", recent], ["书签", bookmark]] as const)("%s的标题", (_, save) => {
  it("普通标题不变", async () => {
    expect(await save(" 普通  标题 ")).toBe(" 普通  标题 ");
  });
  it("去除凭证，保留其余文字", async () => {
    expect(await save(`标题 ${TOKEN}`)).toBe("标题");
    expect(await save(`${SESSION} 标题`)).toBe("标题");
  });
  it("清除后为空时退回文件名或目录标题", async () => {
    expect(await save(TOKEN)).toBe("a.htm");
    toc();
    expect(await save(TOKEN)).toBe("目录标题");
  });
});

it("书页上报的位置进入状态前去除凭证，普通锚点与引文不变", () => {
  const tab = page("标题");
  useTabs.setState({ tabs: [tab], activeId: tab.id });
  const position = () => useTabs.getState().tabs[0]?.position;
  recordPosition(tab.id, { path: "/dir/a.htm", fragment: "s1", quote: { exact: "正文" }, progress: 0.5 });
  expect(position()).toEqual({ book: A, path: "/dir/a.htm", fragment: "s1", quote: { exact: "正文" }, progress: 0.5 });
  recordPosition(tab.id, { path: "/dir/a.htm", fragment: TOKEN, css: `#${TOKEN}`, quote: { exact: `正文 ${TOKEN}` }, progress: 0.6 });
  expect(JSON.stringify(position())).not.toContain(TOKEN);
  expect(position()).toMatchObject({ path: "/dir/a.htm", progress: 0.6 });
});

it("含凭证的页面不进入最近页面", () => {
  expect(pageOfTab({ ...page("标题"), path: `/${TOKEN}.htm` }, 1)).toBeNull();
});
