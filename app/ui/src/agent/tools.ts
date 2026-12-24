import { tool } from "ai";
import { z } from "zod";
import { invokeAgent, type AgentScope } from "../../../ipc/agent";
import { invokeCommand } from "../../../ipc/commands";
import type { AskHandlers, Citation, SentExcerpt, ToolStep } from "./types";
import type { Evidence } from "./evidence";

const book = z.string().min(1).max(64);
const page = { book, path: z.string().startsWith("/").max(4096) };
const offset = z.int().nonnegative().optional();

async function search(scope: AgentScope, query: string, signal: AbortSignal) {
  const job = await invokeCommand("search_start", { request: { scope, query, exact: false, limit: 8 } });
  const cancel = () => { void invokeCommand("search_cancel", { job }).catch(() => {}); };
  signal.addEventListener("abort", cancel, { once: true });
  try {
    if (signal.aborted) cancel();
    for (;;) {
      signal.throwIfAborted();
      const result = await invokeCommand("search_status", { job });
      if (result.state === "finished") {
        const excerpts: SentExcerpt[] = [];
        for (const group of result.result.groups) {
          for (const { book, path, title, snippet } of group.hits) {
            excerpts.push({ source: "search", book, path, title, text: snippet.text });
            if (excerpts.length === 8) return excerpts;
          }
        }
        return excerpts;
      }
      if (result.state !== "running") throw Error();
      await new Promise(resolve => setTimeout(resolve, 100));
    }
  } finally {
    signal.removeEventListener("abort", cancel);
  }
}

/** 范围来自界面。只有通过本次受限查询发现的书才能作为后续工具的目标。 */
export function bookTools(
  scope: AgentScope, signal: AbortSignal, evidence: Evidence, books: Set<string>,
  issued: Citation[], steps: ToolStep[], update: () => void, open: AskHandlers["open"],
) {
  const readPages = new Set<string>();
  let opened = false;

  async function run(
    name: ToolStep["tool"], label: string, execute: (step: ToolStep) => Promise<string>,
  ) {
    signal.throwIfAborted();
    if (evidence.exhausted) return "";
    const step: ToolStep = { id: crypto.randomUUID(), tool: name, state: "running", label };
    steps.push(step);
    update();
    try {
      const result = await execute(step);
      step.state = "done";
      return result;
    } catch {
      step.state = "failed";
      return evidence.tool({ error: "unavailable" });
    } finally {
      update();
    }
  }

  return {
    search: tool({
      description: "在限定范围搜索关键词，返回至多八页及其 book 和 path。",
      inputSchema: z.strictObject({ query: z.string().trim().min(1).max(512) }),
      execute: ({ query }) => run("search", query, async step => {
        const hits = await search(scope, query, signal);
        for (const hit of hits) books.add(hit.book);
        step.count = hits.length;
        return evidence.tool(hits, hits);
      }),
    }),
    read: tool({
      description: "读取正文。offset 为 Unicode 字符偏移，可用 next_offset 续读（续读时省略 fragment）。",
      inputSchema: z.strictObject({
        ...page, fragment: z.string().max(4096).optional(), offset,
        maxChars: z.int().min(1).max(8000).optional(),
      }),
      execute: ({ book, path, fragment, offset, maxChars }) => run("read", path, async () => {
        if (!books.has(book)) throw Error();
        const result = await invokeAgent("agent_read", { request: {
          scope, book, path, offset: offset ?? 0, maxChars: maxChars ?? 4000,
          ...(fragment ? { fragment } : {}),
        } });
        const { title, text, next_offset } = result;
        const excerpt: SentExcerpt = { source: "read", book, path: result.path, title, text };
        readPages.add(JSON.stringify([book, result.path]));
        return evidence.tool({ ...excerpt, offset: result.offset, next_offset }, [excerpt]);
      }),
    }),
    toc: tool({
      description: "查询目录，根节点深度为 1。可用 keyword 过滤标题。",
      inputSchema: z.strictObject({ book, depth: z.int().min(1).max(10).optional(), keyword: z.string().max(256).optional() }),
      execute: ({ book, depth, keyword }) => run("toc", keyword || book, async () => {
        if (!books.has(book)) throw Error();
        const { nodes } = await invokeAgent("agent_toc", { scope, book });
        const levels = new Map<number, number>();
        const entries = [];
        const excerpts: SentExcerpt[] = [];
        for (const { id, parent_id, title, path, fragment } of nodes) {
          const level = parent_id === null ? 1 : (levels.get(parent_id) ?? Infinity) + 1;
          levels.set(id, level);
          if (level > (depth ?? 3) || (keyword && !title.toLowerCase().includes(keyword.toLowerCase()))) continue;
          entries.push({ level, path, fragment, title });
          excerpts.push({ source: "toc", book, path: path ?? "", title, text: title });
          if (entries.length === 80) break;
        }
        return evidence.tool({ book, entries }, excerpts);
      }),
    }),
    cite: tool({
      description: "仅对已 read 的页面签发编号。exact 必须是 1–500 字的逐字原文，near 是整页字符偏移。",
      inputSchema: z.strictObject({ ...page, exact: z.string().min(1).max(1000), near: offset }),
      execute: ({ book, path, exact, near }) => run("cite", path, async () => {
        if (!readPages.has(JSON.stringify([book, path])) || Array.from(exact).length > 500) throw Error();
        const citation = await invokeAgent("agent_cite", { request: {
          scope, book, path, exact, ...(near === undefined ? {} : { near }),
        } });
        const number = issued.push({ ...citation, number: issued.length + 1 });
        return evidence.tool({ number });
      }),
    }),
    open: tool({
      description: "仅在用户明确要求打开时，用 cite 签发的编号打开原文。每次提问至多一次。",
      inputSchema: z.strictObject({ number: z.int().positive() }),
      execute: ({ number }) => run("open", `[^${number}]`, async () => {
        const citation = issued[number - 1];
        if (opened || !citation) throw Error();
        opened = true;
        await open(citation.locator);
        return evidence.tool({ opened: true });
      }),
    }),
  };
}
