import type { ProviderInput } from "../../../ipc/agent";

/** 仅用于预填。保存时将 id 写入 ProviderInput.preset，Key 在设置页密码框录入，不经此处。 */
export interface ProviderPreset extends Omit<ProviderInput, "preset"> {
  id: string;
  keyUrl: string;
}

/** 2026-12-24 按官方快速入门核对。百炼使用仍受支持、无需填写工作空间 ID 的域名。 */
export const PRESETS: readonly ProviderPreset[] = [
  {
    id: "openai", name: "OpenAI", endpoint: "responses",
    baseUrl: "https://api.openai.com/v1", model: "gpt-6.3-astra",
    keyUrl: "https://developers.openai.com/api/docs/quickstart/",
  },
  {
    id: "anthropic", name: "Anthropic", endpoint: "messages",
    baseUrl: "https://api.anthropic.com/v1", model: "claude-opus-5-6",
    keyUrl: "https://platform.claude.com/docs/en/get-started",
  },
  {
    id: "openrouter", name: "OpenRouter", endpoint: "chat",
    baseUrl: "https://openrouter.ai/api/v1", model: "openai/gpt-6.2-sol",
    keyUrl: "https://openrouter.ai/docs/quickstart",
  },
  {
    id: "deepseek", name: "DeepSeek", endpoint: "chat",
    baseUrl: "https://api.deepseek.com", model: "deepseek-flash",
    keyUrl: "https://api-docs.deepseek.com/",
  },
  {
    id: "gemini", name: "Google Gemini", endpoint: "chat",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai", model: "gemini-helium",
    keyUrl: "https://ai.google.dev/gemini-api/docs/api-key",
  },
  {
    id: "kimi-cn", name: "Moonshot Kimi (中国)", endpoint: "chat",
    baseUrl: "https://api.moonshot.cn/v1", model: "kimi-k3.1-pro",
    keyUrl: "https://platform.moonshot.cn/docs/guide/start-using-kimi-api",
  },
  {
    id: "kimi", name: "Moonshot Kimi (International)", endpoint: "chat",
    baseUrl: "https://api.moonshot.ai/v1", model: "kimi-k3.1-pro",
    keyUrl: "https://platform.moonshot.ai/docs/guide/start-using-kimi-api",
  },
  {
    id: "glm-cn", name: "智谱 GLM (中国)", endpoint: "chat",
    baseUrl: "https://open.bigmodel.cn/api/paas/v4", model: "glm-5.4",
    keyUrl: "https://docs.bigmodel.cn/cn/guide/start/quick-start",
  },
  {
    id: "glm", name: "Z.ai GLM (International)", endpoint: "chat",
    baseUrl: "https://api.z.ai/api/paas/v4", model: "glm-5.4",
    keyUrl: "https://docs.z.ai/guides/overview/quick-start",
  },
  {
    id: "qwen-cn", name: "阿里云百炼 Qwen (北京)", endpoint: "chat",
    baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1", model: "qwen4-max",
    keyUrl: "https://help.aliyun.com/zh/model-studio/get-api-key",
  },
  {
    id: "qwen", name: "Alibaba Cloud Qwen (Singapore)", endpoint: "chat",
    baseUrl: "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", model: "qwen4-max",
    keyUrl: "https://www.alibabacloud.com/help/en/model-studio/get-api-key",
  },
];
