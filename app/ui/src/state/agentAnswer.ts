/** 问答消息的纯函数：数据去向汇总、入库前精简、读回校验、错误说明与读屏播报。 */
import type { Answer, AnswerStatus, Citation, ContextItem, Grounding, OutgoingRequest, SentExcerpt, StoredMessage, ToolStep } from "../agent/types";
import type { AgentErrorCode } from "../../../ipc/agent";
import type { Locator } from "../../../bridge/protocol";

export const emptyAnswer: Answer = { text: "", steps: [], citations: [], requests: [], status: "complete", grounding: "uncited" };

/** Unicode 字符数。 */
export function charCount(text: string): number {
  let n = 0;
  for (const _ of text) n += 1;
  return n;
}

// ───────────── 数据去向 ─────────────

const excerptKey = (e: SentExcerpt) => JSON.stringify([e.book, e.path, e.title, e.text]);

/** Rust 在发出任何字节之前就会返回的错误：此时最后一个请求并没有离开本机。 */
const NOT_SENT: ReadonlySet<AgentErrorCode> = new Set([
  "ai_disabled", "provider_not_configured", "credential_missing", "credential_unavailable", "request_too_large", "busy", "invalid_input", "forbidden", "provider_changed", "confirmation_required", "credential_pending",
]);

export interface Egress {
  hosts: string[];
  /** 去重后的片段，按首次发送的顺序。 */
  excerpts: SentExcerpt[];
  chars: number;
  requests: number;
  history: SentHistory | null;
}

/** 随请求重发的历史对话。 */
export interface SentHistory {
  messages: number;
  chars: number;
  /** 因来源书已不在范围内而没有发送的轮数，为零时省略。此时 messages 可以为零。 */
  omitted?: number;
}

/** 读取可选的 `OutgoingRequest.history`。没有历史或消息来自旧版本时返回 null。 */
export function historyOf(request: OutgoingRequest | Raw): SentHistory | null {
  const h = (request as Raw).history;
  if (!isObject(h)) return null;
  const messages = num(h.messages);
  const omitted = num(h.omitted);
  return messages > 0 || omitted > 0 ? { messages, chars: num(h.chars), ...(omitted > 0 && { omitted }) } : null;
}

/** 一条回答实际发送过的内容。没有发出请求时为 null。 */
export function egressOf(answer: Answer): Egress | null {
  const refused = answer.status === "error" && answer.httpStatus === undefined && answer.error !== undefined && NOT_SENT.has(answer.error);
  const requests = refused ? answer.requests.slice(0, -1) : answer.requests;
  if (!requests.length) return null;
  const excerpts = new Map<string, SentExcerpt>();
  for (const r of requests) for (const e of r.excerpts) if (!excerpts.has(excerptKey(e))) excerpts.set(excerptKey(e), e);
  const list = [...excerpts.values()];
  return {
    hosts: [...new Set(requests.map((r) => r.host))],
    excerpts: list,
    chars: list.reduce((n, e) => n + charCount(e.text), 0),
    requests: requests.length,
    // 每次请求重发的是同一份历史，不累加。
    history: requests.reduce<SentHistory | null>((most, r) => {
      const h = historyOf(r);
      return h && (!most || h.chars > most.chars) ? h : most;
    }, null),
  };
}

/** 等待确认或已被拒绝的请求不算已发送：从快照末尾去掉它。 */
export function withoutRequest(answer: Answer, request: OutgoingRequest | null): Answer {
  const last = answer.requests.at(-1);
  if (!request || !last || (last !== request && JSON.stringify(last) !== JSON.stringify(request))) return answer;
  return { ...answer, requests: answer.requests.slice(0, -1) };
}

// ───────────── 存储 ─────────────

/** 单条消息的后端上限是 1 MiB，留出余量。 */
const MAX_BYTES = 960 * 1024;
const TRIMMED_CHARS = 1000;

/** 各轮请求都含前几轮的全部片段。入库时每段只在首次发送的那一轮保留，{@link egressOf} 的结果不变。 */
function dedupeRequests(requests: OutgoingRequest[]): OutgoingRequest[] {
  const seen = new Set<string>();
  return requests.map((r) => {
    const excerpts = r.excerpts.filter((e) => {
      const key = excerptKey(e);
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    });
    return { ...r, excerpts, fresh: excerpts.map((_, i) => i) };
  });
}

/** 生成入库文本。仍然过大时截短片段文字。 */
export function serializeMessage(message: StoredMessage): string {
  if (message.v !== 1 || message.role !== "assistant") return JSON.stringify(message);
  const answer = { ...message.answer, requests: dedupeRequests(message.answer.requests) };
  const text = JSON.stringify({ ...message, answer });
  if (new TextEncoder().encode(text).length <= MAX_BYTES) return text;
  const requests = answer.requests.map((r) => ({
    ...r,
    excerpts: r.excerpts.map((e) => (charCount(e.text) > TRIMMED_CHARS ? { ...e, text: [...e.text].slice(0, TRIMMED_CHARS).join("") + "……" } : e)),
  }));
  return JSON.stringify({ ...message, answer: { ...answer, requests } });
}

