/** 最近页面与书签保存书页上报的标题之前去除会话凭证。 */
import { beforeEach, describe, expect, it } from "vitest";
import { installIpc, type IpcMock } from "../test/ipc";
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
