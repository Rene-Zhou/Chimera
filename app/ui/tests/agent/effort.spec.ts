import { test, expect } from "@playwright/test";
import type { AiEffort, AiEndpoint } from "../../../ipc/agent";
import { PRESETS, type ProviderPreset } from "../../src/agent/presets";
import { answer, cite, read, search } from "./fixtures";
import { run } from "./browser";

function preset(id: string, effort: AiEffort, change: Partial<ProviderPreset> = {}): ProviderPreset {
  const service = { ...PRESETS.find(p => p.id === id)!, ...change };
  return { ...service, models: [{ id: "other", effort: "minimal" }, { id: service.model, effort }] };
}

const disabled = { thinking: { type: "disabled" } };
const cases: [string, AiEffort, Record<string, unknown>, Partial<ProviderPreset>?][] = [
  ["deepseek", "default", {}, { endpoint: "responses" }],
  ["openrouter", "default", {}],
  ["qwen", "default", {}, { endpoint: "responses" }],
  ["deepseek", "low", { thinking: { type: "enabled" }, reasoning_effort: "low" }],
  ["deepseek", "max", { thinking: { type: "enabled" }, reasoning_effort: "max" }, { model: "deepseek-v4-pro" }],
  ["deepseek", "max", { reasoning: { effort: "max" } }, { endpoint: "responses" }],
  ["deepseek", "high", { output_config: { effort: "high" } }, { endpoint: "messages", baseUrl: "https://api.deepseek.com/anthropic/v1" }],
  ["openai", "max", { reasoning: { effort: "max" } }],
  ["openai", "xhigh", { reasoning_effort: "xhigh" }, { endpoint: "chat", model: "gpt-5.2" }],
  ["openai", "minimal", { reasoning_effort: "minimal" }, { endpoint: "chat", model: "gpt-5-mini", baseUrl: "https://custom.invalid/v1" }],
  ["openai", "medium", { reasoning: { effort: "medium" } }, { model: "gpt-5.4", baseUrl: "https://custom.invalid/v1" }],
  ["anthropic", "xhigh", { thinking: { type: "adaptive" }, output_config: { effort: "xhigh" } }],
  ["anthropic", "max", { thinking: { type: "adaptive" }, output_config: { effort: "max" } },
    { model: "claude-sonnet-4-6", baseUrl: "https://custom.invalid/v1" }],
  ["openrouter", "high", { reasoning: { effort: "high" } }],
  ["openrouter", "high", { reasoning: { effort: "high" } }, { endpoint: "responses" }],
  ["openrouter", "xhigh", { reasoning: { effort: "xhigh" } }, { model: "deepseek/deepseek-v4-pro" }],
  ["gemini", "minimal", { reasoning_effort: "minimal" }],
  ["kimi", "low", { reasoning_effort: "low" }],
  ["kimi-cn", "on", { thinking: { type: "enabled" } }, { model: "kimi-k2.6" }],
  ["glm", "max", { reasoning_effort: "max" }],
  ["glm-cn", "on", { thinking: { type: "enabled" } }, { model: "glm-5.1" }],
  ["qwen", "xhigh", { reasoning_effort: "xhigh" }],
  ["qwen-cn", "on", { enable_thinking: true }, { model: "qwen3.5-plus", baseUrl: "https://ws-test.cn-beijing.maas.aliyuncs.com/compatible-mode/v1" }],
  ["qwen-cn", "medium", { reasoning_effort: "medium" }, { model: "kimi-k3.1-pro" }],
  ["qwen", "high", { reasoning: { effort: "high" } }, { endpoint: "responses" }],
  ["qwen", "low", { output_config: { effort: "low" } }, { endpoint: "messages", baseUrl: "https://dashscope-intl.aliyuncs.com/apps/anthropic/v1" }],
];

function controls(body: Record<string, unknown>) {
  return Object.fromEntries(["reasoning_effort", "thinking", "enable_thinking", "reasoning", "output_config"]
    .filter(key => key in body).map(key => [key, body[key]]));
}

