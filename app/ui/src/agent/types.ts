/**
 * WP5.0 问答运行时与界面之间的契约（docs/WP5_AGENT.md §5）。
 * 界面只依赖本文件，经 `await import("../agent/runtime")` 按需加载实现，AI SDK 不进入首屏包。
 */
import type { AgentCitation, AgentErrorCode, AgentScope, Provider } from "../../../ipc/agent";
import type { BookId } from "../../../ipc/commands";
import type { Locator } from "../../../bridge/protocol";

/** 用户附加的上下文。text 来自书页，按不可信数据处理。 */
export interface ContextItem {
  kind: "page" | "selection";
  book: BookId;
  title: string;
  locator: Locator;
  /** 选中文字。当前页省略，由运行时读取。 */
  text?: string;
}

/** 发给模型的一段原文。 */
export interface SentExcerpt {
  book: BookId;
  path: string;
  title: string;
  text: string;
  source: "context" | "search" | "read" | "toc";
}

/** 每次 HTTP 请求发出前生成，工具循环每一轮各有一份。 */
export interface OutgoingRequest {
  host: string;
  model: string;
  /** 实发的历史问答消息数及其正文 Unicode 字符数，不含本次提问和工具循环。 */
  history?: { messages: number; chars: number };
  /** 此请求包含的全部原文片段，含前几轮已经发送过的。 */
  excerpts: SentExcerpt[];
  /** 本次首次发送的片段在 excerpts 中的下标。 */
  fresh: number[];
  /** 全部片段的 Unicode 字符数。 */
  chars: number;
}

export interface ToolStep {
  id: string;
  tool: "search" | "read" | "toc" | "cite" | "open";
  state: "running" | "done" | "failed";
  /** 供界面显示的参数，如查询词或页面标题。纯文本。 */
  label: string;
  /** search 的结果页数。 */
  count?: number;
}

/** 经 agent_cite 逐字核验。number 从 1 起，与正文中的 [^n] 对应。 */
export interface Citation extends AgentCitation {
  number: number;
}

export type AnswerStatus = "complete" | "step_limit" | "length" | "cancelled" | "declined" | "error";
/** cited：至少一条已核验引用。not_found：模型用固定标记声明未找到依据。uncited：两者皆无，界面须警示。 */
export type Grounding = "cited" | "not_found" | "uncited";

export interface Answer {
  /** 受限 Markdown。未核验的引用标记已移除。禁止作为 HTML 插入。 */
  text: string;
  steps: ToolStep[];
  citations: Citation[];
  requests: OutgoingRequest[];
  status: AnswerStatus;
  grounding: Grounding;
  error?: AgentErrorCode;
  /** 上游 HTTP 状态码，仅 status 为 error 时可能存在。 */
  httpStatus?: number;
}

export type StoredMessage =
  | { v: 1; role: "user"; text: string; context: ContextItem[] }
  | { v: 1; role: "assistant"; answer: Answer };

export interface AskInput {
  provider: Provider;
  scope: AgentScope;
  /** 界面语言，回答默认跟随提问语言。 */
  locale: string;
  history: StoredMessage[];
  question: string;
  context: ContextItem[];
}

export interface AskHandlers {
  /** 每次有变化时给出完整的不可变快照，按动画帧合并。 */
  onUpdate(answer: Answer): void;
  /** 仅在 fresh 非空且用户开启发送前确认时调用。返回 false 则不发送，回答以 declined 结束。 */
  confirm?(request: OutgoingRequest): Promise<boolean>;
  /** 模型请求打开已在范围内核验的页面。每个回答至多一次，由界面在新标签或最近页面中打开。 */
  open(locator: Locator): Promise<void>;
}

export interface AgentRun {
  /** 总是以最终快照完成，不会拒绝。 */
  done: Promise<Answer>;
  /** 幂等。 */
  cancel(): void;
}

/** app/ui/src/agent/runtime.ts 的导出。 */
export interface AgentRuntime {
  ask(input: AskInput, handlers: AskHandlers): AgentRun;
}
