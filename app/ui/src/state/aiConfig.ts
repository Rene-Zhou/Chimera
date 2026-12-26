/**
 * 问答配置（WP5.5）。保存在后端独立的表中，不进入通用设置。主窗口与 macOS 独立设置窗口共用本模块，
 * 因此只能调用 PREFERENCES_AGENT_COMMANDS 中的命令。API Key 只写不读：这里不保存它，状态中只有条目是否存在（`keyStatus`）。
 */
import { create } from "zustand";
import { invokeAgent, type AgentCommandError, type AgentCommands, type AgentErrorCode, type AiConfig, type AiModel, type Provider, type ProviderInput } from "../../../ipc/agent";

interface AiConfigState {
  status: "idle" | "loading" | "ready" | "error";
  config: AiConfig | null;
  /** 最近一次读取失败的原因。已有配置时仍保留旧配置，由设置页说明并提供重试。 */
  error: AgentErrorCode | null;
}

export const useAiConfig = create<AiConfigState>(() => ({ status: "idle", config: null, error: null }));

/** 读取与写入共用的序号：较早发出的读取不能覆盖后来的写入结果。 */
let revision = 0;

/** 写入期间收到外部变更通知时，写入完成后重新读取配置。 */
let changes = 0;

export function agentErrorCode(error: unknown): AgentErrorCode {
  return typeof error === "object" && error !== null && "code" in error ? (error as AgentCommandError).code : "internal";
}

/** 采用写入命令返回的配置。写入期间另一个窗口又改过时，返回值可能已过时，须重新读取。 */
async function write(run: () => Promise<AiConfig>): Promise<void> {
  const since = changes;
  const config = await run();
  revision += 1;
  useAiConfig.setState({ status: "ready", config, error: null });
  if (since !== changes) await loadAiConfig();
}

/** 读取配置。失败时保留已有配置，没有配置时进入 error。 */
export async function loadAiConfig(): Promise<void> {
  revision += 1;
  const mine = revision;
  if (!useAiConfig.getState().config) useAiConfig.setState({ status: "loading", error: null });
  try {
    const config = await invokeAgent("ai_config_get");
    if (mine !== revision) return;
    useAiConfig.setState({ status: "ready", config, error: null });
  } catch (e) {
    if (mine === revision) useAiConfig.setState({ status: useAiConfig.getState().config ? "ready" : "error", error: agentErrorCode(e) });
  }
}

/** 另一个窗口改过问答配置时，刷新已加载的配置。 */
export async function refreshAiConfig(): Promise<void> {
  changes += 1;
  if (useAiConfig.getState().status !== "idle") await loadAiConfig();
}

export async function patchAiConfig(patch: AgentCommands["ai_config_set"]["args"]["patch"]): Promise<void> {
  await write(() => invokeAgent("ai_config_set", { patch }));
}

/** 旧配置没有 models，按单个已选模型处理。 */
export function providerModels(provider: ProviderInput): AiModel[] {
  return provider.models ?? (provider.model ? [{ id: provider.model }] : []);
}

/** 编辑时仅复制可写字段，保留原模型的收藏与思考档位。 */
export function providerInput({ name, endpoint, baseUrl, model, models, preset }: Provider): ProviderInput {
  return { name, endpoint, baseUrl, model, ...(models && { models }), ...(preset !== undefined && { preset }) };
}

/** 新建（省略 id）或修改提供方。编辑须传入打开表单时的版本。没有当前服务时把新建的设为当前。 */
export async function saveProvider(provider: ProviderInput, id?: string, originalRevision?: string): Promise<Provider> {
  const saved = await invokeAgent("ai_provider_save", { ...(id !== undefined && { id }), ...(originalRevision !== undefined && { revision: originalRevision }), provider });
  if (id === undefined && !useAiConfig.getState().config?.activeProvider) {
    try {
      await patchAiConfig({ activeProvider: saved.id });
      return saved;
    } catch {
      // 提供方已经保存，不能报成失败，否则重试会重复新建。改为重新读取。
    }
  }
  await loadAiConfig();
  return saved;
}

export async function removeProvider(id: string): Promise<void> {
  await write(() => invokeAgent("ai_provider_remove", { id }));
}

