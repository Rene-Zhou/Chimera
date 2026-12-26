/**
 * 问答对话（WP5.3，docs/WP5_AGENT.md）。两套外壳共用这一份状态，切换外壳、收起面板或离开问答页都不丢失。
 *
 * - 提问只能由界面上的用户操作触发，书页的 bridge 消息不得调用本模块的任何动作。
 * - 每次提问有独立的 {@link Run}：换对话后旧的一次立即取消，迟到的结果只写回它自己的会话，不影响当前界面。
 * - 消息按顺序追加到本机会话。重试只追加新的回答，读回时连续的回答取最后一条。
 * - 清空历史后换新代次：此前开始的提问、创建、读取与写入全部作废，见 {@link historyCleared}。
 * - 允许提问之前先取得 Rust 的历史代次，点击发送的同步时刻固定，此后授权与创建会话都用它，见 {@link prepareEpoch}。
 */
import { create } from "zustand";
import type { AgentRun, Answer, ContextItem, OutgoingRequest, StoredMessage } from "../agent/types";
import { invokeAgent, type AgentScope, type ConversationScope, type ConversationSummary, type HistoryEpoch } from "../../../ipc/agent";
import type { Locator } from "../../../bridge/protocol";
import i18n from "../i18n";
import { agentErrorCode, activeProvider, confirmationNeeded, isExposed, loadAiConfig, refreshAiConfig, useAiConfig } from "./aiConfig";
import { emptyAnswer, parseMessage, serializeMessage, unsavedAnswer } from "./agentAnswer";
import { loadRuntime } from "./agentRuntime";
import { openLibraryBook } from "./actions";
import { useBooks, type BookData, type OpenSession } from "./books";
import { cleanLocator, sessionCredentials, withoutCredentials } from "./credentials";
import { useLibrary } from "./library";
import { documentQuery, fileName } from "../lib/paths";
import { tocNodeFor } from "../reader/tocSync";
import { openLocator } from "./openHit";
import { activeTab, isPreviewTab, useTabs, type Tab } from "./tabs";
import { notify } from "./ui";

export const TITLE_MAX = 80;
export const QUESTION_MAX = 8000;

export interface ChatMessage {
  id: number;
  /** null：保存的内容无法识别。 */
  message: StoredMessage | null;
  /** 本机拒绝保存这一轮，之后的对话不受影响。 */
  unsaved?: true;
}

export interface PendingConfirm {
  request: OutgoingRequest;
  /** 提问时的服务以明文 http 离开本机。 */
  insecure: boolean;
  answer(ok: boolean): void;
}

export type Confirmation = "confirmed" | "not_required" | "declined";

interface AgentState {
  view: "chat" | "history";
  /** 已保存的会话。新对话在第一次提问时创建。 */
  conversation: ConversationSummary | null;
  messages: ChatMessage[];
  /** 更早的消息。`before` 为 null 表示已全部读取。 */
  older: { before: number | null; status: "idle" | "loading" | "error" };
  /** 对话在第一次提问时确定的范围，此后不变。 */
  bound: ConversationScope | null;
  /** 新对话的范围。 */
  scope: "book" | "library";
  draft: string;
  /** 已移除的上下文胶囊：页面键与选中文字。 */
  dismissedPage: string | null;
  dismissedSelection: string | null;
  running: { answerId: number; host: string; stopping: boolean } | null;
  confirm: PendingConfirm | null;
  /** 本次对话没有写入本机。 */
  unsaved: boolean;
  /** 本窗口持有的历史代次。为 null 时不能提问。只会偏旧，由 Rust 拒绝。 */
  epoch: HistoryEpoch | null;
  epochFailed: boolean;
  /** 运行时无法加载（系统网页组件缺少所需能力等）。 */
  unavailable: boolean;
  opening: string | null;
  list: { status: "idle" | "loading" | "ready" | "error"; items: ConversationSummary[] };
  /** 请求把焦点移到输入框的时刻。输入框稍后才出现时也能响应，过期的请求作废。 */
  focusAt: number;
}

const allLoaded: AgentState["older"] = { before: null, status: "idle" };

const initial = (): AgentState => ({
  view: "chat",
  conversation: null,
  messages: [],
  older: allLoaded,
  bound: null,
  scope: "book",
  draft: "",
  dismissedPage: null,
  dismissedSelection: null,
  running: null,
  confirm: null,
  unsaved: false,
  epoch: null,
  epochFailed: false,
  unavailable: false,
  opening: null,
  list: { status: "idle", items: [] },
  focusAt: 0,
});

