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
  if (/^gpt-(6\.3-astra|6\.2-(astra|sol))$/.test(id)) return ["default", ...responses ? full : extended];
  if (/^gpt-(6-astra|6\.1-sol)$/.test(id)) return responses ? ["default", ...full] : defaults;
  if (/^gpt-(6\.1-terra|6-(luna|sol)|5\.6(-(luna|sol|terra))?)$/.test(id)) {
    return ["default", "off", ...responses ? full : extended];
  }
  if (/^gpt-(5\.5|5\.4(-mini|-nano)?|5\.2)$/.test(id)) return ["default", "off", ...extended];
  if (id === "gpt-5.1") return ["default", "off", ...levels];
  if (/^gpt-5(-mini|-nano)?$/.test(id)) return ["default", "minimal", ...levels];
  if (/^(o1|o3|o3-mini|o4-mini)$/.test(id)) return ["default", ...levels];
  return defaults;
}

function claude(model: string): readonly AiEffort[] {
  const id = model.replace(/-\d{8}$/, "");
  if (/^claude-(opus-(5(-[56])?|4-[78])|sonnet-5(-[56])?|haiku-5-5|fable-5(-[12])?)$/.test(id)) {
    return ["default", ...full];
  }
  if (/^claude-(opus|sonnet)-4-6$/.test(id)) return ["default", ...levels, "max"];
  if (id === "claude-opus-4-5") return ["default", ...levels];
  return defaults;
}

/** 当前服务、协议与模型实际支持的档位。第一项始终为不覆盖服务默认值。 */
export function effortOptions({ host, endpoint, model }: Provider): readonly AiEffort[] {
  switch (host) {
    case "api.deepseek.com":
      return /^deepseek-(flash|v4-pro|v4-flash(-vision-exp)?)$/.test(model) ? deepseek : defaults;
    case "openrouter.ai":
      if (endpoint !== "chat") return defaults;
      if (model.startsWith("openai/")) return openai(model.slice(7), true);
      if (model.startsWith("anthropic/")) return claude(model.slice(10).replaceAll(".", "-"));
      return defaults;
    case "generativelanguage.googleapis.com":
      if (endpoint !== "chat") return defaults;
      if (model === "gemini-helium") return ["default", "minimal", ...extended];
      if (/^gemini-4-(neon|hydrogen)$/.test(model)) return ["default", ...extended];
      if (/^gemini-(3-flash|3\.1-flash-lite)(-preview)?$/.test(model)) return ["default", "minimal", ...levels];
      if (/^gemini-2\.5-(flash(-lite)?|pro)$/.test(model)) return ["default", ...levels];
      return defaults;
    case "api.moonshot.cn":
    case "api.moonshot.ai":
    case "api.kimi.com":
      if (endpoint !== "chat") return defaults;
      if (/^kimi-k3(\.1-pro)?(-highspeed)?$/.test(model)) return ["default", "low", "high", "max"];
      return /^kimi-k2\.[56]$/.test(model) ? toggle : defaults;
    case "open.bigmodel.cn":
    case "api.z.ai":
      if (endpoint !== "chat") return defaults;
      if (model === "glm-5.4") return ["default", "low", "high", "max"];
      return /^glm-(5|4\.[567])$/.test(model) ? toggle : defaults;
    case "dashscope.aliyuncs.com":
    case "dashscope-intl.aliyuncs.com":
    case "dashscope-us.aliyuncs.com":
      if (model === "qwen4-max") return ["default", "low", "high", "xhigh"];
      return endpoint === "chat" && /^qwen3\.5-(plus|flash)$/.test(model) ? toggle : defaults;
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