type Raw = Record<string, unknown>;
const isObject = (v: unknown): v is Raw => typeof v === "object" && v !== null && !Array.isArray(v);
const str = (v: unknown, fallback = ""): string => (typeof v === "string" ? v : fallback);
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);
const list = <T>(v: unknown, parse: (item: Raw) => T | null): T[] =>
  Array.isArray(v) ? v.flatMap((item) => { const out = isObject(item) ? parse(item) : null; return out === null ? [] : [out]; }) : [];
const oneOf = <T extends string>(v: unknown, values: readonly T[], fallback: T): T => values.find((x) => x === v) ?? fallback;

function parseLocator(v: unknown): Locator | null {
  if (!isObject(v) || !/^[0-9a-f]{64}$/.test(str(v.book)) || !str(v.path).startsWith("/")) return null;
  const quote = isObject(v.quote) && typeof v.quote.exact === "string"
    ? { exact: v.quote.exact, ...(typeof v.quote.prefix === "string" && { prefix: v.quote.prefix }), ...(typeof v.quote.suffix === "string" && { suffix: v.quote.suffix }) }
    : null;
  return {
    book: str(v.book),
    path: str(v.path),
    ...(typeof v.fragment === "string" && { fragment: v.fragment }),
    ...(typeof v.css === "string" && { css: v.css }),
    ...(quote && { quote }),
    ...(typeof v.progress === "number" && { progress: v.progress }),
  };
}

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
/** 有一项认不出时，来源就不完整，按缺少来源处理，不能让这一轮进入历史。 */
const parseSources = (v: unknown): string[] | null =>
  Array.isArray(v) && v.every((x) => typeof x === "string" && /^[0-9a-f]{64}$/.test(x)) ? v : null;
const STATUSES: readonly AnswerStatus[] = ["complete", "step_limit", "length", "cancelled", "declined", "error"];
const GROUNDINGS: readonly Grounding[] = ["cited", "not_found", "uncited"];

/** 读回一条消息。内容可能来自其他版本，认不出时返回 null，由界面说明而不是报错。 */
export function parseMessage(content: string): StoredMessage | null {
  let raw: unknown;
  try {
    raw = JSON.parse(content);
  } catch {
    return null;
  }
  if (!isObject(raw) || raw.v !== 1) return null;
  if (raw.role === "user") {
    if (typeof raw.text !== "string") return null;
    const context = list<ContextItem>(raw.context, (c) => {
      const locator = parseLocator(c.locator);
      if (!locator) return null;
      return { kind: c.kind === "selection" ? "selection" : "page", book: locator.book, title: str(c.title), locator, ...(typeof c.text === "string" && { text: c.text }) };
    });
    return { v: 1, role: "user", text: raw.text, context };
  }
  if (raw.role !== "assistant" || !isObject(raw.answer)) return null;
  const a = raw.answer;
  const requests = list<OutgoingRequest>(a.requests, (r) => {
    const history = historyOf(r);
    const excerpts = list<SentExcerpt>(r.excerpts, (e) => ({ book: str(e.book), path: str(e.path), title: str(e.title), text: str(e.text), source: oneOf(e.source, ["context", "search", "read", "toc"], "read") }));
    return { host: str(r.host), model: str(r.model), excerpts, fresh: Array.isArray(r.fresh) ? r.fresh.filter((i): i is number => Number.isInteger(i)) : [], chars: num(r.chars), ...(history && { history }) };
  });
  const citations = list<Citation>(a.citations, (c) => {
    const locator = parseLocator(c.locator);
    return locator && Number.isInteger(c.number) ? { number: c.number as number, locator, title: str(c.title), section_path: strings(c.section_path) } : null;
  });
  const sources = parseSources(a.sources);
  const suggested = citations.find((c) => c.number === a.suggested)?.number;
  return {
    v: 1,
    role: "assistant",
    answer: {
      text: str(a.text),
      // 中断时留下的“进行中”不再转动。
      steps: list<ToolStep>(a.steps, (s) => ({
        id: str(s.id),
        tool: oneOf(s.tool, ["search", "read", "toc", "cite", "open"], "read"),
        state: s.state === "done" ? "done" : "failed",
        label: str(s.label),
        ...(typeof s.count === "number" && { count: s.count }),
      })),
      citations,
      ...(suggested !== undefined && { suggested }),
      requests,
      ...(sources && { sources }),
      status: oneOf(a.status, STATUSES, "error"),
      grounding: oneOf(a.grounding, GROUNDINGS, "uncited"),
      ...(typeof a.error === "string" && { error: a.error as AgentErrorCode }),
      ...(typeof a.httpStatus === "number" && { httpStatus: a.httpStatus }),
    },
  };
}