export const useAgent = create<AgentState>(initial);
const set = useAgent.setState;
const get = useAgent.getState;

/** 消息区的滚动位置。离开再回来时恢复，不触发渲染。 */
export const chatScroll = { top: 0, pinned: true };

// ───────────── 外壳接入 ─────────────

/** 引用跳转与打开书由外壳决定怎么呈现。 */
export interface AgentShell {
  /** 用户点击引用。 */
  openCitation(locator: Locator, newTab: boolean): Promise<void>;
  /** 为继续提问打开对话所属的书。 */
  openBook(book: string): Promise<void>;
}

const wideShell: AgentShell = {
  async openCitation(locator, newTab) {
    await openLocator(locator, { newTab, highlight: true, requireQuote: true });
  },
  async openBook(book) {
    const entry = useLibrary.getState().books.find((b) => b.book === book);
    if (entry) await openLibraryBook(entry);
  },
};

let shell = wideShell;

export function setAgentShell(next: AgentShell | null) {
  shell = next ?? wideShell;
}

/** 书是否还能跳转：有打开的标签，或仍在可见书库中。 */
async function reachable(book: string): Promise<boolean> {
  if (tabOfBook(book)) return true;
  const listed = () => useLibrary.getState().books.some((b) => b.book === book);
  if (listed()) return true;
  await useLibrary.getState().refresh();
  return listed();
}

export async function openCitation(locator: Locator, newTab: boolean): Promise<void> {
  if (!(await reachable(locator.book))) {
    notify(i18n.t("agent.book.citationMissing"));
    return;
  }
  await shell.openCitation(locator, newTab);
}

export function openConversationBook(book: string): Promise<void> {
  return shell.openBook(book);
}

// ───────────── 范围与上下文 ─────────────

function tabOfBook(book: string): Tab | null {
  const active = activeTab();
  if (active?.bookId === book && !active.closing) return active;
  return useTabs.getState().tabs.find((t) => t.bookId === book && !t.closing) ?? null;
}

export type Target =
  | { state: "ready"; scope: AgentScope; stored: ConversationScope }
  /** 没有可问的书。 */
  | { state: "none" }
  /** 会话所属的书没有打开，或已不在书库。 */
  | { state: "closed" | "missing"; book: string };

interface TargetInput {
  bound: ConversationScope | null;
  scope: "book" | "library";
  tabs: readonly Tab[];
  activeId: string | null;
  sessions: Readonly<Record<string, OpenSession>>;
  library: readonly { book: string }[];
}

/** 本次提问的范围。书内范围必须有这本书的有效会话，由 Rust 再次核对。 */
export function resolveTarget(s: TargetInput): Target {
  const active = s.tabs.find((t) => t.id === s.activeId && !t.closing) ?? null;
  const stored: ConversationScope | null = s.bound ?? (s.scope === "book" && active ? { type: "book", book: active.bookId } : s.library.length ? { type: "library" } : null);
  if (!stored) return { state: "none" };
  if (stored.type === "library") return s.library.length ? { state: "ready", scope: { type: "library" }, stored } : { state: "none" };
  const usable = (t: Tab) => t.bookId === stored.book && !t.closing && s.sessions[t.session] !== undefined;
  const tab = active && usable(active) ? active : s.tabs.find(usable);
  if (tab) return { state: "ready", scope: { type: "session", session: tab.session }, stored };
  return { state: s.library.some((b) => b.book === stored.book) ? "closed" : "missing", book: stored.book };
}

export function currentTarget(): Target {
  const { bound, scope } = get();
  const { tabs, activeId } = useTabs.getState();
  return resolveTarget({ bound, scope, tabs, activeId, sessions: useBooks.getState().sessions, library: useLibrary.getState().books });
}

export const pageKey = (item: Pick<ContextItem, "locator">) => `${item.locator.book}:${item.locator.path}`;

export interface Contexts {
  page: ContextItem | null;
  selection: ContextItem | null;
}

/**
 * 当前标签可以附加的上下文。不在提问范围内的书不附加，否则 Rust 会拒绝读取。
 * 标题取自目录，没有对应条目时用文件名。标签标题来自书页的 document.title，不能进入请求与存储。
 */