for (const [id, effort, expected, change] of cases) {
  const service = preset(id, effort, change);
  test(`${id} ${service.endpoint} ${service.model} ${effort} 四轮保持选择与推理上下文`, async ({ page }) => {
    const out = await run(page, [search, read, cite, answer], "thinking", false, service);
    expect(out.result.status).toBe("complete");
    expect(out.result.text).toBe(answer);
    expect(out.attempts).toHaveLength(4);
    expect(JSON.stringify(out.updates)).not.toMatch(/PRIVATE-|sig-\d/);
    for (const [i, start] of out.starts.entries()) {
      const body = JSON.parse(start.body);
      const fields = controls(body);
      expect(fields).toMatchObject(expected);
      expect(Object.keys(fields).sort()).toEqual(Object.keys(expected).sort());
      if (service.endpoint === "responses" && id !== "openai") expect(body.include).toBeUndefined();
      for (let j = 0; j < i; j++) {
        const hidden = "PRIVATE-" + j;
        if (service.endpoint === "responses") {
          const block = id === "deepseek" ? { content: [{ type: "reasoning_text", text: hidden }] }
            : id === "qwen" ? { summary: [{ type: "summary_text", text: hidden }] }
            : { encrypted_content: hidden };
          expect(body.input).toContainEqual(expect.objectContaining({ type: "reasoning", ...block }));
        } else {
          const assistant = body.messages.filter((m: { role: string }) => m.role === "assistant")[j];
          if (service.endpoint === "messages") {
            expect(assistant.content).toContainEqual({ type: "thinking", thinking: hidden, signature: "sig-" + j });
          } else if (id === "gemini") expect(assistant.tool_calls[0].extra_content.google.thought_signature).toBe(hidden);
          else if (id === "openrouter") expect(assistant.reasoning_details).toEqual([{ type: "reasoning.encrypted", data: hidden, index: 0 }]);
          else expect(assistant.reasoning_content).toBe(hidden);
        }
      }
    }
  });
}

for (const [id, endpoint, expected, model] of [
  ["deepseek", "chat", disabled], ["deepseek", "responses", { reasoning: { effort: "none" } }],
  ["deepseek", "messages", disabled], ["openai", "responses", { reasoning: { effort: "none" } }, "gpt-5.4"],
  ["openai", "chat", { reasoning_effort: "none" }, "gpt-5.2"], ["kimi", "chat", disabled, "kimi-k2.5"],
  ["anthropic", "messages", disabled, "claude-sonnet-4-6"],
  ["glm", "chat", disabled, "glm-5"], ["qwen", "chat", { enable_thinking: false }, "deepseek-v4-pro"],
] as [string, AiEndpoint, object, string?][]) {
  test(`${id} ${endpoint} 关闭只发送该服务接受的字段`, async ({ page }) => {
    const out = await run(page, [answer], "normal", false, preset(id, "off", { endpoint, ...(model && { model }) }));
    expect(out.result.status).toBe("complete");
    expect(controls(JSON.parse(out.starts[0]!.body))).toEqual(expected);
  });
}

for (const service of [
  preset("deepseek", "default"), preset("deepseek", "medium", { endpoint: "responses" }),
  preset("deepseek", "max", { baseUrl: "https://api.deepseek.com.invalid/v1" }),
  preset("openai", "default"), preset("anthropic", "default"),
]) {
  test(`${service.model} ${service.endpoint} ${service.baseUrl} 默认或失效档位不加参数`, async ({ page }) => {
    const out = await run(page, [search, answer], "normal", false, service);
    expect(out.starts).toHaveLength(2);
    for (const request of out.starts) {
      const fields = controls(JSON.parse(request.body));
      // SDK 对 Opus 5.6 已有的默认 block_binding 不属于用户配置。
      if (service.endpoint === "messages") expect(fields).toEqual({
        thinking: { type: "adaptive", block_binding: { prefix_mismatch_behavior: "drop_block" } },
      });
      else expect(fields).toEqual({});
    }
  });
}

for (const mode of ["400", "429", "poll", "changed"] as const) {
  test(`已选档位 ${mode} 不降级或重放`, async ({ page }) => {
    const out = await run(page, [search], mode, false, preset("deepseek", "max"));
    expect(out.result.status).toBe(mode === "poll" ? "cancelled" : "error");
    if (mode === "400" || mode === "429") expect(out.result.httpStatus).toBe(Number(mode));
    expect(JSON.stringify(out.updates)).not.toContain("SECRET");
    expect(out.starts).toHaveLength(1);
    expect(out.attempts).toHaveLength(mode === "changed" ? 2 : 1);
    for (const attempt of out.attempts) expect(JSON.parse(attempt.body).reasoning_effort).toBe("max");
  });
}
