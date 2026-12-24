import { invokeAgent, type AgentCommandError } from "../../../ipc/agent";
import { Evidence, ground, historyCandidates } from "./evidence";
import { ipcFetch } from "./transport";
import type { AgentRuntime, Answer, Citation } from "./types";

/** 开始一次独立的流式问答。只有调用时才加载 SDK，取消无需等待确认框或 IPC 返回。 */
export const ask: AgentRuntime["ask"] = (input, handlers) => {
  const controller = new AbortController();
  const { signal } = controller;
  const provider = { ...input.provider };
  const scope = { ...input.scope };
  const issued: Citation[] = [];
  // 历史来源参与每次发送复核，但不扩大工具可直接读取的书目。
  const books = new Set<string>();
  let historyBooks = new Set<string>();
  const sources = () => [...new Set([...historyBooks, ...books])];
  const answer: Answer = {
    text: "", steps: [], citations: [], requests: [], status: "complete", grounding: "uncited",
  };
  let frame: number | undefined;
  let finished = false;
  function publish() {
    frame = undefined;
    const incomplete = !finished || answer.status !== "complete";
    const snapshot = structuredClone({ ...answer, sources: sources(), ...ground(answer.text, issued, incomplete) });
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
    const candidates = historyCandidates(input.history);
    const { grant, allowed } = await invokeAgent("agent_grant_open", { scope, books: candidates.books, epoch: input.epoch }).catch(fail);
    signal.throwIfAborted();
    const evidence = new Evidence(candidates.turns, allowed);
    historyBooks = evidence.history.books;
    await import("./compat");
    const { streamAnswer } = await import("./sdk");
    signal.throwIfAborted();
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
        source: "context", book, path: page.path, title: page.title,
        text: selection ? item.text ?? "" : page.text,
      }));
    }

    const fetch = ipcFetch(provider, body => {
      const request = evidence.outgoing(body, provider);
      const allBooks = sources();
      return {
        async authorize(required) {
          signal.throwIfAborted();
          await invokeAgent("agent_scope_check", { scope, books: allBooks }).catch(fail);
          signal.throwIfAborted();
          if (!required && !request.fresh.length) return { grant, books: allBooks, confirmation: "none_new" };
          const confirmation = await handlers.confirm(structuredClone(request), required);
          signal.throwIfAborted();
          if (confirmation === "confirmed" || (!required && confirmation === "not_required")) {
            return { grant, books: allBooks, confirmation };
          }
          answer.status = "declined";
          controller.abort();
          throw signal.reason;
        },
        record(started) {
          if (started) evidence.markSent(request);
          answer.requests.push(started ? request : { ...request, uncertain: true });
          update();
        },
      };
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
