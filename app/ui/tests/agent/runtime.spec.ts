import { test, expect } from "@playwright/test";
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
  expect(out.opened).toBe(1);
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
  expect(out.starts[2]!.body).not.toMatch(/火炬隐藏|其他/);
});

test("查无依据", async ({ page }) => {
  expect((await run(page, ["书中未找到[^99]"])).result.grounding).toBe("not_found");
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
  const out = await run(page, [search, ...Array(10).fill(read), "书中未找到"], "long");
  const last = out.result.requests.at(-1)!;
  expect(last.chars).toBe(56003);
  expect(out.starts.at(-1)!.body.split("书".repeat(8000))).toHaveLength(8);
});