export function availableContext(target: Target, tab: Tab | null, library: readonly { book: string }[], books: { sessions: Readonly<Record<string, OpenSession>>; data: Readonly<Record<string, BookData>> }): Contexts {
  const none: Contexts = { page: null, selection: null };
  if (target.state !== "ready" || tab?.kind !== "page" || !tab.ready || !tab.path || tab.closing || isPreviewTab(tab)) return none;
  const inScope = target.stored.type === "book" ? target.stored.book === tab.bookId : library.some((b) => b.book === tab.bookId);
  if (!inScope) return none;
  const credentials = sessionCredentials(books.sessions);
  const locator = cleanLocator({ book: tab.bookId, path: tab.path }, credentials);
  if (!locator) return none;
  const toc = books.data[tab.bookId]?.toc;
  const model = toc?.status === "ready" ? toc.value : null;
  const node = model ? tocNodeFor(model, tab.path, null, documentQuery(tab.docUrl)) : null;
  const base = { book: tab.bookId, title: (node !== null && model?.nodes[node]?.title) || fileName(tab.path) };
  const text = withoutCredentials(tab.selection?.text ?? "", credentials).trim();
  return {
    page: { ...base, kind: "page", locator },
    selection: text ? { ...base, kind: "selection", locator: (tab.selection?.locator && cleanLocator(tab.selection.locator, credentials)) ?? locator, text } : null,
  };
}

/** 会随提问发送的上下文：去掉用户移除的部分。 */
export function attachedContext(available: Contexts, s: Pick<AgentState, "dismissedPage" | "dismissedSelection">): ContextItem[] {
  const out: ContextItem[] = [];
  if (available.page && pageKey(available.page) !== s.dismissedPage) out.push(available.page);
  if (available.selection && available.selection.text !== s.dismissedSelection) out.push(available.selection);
  return out;
}

// ───────────── 会话存储 ─────────────

/** 一次对话的写入队列。 */
interface Conversation {
  id: string | null;
  /** 开始时的历史代次。与当前代次不同即已作废。 */
  generation: number;
  /** 创建会话用的 Rust 代次，点击发送时固定。 */
  epoch: HistoryEpoch;
  scope: ConversationScope;
  /** 已保存的最后一轮：没有保存问题、只有问题、已有回答。问题没有保存时回答也不保存。 */
  tail: "none" | "question" | "answered";
  chain: Promise<void>;
  /** 用户已删除，不再写入。 */
  dead: boolean;
  failed: boolean;
}

let current: Conversation | null = null;

/** 本窗口所知的历史代次，每次清空后递增。 */
let generation = 0;
/** 进行中的代次读取。 */
let epochRead: Promise<void> | null = null;
/** 主窗口已接入问答。独立设置窗口无权读取历史，不预取代次。 */
let watching = false;
/** 本窗口正在清空。结果未定之前不写入。 */
let clearing: Promise<void> | null = null;

const alive = (c: Conversation) => !c.dead && c.generation === generation;

/** 取得历史代次，不拒绝。失败记入 `epochFailed`，由用户重试。清空之前发出的读取作废。 */
export function prepareEpoch(): Promise<void> {
  if (get().epoch !== null) return Promise.resolve();
  // 清空的结果未定，先等它结束。
  if (clearing) return clearing.catch(() => {}).then(prepareEpoch);
  if (epochRead) return epochRead;
  const mine = generation;
  const pending = () => mine === generation && get().epoch === null;
  const read = invokeAgent("conversations_list")
    .then(({ epoch }) => { if (pending()) set({ epoch, epochFailed: false }); }, () => { if (pending()) set({ epochFailed: true }); })
    .finally(() => { if (epochRead === read) epochRead = null; });
  epochRead = read;
  return read;
}

/** 问答可用时预先取得代次。 */
function prefetchEpoch() {
  const { config } = useAiConfig.getState();
  if (watching && config?.enabled && activeProvider(config)) void prepareEpoch();
}

/** 历史已清空：取消进行中的问答，清空当前对话，此前开始的读取与写入全部作废。未发送的草稿保留。`next` 为已知的新代次。 */
function historyCleared(next: HistoryEpoch | null = null) {
  generation += 1;
  epochRead = null;
  resetChat({ view: get().view, epoch: next, epochFailed: false });
  listSeq += 1;
  if (get().list.status !== "idle") set({ list: { status: "ready", items: [] } });
  prefetchEpoch();
}

