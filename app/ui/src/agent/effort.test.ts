import { describe, expect, it } from "vitest";
import type { AiEffort, AiEndpoint, Provider } from "../../../ipc/agent";
import { effortOptions, selectedEffort } from "./effort";
import { PRESETS } from "./presets";

function service(host: string, endpoint: AiEndpoint, model: string): Provider {
  const origin = "https://" + host;
  return {
    id: "service", name: "service", host, origin, baseUrl: origin + "/v1", endpoint, model,
    hasKey: true, insecure: false, keyStatus: "present", revision: "initial",
  };
}

describe("按服务、协议和精确模型 ID 提供思考档位", () => {
  it.each(PRESETS)("$id 预设至少支持一项明确选择", preset => {
    const provider = service(new URL(preset.baseUrl).host, preset.endpoint, preset.model);
    const choices = effortOptions(provider);
    expect(choices[0]).toBe("default");
    expect(choices.length).toBeGreaterThan(1);
    expect(new Set(choices).size).toBe(choices.length);
    expect(selectedEffort(provider)).toBe("default");
  });

  const cases: [string, AiEndpoint, string, AiEffort[]][] = [
    ["api.deepseek.com", "chat", "deepseek-v4-flash", ["off", "low", "high", "max"]],
    ["api.deepseek.com", "responses", "deepseek-flash", ["off", "low", "high", "max"]],
    ["api.deepseek.com", "messages", "deepseek-v4-pro", ["off", "low", "high", "max"]],
    ["api.deepseek.com", "chat", "deepseek-reasoner", []],
    ["api.deepseek.com.invalid", "chat", "deepseek-flash", []],
    ["api.openai.com", "chat", "gpt-6.3-astra", []],
    ["api.openai.com", "responses", "gpt-6.3-astra", ["low", "medium", "high", "xhigh", "max"]],
    ["api.openai.com", "messages", "claude-sonnet-4-6", []],
    ["custom.invalid", "responses", "gpt-5-mini-2025-08-07", ["minimal", "low", "medium", "high"]],
    ["custom.invalid", "chat", "o3-mini", ["low", "medium", "high"]],
    ["custom.invalid", "chat", "gpt-5.2-chat-latest", []],
    ["custom.invalid", "chat", "gpt-4o", []],
    ["custom.invalid", "chat", "some/gpt-5.2", []],
    ["custom.invalid", "chat", "my-model", []],
    ["custom.invalid", "messages", "claude-sonnet-4-6", ["off", "low", "medium", "high", "max"]],
    ["custom.invalid", "messages", "claude-invented-5", []],
    ["openrouter.ai", "chat", "deepseek/deepseek-v4-pro", ["high", "xhigh"]],
    ["openrouter.ai", "chat", "anthropic/claude-opus-4.6", ["off", "low", "medium", "high", "max"]],
    ["openrouter.ai", "chat", "openai/gpt-6.2-sol", ["low", "medium", "high", "xhigh", "max"]],
    ["generativelanguage.googleapis.com", "chat", "gemini-helium", ["minimal", "low", "medium", "high", "xhigh"]],
    ["api.moonshot.ai", "chat", "kimi-k2.6", ["off", "on"]],
    ["api.moonshot.cn", "chat", "kimi-k2.7-code", []],
    ["api.moonshot.cn", "chat", "kimi-k3.1-pro", ["low", "high", "max"]],
    ["open.bigmodel.cn", "chat", "glm-5.1", ["off", "on"]],
    ["api.z.ai", "chat", "glm-5.2", ["off", "high", "max"]],
    ["api.z.ai", "chat", "glm-5.4", ["low", "high", "max"]],
    ["dashscope.aliyuncs.com", "chat", "deepseek-v4-pro", ["off", "high", "max"]],
    ["dashscope-intl.aliyuncs.com", "chat", "kimi-k3.1-pro", ["off", "low", "medium", "high", "max"]],
    ["test.cn-beijing.maas.aliyuncs.com", "chat", "qwen4-max", ["off", "low", "high", "xhigh"]],
    ["dashscope.aliyuncs.com.invalid", "chat", "qwen4-max", []],
  ];
  it.each(cases)("%s %s %s", (host, endpoint, model, levels) => {
    const provider = service(host, endpoint, model);
    expect(effortOptions(provider)).toEqual(["default", ...levels]);
    for (const effort of levels) {
      provider.models = [{ id: "other", effort: "default" }, { id: model, effort }];
      expect(selectedEffort(provider)).toBe(effort);
    }
  });

  it("原预设与已存档位不能覆盖新服务、新协议或新模型的能力", () => {
    const provider = service("api.deepseek.com", "chat", "deepseek-v4-pro");
    provider.preset = "deepseek";
    provider.models = [{ id: provider.model, effort: "low" }, { id: "other", effort: "max" }];
    expect(selectedEffort(provider)).toBe("low");
    expect(selectedEffort({ ...provider, host: "dashscope.aliyuncs.com" })).toBe("default");
    expect(selectedEffort({ ...provider, model: "deepseek-flash" })).toBe("default");
    const gpt = service("api.openai.com", "responses", "gpt-6.3-astra");
    gpt.models = [{ id: gpt.model, effort: "max" }];
    expect(selectedEffort({ ...gpt, endpoint: "chat" })).toBe("default");
  });
});
