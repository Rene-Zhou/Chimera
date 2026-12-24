import { invokeAgent, type AgentCommandError } from "../../../ipc/agent";
import { Evidence, ground } from "./evidence";
import { ipcFetch } from "./transport";
import type { AgentRuntime, Answer, Citation } from "./types";

/** 开始一次独立的流式问答。只有调用时才加载 SDK，取消无需等待确认框或 IPC 返回。 */
export const ask: AgentRuntime["ask"] = (input, handlers) => {
  const controller = new AbortController();
  const { signal } = controller;
  const provider = { ...input.provider };
  const scope = { ...input.scope };
  const issued: Citation[] = [];
  const answer: Answer = {
    text: "", steps: [], citations: [], requests: [], status: "complete", grounding: "uncited",
  };
  let frame: number | undefined;
  let finished = false;
  function publish() {
    frame = undefined;
    const incomplete = !finished || answer.status !== "complete";
    const snapshot = structuredClone({ ...answer, ...ground(answer.text, issued, incomplete) });
    if (!snapshot.citations.some(c => c.number === snapshot.suggested)) delete snapshot.suggested;
    try { handlers.onUpdate(snapshot); } catch { /* 界面卸载不影响 done。 */ }
    return snapshot;
  }
  function update() {
    if (!finished && frame === undefined) frame = requestAnimationFrame(publish);
  }

  function fail(error: AgentCommandError): never {
    answer.error = error.code;
    throw error;
  }

  async function start() {
    if (typeof ReadableStream !== "function" || typeof TransformStream !== "function"
        || typeof TextDecoderStream !== "function" || typeof TextDecoder !== "function") {
      answer.error = "content_unavailable";
      return;
    }
    await import("./compat");
    const { streamAnswer } = await import("./sdk");
    signal.throwIfAborted();
    const evidence = new Evidence(input.history);
    const books = new Set<string>();
    const context = [];
    for (const item of input.context) {
      const { book, locator } = item;
      const selection = item.kind === "selection";
      // 选区也先通过 Rust 复核范围，不向模型传 Locator 中未选择的前后文。
      const page = await invokeAgent("agent_read", { request: {
        scope, book, path: locator.path, maxChars: selection ? 1 : 8000,
      } }).catch(fail);
      signal.throwIfAborted();
      books.add(book);
      context.push(evidence.context({
        source: "context", book, path: page.path, title: item.title,
        text: selection ? item.text ?? "" : page.text,
      }));
    }

    const fetch = ipcFetch(provider, async body => {
      signal.throwIfAborted();
      const request = evidence.outgoing(body, provider);
      if (request.fresh.length && handlers.confirm && !await handlers.confirm(structuredClone(request))) {
        answer.status = "declined";
        controller.abort();
      }
      signal.throwIfAborted();
      // 用户确认期间范围也可能撤销。每一轮都复核，包括无新片段以及只有上下文的请求。
      await invokeAgent("agent_scope_check", { scope, books: [...books] }).catch(fail);
      signal.throwIfAborted();
      answer.requests.push(request);
      update();
    }, (code, status) => {
      answer.error = code;
      if (status) answer.httpStatus = status;
    });
    await streamAnswer({ ...input, provider, scope }, context, fetch, signal, evidence,
      books, issued, answer, update);
  }

  const cancelled = new Promise<void>(resolve => {
    signal.addEventListener("abort", () => resolve(), { once: true });
  });
  const done = Promise.race([start(), cancelled]).catch(() => {
    answer.error ??= "stream_error";
  }).then(() => {
    finished = true;
    if (frame !== undefined) cancelAnimationFrame(frame);
    if (signal.aborted || answer.error === "cancelled") {
      if (answer.status !== "declined") answer.status = "cancelled";
      delete answer.error;
      delete answer.httpStatus;
    } else if (answer.error) answer.status = "error";
    for (const step of answer.steps) if (step.state === "running") step.state = "failed";
    return publish();
  });
  return { done, cancel: () => { if (!finished) controller.abort(); } };
};
