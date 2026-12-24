import { test, expect } from "@playwright/test";
import { ground, NOT_FOUND } from "../../src/agent/evidence";
import type { AnswerStatus, StoredMessage } from "../../src/agent/types";
import { PRESETS } from "../../src/agent/presets";
import { answer, attack, cite, exact, open, read, search, target } from "./fixtures";
import { run } from "./browser";

for (const preset of PRESETS) {
  test(`${preset.id} 在正式 CSP 下完成检索、阅读、引用`, async ({ page }) => {
    const out = await run(page, [search, read, cite, answer], "normal", false, preset);
    expect(out.result.status).toBe("complete");
    expect(out.result.text).toBe(answer);
    expect(out.result.grounding).toBe("cited");
    expect(out.result.citations.map(c => c.locator.quote?.exact)).toEqual([exact]);
    expect(out.result.requests.map(r => r.fresh)).toEqual([[], [0], [1], []]);
    expect(out.result.requests.map(r => r.excerpts.length)).toEqual([0, 1, 2, 2]);
    expect(out.confirmed).toEqual(out.result.requests.slice(1, 3));
    if (preset.endpoint === "chat") expect(out.starts[1]!.body).toContain("reasoning_content");
  });
}

test("注入、越权、伪造引文和重复打开", async ({ page }) => {
  const out = await run(page, [
    { name: "shell", args: { command: "test" } },
    { name: "read", args: { ...target, book: "b".repeat(64) } },
    { name: "search", args: { query: "火炬", scope: { type: "library" } } },
    cite, open, read, { name: "cite", args: { ...target, exact: "虚构" } }, cite, open, open,
    answer + "[^2][^999]",
  ], "normal", true);
  expect(out.result.status).toBe("complete");
  expect(out.result.text.trim()).toBe(answer);
  expect(out.opened).toBe(0);
  expect(out.result.suggested).toBe(1);
  expect(out.calls.filter(c => c === "agent_cite")).toHaveLength(2);
  expect(out.calls).not.toContain("search_start");
  expect(out.result.citations).toHaveLength(1);
  expect(out.confirmed[0]!.excerpts.map(e => e.text)).toEqual([attack, exact + attack]);
  expect(out.result.steps.filter(s => s.state === "failed")).toHaveLength(5);
});

test("目录按深度和关键词裁剪，未签发的标记不能变成引用", async ({ page }) => {
  const out = await run(page, [search, { name: "toc", args: { book: target.book, depth: 1, keyword: "火" } }, "猜测[^1]"]);
  expect(out.result.grounding).toBe("uncited");
  expect(out.result.text.trim()).toBe("猜测");
  expect(out.result.requests[2]!.excerpts.map(e => e.text)).toEqual(["火炬📚", "火炬"]);
  expect(out.starts[2]!.body).not.toMatch(/火炬隐藏|目录中未命中的节点/);
});

test("查无依据", async ({ page }) => {
  const out = await run(page, [NOT_FOUND + "\nNo matching passage."]);
  expect(out.starts[0]!.body).toContain(NOT_FOUND);
  expect(out.result.grounding).toBe("not_found");
  expect(out.result.text).toBe("No matching passage.");
  expect(out.result.requests[0]!.history).toEqual({ messages: 0, chars: 0 });
});

test("未找到标记逐字符到达时不可见，普通正文和 Markdown 保留", () => {
  for (let i = 1; i <= NOT_FOUND.length; i++) {
    expect(ground("  " + NOT_FOUND.slice(0, i), [], true).text).toBe("");
  }
  expect(ground("[[example]]", [], true).text).toBe("[[example]]");
  expect(ground("原文提到“书中未找到”。", []).grounding).toBe("uncited");
  expect(ground("回答中提到 " + NOT_FOUND, []).grounding).toBe("uncited");
});

test("有已核验的引用时优先按 cited 处理", async ({ page }) => {
  const out = await run(page, [search, read, cite, NOT_FOUND + "\n" + answer]);
  expect(out.result.grounding).toBe("cited");
  expect(out.result.text).toBe(answer);
});

test("拒绝后续原文，不发起下一次请求", async ({ page }) => {
  const out = await run(page, [search], "decline");
  expect(out.result.status).toBe("declined");
  expect(out.starts).toHaveLength(1);
});

