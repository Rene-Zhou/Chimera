/**
 * WP5.0 内置问答线格式。行为、上限与授权见 docs/WP5_AGENT.md。
 * 只在顶层应用文档中导入。任何 bridge 消息都不得映射到下列命令。
 * API Key 只能经 ai_key_set 写入，契约不提供读取或回显的途径。
 */
import type { Locator } from "../bridge/protocol";
import type {
  BookId, CommandError, CommandErrorCode, SearchJobId, SearchStatus, SessionId, Sitemap,
} from "./commands";

/** 前端生成的 UUID v4，小写带连字符。取消可以先于 start 返回。 */
export type AiRequestId = string;
/** 由 Rust 生成。 */
export type ProviderId = string;
export type ConversationId = string;

export type AiEndpoint = "chat" | "responses" | "messages";

/** 模型的思考档位。省略时使用服务默认值。 */
export type AiEffort = "default" | "off" | "on" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max";

/** 同一服务的模型共用地址与 Key。 */
export interface AiModel {
  /** 去掉首尾空格后为 1–200 个 Unicode 字符，不能含控制字符。 */
  id: string;
  effort?: AiEffort;
  favorite?: boolean;
}

const agentErrorCodes = [
  "ai_disabled", "provider_not_configured", "endpoint_denied", "credential_missing",
  "credential_unavailable", "network_error", "tls_error", "timeout", "stream_error",
  "request_too_large", "response_too_large", "request_expired", "provider_changed",
  "credential_pending", "history_cleared", "not_delivered",
] as const;
export type AgentErrorCode = CommandErrorCode | typeof agentErrorCodes[number];
export interface AgentCommandError { code: AgentErrorCode }

export interface ProviderInput {
  /** 1–80 个 Unicode 字符。 */
  name: string;
  /** chat / responses 属于 OpenAI 兼容接口，messages 属于 Anthropic 兼容接口。 */
  endpoint: AiEndpoint;
  /** 含版本前缀，如 https://api.openai.com/v1。Rust 追加固定的端点路径。
   * 拒绝用户信息、查询串与锚点。http 仅限回环和私有网段地址。 */
  baseUrl: string;
  /** 当前选中的模型 ID。仅 models 为空数组时使用空字符串，此时不能提问。 */
  model: string;
  /** 最多 256 个不同的模型。省略时按单个 model 处理。 */
  models?: AiModel[];
  /** 来自预设时的标识，仅用于界面显示。至多 64 个 ASCII 字符。 */
  preset?: string;
}

export interface Provider extends ProviderInput {
  id: ProviderId;
  /** 不透明版本。提供方配置变更后换新值，不复用旧值。 */
  revision: string;
  /** Rust 规范化后的 host[:port]，界面显示数据去向时使用。 */
  host: string;
  /** 规范化的 scheme://host[:port]。录入 Key 时显示。 */
  origin: string;
  /** 以明文 http 发送。界面须提示。 */
  insecure: boolean;
  /** 等价于 keyStatus === "present"。 */
  hasKey: boolean;
  /**
   * 只表示条目是否存在，不含 Key 的任何片段。unavailable 只影响本项，不使整个配置读取失败。
   * pending：写入或删除尚未得到系统答复，结果未定。界面每 2 秒重新读取配置，直到状态改变。
   */
  keyStatus: "present" | "missing" | "unavailable" | "pending";
}

export interface AiConfig {
  schema_version: 1;
  /** 默认 false。为 false 时 ai_fetch_start 一律返回 ai_disabled。 */
  enabled: boolean;
  activeProvider: ProviderId | null;
  providers: Provider[];
}

export interface AiFetchStart {
  requestId: AiRequestId;
  providerId: ProviderId;
  /** 本轮提问开始时的 Provider.revision。Rust 在读取 Key 和联网前核对，不符返回 provider_changed。 */
  revision: string;
  /** 须与已保存配置一致，否则 endpoint_denied。 */
  endpoint: AiEndpoint;
  /** JSON 对象文本。model 须与已保存配置一致，UTF-8 至多 2 MiB。含任一有效书页会话凭证时返回 invalid_input。 */
  body: string;
  /** 本轮提问开始时由 agent_grant_open 签发。 */
  grant: AgentGrantId;
  /** body 中全部书籍原文的来源，含历史回答的来源。撤销任何一本都不得发送。 */
  books: BookId[];
}

/** 不透明，只在当前进程内有效。 */
export type AgentGrantId = string;

export interface AgentGrant {
  grant: AgentGrantId;
  /** 请求的 books 中当前仍在范围内的部分。 */
  allowed: BookId[];
}

/** 不透明。每次清空全部会话后换新值。 */
export type HistoryEpoch = string;

