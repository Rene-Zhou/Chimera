/**
 * WP5.0 问答运行时与界面之间的契约（docs/WP5_AGENT.md §5）。
 * 界面只依赖本文件，经 `await import("../agent/runtime")` 按需加载实现，AI SDK 不进入首屏包。
 */
import type { AgentCitation, AgentErrorCode, AgentScope, HistoryEpoch, Provider } from "../../../ipc/agent";
import type { BookId } from "../../../ipc/commands";
import type { Locator } from "../../../bridge/protocol";

/** 用户附加的上下文。text 来自书页，按不可信数据处理。 */
export interface ContextItem {
  kind: "page" | "selection";
  book: BookId;
  /** 仅供界面显示，不得来自书页上报的 document.title。发给模型的标题由运行时取自 agent_read。 */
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
  history?: { messages: number; chars: number; /** 因来源书已不在范围内而略去的问答轮数。 */ omitted?: number };
  /** 此请求包含的全部原文片段，含前几轮已经发送过的。 */
  excerpts: SentExcerpt[];
  /** 本次首次发送的片段在 excerpts 中的下标。 */
  fresh: number[];
  /** 全部片段的 Unicode 字符数。 */
  chars: number;
  /** 无法确定正文是否送达（取消、超时、连接中断等）。界面不得说成已发送。 */
  uncertain?: true;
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
  /** 只含已发送或可能已发送的请求，由运行时唯一判定，界面不再增删。 */
  requests: OutgoingRequest[];
  /** 本回答依据的全部书，含所带历史的来源。作为后续历史时须一并授权。缺少此字段的旧回答不进入历史。 */
  sources?: BookId[];
  status: AnswerStatus;
  grounding: Grounding;
  /** 模型建议打开的引用编号，必在 citations 中。界面只显示按钮，用户点击才打开。 */
  suggested?: number;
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
  /** 用户点击发送时已经持有的历史代次，不得在提问之后再查询。 */
  epoch: HistoryEpoch;
  /** 界面语言，回答默认跟随提问语言。 */
  locale: string;
  history: StoredMessage[];
  question: string;
  context: ContextItem[];
}

export interface AskHandlers {
  /** 每次有变化时给出完整的不可变快照，按动画帧合并。 */
  onUpdate(answer: Answer): void;
  /**
   * fresh 非空时调用。declined 则不发送，回答以 declined 结束。
   * required 为 true 表示 Rust 以 confirmation_required 拒绝过本次请求，必须弹出确认框，不得返回 not_required。
   */
  confirm(request: OutgoingRequest, required: boolean): Promise<"confirmed" | "not_required" | "declined">;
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
