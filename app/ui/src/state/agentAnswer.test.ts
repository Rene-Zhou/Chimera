import { describe, expect, it } from "vitest";
import type { Answer, OutgoingRequest, SentExcerpt } from "../agent/types";
import i18n from "../i18n";
import { charCount, egressOf, emptyAnswer, errorKeys, explainError, historyOf, isTrimmed, parseMessage, sentenceEnd, serializeMessage, speakable, stepLabel } from "./agentAnswer";

const BOOK = "a".repeat(64);
const ex = (text: string, patch: Partial<SentExcerpt> = {}): SentExcerpt => ({ book: BOOK, path: "/a.htm", title: "A", text, source: "read", ...patch });
const req = (excerpts: SentExcerpt[], fresh = excerpts.map((_, i) => i), extra: object = {}): OutgoingRequest => ({ host: "api.example.com", model: "m", excerpts, fresh, chars: 0, ...extra });
const answer = (patch: Partial<Answer>): Answer => ({ ...emptyAnswer, ...patch });

describe("数据去向", () => {
  it("各轮重复带上的片段只算一次，字数按 Unicode 字符", () => {
    const requests = [req([]), req([ex("一二📚")]), req([ex("一二📚"), ex("四五")], [1])];
    expect(egressOf(answer({ requests }))).toMatchObject({ hosts: ["api.example.com"], chars: 5, requests: 3, history: null });
    expect(charCount("📚")).toBe(1);
  });

  it("已发记录由运行时判定，不按错误码增删", () => {
    expect(egressOf(emptyAnswer)).toBeNull();
    for (const error of ["provider_changed", "confirmation_required", "credential_pending", "invalid_input", "timeout"] as const) {
      const a = answer({ status: "error", error, requests: [req([ex("一"), ex("二")])] });
      expect(egressOf(a)).toMatchObject({ requests: 1, chars: 2 });
      const back = parseMessage(serializeMessage({ v: 1, role: "assistant", answer: a }));
      expect(back?.role === "assistant" && egressOf(back.answer)).toEqual(egressOf(a));
    }
  });

  it("可选的 history 字段：缺少、为零或畸形时忽略，多次请求不累加，存取后保留", () => {
    const history = { messages: 4, chars: 120 };
    expect(historyOf(req([]))).toBeNull();
    expect(historyOf(req([], [], { history: { messages: 0, chars: 0 } }))).toBeNull();
    expect(historyOf(req([], [], { history: "x" }))).toBeNull();
    const a = answer({ requests: [req([], [], { history }), req([ex("a")], [0], { history })] });
    expect(egressOf(a)?.history).toEqual(history);
    const back = parseMessage(serializeMessage({ v: 1, role: "assistant", answer: a }));
    expect(back?.role === "assistant" && egressOf(back.answer)?.history).toEqual(history);
  });

  it("略去的旧对话轮数单独保留，没有重发历史时也保留", () => {
    const a = answer({ requests: [req([ex("a")], [0], { history: { messages: 0, chars: 0, omitted: 2 } })] });
    expect(egressOf(a)?.history).toEqual({ messages: 0, chars: 0, omitted: 2 });
    const back = parseMessage(serializeMessage({ v: 1, role: "assistant", answer: a }));
    expect(back?.role === "assistant" && egressOf(back.answer)?.history?.omitted).toBe(2);
  });
});

