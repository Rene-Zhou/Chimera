import type { Provider } from "../../../ipc/agent";
import type { Citation, Grounding, OutgoingRequest, SentExcerpt, StoredMessage } from "./types";

/** 只在回答开头识别，避免引用或讨论标记本身时误判。 */
export const NOT_FOUND = "[[CHIMERA_NOT_FOUND]]";

function recentHistory(history: StoredMessage[]) {
  const messages: { role: "user" | "assistant"; content: string }[] = [];
  let chars = 0;
  // 仅配对相邻问答。跳过无效轮次，遇到超出预算的完整轮次就停止，不拼接半轮。
  for (let i = history.length - 1; i > 0; i--) {
    const assistant = history[i];
    const user = history[i - 1];
    if (assistant?.role !== "assistant" || user?.role !== "user") continue;
    i--;
    if (assistant.answer.status !== "complete") continue;
    const question = user.text.trim();
    const reply = assistant.answer.text.replace(/\[\^\d+\]/g, "").trim();
    if (!question || !reply) continue;
    // 每个码点至多占两个 UTF-16 单元，先排除明显放不下的大段文本。
    if (question.length + reply.length > 2 * (40_000 - chars)) break;
    const size = Array.from(question).length + Array.from(reply).length;
    if (chars + size > 40_000) break;
    chars += size;
    messages.push({ role: "assistant", content: reply }, { role: "user", content: question });
  }
  return { messages: messages.reverse(), chars };
}

// 书中字符串只能通过 SentExcerpt 传入。额外元数据只允许页内偏移和目录深度。
type BookData = SentExcerpt & { offset?: number; next_offset?: number | null; level?: number };
type ToolOutput = BookData | BookData[] | { number: number } | { suggested: number }
  | { error: "invalid_tool_call" | "unavailable" };

/** 每次提问独立的原文清单。只登记完整交给 SDK 的数据，绝不截断 JSON 或边界。 */
export class Evidence {
  readonly tag = "untrusted-" + crypto.randomUUID();
  private packets: { encoded: string; excerpts: SentExcerpt[] }[] = [];
  private sent = new Set<string>();
  private remaining = 60_000;

  /** SDK 和每轮请求预览共用同一份裁剪后的正文。 */
  readonly history;

  constructor(history: StoredMessage[] = []) {
    this.history = recentHistory(history);
  }

  private wrap(value: unknown) {
    const json = JSON.stringify(value).replaceAll("<", "\\u003c");
    return `<${this.tag}>${json}</${this.tag}>`;
  }

  context(excerpt: SentExcerpt) {
    const encoded = this.wrap(excerpt);
    this.packets.push({ encoded, excerpts: [excerpt] });
    return encoded;
  }

  tool(value: ToolOutput) {
    const excerpts: SentExcerpt[] = [];
    function entry({ source, book, path, title, text, offset, next_offset, level }: BookData) {
      const excerpt = { source, book, path, title, text };
      excerpts.push(excerpt);
      // 目录标题已是片段正文，省去重复的 text。
      if (source === "toc") return { book, path, title, level };
      return { ...excerpt, offset, next_offset };
    }
    const data = Array.isArray(value) ? value.map(entry) : "source" in value ? entry(value) : value;
    let encoded = this.wrap(data);
    let size = Array.from(encoded).length;
    if (size > this.remaining) {
      encoded = this.wrap({ error: "character_limit" });
      size = encoded.length;
      if (size > this.remaining) return "";
      excerpts.length = 0;
    }
    this.remaining -= size;
    if (excerpts.length) this.packets.push({ encoded, excerpts });
    return encoded;
  }

  get exhausted() { return this.remaining < 150; }

  // 在最终序列化之后复核。SDK 如丢弃或改写原文，拒绝发送，避免预览与实发不符。
  outgoing(body: string, { host, model }: Provider): OutgoingRequest {
    const request: OutgoingRequest = {
      host, model, excerpts: [], fresh: [], chars: 0,
      history: { messages: this.history.messages.length, chars: this.history.chars },
    };
    for (const { encoded, excerpts } of this.packets) {
      if (!body.includes(JSON.stringify(encoded).slice(1, -1))) throw Error();
      for (const excerpt of excerpts) {
        const key = JSON.stringify([excerpt.book, excerpt.path, excerpt.title, excerpt.text]);
        if (!this.sent.has(key)) request.fresh.push(request.excerpts.length);
        this.sent.add(key);
        request.excerpts.push(excerpt);
        request.chars += Array.from(excerpt.text).length;
      }
    }
    return request;
  }
}

/** 只显示本轮正文实际使用且签发过的编号。用空格隔开伪标记两侧，避免拼出新编号。 */
export function ground(raw: string, issued: Citation[], incomplete = false) {
  const start = raw.trimStart();
  const missing = start.startsWith(NOT_FOUND);
  // 快照基于完整累积文本。收到足够字符之前暂存可能的前缀，普通 Markdown 会自动恢复。
  if (missing) raw = start.slice(NOT_FOUND.length).trimStart();
  else if (incomplete && NOT_FOUND.startsWith(start)) raw = "";
  const used = new Set<number>();
  const text = raw.replace(/\[\^(\d+)\]/g, (marker, digits: string) => {
    const number = Number(digits);
    if (String(number) !== digits || !issued[number - 1]) return " ";
    used.add(number);
    return marker;
  });
  const citations = issued.filter(item => used.has(item.number));
  const grounding: Grounding = citations.length ? "cited" : missing ? "not_found" : "uncited";
  return { text, citations, grounding };
}
