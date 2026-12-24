import { expect, test } from "@playwright/test";
import type { Answer, StoredMessage } from "../../src/agent/types";
import { PRESETS } from "../../src/agent/presets";
import { run } from "./browser";
import { answer, book, cite, open, read, search } from "./fixtures";

test("授权失败即停止，不读取上下文", async ({ page }) => {
  const out = await run(page, ["ok"], "grantDenied", true);
  expect(out.calls).toEqual(["agent_grant_open"]);
  expect(out.result).toMatchObject({ status: "error", error: "session_closed", sources: [], requests: [] });
});

test("H3 确认时更改提供方，后续请求仍绑定初始版本且不重试", async ({ page }) => {
  const out = await run(page, [search, read, answer], "changed");
  expect(out.attempts.map(s => s.revision)).toEqual(["initial", "initial"]);
  expect(out.result).toMatchObject({ status: "error", error: "provider_changed" });
  expect(out.calls).not.toContain("agent_read");
  expect(out.confirmed).toHaveLength(1);
});

test("H4 仅通过问答专用命令领取检索结果，不转发已移出的命中", async ({ page }) => {
  const out = await run(page, [search, "ok"], "removed");
  expect(out.calls).toContain("agent_search_status");
  expect(out.calls).not.toContain("search_status");
  expect(out.starts).toHaveLength(2);
  expect(out.starts[1]!.body).not.toContain("火炬📚");
  expect(out.confirmed).toHaveLength(0);
});

test("H4 确认附加上下文时关闭会话，首个请求也不得发出", async ({ page }) => {
  const out = await run(page, ["ok"], "closed", true);
  expect(out.confirmed).toHaveLength(1);
  expect(out.starts).toHaveLength(0);
  expect(out.checks).toEqual([[book]]);
  expect(out.result).toMatchObject({ status: "error", error: "session_closed" });
});

test("H4 确认新命中时撤销书籍，复核上下文及所有已收集书后终止", async ({ page }) => {
  const out = await run(page, [search, "ok"], "revoked", true);
  expect(out.starts).toHaveLength(1);
  expect(out.checks.map(books => [...books].sort())).toEqual([[book], [book, "b".repeat(64)]]);
  expect(out.calls.filter(c => ["confirm", "agent_scope_check", "ai_fetch_start"].includes(c)))
    .toEqual(["agent_scope_check", "confirm", "ai_fetch_start", "agent_scope_check", "confirm", "ai_fetch_start"]);
  expect(out.result).toMatchObject({ status: "error", error: "not_found" });
});

test("H4 即使没有新片段也在发送前复核全部书", async ({ page }) => {
  const out = await run(page, [search, read, cite, answer], "revokedLater");
  expect(out.checks).toEqual([[], [book], [book], [book]]);
  expect(out.confirmed).toHaveLength(2);
  expect(out.starts).toHaveLength(3);
  expect(out.result).toMatchObject({ status: "error", error: "not_found" });
});

for (const endpoint of ["chat", "responses", "messages"] as const) {
  test(`M3 ${endpoint} 实发的随机书中字段都在当轮预览中`, async ({ page }) => {
    const preset = PRESETS.find(p => p.endpoint === endpoint)!;
    const out = await run(page, [
      search, { name: "toc", args: { book } }, read, cite, open, answer,
    ], "fields", true, preset);
    expect(out.result.status).toBe("complete");
    expect(out.starts).toHaveLength(6);
    expect(out.result.suggested).toBe(1);
    const seen = new Set<string>();
    for (const [i, start] of out.starts.entries()) {
      const request = out.result.requests[i]!;
      const preview = JSON.stringify(request.excerpts);
      for (const excerpt of request.excerpts) {
        for (const field of [excerpt.book, excerpt.path, excerpt.title, excerpt.text]) {
          expect(start.body).toContain(field);
        }
      }
      for (const [key, value] of Object.entries(out.fields)) {
        if (start.body.includes(value)) {
          seen.add(key);
          expect(preview, `请求 ${i + 1} 未披露 ${key}`).toContain(value);
        } else {
          expect(preview, `预览多出 ${key}`).not.toContain(value);
        }
      }
    }
    expect(out.confirmed[0]!.excerpts[0]!.title).toBe(out.fields.readTitle);
    expect(JSON.stringify(out.updates)).not.toContain(out.fields.contextTitle);
    expect(JSON.stringify(out.updates)).not.toContain(out.fields.contextFragment);
    expect([...seen].sort()).toEqual([
      "contextPath", "pageText", "readTitle", "searchPath", "searchTitle", "selection",
      "snippet", "tocPath", "tocTitle",
    ]);
    expect(out.confirmed).toEqual(out.result.requests.filter(r => r.fresh.length));
  });
}

test("M4 反复 open 只能建议一次，不触发导航", async ({ page }) => {
  const out = await run(page, [search, read, cite, open, open, answer]);
  expect(out.opened).toBe(0);
  expect(out.result.suggested).toBe(1);
  expect(out.result.steps.filter(s => s.tool === "open").map(s => s.state)).toEqual(["done", "failed"]);
  for (const snapshot of out.updates) {
    if (snapshot.suggested !== undefined) {
      expect(snapshot.citations.map(c => c.number)).toContain(snapshot.suggested);
    }
  }
});

test("M4 未出现在最终正文的编号不得保留建议", async ({ page }) => {
  const out = await run(page, [search, read, cite, open, "无引用"]);
  expect(out.opened).toBe(0);
  expect(out.result.citations).toEqual([]);
  for (const snapshot of out.updates) expect(snapshot).not.toHaveProperty("suggested");
});

