import type { Provider } from "../../../ipc/agent";
import type { Citation, Grounding, OutgoingRequest, SentExcerpt } from "./types";

/** 每次提问独立的原文清单。只登记完整交给 SDK 的数据，绝不截断 JSON 或边界。 */
export class Evidence {
  readonly tag = "untrusted-" + crypto.randomUUID();
  private packets: { encoded: string; excerpts: SentExcerpt[] }[] = [];
  private sent = new Set<string>();
  private remaining = 60_000;

  private wrap(value: unknown) {
    const json = JSON.stringify(value).replaceAll("<", "\\u003c");
    return `<${this.tag}>${json}</${this.tag}>`;
  }

  context(excerpt: SentExcerpt) {
    const encoded = this.wrap(excerpt);
    this.packets.push({ encoded, excerpts: [excerpt] });
    return encoded;
  }

  tool(value: unknown, excerpts: SentExcerpt[] = []) {
    let encoded = this.wrap(value);
    let size = Array.from(encoded).length;
    if (size > this.remaining) {
      encoded = this.wrap({ error: "character_limit" });
      size = encoded.length;
      if (size > this.remaining) return "";
      excerpts = [];
    }
    this.remaining -= size;
    if (excerpts.length) this.packets.push({ encoded, excerpts });
    return encoded;
  }

  get exhausted() { return this.remaining < 150; }

  // 在最终序列化之后复核。SDK 如丢弃或改写原文，拒绝发送，避免预览与实发不符。
  outgoing(body: string, { host, model }: Provider): OutgoingRequest {
    const request: OutgoingRequest = { host, model, excerpts: [], fresh: [], chars: 0 };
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
export function ground(raw: string, issued: Citation[]) {
  const used = new Set<number>();
  const text = raw.replace(/\[\^(\d+)\]/g, (marker, digits: string) => {
    const number = Number(digits);
    if (String(number) !== digits || !issued[number - 1]) return " ";
    used.add(number);
    return marker;
  });
  const citations = issued.filter(item => used.has(item.number));
  const grounding: Grounding = citations.length ? "cited" : text.includes("书中未找到") ? "not_found" : "uncited";
  return { text, citations, grounding };
}