/** 独立设置窗口清空了历史（`chimera-history-cleared`），或后端指出代次已换。`next` 为通知附带的新代次，已经持有时不重复清空。 */
export function historyClearedElsewhere(next?: unknown) {
  if (typeof next === "string" && next === get().epoch) return;
  historyCleared();
  if (get().list.status !== "idle") void loadConversations();
}

/** 写入一条消息，第一次写入时创建会话。 */
async function write(c: Conversation, message: StoredMessage) {
  if (c.id === null && message.role === "user") {
    const title = conversationTitle(withoutCredentials(message.text, sessionCredentials(useBooks.getState().sessions)));
    const summary = await invokeAgent("conversation_create", { epoch: c.epoch, title, scope: c.scope });
    c.id = summary.id;
    // 创建途中被清空：Rust 已连同这个会话一起删除，或按代次拒绝了创建。
    if (!alive(c)) return;
    if (current === c) set({ conversation: summary });
  }
  if (c.id === null) return;
  await invokeAgent("conversation_append", { id: c.id, content: serializeMessage(message) });
  c.tail = message.role === "user" ? "question" : "answered";
}

/**
 * 排队写入一轮中的提问或回答。Rust 拒绝内容时（含书页会话凭证或超出上限）只跳过这一轮，并在 `answerId` 处说明。
 * 问答始终成对：提问没有保存时不保存回答，回答被拒时写入占位。重试时提问已保存就不再写入。
 */
function save(conversation: Conversation, message: StoredMessage, answerId: number, isRetry = false) {
  conversation.chain = conversation.chain.then(async () => {
    await clearing?.catch(() => {});
    if (!alive(conversation) || conversation.failed) return;
    if (message.role === "user") {
      if (isRetry && conversation.tail !== "none") return;
      conversation.tail = "none";
    } else if (conversation.tail === "none") return;
    try {
      await write(conversation, message);
    } catch (e) {
      let code = agentErrorCode(e);
      if (code === "invalid_input" && message.role === "assistant" && conversation.tail === "question" && alive(conversation)) {
        code = await write(conversation, { v: 1, role: "assistant", answer: unsavedAnswer }).then(() => code, agentErrorCode);
      }
      if (!alive(conversation)) return;
      // 清空先于事件到达。这不是写入失败。
      if (code === "history_cleared") return historyClearedElsewhere();
      if (code !== "invalid_input") conversation.failed = true;
      if (current === conversation) {
        set(conversation.failed ? { unsaved: true } : { messages: get().messages.map((m) => (m.id === answerId ? { ...m, unsaved: true } : m)) });
      }
    }
    if (get().list.status === "ready") void loadConversations();
  });
}

export function conversationTitle(question: string): string {
  const line = [...question.replace(/\s+/g, " ").trim()];
  return line.length > 60 ? line.slice(0, 59).join("") + "…" : line.join("");
}

let listSeq = 0;

export async function loadConversations(): Promise<void> {
  listSeq += 1;
  const mine = listSeq;
  if (get().list.status !== "ready") set({ list: { status: "loading", items: get().list.items } });
  try {
    const { epoch, items } = await invokeAgent("conversations_list");
    if (mine !== listSeq) return;
    // 没有收到事件时，从代次发现另一个窗口清空过。
    const known = get().epoch;
    if (known !== null && known !== epoch) historyCleared(epoch);
    // 本窗口正在清空时不恢复提问，由清空的结果决定。
    set({ ...(!clearing && { epoch, epochFailed: false }), list: { status: "ready", items } });
  } catch {
    if (mine === listSeq) set({ list: { status: "error", items: get().list.items } });
  }
}

export function setAgentView(view: AgentState["view"]) {
  set({ view });
  if (view === "history") void loadConversations();
}

let openSeq = 0;
let messageIds = 0;
const chat = (message: StoredMessage | null): ChatMessage => ({ id: ++messageIds, message });

/** 重试会留下连续的回答，只显示最后一条。 */
export function collapseRetries(messages: readonly (StoredMessage | null)[]): (StoredMessage | null)[] {
  return messages.filter((m, i) => !(m?.role === "assistant" && messages[i + 1]?.role === "assistant"));
}

function resetChat(patch: Partial<AgentState> = {}) {
  detachRun();
  openSeq += 1;
  current = null;
  chatScroll.top = 0;
  chatScroll.pinned = true;
  set({ view: "chat", conversation: null, messages: [], older: allLoaded, bound: null, unsaved: false, opening: null, dismissedPage: null, ...patch });
}