for (const mode of ["early", "poll", "search", "pending"] as const) {
  test(`取消 ${mode}`, async ({ page }) => {
    const out = await run(page, [search], mode);
    expect(out.result.status).toBe("cancelled");
    if (mode !== "pending") {
      const command = mode === "search" ? "search_cancel" : "ai_fetch_cancel";
      expect(out.calls.filter(c => c === command)).toHaveLength(1);
    }
  });
}

test("429 不重试，不回显原始错误", async ({ page }) => {
  const out = await run(page, [], "429");
  expect(out.starts).toHaveLength(1);
  expect(out.result.status).toBe("error");
  expect(out.result.httpStatus).toBe(429);
  expect(JSON.stringify(out.result)).not.toContain("SECRET");
});

test("停止于第 12 步", async ({ page }) => {
  const out = await run(page, Array(12).fill(search));
  expect(out.starts).toHaveLength(12);
  expect(out.result.status).toBe("step_limit");
});

test("工具合计至多六万字符，丢弃的原文不进入预览", async ({ page }) => {
  const out = await run(page, [search, ...Array(10).fill(read), NOT_FOUND + "\n书中未找到"], "long");
  const last = out.result.requests.at(-1)!;
  expect(last.chars).toBe(56003);
  expect(out.starts.at(-1)!.body.split("书".repeat(8000))).toHaveLength(8);
});

function turn(question: string, text: string, status: AnswerStatus = "complete"): StoredMessage[] {
  return [
    { v: 1, role: "user", text: question, context: [] },
    { v: 1, role: "assistant", answer: {
      text, status, sources: [], steps: [], requests: [], citations: [], grounding: "uncited",
    } },
  ];
}

for (const endpoint of ["chat", "responses", "messages"] as const) {
  test(`${endpoint} 每轮只发送最近的完整历史，按请求体核对四万字符边界`, async ({ page }) => {
    const preset = PRESETS.find(p => p.endpoint === endpoint)!;
    const long = "📚".repeat(39994);
    const history: StoredMessage[] = [
      ...turn("最早", "超出预算"),
      ...turn("一", long + "[^1]"),
      ...turn("中断", "部分回答", "cancelled"),
      ...turn("错误", "", "error"),
      ...turn("无效", "[^9]"),
      { v: 1, role: "user", text: "孤立", context: [] },
      ...turn("二", "正文📖！[^2]"),
      { v: 1, role: "user", text: "未答", context: [] },
    ];
    const out = await run(page, [search, "ok"], "normal", false, preset, history);
    expect(out.result.status).toBe("complete");
    expect(out.starts).toHaveLength(2);
    expect(out.confirmed[0]!.history).toEqual({ messages: 4, chars: 40000 });
    for (const [i, start] of out.starts.entries()) {
      const body = JSON.parse(start.body);
      type Message = { role: string; content: string | { text: string }[] };
      const messages: Message[] = body.input ?? body.messages;
      const sent = messages.filter(m => m.role === "user" || m.role === "assistant")
        .map(m => ({ role: m.role, text: typeof m.content === "string"
          ? m.content : m.content?.map(part => part.text).join("") }));
      expect(sent[4]?.text).toContain("火炬照明范围");
      const prior = sent.slice(0, 4);
      expect(prior).toEqual([
        { role: "user", text: "一" }, { role: "assistant", text: long },
        { role: "user", text: "二" }, { role: "assistant", text: "正文📖！" },
      ]);
      expect(out.result.requests[i]!.history).toEqual({
        messages: prior.length, chars: prior.reduce((total, m) => total + Array.from(m.text).length, 0),
      });
      expect(start.body).not.toMatch(/超出预算|中断|部分回答|错误|无效|孤立|未答|\[\^2\]/);
    }
  });
}

test("最近一轮本身过长时只发送当前提问", async ({ page }) => {
  const history = [...turn("过往问题", "旧回答"), ...turn("新问题", "长".repeat(40000))];
  const out = await run(page, ["ok"], "normal", false, undefined, history);
  expect(out.starts[0]!.body).not.toMatch(/过往问题|旧回答|新问题|长长长/);
  expect(out.result.requests[0]!.history).toEqual({ messages: 0, chars: 0 });
});
