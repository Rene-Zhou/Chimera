import { expect, test } from "@playwright/test";
import { PRESETS } from "../../src/agent/presets";
import type { Answer, StoredMessage } from "../../src/agent/types";
import { run } from "./browser";
import { book, exact, search, target } from "./fixtures";

for (const endpoint of ["chat", "responses", "messages"] as const) {
  const preset = PRESETS.find(p => p.endpoint === endpoint)!;

  test(`H4-B ${endpoint} 来源缺少上下文、引用或任一发送记录时略去整轮`, async ({ page }) => {
    const history: StoredMessage[] = [];
    const previous: Answer = {
      text: exact, status: "complete", sources: [], steps: [], requests: [], citations: [], grounding: "uncited",
    };
    for (const field of ["context", "citation", "excerpt"]) {
      const answer = structuredClone(previous);
      if (field === "citation") answer.citations.push({
        number: 1, title: "old", section_path: [], locator: { ...target, quote: { exact } },
      });
      if (field === "excerpt") {
        const request = { host: "old.invalid", model: "old", fresh: [], excerpts: [], chars: 0 };
        answer.requests.push(request, {
          ...request, excerpts: [{ ...target, source: "read", title: "old", text: exact }], fresh: [0], chars: exact.length,
        });
      }
      history.push({ v: 1, role: "user", text: "synthetic-old-" + field,
        context: field === "context" ? [{ kind: "page", book, title: "old", locator: target }] : [] },
        { v: 1, role: "assistant", answer });
    }
    history.push({ v: 1, role: "user", text: "甲问", context: [] },
      { v: 1, role: "assistant", answer: { ...previous, text: "甲答" } });
    const out = await run(page, ["ok"], "history", false, preset, history);
    expect(out.starts[0]!.body).not.toContain(exact);
    expect(out.starts[0]!.body).not.toContain("synthetic-old");
    expect(out.starts[0]!.body).toContain("甲答");
    expect(out.result.requests[0]!.history).toEqual({ messages: 2, chars: 4, omitted: 3 });
  });

  test(`M2 ${endpoint} 提问代次过期时停止授权并保留错误码`, async ({ page }) => {
    const out = await run(page, ["ok"], "cleared", true, preset);
    expect(out.grantEpoch).toBe("epoch-at-click");
    expect(out.calls).toEqual(["agent_grant_open"]);
    expect(out.result).toMatchObject({ status: "error", error: "history_cleared", requests: [] });
    for (const mode of ["clearAtStart", "clearAtPoll"] as const) {
      const pending = await run(page, [search, "ok"], mode, true, preset);
      expect(pending.attempts).toHaveLength(1);
      expect(pending.result).toMatchObject({ status: "error", error: "history_cleared" });
      expect(pending.marked).toBe(mode === "clearAtStart" ? 0 : 1);
    }
  });

  test(`H5 ${endpoint} 提前应答使 start 失败，不能把片段标为已发或继续工具循环`, async ({ page }) => {
    const out = await run(page, [search, "ok"], "not_delivered", true, preset);
    expect(out.attempts).toHaveLength(1);
    expect(out.attempts[0]!.body).toContain(exact);
    expect(out.attempts[0]!.confirmation).toBe("not_required");
    expect(out.result).toMatchObject({ status: "error", error: "not_delivered", requests: [] });
    expect(out.marked).toBe(0);
    expect(out.calls).not.toContain("ai_fetch_poll");
    // 不能确定是否送达的失败仍要列出，但标为不确定。
    const cut = await run(page, [search, "ok"], "stream_error", true, preset);
    expect(cut.result.requests).toMatchObject([{ uncertain: true }]);
    expect(cut.marked).toBe(0);
  });
}
