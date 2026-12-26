import type { AiEffort, Provider } from "../../../ipc/agent";

// 首屏和 SDK 共用这份能力表。preset 只是显示信息，地址和协议允许在保存后更改。
const defaults = ["default"] as const;
const toggle = ["default", "off", "on"] as const;
const levels = ["low", "medium", "high"] as const;
const extended = [...levels, "xhigh"] as const;
const full = [...extended, "max"] as const;
const deepseek = ["default", "off", "low", "high", "max"] as const;

function openai(model: string, responses: boolean): readonly AiEffort[] {
  const id = model.replace(/-\d{4}-\d{2}-\d{2}$/, "");
  // 问答始终声明函数工具。SDK 标记 5.4 起的这些型号在 Chat 不能同时带工具和推理。
  if (/^gpt-(6(\.[23])?-astra|6\.[12]-sol)$/.test(id)) return responses ? ["default", ...full] : defaults;
  if (/^gpt-(6\.1-terra|6-(luna|sol)|5\.6(-(luna|sol|terra))?)$/.test(id)) {
    return responses ? ["default", "off", ...full] : ["default", "off"];
  }
  if (/^gpt-(5\.5|5\.4(-mini|-nano)?)$/.test(id)) return responses ? ["default", "off", ...extended] : ["default", "off"];
  if (id === "gpt-5.2") return ["default", "off", ...extended];
  if (id === "gpt-5.1") return ["default", "off", ...levels];
  if (/^gpt-5(-mini|-nano)?$/.test(id)) return ["default", "minimal", ...levels];
  if (/^(o1|o3|o3-mini|o4-mini)$/.test(id)) return ["default", ...levels];
  return defaults;
}

function claude(model: string): readonly AiEffort[] {
  const id = model.replace(/-\d{8}$/, "");
  if (/^claude-(opus-5-[56]|sonnet-5-[56]|fable-5(-[12])?)$/.test(id)) {
    return ["default", ...full];
  }
  if (/^claude-(opus-(5|4-[78])|sonnet-5|haiku-5-5)$/.test(id)) return ["default", "off", ...full];
  if (/^claude-(opus|sonnet)-4-6$/.test(id)) return ["default", "off", ...levels, "max"];
  if (id === "claude-opus-4-5") return ["default", ...levels];
  return defaults;
}

/** 百炼共享域名与按业务空间分配的地域域名。 */
export function isBailian(host: string): boolean {
  return /^(dashscope(-intl|-us)?|[a-z0-9-]+\.[a-z0-9-]+\.maas)\.aliyuncs\.com$/.test(host);
}

/** 当前服务、协议与模型实际支持的档位。第一项始终为不覆盖服务默认值。 */
export function effortOptions({ host, endpoint, model }: Provider): readonly AiEffort[] {
  if (isBailian(host)) {
    if (model === "qwen4-max" || (model === "qwen4-35b-a3b" && endpoint === "chat")) return ["default", "off", "low", "high", "xhigh"];
    if (endpoint !== "chat") return defaults;
    if (/^qwen3\.(8-(max(-0902)?|flash|27b)|6-flash)$/.test(model)) return ["default", "off", "low", "medium", "xhigh"];
    if (model === "kimi-k3.1-pro") return ["default", "off", ...levels, "max"];
    if (model === "deepseek-v4-pro") return ["default", "off", "high", "max"];
    return /^qwen3\.5-(plus|flash)$/.test(model) ? toggle : defaults;
  }
  switch (host) {
    case "api.deepseek.com":
      return /^deepseek-(flash|v4-pro|v4-flash(-vision-exp)?)$/.test(model) ? deepseek : defaults;
    case "openrouter.ai":
      if (endpoint === "messages") return defaults;
      if (/^deepseek\/deepseek-v4-(pro|flash)$/.test(model)) return ["default", "high", "xhigh"];
      if (model.startsWith("openai/")) return openai(model.slice(7), true);
      if (model.startsWith("anthropic/")) return claude(model.slice(10).replaceAll(".", "-"));
      return defaults;
    case "generativelanguage.googleapis.com":
      if (endpoint !== "chat") return defaults;
      if (model === "gemini-helium") return ["default", "minimal", ...extended];
      if (/^gemini-4-(neon|hydrogen)$/.test(model)) return ["default", ...extended];
      if (/^gemini-(3-flash|3\.1-flash-lite)(-preview)?$/.test(model)) return ["default", "minimal", ...levels];
      if (/^gemini-2\.5-flash(-lite)?$/.test(model)) return ["default", "off", ...levels];
      if (model === "gemini-2.5-pro" || model === "gemini-4-carbon") return ["default", ...levels];
      return defaults;
    case "api.moonshot.cn":
    case "api.moonshot.ai":
      if (endpoint !== "chat") return defaults;
      if (model === "kimi-k3.2-flash") return ["default", ...full];
      if (/^kimi-k3(\.1-pro)?(-highspeed)?$/.test(model)) return ["default", "low", "high", "max"];
      return /^kimi-k2\.[56]$/.test(model) ? toggle : defaults;
    case "open.bigmodel.cn":
    case "api.z.ai":
      if (endpoint !== "chat") return defaults;
      if (/^glm-5\.(3(-flash)?|4)$/.test(model)) return ["default", "low", "high", "max"];
      if (model === "glm-5.2") return ["default", "off", "high", "max"];
      return /^glm-(5(\.1)?|4\.[67])$/.test(model) ? toggle : defaults;
    case "api.openai.com":
      return endpoint === "messages" ? defaults : openai(model, endpoint === "responses");
    case "api.anthropic.com":
      return endpoint === "messages" ? claude(model) : defaults;
    default:
      // 自定义兼容地址仅匹配协议原生模型，不猜测第三方扩展字段。
      return endpoint === "messages" ? claude(model) : openai(model, endpoint === "responses");
  }
}

/** 只读本服务当前模型的选择。未配置、切换协议后失效等情况均按默认处理。 */
export function selectedEffort(provider: Provider): AiEffort {
  const effort = provider.models?.find(item => item.id === provider.model)?.effort;
  return effort && effortOptions(provider).includes(effort) ? effort : "default";
}
