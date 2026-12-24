import type { AiFetchStart, Provider } from "../../../ipc/agent";
import type { AgentRun, Answer, OutgoingRequest, StoredMessage } from "../../src/agent/types";
import { attack, book, exact, path, target } from "./fixtures";

export type Mode = "normal" | "decline" | "early" | "poll" | "429" | "search" | "long" | "live" | "pending"
  | "cleared" | "clearAtStart" | "clearAtPoll" | "stream_error" | "not_delivered"
  | "grantDenied" | "later" | "required" | "twice" | "refuse" | "stale" | "disabled" | "network_error" | "timeout" | "history"
  | "changed" | "closed" | "removed" | "revoked" | "revokedLater" | "fields";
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
  const { Evidence } = await import("../../src/agent/evidence");
  let marked = 0;
  const markSent = Evidence.prototype.markSent;
  Evidence.prototype.markSent = function (request) {
    marked++;
    markSent.call(this, request);
  };
  let grantEpoch: string | undefined;
  const starts: AiFetchStart[] = [];
  const attempts: AiFetchStart[] = [];
  const grants: string[][] = [];
  const required: boolean[] = [];
  const calls: string[] = [];
  const checks: string[][] = [];
  const fields = {
    selection: crypto.randomUUID(), contextPath: "/" + crypto.randomUUID(),
    contextTitle: crypto.randomUUID(), contextFragment: crypto.randomUUID(),
    searchPath: "/" + crypto.randomUUID(), searchTitle: crypto.randomUUID(), snippet: crypto.randomUUID(),
    searchSection: crypto.randomUUID(), match: crypto.randomUUID(), readSection: crypto.randomUUID(),
    readTitle: crypto.randomUUID(), pageText: crypto.randomUUID(), tocTitle: crypto.randomUUID(),
    tocPath: "/" + crypto.randomUUID(), fragment: crypto.randomUUID(), href: crypto.randomUUID(),
    query: crypto.randomUUID(), citeTitle: crypto.randomUUID(), citeSection: crypto.randomUUID(),
    prefix: crypto.randomUUID(), suffix: crypto.randomUUID(), css: crypto.randomUUID(),
  };
  const random = mode === "fields";
  const confirmed: OutgoingRequest[] = [];
  const updates: Answer[] = [];
  let run: AgentRun;
  let opened = 0;
  let data = new Uint8Array();
  let polling = false;
  const title = "火炬";
  const scope = history.length || mode === "revoked" || mode === "removed" || mode === "revokedLater"
    ? { type: "library" as const } : { type: "session" as const, session: "never-send-session" };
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
        case "agent_grant_open":
          grants.push(request.books);
          grantEpoch = request.epoch;
          if (mode === "cleared") throw { code: "history_cleared" };
          if (mode === "grantDenied") throw { code: "session_closed" };
          return { grant: "current-grant", allowed: request.books.filter((id: string) => mode !== "history" || id !== book) };
        case "agent_scope_check":
          checks.push(request.books);
          if (mode === "revokedLater" && starts.length === 3) throw { code: "not_found" };
          return null;
        case "agent_read":
          if (random) return { book, path: request.path === "/dynamic-path" ? fields.contextPath : path, title: fields.readTitle, text: exact + fields.pageText,
            section_path: [fields.readSection], offset: 0, next_offset: null };
          return { ...target, title, offset: 0, next_offset: null, text: mode === "long"
            ? "书".repeat(8000) : exact + attack };
        case "agent_toc":
          if (random) return { book, nodes: [{ id: 0, parent_id: null, title: fields.tocTitle,
            path: fields.tocPath, fragment: fields.fragment, href: fields.href, query: fields.query }] };
          return { book, nodes: [
            { id: 0, title, path, parent_id: null },
            { id: 1, title: "火炬隐藏", path, parent_id: 0 },
            { id: 2, title: "目录中未命中的节点", path, parent_id: null },
          ] };
        case "agent_cite":
          if (request.path !== path || !exact.includes(request.exact)) throw { code: "not_found" };
          if (random) return { locator: { ...target, css: fields.css, quote: {
            exact, prefix: fields.prefix, suffix: fields.suffix,
          } }, title: fields.citeTitle, section_path: [fields.citeSection] };
          return { locator: { ...target, quote: { exact: request.exact } }, title, section_path: [] };
        case "search_start": return "job";
        case "search_status":
        case "agent_search_status":
          if (request.job !== "job") window.violations.push("job");
          if (command === "agent_search_status" && mode === "removed") {
            return { state: "finished", result: { groups: [] } };
          }
          if (random) return { state: "finished", result: { groups: [{ hits: [{
            book, path: fields.searchPath, title: fields.searchTitle, snippet: { text: fields.snippet },
            section_path: [fields.searchSection], matches: [{ snippet: { text: fields.match } }],
          }] }] } };
          if (mode === "revoked") return { state: "finished", result: { groups: [
            { hits: [{ book: "b".repeat(64), path, title, snippet: { text: "新命中" } }] },
          ] } };
          if (mode === "search") { cancel(); return { state: "running" }; }
          return { state: "finished", result: { groups: [
            { hits: [{ ...target, title, snippet: { text: "火炬📚" } }] },
          ] } };
        case "search_cancel": return null;
        case "ai_fetch_start": {
          attempts.push(request);
          if (mode === "closed" && confirmed.length) throw { code: "session_closed" };
          if (mode === "revoked" && confirmed.length === 2) throw { code: "not_found" };
          if (mode === "disabled") throw { code: "ai_disabled" };
          if (mode === "twice" || (mode === "later" && attempts.length === 2)
              || (["required", "refuse", "stale"].includes(mode) && attempts.length === 1)) {
            throw { code: "confirmation_required" };
          }
          if (mode === "changed" && request.revision !== provider.revision) throw { code: "provider_changed" };
          if (mode === "not_delivered") throw { code: mode };
          starts.push(request);
          if (mode === "clearAtStart") throw { code: "history_cleared" };
          if (mode === "stream_error" || mode === "network_error" || mode === "timeout") throw { code: mode };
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
          if (mode === "clearAtPoll") throw { code: "history_cleared" };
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
  // 即便旧版界面仍传入导航回调，运行时也不得调用。
  const legacy = { async open() { opened++; } };
  window.open = () => { opened++; return null; };
  run = ask({
    provider, scope, epoch: "epoch-at-click", locale: "zh-CN", history, question: "火炬照明范围有多大？请查书并给出逐字引用。",
    context: random ? [{ kind: "selection", book, locator: { book, path: "/dynamic-path", fragment: fields.contextFragment },
      title: fields.contextTitle, text: fields.selection }] : attach ? [{ kind: "selection", book, locator: target, title, text: attack },
      { kind: "page", book, locator: target, title: fields.contextTitle }] : [],
  }, {
    onUpdate: state => updates.push(state),
    ...legacy,
    async confirm(request, force) {
      required.push(force);
      calls.push("confirm");
      confirmed.push(request);
      if (mode === "changed") provider.revision = "after-confirm";
      if (mode === "pending") { cancel(); return new Promise<never>(() => {}); }
      if (mode === "later" && !force && starts.length === 1) return "not_required";
      if (mode === "stream_error" || mode === "not_delivered" || mode === "stale" || (!force && ["required", "twice", "refuse"].includes(mode))) return "not_required";
      return mode === "decline" || mode === "refuse" ? "declined" : "confirmed";
    },
  });
  const result = await run.done;
  await new Promise(resolve => setTimeout(resolve, 20));
  Evidence.prototype.markSent = markSent;
  return { result, marked, grantEpoch, attempts, starts, confirmed, required, grants, calls, checks, fields, opened, updates, violations: window.violations };
}
window.runAgent = runAgent;
