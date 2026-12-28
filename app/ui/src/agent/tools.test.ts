import { afterEach, expect, it, vi } from "vitest";
import expected from "../../../../fixtures/chm-src/cross-book-b/expected.json";
import type { AgentScope } from "../../../ipc/agent";
import { Evidence } from "./evidence";
import { bookTools } from "./tools";
import type { Answer } from "./types";

const { q: query, expect_paths: paths } = expected.search[0]!;
const options = { toolCallId: "call", messages: [], context: {} };
const library = { type: "library" } as const;

// 每卷复用 A 层样本的匹配页。模拟宿主按书返回排名，含旧版的每书八页上限。
function group(id: number, count: number) {
  const book = id.toString(16).padStart(64, "0");
  const hits = Array.from({ length: count }, (_, rank) => ({
    book, path: `/${Math.floor(rank / paths.length)}${paths[rank % paths.length]}`,
    title: expected.system.title, snippet: { text: query }, score: id * 100 - rank,
  }));
  return { book, hits, total_pages: count };
}

afterEach(() => { vi.unstubAllGlobals(); });

async function search(groups: ReturnType<typeof group>[], scope: AgentScope = library) {
  const invoke = vi.fn().mockResolvedValueOnce("job").mockResolvedValueOnce({
    state: "finished", result: { schema_version: 1, groups, unavailable_books: [] },
  });
  vi.stubGlobal("window", { chimeraInvoke: invoke });
  const books = new Set<string>();
  const answer: Answer = {
    text: "", steps: [], citations: [], requests: [], status: "complete", grounding: "uncited",
  };
  const evidence = new Evidence([], []);
  const tools = bookTools(scope, new AbortController().signal, evidence, books, [], answer, () => {});
  const output = await tools.search.execute!({ query }, options);
  expect(invoke).toHaveBeenNthCalledWith(1, "search_start", { request: { scope, query, exact: false, limit: 8 } });
  expect(invoke).toHaveBeenNthCalledWith(2, "agent_search_status", { scope, job: "job" });
  const data = JSON.parse(String(output).slice(`<${evidence.tag}>`.length, -`</${evidence.tag}>`.length));
  return { data, tools, books, invoke, step: answer.steps[0] };
}

it("全库检索逐轮选页，跳过空书和已取完的书，允许继续查后一本书的正文和目录", async () => {
  const first = group(3, 8);
  const last = group(1, 2);
  const short = group(4, 1);
  const { data, books, tools, invoke, step } = await search([first, group(2, 0), short, last]);
  const page = ({ hits }: typeof first, rank: number) => {
    const { book, path } = hits[rank]!;
    return { book, path };
  };
  expect(data).toMatchObject([
    page(first, 0), page(short, 0), page(last, 0), page(first, 1),
    page(last, 1), page(first, 2), page(first, 3), page(first, 4),
  ]);
  expect(step).toMatchObject({ state: "done", count: 8 });
  expect([...books]).toEqual([first.book, short.book, last.book]);

  const { book, path } = page(last, 0);
  const title = expected.system.title;
  invoke.mockResolvedValueOnce({ path, title, text: query, offset: 0, next_offset: null })
    .mockResolvedValueOnce({ nodes: [{ id: 0, parent_id: null, title, path }] });
  expect(await tools.read.execute!({ book, path }, options)).toContain('"source":"read"');
  expect(await tools.toc.execute!({ book }, options)).toContain(title);
  expect(invoke).toHaveBeenCalledWith("agent_read", { request: { scope: library, book, path, offset: 0, maxChars: 4000 } });
  expect(invoke).toHaveBeenCalledWith("agent_toc", { scope: library, book });
});

it("九本书有匹配时按宿主顺序只选前八本，第九本无权读取或查目录", async () => {
  const groups = Array.from({ length: 9 }, (_, i) => group(9 - i, 2));
  const { data, books, invoke, tools } = await search(groups);
  const selected = groups.slice(0, 8).map(({ book }) => book);
  expect(data).toMatchObject(selected.map(book => ({ book })));
  expect([...books]).toEqual(selected);
  const { book, path } = groups[8]!.hits[0]!;
  expect(await tools.read.execute!({ book, path }, options)).toContain("unavailable");
  expect(await tools.toc.execute!({ book }, options)).toContain("unavailable");
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("单书检索保持原顺序和会话范围", async () => {
  const single = group(1, 8);
  const { data } = await search([single], { type: "session", session: "session" });
  expect(data).toMatchObject(single.hits.map(({ book, path }) => ({ book, path })));
});

it("没有匹配时返回空数组，不增加授权", async () => {
  const { data, books, step } = await search([group(1, 0)]);
  expect(data).toEqual([]);
  expect(books.size).toBe(0);
  expect(step?.count).toBe(0);
});

it("超出字符预算时整组命中均不授权", async () => {
  const large = group(1, 1);
  large.hits[0]!.snippet.text = query.repeat(15_000);
  const { data, books, step } = await search([large, group(2, 1)]);
  expect(data).toEqual({ error: "character_limit" });
  expect(books.size).toBe(0);
  expect(step?.count).toBe(0);
});

it("字符预算连错误消息都放不下时不登记检索来源", () => {
  const evidence = new Evidence([], []);
  const { book, path, title } = group(1, 1).hits[0]!;
  const hit = { source: "search" as const, book, path, title, text: query };
  const included = vi.fn();
  expect(evidence.tool([{ ...hit, text: "x".repeat(59_700) }])).toContain(book);
  expect(evidence.tool([hit], included)).toBe("");
  expect(included).not.toHaveBeenCalled();
});