/** 新对话。未发送的草稿保留。 */
export function newConversation(scope?: "book" | "library") {
  resetChat({ scope: scope ?? get().bound?.type ?? get().scope });
  requestAgentFocus();
}

/** 切换范围。会话的范围在创建时固定，已有内容时开始新对话。 */
export function setAgentScope(scope: "book" | "library") {
  if (get().messages.length) newConversation(scope);
  else set({ scope });
}

export async function openConversation(id: string): Promise<void> {
  if (get().conversation?.id === id) {
    set({ view: "chat" });
    return;
  }
  openSeq += 1;
  const mine = openSeq;
  set({ opening: id });
  try {
    // 先有代次再读取内容，读到的内容才不会配上清空之后的代次。
    await prepareEpoch();
    if (mine !== openSeq) return;
    const { epoch } = get();
    if (epoch === null) throw { code: "storage" };
    const page = await invokeAgent("conversation_get", { id });
    if (mine !== openSeq) return;
    const { summary } = page;
    let messages = page.messages.map((m) => parseMessage(m.content));
    let before = page.next_before;
    // 重试要用到最近一次提问。最新一页没有提问时继续往前读。
    while (before !== null && !messages.some((m) => m?.role === "user")) {
      const earlier = await invokeAgent("conversation_get", { id, before });
      if (mine !== openSeq) return;
      messages = [...earlier.messages.map((m) => parseMessage(m.content)), ...messages];
      before = earlier.next_before;
    }
    resetChat({
      conversation: summary,
      bound: summary.scope,
      scope: summary.scope.type,
      messages: collapseRetries(messages).map(chat),
      older: { before, status: "idle" },
    });
    current = { id, generation, epoch, scope: summary.scope, tail: messages.at(-1)?.role === "user" ? "question" : "answered", chain: Promise.resolve(), dead: false, failed: false };
  } catch (e) {
    if (mine !== openSeq) return;
    set({ opening: null });
    notify(i18n.t(agentErrorCode(e) === "not_found" ? "agent.history.gone" : "agent.history.openFailed"));
    void loadConversations();
  }
}

/** 读取更早的一页，插在现有消息之前。`beforeInsert` 在插入前同步调用，供界面记下滚动位置。 */
export async function loadOlderMessages(beforeInsert?: () => void): Promise<void> {
  const { conversation, older } = get();
  if (!conversation || older.before === null || older.status === "loading") return;
  const mine = openSeq;
  set({ older: { ...older, status: "loading" } });
  try {
    const page = await invokeAgent("conversation_get", { id: conversation.id, before: older.before });
    if (mine !== openSeq) return;
    const { messages } = get();
    // 重试留下的回答可能跨页：上一页末尾的回答已被这一页开头的回答取代。
    const head = messages[0]?.message ?? null;
    const earlier = collapseRetries([...page.messages.map((m) => parseMessage(m.content)), head]).slice(0, -1);
    beforeInsert?.();
    set({ messages: [...earlier.map(chat), ...messages], older: { before: page.next_before, status: "idle" } });
  } catch {
    if (mine === openSeq) set({ older: { ...older, status: "error" } });
  }
}

export async function renameConversation(id: string, title: string): Promise<boolean> {
  const clean = [...withoutCredentials(title, sessionCredentials(useBooks.getState().sessions)).replace(/\s+/g, " ").trim()].slice(0, TITLE_MAX).join("");
  if (!clean) return false;
  const mine = generation;
  try {
    await invokeAgent("conversation_rename", { id, title: clean });
  } catch {
    if (mine === generation) notify(i18n.t("agent.history.renameFailed"));
    return false;
  }
  const s = get();
  if (s.conversation?.id === id) set({ conversation: { ...s.conversation, title: clean } });
  set({ list: { ...s.list, items: s.list.items.map((c) => (c.id === id ? { ...c, title: clean } : c)) } });
  return true;
}

export async function removeConversation(id: string): Promise<boolean> {
  const doomed = current?.id === id ? current : null;
  // 先停止写入，避免删除后又被回答写回来。
  if (doomed) {
    doomed.dead = true;
    detachRun();
  }
  try {
    await invokeAgent("conversation_remove", { id });
  } catch (e) {
    if (agentErrorCode(e) !== "not_found") {
      if (doomed) doomed.dead = false;
      notify(i18n.t("agent.history.removeFailed"));
      return false;
    }
  }
  if (doomed && current === doomed) resetChat({ view: get().view });
  listSeq += 1;
  set({ list: { status: "ready", items: get().list.items.filter((c) => c.id !== id) } });
  return true;
}