export interface AiFetchStarted {
  /** 上游的 4xx / 5xx 也正常返回，由 SDK 处理。重定向不跟随，返回 endpoint_denied。 */
  status: number;
  /** 仅 content-type、retry-after 与 request-id 类响应头，名称为小写。 */
  headers: Record<string, string>;
  /** 本次实际发送的目标。 */
  host: string;
}

export interface AiFetchChunk {
  /** 原始响应字节的标准 Base64，解码后至多 32 KiB。done 时仍可能带有数据。 */
  data: string;
  done: boolean;
}

/** Rust 在每次读取时复核。session 只含当前标签的书，library 只含可见书库。 */
export type AgentScope =
  | { type: "session"; session: SessionId }
  | { type: "library" };

export interface AgentReadInput {
  scope: AgentScope;
  book: BookId;
  /** 规范内部路径，不含锚点。 */
  path: string;
  /** 从该锚点对应的正文开始。找不到锚点时返回 not_found。 */
  fragment?: string;
  /** Unicode 字符偏移，默认 0。与 fragment 同时给出时相对于锚点。 */
  offset?: number;
  /** 1–8000，默认 4000。 */
  maxChars?: number;
}

export interface AgentPage {
  schema_version: 1;
  book: BookId;
  path: string;
  title: string;
  section_path: string[];
  /** 纯文本，不可信数据。 */
  text: string;
  /** 本段在整页正文中的 Unicode 字符起点。 */
  offset: number;
  total_chars: number;
  /** 传给下次 offset（不带 fragment）的值，读完为 null。 */
  next_offset: number | null;
}

export interface AgentCiteInput {
  scope: AgentScope;
  book: BookId;
  path: string;
  /** 逐字引文，1–500 个 Unicode 字符。只容忍空白差异。 */
  exact: string;
  /** 引文多次出现时，取距此整页字符偏移最近的一处。 */
  near?: number;
}

export interface AgentCitation {
  locator: Locator;
  title: string;
  section_path: string[];
}

export type ConversationScope = { type: "book"; book: BookId } | { type: "library" };

export interface ConversationSummary {
  id: ConversationId;
  title: string;
  scope: ConversationScope;
  created_at: number;
  updated_at: number;
}

/** content 为 app/ui/src/agent/types.ts 的 StoredMessage JSON 文本，Rust 不解释其内容。 */
export interface ConversationMessage {
  seq: number;
  content: string;
}

export interface AgentCommands {
  ai_config_get: { args: undefined; result: AiConfig };
  /** 至少一个字段。selection 和 favorite 各自单独提交。启用时不检查 Key，发送时再检查。 */
  ai_config_set: {
    args: { patch: {
      enabled?: boolean;
      activeProvider?: ProviderId | null;
      /** 激活服务并选中已配置的模型。省略 effort 保留原档位。 */
      selection?: { id: ProviderId; revision: string; model: string; effort?: AiEffort };
      /** 只更改收藏，不切换服务或模型。 */
      favorite?: { id: ProviderId; revision: string; model: string; favorite: boolean };
    } };
    result: AiConfig;
  };
  /** 省略 id 为新建。编辑时传入 revision，版本不符返回 provider_changed。
   * 更改 baseUrl 的 scheme、host 或 port 时，先删除已存 Key，再保存新配置。 */
  ai_provider_save: { args: { id?: ProviderId; revision?: string; provider: ProviderInput }; result: Provider };
  /** 用户显式获取指定服务的模型列表。 */
  ai_models_list: {
    args: { id: ProviderId; revision: string };
    result: { status: number; models: string[]; truncated: boolean };
  };
  /** 用户显式测试已配置的模型。 */
  ai_model_test: {
    args: { id: ProviderId; revision: string; model: string };
    result: { status: number; ok: boolean };
  };
  /** 同时删除 Key。删除当前项时 activeProvider 置空。 */
  ai_provider_remove: { args: { id: ProviderId }; result: AiConfig };
  /** 只写。仅由用户在密码框提交时调用，写入系统钥匙串并覆盖旧值。
   * revision 为开始录入时的 Provider.revision，与当前配置不符时返回 provider_changed，不写入。
   * 去除首尾空白后须为 1–4096 个可见 ASCII 字符。 */
  ai_key_set: { args: { id: ProviderId; revision: string; key: string }; result: null };
  ai_key_clear: { args: { id: ProviderId }; result: null };

  /** 正文确认已交付网络层，且取得上游响应头后才返回成功。上游提前响应而正文未交付时返回 not_delivered。
   * 同一窗口至多两个活动请求，超出返回 busy。 */
  ai_fetch_start: { args: { request: AiFetchStart }; result: AiFetchStarted };
  /** 长轮询。每个请求至多一个未完成的 poll。done 或出错后请求即释放。 */
  ai_fetch_poll: { args: { requestId: AiRequestId }; result: AiFetchChunk };
  /** 幂等，未知编号也成功。唤醒等待中的 start / poll，二者返回 cancelled。 */
  ai_fetch_cancel: { args: { requestId: AiRequestId }; result: null };

