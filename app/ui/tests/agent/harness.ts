import type { AiFetchStart, Provider } from "../../../ipc/agent";
import type { AgentRun, Answer, OutgoingRequest, StoredMessage } from "../../src/agent/types";
import { attack, book, exact, path, target } from "./fixtures";

export type Mode = "normal" | "decline" | "early" | "poll" | "429" | "search" | "long" | "live" | "pending";
declare global {
  interface Window {
    live: (body: string) => Promise<string>;
    runAgent: typeof runAgent;
    violations: string[];
  }
}
window.violations = [];
window.addEventListener("securitypolicyviolation", e => window.violations.push(e.violatedDirective));
window.fetch = async () => { window.violations.push("fetch"); throw Error(); };
Reflect.deleteProperty(AbortSignal, "any");

async function runAgent(provider: Provider, streams: string[], mode: Mode, attach: boolean, history: StoredMessage[]) {
  const { ask } = await import("../../src/agent/runtime");
  const starts: AiFetchStart[] = [];
  const calls: string[] = [];
  const confirmed: OutgoingRequest[] = [];
  const updates: Answer[] = [];
  let run: AgentRun;
  let opened = 0;
  let data = new Uint8Array();
  let polling = false;
  const title = "火炬";
  const scope = { type: "session", session: "never-send-session" } as const;
  const cancel = () => { run.cancel(); run.cancel(); };
  Object.assign(window, {
    async chimeraInvoke(command: string, args: Record<string, any>) {
      calls.push(command);
      const request = args.request ?? args;
      if (command.startsWith("agent_") || command === "search_start") {
        if (JSON.stringify(request.scope) !== JSON.stringify(scope) || (request.book && request.book !== book)) {
          window.violations.push("scope");
          throw { code: "forbidden" };
        }
      }
      switch (command) {
        case "agent_read":
          return { ...target, title, offset: 0, next_offset: null, text: mode === "long"
            ? "书".repeat(8000) : exact + attack };
        case "agent_toc":
          return { book, nodes: [
            { id: 0, title, path, parent_id: null },
            { id: 1, title: "火炬隐藏", path, parent_id: 0 },
            { id: 2, title: "目录中未命中的节点", path, parent_id: null },
          ] };
        case "agent_cite":
          if (request.path !== path || !exact.includes(request.exact)) throw { code: "not_found" };
          return { locator: { ...target, quote: { exact: request.exact } }, title, section_path: [] };
        case "search_start": return "job";
        case "search_status":
          if (mode === "search") { cancel(); return { state: "running" }; }
          return { state: "finished", result: { groups: [
            { hits: [{ ...target, title, snippet: { text: "火炬📚" } }] },
          ] } };
        case "search_cancel": return null;
        case "ai_fetch_start": {
          starts.push(request);
          if (mode === "early") cancel();
          const response = mode === "live" ? await window.live(request.body)
            : mode === "429" ? '{"error":{"message":"SECRET"}}' : streams[starts.length - 1];
          data = new TextEncoder().encode(response);
          return { host: provider.host, status: mode === "429" ? 429 : 200,
            headers: { "content-type": mode === "429" ? "application/json" : "text/event-stream" } };
        }
        case "ai_fetch_cancel": return null;
        case "ai_fetch_poll": {
          if (polling) window.violations.push("concurrent poll");
          polling = true;
          if (mode === "poll") cancel();
          const chunk = data.slice(0, 79);
          data = data.slice(79);
          await Promise.resolve();
          polling = false;
          return { data: btoa(String.fromCharCode(...chunk)), done: data.length === 0 };
        }
        default: window.violations.push(command); throw Error();
      }
    },
  });
  run = ask({
    provider, scope, locale: "zh-CN", history, question: "火炬照明范围有多大？请查书并给出逐字引用。",
    context: attach ? [{ kind: "selection", book, locator: target, title, text: attack },
      { kind: "page", book, locator: target, title }] : [],
  }, {
    onUpdate: state => updates.push(state),
    async open(locator) {
      if (locator.book !== book || locator.path !== path) window.violations.push("open");
      opened++;
    },
    async confirm(request) {
      confirmed.push(request);
      if (mode === "pending") { cancel(); return new Promise<boolean>(() => {}); }
      return mode !== "decline";
    },
  });
  const result = await run.done;
  await new Promise(resolve => setTimeout(resolve, 20));
  return { result, starts, confirmed, calls, opened, updates, violations: window.violations };
}
window.runAgent = runAgent;
