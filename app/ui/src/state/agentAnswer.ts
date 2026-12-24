/** 问答消息的纯函数：数据去向汇总、入库前精简、读回校验、错误说明与读屏播报。 */
import type { Answer, AnswerStatus, Citation, ContextItem, Grounding, OutgoingRequest, SentExcerpt, StoredMessage, ToolStep } from "../agent/types";
import type { AgentErrorCode } from "../../../ipc/agent";
import type { Locator } from "../../../bridge/protocol";

export const emptyAnswer: Answer = { text: "", steps: [], citations: [], requests: [], status: "complete", grounding: "uncited" };

/** 读回的回答可能只是占位：内容被拒绝保存，只留下提问。 */
type SavedAnswer = Answer & { notSaved?: true; /** 正文过长，只保存了开头。 */ trimmed?: true };

/** 代替无法保存的回答写入，使问答仍然成对。状态为失败，不会作为历史重发。 */
export const unsavedAnswer: SavedAnswer = { ...emptyAnswer, status: "error", notSaved: true };

/** Unicode 字符数。 */
export function charCount(text: string): number {
  let n = 0;
  for (const _ of text) n += 1;
  return n;
}

// ───────────── 数据去向 ─────────────

const excerptKey = (e: SentExcerpt) => JSON.stringify([e.book, e.path, e.title, e.text]);

export interface Egress {
  hosts: string[];
  /** 去重后的片段，按首次发送的顺序。 */
  excerpts: SentExcerpt[];
  chars: number;
  requests: number;
  history: SentHistory | null;
  /** 无法确定是否送达的请求：全部，或只是其中一部分。 */
  uncertain: "all" | "some" | null;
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

/** 一条回答实际发送过的内容。没有发出请求时为 null。`requests` 由运行时唯一判定，这里不按状态或错误码增删。 */
export function egressOf(answer: Answer): Egress | null {
  const { requests } = answer;
  if (!requests.length) return null;
  const excerpts = new Map<string, SentExcerpt>();
  for (const r of requests) for (const e of r.excerpts) if (!excerpts.has(excerptKey(e))) excerpts.set(excerptKey(e), e);
  const list = [...excerpts.values()];
  return {
    hosts: [...new Set(requests.map((r) => r.host))],
    excerpts: list,
    chars: list.reduce((n, e) => n + charCount(e.text), 0),
    requests: requests.length,
    uncertain: requests.every((r) => r.uncertain) ? "all" : requests.some((r) => r.uncertain) ? "some" : null,
    // 每次请求重发的是同一份历史，不累加。
    history: requests.reduce<SentHistory | null>((most, r) => {
      const h = historyOf(r);
      return h && (!most || h.chars > most.chars) ? h : most;
    }, null),
  };
}

// ───────────── 存储 ─────────────

/** 单条消息的后端上限。 */
const MAX_BYTES = 1024 * 1024;
const bytes = (text: string) => new TextEncoder().encode(text).length;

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

/** 生成入库文本。过大时只截短回答正文并注明，发送记录始终完整。仍放不下时由 Rust 拒绝，按未保存处理。 */
export function serializeMessage(message: StoredMessage): string {
  if (message.v !== 1 || message.role !== "assistant") return JSON.stringify(message);
  const answer = { ...message.answer, requests: dedupeRequests(message.answer.requests) };
  const text = JSON.stringify({ ...message, answer });
  if (bytes(text) <= MAX_BYTES) return text;
  const trimmed = (end: number) => {
    // 不从代理对中间截断。
    const at = /[\uD800-\uDBFF]/.test(answer.text[end - 1] ?? "") ? end - 1 : end;
    return JSON.stringify({ ...message, answer: { ...answer, text: answer.text.slice(0, at), trimmed: true } });
  };
  if (bytes(trimmed(0)) > MAX_BYTES) return text;
  let low = 0, high = answer.text.length;
  while (low < high) {
    const middle = Math.ceil((low + high) / 2);
    if (bytes(trimmed(middle)) <= MAX_BYTES) low = middle;
    else high = middle - 1;
  }
  return trimmed(low);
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
    let conflict = false;
    const context = list<ContextItem>(raw.context, (c) => {
      const locator = parseLocator(c.locator);
      if (!locator) return null;
      if (c.book !== locator.book) conflict = true;
      return { kind: c.kind === "selection" ? "selection" : "page", book: locator.book, title: str(c.title), locator, ...(typeof c.text === "string" && { text: c.text }) };
    });
    // 书籍标识自相矛盾时来源不明，这一轮不能进入历史。
    return conflict ? null : { v: 1, role: "user", text: raw.text, context };
  }
  if (raw.role !== "assistant" || !isObject(raw.answer)) return null;
  const a = raw.answer;
  const requests = list<OutgoingRequest>(a.requests, (r) => {
    const history = historyOf(r);
    const excerpts = list<SentExcerpt>(r.excerpts, (e) => ({ book: str(e.book), path: str(e.path), title: str(e.title), text: str(e.text), source: oneOf(e.source, ["context", "search", "read", "toc"], "read") }));
    return { host: str(r.host), model: str(r.model), excerpts, fresh: Array.isArray(r.fresh) ? r.fresh.filter((i): i is number => Number.isInteger(i)) : [], chars: num(r.chars), ...(history && { history }), ...(r.uncertain === true && { uncertain: true as const }) };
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
      ...(a.notSaved === true && { notSaved: true }),
      ...(a.trimmed === true && { trimmed: true }),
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
  not_delivered: ["notDelivered", "retry"],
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
export function explainError(answer: Pick<SavedAnswer, "error" | "httpStatus" | "notSaved">): ErrorView {
  if (answer.notSaved) return { key: "notSaved", action: "retry" };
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

/** 读回的回答是否只有开头部分。 */
export const isTrimmed = (answer: SavedAnswer): boolean => answer.trimmed === true;

/** 供测试核对每个键都有文案。 */
export const errorKeys: readonly string[] = [...new Set([...Object.values(BY_CODE).map(([key]) => key), "http401", "http402", "http403", "http404", "http429", "http5xx", "http4xx", "unknown", "notSaved"])];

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