  /** 领取问答发起的 search_start 结果。交付前按 scope 复核每本书，剔除已撤销的书。
   * 问答不得使用 search_status，后者保留启动时的快照。 */
  agent_search_status: { args: { scope: AgentScope; job: SearchJobId }; result: SearchStatus };
  /** 签发本轮授权，绑定会话对象或此刻的书库登记版本。移出后重新加入的书不属于旧授权。
   * books 为历史回答的来源。同一窗口保留最近 8 个授权，更早的失效。
   * epoch 为提问开始时已知的历史代次，不符返回 history_cleared。清空历史使全部授权失效并取消活动请求。 */
  agent_grant_open: { args: { scope: AgentScope; books: BookId[]; epoch: HistoryEpoch }; result: AgentGrant };
  /** 全部书仍在范围内才成功，否则返回 not_found 或 session_closed。
   * 用于尽早发现来源已失效，ai_fetch_start 仍会复核。 */
  agent_scope_check: { args: { scope: AgentScope; books: BookId[] }; result: null };
  agent_toc: { args: { scope: AgentScope; book: BookId }; result: Sitemap };
  agent_read: { args: { request: AgentReadInput }; result: AgentPage };
  /** 引文不在该页时返回 not_found。 */
  agent_cite: { args: { request: AgentCiteInput }; result: AgentCitation };

  /** 按 updated_at 倒序，至多 200 条。epoch 与列表取自同一时刻。 */
  conversations_list: { args: undefined; result: { epoch: HistoryEpoch; items: ConversationSummary[] } };
  /** epoch 须为提问开始时的值。其间清空过则返回 history_cleared，不创建。 */
  conversation_create: {
    args: { epoch: HistoryEpoch; title: string; scope: ConversationScope };
    result: ConversationSummary;
  };
  /** 从最新消息往前分页，页内按 seq 升序，每页正文合计至多 4 MiB。next_before 传给下次的 before，读完为 null。 */
  conversation_get: {
    args: { id: ConversationId; before?: number };
    result: { summary: ConversationSummary; messages: ConversationMessage[]; next_before: number | null };
  };
  /** 返回新的 seq。content 含任一有效书页会话凭证时返回 invalid_input。单条至多 1 MiB，每个会话至多 500 条且合计 32 MiB。 */
  conversation_append: { args: { id: ConversationId; content: string }; result: number };
  conversation_rename: { args: { id: ConversationId; title: string }; result: null };
  conversation_remove: { args: { id: ConversationId }; result: null };
  conversations_clear: { args: undefined; result: null };
}

/** macOS 独立设置窗口只允许这些命令，其余全部拒绝。 */
export const PREFERENCES_AGENT_COMMANDS = [
  "ai_config_get", "ai_config_set", "ai_provider_save", "ai_provider_remove",
  "ai_key_set", "ai_key_clear", "conversations_clear",
  "ai_models_list", "ai_model_test",
] as const satisfies readonly (keyof AgentCommands)[];

type Args<C extends keyof AgentCommands> = AgentCommands[C]["args"];
type AgentInvoke = <C extends keyof AgentCommands>(command: C, args?: Args<C>) => Promise<AgentCommands[C]["result"]>;

function normalizeAgentError(error: unknown): AgentCommandError {
  if (typeof error === "object" && error !== null && "code" in error) {
    const code = [...commonErrorCodes, ...agentErrorCodes].find(code => code === error.code);
    if (code) return { code };
  }
  const message = typeof error === "string" ? error : error instanceof Error ? error.message : "";
  if (/^invalid args `[^`]+` for command `[^`]+`:/i.test(message)) return { code: "invalid_input" };
  if (/not allowed|explicitly denied|denied by ACL/i.test(message)) return { code: "forbidden" };
  return { code: "internal" };
}

const commonErrorCodes = [
  "invalid_input", "not_found", "ambiguous", "session_closed", "content_unavailable",
  "cancelled", "forbidden", "book", "storage", "search", "busy", "io", "internal",
] as const satisfies readonly CommandError["code"][];

/** 业务与传输错误统一以 AgentCommandError 拒绝 Promise。 */
export async function invokeAgent<C extends keyof AgentCommands>(
  command: C,
  ...args: undefined extends Args<C> ? [args?: Args<C>] : [args: Args<C>]
): Promise<AgentCommands[C]["result"]> {
  const invoke = window.chimeraInvoke as AgentInvoke | undefined;
  if (!invoke) throw { code: "forbidden" } satisfies AgentCommandError;
  try {
    return await invoke(command, args[0]);
  } catch (error) {
    throw normalizeAgentError(error);
  }
}