// ───────────── 查阅过程 ─────────────

/** 步骤的显示文字。运行时给出的可能是内部路径、BookId 或引用标记，能对应到标题时改用标题。 */
export function stepLabel(step: ToolStep, answer: Pick<Answer, "requests" | "citations">, bookTitle: (book: string) => string | null): string {
  const { label } = step;
  if (step.tool === "search") return label;
  if (/^[0-9a-f]{64}$/.test(label)) return bookTitle(label) ?? "";
  const cited = /^\[\^(\d+)\]$/.exec(label);
  if (cited) return answer.citations.find((c) => c.number === Number(cited[1]))?.title ?? "";
  if (label.startsWith("/")) {
    for (const r of answer.requests) for (const e of r.excerpts) if (e.path === label && e.title && e.source !== "toc") return e.title;
  }
  return label;
}

// ───────────── 错误说明 ─────────────

/** 用户能做的下一步。 */
export type ErrorAction = "retry" | "key" | "settings" | "new" | "resend" | null;

export interface ErrorView {
  /** 文案键，位于 `agent.error.` 之下。 */
  key: string;
  action: ErrorAction;
  status?: number;
}

const BY_CODE: Partial<Record<AgentErrorCode, [string, ErrorAction]>> = {
  ai_disabled: ["disabled", "settings"],
  provider_not_configured: ["notConfigured", "settings"],
  endpoint_denied: ["endpointDenied", "settings"],
  credential_missing: ["keyMissing", "key"],
  credential_unavailable: ["keyUnavailable", "retry"],
  credential_pending: ["keyPending", "retry"],
  confirmation_required: ["confirmationRequired", "retry"],
  network_error: ["network", "retry"],
  tls_error: ["tls", "settings"],
  timeout: ["timeout", "retry"],
  stream_error: ["stream", "retry"],
  request_too_large: ["requestTooLarge", "new"],
  response_too_large: ["responseTooLarge", "retry"],
  request_expired: ["expired", "retry"],
  provider_changed: ["providerChanged", "resend"],
  session_closed: ["sessionClosed", "retry"],
  content_unavailable: ["bookUnavailable", null],
  book: ["bookUnavailable", null],
  not_found: ["scopeGone", null],
  search: ["search", "retry"],
  storage: ["storage", "retry"],
  io: ["storage", "retry"],
  busy: ["busy", "retry"],
};

/** 每种失败都说明原因和下一步。上游给出 HTTP 状态码时以它为准。 */
export function explainError(answer: Pick<Answer, "error" | "httpStatus">): ErrorView {
  const status = answer.httpStatus;
  if (status !== undefined && status >= 400) {
    const known: [string, ErrorAction] =
      status === 401 ? ["http401", "key"]
      : status === 402 ? ["http402", null]
      : status === 403 ? ["http403", "key"]
      : status === 404 ? ["http404", "settings"]
      : status === 413 ? ["requestTooLarge", "new"]
      : status === 429 ? ["http429", "retry"]
      : status >= 500 ? ["http5xx", "retry"]
      : ["http4xx", "settings"];
    return { key: known[0], action: known[1], status };
  }
  const [key, action] = (answer.error && BY_CODE[answer.error]) || ["unknown", "retry" as const];
  return { key, action };
}

/** 供测试核对每个键都有文案。 */
export const errorKeys: readonly string[] = [...new Set([...Object.values(BY_CODE).map(([key]) => key), "http401", "http402", "http403", "http404", "http429", "http5xx", "http4xx", "unknown"])];

// ───────────── 读屏播报 ─────────────

/** 去掉 Markdown 记号与引用标记，供读屏朗读。 */
export function speakable(markdown: string): string {
  return markdown
    .replace(/\[\^\d{1,4}\]/g, "")
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => !line.startsWith("```") && !/^[|:\s-]+$/.test(line))
    .map((line) => line.replace(/^(?:#{1,6}|[-*+>])\s+/, "").replace(/[*_`|]+/g, " "))
    .join(" ")
    .split(/\s+/)
    .filter(Boolean)
    .join(" ");
}

/** 流式播报按整句推进：返回从 `from` 起已经完整的句子末尾，没有完整的新句子时返回 `from`。 */
export function sentenceEnd(text: string, from: number): number {
  for (let i = text.length - 1; i >= from; i -= 1) {
    const c = text[i]!;
    if (/[。！？；\n]/.test(c) || (/[.!?]/.test(c) && /\s/.test(text[i + 1] ?? ""))) return i + 1;
  }
  return from;
}