describe("存储", () => {
  it("来源书读回后保留，缺少或畸形时视为旧回答", () => {
    const read = (sources: unknown) => {
      const m = parseMessage(JSON.stringify({ v: 1, role: "assistant", answer: { ...emptyAnswer, sources } }));
      return m?.role === "assistant" ? m.answer.sources : null;
    };
    expect(read([BOOK])).toEqual([BOOK]);
    expect(read([])).toEqual([]);
    for (const bad of [undefined, "x", [BOOK, "nope"], [1]]) expect(read(bad)).toBeUndefined();
  });

  it("入库去重后，去向统计不变", () => {
    const a = answer({ text: "t", requests: [req([ex("one")]), req([ex("one"), ex("two")], [1])] });
    const content = serializeMessage({ v: 1, role: "assistant", answer: a });
    expect(content.split("one")).toHaveLength(2);
    const back = parseMessage(content);
    expect(back?.role === "assistant" && egressOf(back.answer)).toEqual(egressOf(a));
  });

  it("超过单条上限时只截短正文并注明，发送记录保持完整", () => {
    const size = (s: string) => new TextEncoder().encode(s).length;
    const read = (a: Answer) => {
      const content = serializeMessage({ v: 1, role: "assistant", answer: a });
      const back = parseMessage(content);
      if (back?.role !== "assistant") throw Error();
      return { content, answer: back.answer };
    };
    const requests = [req([ex("书".repeat(8000))])];
    // 低于上限时原样保存。
    const near = read(answer({ text: "a".repeat(965 * 1024), requests }));
    expect(near.answer.text).toHaveLength(965 * 1024);
    expect(isTrimmed(near.answer)).toBe(false);
    for (const text of ["a".repeat(2 ** 20), "😀\n".repeat(300_000)]) {
      const a = answer({ text, requests });
      const back = read(a);
      expect(size(back.content)).toBeLessThanOrEqual(1024 * 1024);
      expect(size(back.content)).toBeGreaterThan(1024 * 1024 - 16);
      expect(text.startsWith(back.answer.text)).toBe(true);
      expect(back.answer.text).not.toMatch(/[\uD800-\uDBFF]$/);
      expect(isTrimmed(back.answer)).toBe(true);
      expect(egressOf(back.answer)).toEqual(egressOf(a));
    }
    // 发送记录本身就放不下：不改动，由 Rust 拒绝。
    const huge = answer({ text: "短", requests: Array.from({ length: 200 }, (_, i) => req([ex(`${i}` + "书".repeat(8000))])) });
    expect(read(huge).answer.text).toBe("短");
    expect(egressOf(read(huge).answer)).toEqual(egressOf(huge));
  });

  it("无法确定是否送达的请求读回后仍如实区分", () => {
    const sent = req([ex("one")]), lost = { ...req([ex("one"), ex("two")], [1]), uncertain: true as const };
    const read = (requests: OutgoingRequest[]) => {
      const back = parseMessage(serializeMessage({ v: 1, role: "assistant", answer: answer({ requests }) }));
      return back?.role === "assistant" ? egressOf(back.answer)?.uncertain : undefined;
    };
    expect([read([sent]), read([sent, lost]), read([lost])]).toEqual([null, "some", "all"]);
  });

  it("上下文的书籍标识自相矛盾时整条不识别", () => {
    const item = (book: string) => JSON.stringify({ v: 1, role: "user", text: "q", context: [{ kind: "page", book, title: "t", locator: { book: BOOK, path: "/a.htm" } }] });
    expect(parseMessage(item(BOOK))).toMatchObject({ context: [{ book: BOOK }] });
    expect(parseMessage(item("f".repeat(64)))).toBeNull();
  });

  it("suggested 只在对应引用存在时保留", () => {
    const citations = [{ number: 1, title: "t", section_path: [], locator: { book: BOOK, path: "/a.htm" } }];
    const read = (suggested: unknown) => {
      const m = parseMessage(JSON.stringify({ v: 1, role: "assistant", answer: { ...emptyAnswer, citations, suggested } }));
      return m?.role === "assistant" ? m.answer.suggested : null;
    };
    expect([1, 2, "1", undefined].map(read)).toEqual([1, undefined, undefined, undefined]);
  });

  it("认不出的内容返回 null，畸形字段被丢弃", () => {
    for (const bad of ["", "{", "[]", '{"v":2,"role":"user","text":"x"}', '{"v":1,"role":"system"}', '{"v":1,"role":"assistant"}']) expect(parseMessage(bad)).toBeNull();
    const back = parseMessage(JSON.stringify({ v: 1, role: "assistant", answer: { text: "x", steps: [{ id: "1", tool: "rm", state: "running", label: 3 }], citations: [{ number: 1, locator: { book: "nope", path: "/a" } }, null], requests: "x", status: "weird" } }));
    expect(back).toMatchObject({ answer: { status: "error", grounding: "uncited", citations: [], requests: [], steps: [{ tool: "read", state: "failed", label: "" }] } });
  });
});

describe("步骤文字", () => {
  const a = answer({ requests: [req([ex("x", { path: "/rules.htm", title: "规则" })])], citations: [{ number: 1, title: "火炬", section_path: [], locator: { book: BOOK, path: "/rules.htm" } }] });
  const step = (tool: "search" | "read" | "toc" | "open", label: string) => stepLabel({ id: "1", tool, state: "done", label }, a, (b) => (b === BOOK ? "样书" : null));
  it("路径、BookId 与引用标记换成标题，查询词不动", () => {
    expect(step("read", "/rules.htm")).toBe("规则");
    expect(step("read", "/other.htm")).toBe("/other.htm");
    expect(step("toc", BOOK)).toBe("样书");
    expect(step("toc", "b".repeat(64))).toBe("");
    expect(step("open", "[^1]")).toBe("火炬");
    expect(step("search", "/rules.htm")).toBe("/rules.htm");
  });
});

describe("错误说明", () => {
  it("每种错误在两种语言中都有文案", () => {
    for (const lng of ["zh-CN", "en"]) for (const key of errorKeys) expect(i18n.exists(`agent.error.${key}`, { lng, fallbackLng: [] }), `${lng} ${key}`).toBe(true);
  });
  it("有 HTTP 状态码时以它为准", () => {
    expect(explainError({ error: "network_error", httpStatus: 401 })).toMatchObject({ key: "http401", action: "key" });
    expect(explainError({ error: "network_error", httpStatus: 429 })).toMatchObject({ key: "http429", action: "retry" });
    expect(explainError({ error: "network_error", httpStatus: 503 })).toMatchObject({ key: "http5xx", status: 503 });
    expect(explainError({ error: "credential_missing" })).toMatchObject({ key: "keyMissing", action: "key" });
    expect(explainError({ error: "confirmation_required" })).toMatchObject({ key: "confirmationRequired", action: "retry" });
    expect(explainError({ error: "credential_pending" })).toMatchObject({ key: "keyPending", action: "retry" });
    expect(explainError({})).toMatchObject({ key: "unknown" });
  });
});

describe("读屏播报", () => {
  it("去掉记号，只推进到完整的句子", () => {
    expect(speakable("## 小结\n- **甲**`乙`[^1]\n\n| a | b |\n|---|---|")).toBe("小结 甲 乙 a b");
    const text = "第一句。第二";
    expect(sentenceEnd(text, 0)).toBe(4);
    expect(sentenceEnd(text, 4)).toBe(4);
    expect(sentenceEnd("v1.2 is", 0)).toBe(0);
  });
});