/** 清空全部会话。结果未定之前不能提问，失败时拒绝并恢复原代次。也供独立设置窗口使用。 */
export async function clearConversations(): Promise<void> {
  detachRun();
  const held = get().epoch;
  const before = generation;
  set({ epoch: null, epochFailed: false });
  const mine = invokeAgent("conversations_clear").then(() => historyCleared());
  clearing = mine;
  try {
    await mine;
  } finally {
    if (clearing === mine) clearing = null;
    // 失败：代次没有换。
    if (generation === before && !clearing && get().epoch === null) {
      if (held !== null) set({ epoch: held });
      else prefetchEpoch();
    }
  }
}

// ───────────── 提问 ─────────────

interface Run {
  answerId: number;
  conversation: Conversation;
  handle: AgentRun | null;
  cancelled: boolean;
  insecure: boolean;
  last: Answer;
}

let run: Run | null = null;

function show(r: Run, answer: Answer) {
  r.last = answer;
  if (run !== r) return;
  const message: StoredMessage = { v: 1, role: "assistant", answer };
  set({ messages: get().messages.map((m) => (m.id === r.answerId ? { ...m, message } : m)) });
}

function cancelRun(r: Run) {
  if (r.cancelled) return;
  r.cancelled = true;
  if (run === r) get().confirm?.answer(false);
  r.handle?.cancel();
}

/** 停止当前回答。已收到的内容保留。 */
export function stopAnswer() {
  if (!run) return;
  const r = run;
  if (get().running) set({ running: { ...get().running!, stopping: true } });
  cancelRun(r);
}

/** 当前界面不再跟随这次回答：取消请求，结果仍写回它自己的会话。 */
function detachRun() {
  if (!run) return;
  const r = run;
  cancelRun(r);
  // 对话可能保留下来（清空或删除失败），中断的回答不能当作已完成的一轮进入历史。
  show(r, { ...r.last, status: "cancelled" });
  run = null;
  set({ running: null, confirm: null });
}

/** `required`：Rust 已因发送前确认拒绝过这次请求，本地配置一定过时，必须弹框。最终由 Rust 在发送时把关。 */
function askConfirm(r: Run, request: OutgoingRequest, required: boolean): Promise<Confirmation> {
  if (run !== r || r.cancelled) return Promise.resolve("declined");
  if (required) void refreshAiConfig();
  // 上次没有读到新配置，趁这次再试。
  else if (useAiConfig.getState().error !== null) void loadAiConfig();
  // 以当前设置为准，回答途中开启也立即生效。另一个窗口改过而尚未读到时也要确认。
  if (!confirmationNeeded()) return Promise.resolve("not_required");
  return new Promise((resolve) => {
    let settled = false;
    const answer = (ok: boolean) => {
      if (settled) return;
      settled = true;
      if (get().confirm?.request === request) set({ confirm: null });
      resolve(ok ? "confirmed" : "declined");
    };
    set({ confirm: { request, insecure: r.insecure, answer } });
  });
}

