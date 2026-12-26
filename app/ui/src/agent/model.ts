import { createAnthropic } from "@ai-sdk/anthropic";
import { createOpenAI } from "@ai-sdk/openai";
import { createOpenAICompatible } from "@ai-sdk/openai-compatible";
import { wrapLanguageModel, type LanguageModelMiddleware, type ToolLoopAgentSettings } from "ai";
import { z } from "zod";
import type { AiEffort, Provider } from "../../../ipc/agent";
import { effortOptions, isBailian, selectedEffort } from "./effort";

type Options = NonNullable<ToolLoopAgentSettings["providerOptions"]>;

function options({ host, endpoint, model }: Provider, effort: AiEffort, customResponses: boolean): Options {
  const value = effort === "off" ? "none" : effort;
  if (endpoint === "responses") {
    // 兼容模型另行写入 effort。forceReasoning 会附加 DeepSeek 不支持的 include。
    return effort === "default" || customResponses
      ? { openai: { store: false } }
      : { openai: { store: false, reasoningEffort: value, reasoningSummary: null } };
  }
  if (effort === "default") return {};
  if (endpoint === "messages") {
    if (effort === "off") return { anthropic: { thinking: { type: "disabled" } } };
    // DeepSeek 和百炼默认开启，显式 enabled 会让 SDK 添加额外的 1024 token 预算。
    if (!model.startsWith("claude-") || model.startsWith("claude-opus-4-5")) return { anthropic: { effort } };
    return { anthropic: { effort, thinking: { type: "adaptive" } } };
  }
  // openai-compatible 将同名 provider 的扩展原样放在顶层，并负责回传 reasoning_content 和 Gemini 签名。
  if (host === "openrouter.ai") return { chimera: { reasoning: { effort: value } } };
  if (host === "api.deepseek.com") {
    return { chimera: effort === "off" ? { thinking: { type: "disabled" } }
      : { thinking: { type: "enabled" }, reasoningEffort: effort } };
  }
  if (isBailian(host)) {
    if (effort === "on" || effort === "off") return { chimera: { enable_thinking: effort === "on" } };
  } else if (effort === "on" || (effort === "off" && /^(kimi-|glm-)/.test(model))) {
    return { chimera: { thinking: { type: effort === "off" ? "disabled" : "enabled" } } };
  }
  return { chimera: { reasoningEffort: value } };
}

const reasoningItem = z.object({
  type: z.literal("reasoning"), id: z.string().optional(), signature: z.string().nullish(),
  encrypted_content: z.string().nullish(),
  summary: z.array(z.object({ type: z.literal("summary_text"), text: z.string() })).optional(),
  content: z.array(z.object({ type: z.literal("reasoning_text"), text: z.string() })).optional(),
});
const routerChunk = z.object({
  choices: z.array(z.object({ delta: z.object({ reasoning_details: z.array(z.object({
    type: z.enum(["reasoning.text", "reasoning.summary", "reasoning.encrypted"]),
    id: z.string().nullish(), format: z.string().nullish(), index: z.number().nullish(),
    text: z.string().nullish(), signature: z.string().nullish(), summary: z.string().nullish(), data: z.string().nullish(),
  })) }) })),
});

// 这两类续传字段没有 SDK 对应物。只在本次循环内按工具轮次保存，原始块不进入回答或历史。
function continuation(responses: boolean) {
  const rounds: object[][] = [];
  const middleware: LanguageModelMiddleware = {
    transformParams: async ({ params }) => ({ ...params, includeRawChunks: true }),
    async wrapStream({ doStream }) {
      const result = await doStream();
      const blocks: object[] = [];
      rounds.push(blocks);
      return { ...result, stream: result.stream.pipeThrough(new TransformStream({
        transform(part, controller) {
          if (part.type !== "raw") return controller.enqueue(part);
          const raw = part.rawValue;
          if (!raw || typeof raw !== "object") return;
          if (responses) {
            if (!("type" in raw) || raw.type !== "response.output_item.done" || !("item" in raw)) return;
            const item = reasoningItem.safeParse(raw.item);
            // SDK 在 store:false 下只保留密文。无密文时回传原始明文块或摘要。
            if (item.success && !item.data.encrypted_content) blocks.push(item.data);
          } else {
            const event = routerChunk.safeParse(raw);
            if (event.success && event.data.choices[0]) blocks.push(...event.data.choices[0].delta.reasoning_details);
          }
        },
      })) };
    },
  };
  function restore(body: Record<string, unknown>) {
    let round = 0;
    if (responses && Array.isArray(body.input)) {
      // 一轮可有多个并行函数，只在本轮第一个调用前回传思考块。
      let pending = false;
      body.input = body.input.flatMap(item => {
        if (item.type === "function_call_output") pending = false;
        if (item.type !== "function_call" || pending) return [item];
        pending = true;
        return [...(rounds[round++] ?? []), item];
      });
    } else if (Array.isArray(body.messages)) {
      for (const message of body.messages) {
        if (message.role !== "assistant" || !message.tool_calls) continue;
        const details = rounds[round++];
        if (details?.length) message.reasoning_details = details;
      }
    }
  }
  return { middleware, restore, hasBlocks: () => rounds.some(round => round.length > 0) };
}

/** 每次提问只创建一次模型和选项，工具轮次复用。默认不写入任何档位参数。 */
export function modelSettings(provider: Provider, fetch: typeof globalThis.fetch) {
  const { endpoint, model, host } = provider;
  const effort = selectedEffort(provider);
  const customResponses = endpoint === "responses"
    && (host === "api.deepseek.com" || host === "openrouter.ai" || isBailian(host));
  const override = customResponses && effort !== "default";
  // 服务可能默认开启思考。只在实际收到续传块后补回，不改变首轮或没有思考块的请求。
  const carry = effort !== "off" && (customResponses || host === "openrouter.ai") && effortOptions(provider).length > 1
    ? continuation(customResponses) : undefined;
  const send: typeof fetch = override || carry ? (url, init) => {
    if (!override && !carry?.hasBlocks()) return fetch(url, init);
    if (typeof init?.body !== "string") throw Error();
    const body = JSON.parse(init.body);
    if (override) body.reasoning = { effort: effort === "off" ? "none" : effort };
    carry?.restore(body);
    return fetch(url, { ...init, body: JSON.stringify(body) });
  } : fetch;
  const settings = { apiKey: "CHIMERA_PLACEHOLDER", baseURL: "https://provider.invalid/v1", fetch: send };
  const languageModel = endpoint === "messages" ? createAnthropic(settings)(model)
    : endpoint === "responses" ? createOpenAI(settings).responses(model)
    : createOpenAICompatible({ ...settings, name: "chimera" }).chatModel(model);
  return {
    model: carry ? wrapLanguageModel({ model: languageModel, middleware: carry.middleware }) : languageModel,
    providerOptions: options(provider, effort, customResponses),
  };
}