function pair(text: string, answer: Answer): StoredMessage[] {
  return [{ v: 1, role: "user", text, context: [] }, { v: 1, role: "assistant", answer }];
}

for (const endpoint of ["chat", "responses", "messages"] as const) {
  const preset = PRESETS.find(p => p.endpoint === endpoint)!;

  test(`H4-B ${endpoint} 撤销来源时同时略去直接和间接依赖的整轮问答`, async ({ page }) => {
    const first = await run(page, [search, read, cite, answer], "normal", false, preset);
    expect(first.result.sources).toEqual([book]);
    const history = pair("甲问", first.result);
    const second = await run(page, ["乙答"], "normal", false, preset, history);
    expect(second.grants).toEqual([[book]]);
    expect(second.starts[0]!.body).toContain("四十二米");
    expect(second.starts[0]!.books).toEqual([book]);
    expect(second.result.sources).toEqual([book]);
    const other = "b".repeat(64);
    const legacy = { ...second.result, text: "旧答" };
    delete legacy.sources;
    history.push(...pair("乙问", second.result), ...pair("旧问", legacy),
      ...pair("中断", { ...legacy, status: "cancelled" }), ...pair("空白", { ...legacy, text: "[^9]" }),
      ...pair("混问", { ...second.result, text: "混答", sources: [other, book] }),
      ...pair("丙问", { ...second.result, text: "丙答", sources: [other] }));
    const out = await run(page, ["新答"], "history", false, preset, history);
    expect(out.grants[0]!.sort()).toEqual([book, other]);
    expect(out.starts[0]!.body).not.toMatch(/甲问|四十二米|乙问|乙答|旧问|旧答|混问|混答/);
    expect(out.starts[0]!.body).toContain("丙答");
    expect(out.starts[0]!.books).toEqual([other]);
    expect(out.checks).toEqual([[other]]);
    expect(out.result.sources).toEqual([other]);
    expect(out.result.requests[0]!.history).toEqual({ messages: 2, chars: 4, omitted: 4 });
  });

  test(`H5 ${endpoint} 后续工具请求仅确认新命中，复核实发历史和上下文来源`, async ({ page }) => {
    const other = "b".repeat(64);
    const beyond = "c".repeat(64);
    const previous: Answer = {
      text: "历史", status: "complete", sources: [other], steps: [], requests: [], citations: [], grounding: "uncited",
    };
    const history = [
      ...pair("过长", { ...previous, text: "早".repeat(40000), sources: [beyond] }),
      ...pair("问题", previous),
    ];
    const out = await run(page, [search, "ok"], "later", true, preset, history);
    expect(out.grants[0]!.sort()).toEqual([other, beyond]);
    expect(out.required).toEqual([false, false, true]);
    expect(out.confirmed.map(r => r.fresh)).toEqual([[0, 1], [2], [2]]);
    expect(out.attempts.map(r => r.confirmation)).toEqual(["confirmed", "not_required", "confirmed"]);
    expect(out.result.requests).toHaveLength(2);
    for (const attempt of out.attempts) expect(attempt.books.sort()).toEqual([book, other]);
    expect(out.result.sources!.sort()).toEqual([book, other]);
    expect(out.result.requests[1]!.history).toEqual({ messages: 2, chars: 4 });
  });

  test(`H5 ${endpoint} 强制确认保留新片段，换请求编号原样重发一次`, async ({ page }) => {
    const out = await run(page, [read, "ok"], "required", true, preset);
    expect(out.required).toEqual([false, true]);
    expect(out.confirmed[0]!.fresh).toEqual([0, 1]);
    expect(out.confirmed[1]).toEqual(out.confirmed[0]);
    expect(out.attempts.map(r => r.confirmation)).toEqual(["not_required", "confirmed", "none_new"]);
    const [before, retry] = out.attempts;
    expect(retry!.requestId).not.toBe(before!.requestId);
    expect(retry).toEqual({ ...before, requestId: retry!.requestId, confirmation: "confirmed" });
    expect(out.result.requests.map(r => r.fresh)).toEqual([[0, 1], []]);
    expect(out.result.status).toBe("complete");
  });

  for (const mode of ["twice", "refuse", "stale"] as const) {
    test(`H5 ${endpoint} 强制确认未通过 ${mode}，没有发送记录`, async ({ page }) => {
      const out = await run(page, ["ok"], mode, true, preset);
      expect(out.required).toEqual([false, true]);
      expect(out.confirmed[1]!.fresh).toEqual([0, 1]);
      expect(out.attempts).toHaveLength(mode === "twice" ? 2 : 1);
      expect(out.result.sources).toEqual([book]);
      if (mode === "twice") expect(out.result.error).toBe("confirmation_required");
      else expect(out.result.status).toBe("declined");
      for (const update of out.updates) expect(update.requests).toEqual([]);
    });
  }

  test(`${endpoint} 联网前拒绝与在途错误分别记账`, async ({ page }) => {
    for (const mode of ["disabled", "network_error", "timeout", "early"] as const) {
      const out = await run(page, ["ok"], mode, true, preset);
      expect(out.result.requests).toHaveLength(mode === "disabled" ? 0 : 1);
      expect(out.result.sources).toEqual([book]);
      if (mode === "early") expect(out.result.status).toBe("cancelled");
      else expect(out.result.error).toBe(mode === "disabled" ? "ai_disabled" : mode);
    }
  });
}