async function ask(question: string, context: ContextItem[], before: ChatMessage[], user: ChatMessage, isRetry: boolean): Promise<void> {
  const provider = activeProvider(useAiConfig.getState().config);
  const target = currentTarget();
  // 点击时持有的代次。此后不再查询替换，历史被清空时由 Rust 拒绝。
  const { epoch } = get();
  if (!provider || target.state !== "ready" || epoch === null) return;
  const previous = get();
  const answer = chat({ v: 1, role: "assistant", answer: emptyAnswer });
  const conversation = current ?? (current = { id: null, generation, epoch, scope: target.stored, tail: "none", chain: Promise.resolve(), dead: false, failed: false });
  const r: Run = { answerId: answer.id, conversation, handle: null, cancelled: false, insecure: isExposed(provider), last: emptyAnswer };
  run = r;
  chatScroll.pinned = true;
  set({
    view: "chat",
    messages: [...before, user, answer],
    bound: target.stored,
    running: { answerId: answer.id, host: provider.host, stopping: false },
    unavailable: false,
    ...(!isRetry && { draft: "", dismissedSelection: context.find((c) => c.kind === "selection")?.text ?? previous.dismissedSelection }),
  });
  let final: Answer;
  try {
    const runtime = await loadRuntime();
    if (user.message) save(conversation, user.message, answer.id, isRetry);
    if (r.cancelled) final = { ...emptyAnswer, status: "cancelled" };
    else {
      try {
        r.handle = runtime.ask(
          {
            provider,
            scope: target.scope,
            epoch,
            locale: i18n.language,
            history: before.flatMap((m) => (m.message ? [m.message] : [])),
            question,
            context,
          },
          {
            onUpdate: (next) => show(r, next),
            confirm: (request, required) => askConfirm(r, request, required),
          },
        );
        final = await r.handle.done;
        // 停止时等待确认的请求一并作罢，不能说成用户拒绝发送。
        if (r.cancelled && final.status === "declined") final = { ...final, status: "cancelled" };
      } catch (e) {
        final = { ...r.last, status: "error", error: agentErrorCode(e) };
      }
    }
  } catch {
    // 运行时没有加载成功，什么也没有发出：恢复原样并说明。
    if (run !== r) return;
    run = null;
    if (previous.conversation === null && !previous.messages.length) current = null;
    // 等待期间可能读入了更早的消息，一并保留。
    const now = get().messages;
    const earlier = now.slice(0, Math.max(0, now.findIndex((m) => m.id === previous.messages[0]?.id)));
    set({ messages: [...earlier, ...previous.messages], bound: previous.bound, running: null, unavailable: true, ...(!isRetry && !get().draft && { draft: question, dismissedSelection: previous.dismissedSelection }) });
    return;
  }
  if (final.error === "history_cleared") {
    if (alive(conversation)) historyClearedElsewhere();
    return;
  }
  // 配置在别处改过。先读到新的去向再由用户决定，不自动重发。
  if (final.error === "provider_changed") await loadAiConfig();
  show(r, final);
  save(conversation, { v: 1, role: "assistant", answer: final }, answer.id);
  if (run === r) {
    run = null;
    set({ running: null, confirm: null });
  }
}

/** 能否提问：已启用、已选择服务、已持有历史代次，且没有进行中的回答。 */
function ready(): boolean {
  const config = useAiConfig.getState().config;
  return !run && !clearing && get().epoch !== null && Boolean(config?.enabled) && activeProvider(config) !== null && currentTarget().state === "ready";
}

/** 发送输入框中的问题。 */
export async function sendQuestion(): Promise<void> {
  const s = get();
  const books = useBooks.getState();
  // 用户可能从书页复制了显示出来的地址。
  const question = withoutCredentials(s.draft, sessionCredentials(books.sessions)).trim();
  if (!question || !ready()) return;
  const context = attachedContext(availableContext(currentTarget(), activeTab(), useLibrary.getState().books, books), s);
  await ask(question, context, s.messages, chat({ v: 1, role: "user", text: question, context }), false);
}

/** 用同样的问题和上下文重新回答，替换最后一条回答。 */
export async function retryAnswer(): Promise<void> {
  if (!ready()) return;
  const { messages } = get();
  let at = messages.length - 1;
  while (at >= 0 && messages[at]!.message?.role !== "user") at -= 1;
  const user = messages[at];
  if (user?.message?.role !== "user") return;
  await ask(user.message.text, user.message.context, messages.slice(0, at), user, true);
}

export function requestAgentFocus() {
  set({ focusAt: Date.now() });
}

/** 主窗口接入：问答可用时预先取得历史代次，停用问答或换掉服务时停止进行中的回答。返回注销函数。 */
export function watchAgentConfig(): () => void {
  watching = true;
  prefetchEpoch();
  const off = useAiConfig.subscribe((s, prev) => {
    if (s.config === prev.config) return;
    prefetchEpoch();
    if (!run) return;
    if (!s.config?.enabled || s.config.activeProvider !== prev.config?.activeProvider) stopAnswer();
  });
  return () => {
    watching = false;
    off();
  };
}

/** 测试用。 */
export function resetAgent() {
  detachRun();
  current = null;
  openSeq += 1;
  listSeq += 1;
  generation += 1;
  epochRead = null;
  watching = false;
  clearing = null;
  shell = wideShell;
  chatScroll.top = 0;
  chatScroll.pinned = true;
  set(initial());
}
