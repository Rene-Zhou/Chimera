import { expect, test } from "@playwright/test";
import { PRESETS } from "../../src/agent/presets";
import { run } from "./browser";
import { answer, book, cite, open, read, search } from "./fixtures";

test("H3 确认时更改提供方，后续请求仍绑定初始版本且不重试", async ({ page }) => {
  const out = await run(page, [search, read, answer], "changed");
  expect(out.starts.map(s => s.revision)).toEqual(["initial", "initial"]);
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
    .toEqual(["confirm", "agent_scope_check", "ai_fetch_start", "confirm", "agent_scope_check"]);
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
    expect([...seen].sort()).toEqual([
      "contextPath", "contextTitle", "pageText", "readTitle", "searchPath", "searchTitle", "selection",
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