/** 写入或删除 Key，之后以重新读取的配置为准。系统钥匙串没有及时答复时结果未定，读取失败也不能显示为旧状态。 */
async function changeKey(id: string, run: () => Promise<null>): Promise<void> {
  try {
    await run();
  } catch (e) {
    const { config } = useAiConfig.getState();
    if (agentErrorCode(e) === "credential_pending" && config) {
      useAiConfig.setState({ config: { ...config, providers: config.providers.map((p) => (p.id === id ? { ...p, keyStatus: "pending", hasKey: false } : p)) } });
    }
    throw e;
  } finally {
    await loadAiConfig();
  }
}

/**
 * 保存 Key。只写：Key 只在这次调用的参数中出现，不进入任何状态、错误或日志。`revision` 是开始录入时的配置版本，
 * 由 Rust 核对。配置已变化时拒绝（`provider_changed`），并重新读取配置。
 */
export async function saveKey(id: string, revision: string, key: string): Promise<void> {
  await changeKey(id, () => invokeAgent("ai_key_set", { id, revision, key }));
}

/** Rust 只接受 1–4096 个可见 ASCII 字符（首尾空白已去除）。 */
export function validKey(key: string): boolean {
  return /^[\x21-\x7e]{1,4096}$/.test(key);
}

export async function clearKey(id: string): Promise<void> {
  await changeKey(id, () => invokeAgent("ai_key_clear", { id }));
}

/** 当前服务。未选择或已删除时为 null。 */
export function activeProvider(config: AiConfig | null): Provider | null {
  return config?.providers.find((p) => p.id === config.activeProvider) ?? null;
}

/** 去掉端口与 IPv6 方括号。 */
const hostName = (host: string) => host.replace(/(^[^:]*|\]):\d+$/, "$1").replace(/^\[|\]$/g, "").toLowerCase();

/** 回环地址。发往这里的内容不离开本机。 */
export function isLoopback(host: string): boolean {
  const name = hostName(host);
  return name === "localhost" || name.endsWith(".localhost") || name === "::1" || /^127(\.\d{1,3}){3}$/.test(name);
}

/** 以明文 http 离开本机，同一网络中的其他设备可能看到。界面据此警告。 */
export function isExposed({ insecure, host }: Pick<Provider, "insecure" | "host">): boolean {
  return insecure && !isLoopback(host);
}

/** 本机或局域网地址。这些服务可以不带 Key。 */
export function isLocalHost(host: string): boolean {
  const name = hostName(host);
  if (isLoopback(host) || name.endsWith(".local") || name.endsWith(".lan")) return true;
  if (name.includes(":")) return /^f[cd][0-9a-f]{2}:/.test(name) || /^fe[89ab][0-9a-f]:/.test(name);
  if (!/^\d+(\.\d+){3}$/.test(name)) return !name.includes(".");
  const [a, b] = name.split(".").map(Number) as [number, number];
  return a === 10 || (a === 192 && b === 168) || (a === 172 && b >= 16 && b <= 31) || (a === 169 && b === 254);
}

/** 看起来需要 Key 却没有保存。只用于提示，是否放行由 Rust 决定。 */
export function keyMissing(provider: Provider): boolean {
  return provider.keyStatus === "missing" && !provider.insecure && !isLocalHost(provider.host);
}

/** 保存后已存的 Key 会失效：scheme、host 或 port 有变化。 */
export function originChanged(before: string, after: string): boolean {
  try {
    return new URL(before).origin !== new URL(after).origin;
  } catch {
    return true;
  }
}

/** 前端对接口地址的初步检查。最终由 Rust 校验。 */
export function checkBaseUrl(value: string): "ok" | "loopback" | "insecure" | "public_http" | "invalid" {
  let url: URL;
  try {
    url = new URL(value.trim());
  } catch {
    return "invalid";
  }
  if (url.username || url.password || url.search || url.hash || !url.hostname) return "invalid";
  if (url.protocol === "https:") return "ok";
  if (url.protocol !== "http:") return "invalid";
  if (isLoopback(url.hostname)) return "loopback";
  return isLocalHost(url.hostname) ? "insecure" : "public_http";
}

/** 测试用。 */
export function resetAiConfig() {
  revision += 1;
  useAiConfig.setState({ status: "idle", config: null, error: null });
}
