/**
 * 问答对话（WP5.3，docs/WP5_AGENT.md）。两套外壳共用这一份状态，切换外壳、收起面板或离开问答页都不丢失。
 *
 * - 提问只能由界面上的用户操作触发，书页的 bridge 消息不得调用本模块的任何动作。
 * - 每次提问有独立的 {@link Run}：换对话后旧的一次立即取消，迟到的结果只写回它自己的会话，不影响当前界面。
 * - 消息按顺序追加到本机会话。重试只追加新的回答，读回时连续的回答取最后一条。
 */
import { create } from "zustand";
import type { AgentRun, Answer, ContextItem, OutgoingRequest, StoredMessage } from "../agent/types";
import { invokeAgent, type AgentScope, type ConversationScope, type ConversationSummary } from "../../../ipc/agent";
import type { Locator } from "../../../bridge/protocol";
import i18n from "../i18n";
import { agentErrorCode, activeProvider, loadAiConfig, useAiConfig } from "./aiConfig";
import { emptyAnswer, parseMessage, serializeMessage, withoutRequest } from "./agentAnswer";
import { loadRuntime } from "./agentRuntime";
import { openLibraryBook } from "./actions";
import { useBooks, type OpenSession } from "./books";
import { useLibrary } from "./library";
import { openLocator } from "./openHit";
import { activeTab, isPreviewTab, useTabs, type Tab } from "./tabs";
import { notify } from "./ui";

export const TITLE_MAX = 80;
export const QUESTION_MAX = 8000;

export interface ChatMessage {
  id: number;
  /** null：保存的内容无法识别。 */
  message: StoredMessage | null;
}

export interface PendingConfirm {
  request: OutgoingRequest;
  /** 提问时的服务以明文 http 发送。 */
  insecure: boolean;
  answer(ok: boolean): void;
}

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
    await openLocator(locator, { newTab, highlight: true });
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

/** 当前标签可以附加的上下文。不在提问范围内的书不附加，否则 Rust 会拒绝读取。 */
export function availableContext(target: Target, tab: Tab | null, library: readonly { book: string }[]): Contexts {
  const none: Contexts = { page: null, selection: null };
  if (target.state !== "ready" || tab?.kind !== "page" || !tab.ready || !tab.path || tab.closing || isPreviewTab(tab)) return none;
  const inScope = target.stored.type === "book" ? target.stored.book === tab.bookId : library.some((b) => b.book === tab.bookId);
  if (!inScope) return none;
  const base = { book: tab.bookId, title: tab.title };
  const locator: Locator = { book: tab.bookId, path: tab.path };
  const text = tab.selection?.text.trim();
  return {
    page: { ...base, kind: "page", locator },
    selection: text ? { ...base, kind: "selection", locator: tab.selection?.locator ?? locator, text } : null,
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
  scope: ConversationScope;
  title: string;
  chain: Promise<void>;
  /** 用户已删除或清空，不再写入。 */
  dead: boolean;
  failed: boolean;
}

let current: Conversation | null = null;

function save(conversation: Conversation, message: StoredMessage) {
  conversation.chain = conversation.chain.then(async () => {
    if (conversation.dead || conversation.failed) return;
    try {
      if (conversation.id === null) {
        const summary = await invokeAgent("conversation_create", { title: conversation.title, scope: conversation.scope });
        conversation.id = summary.id;
        // 创建途中被清空或删除：不留下空会话。
        if (conversation.dead as boolean) return void (await invokeAgent("conversation_remove", { id: summary.id }));
        if (current === conversation) set({ conversation: summary });
      }
      await invokeAgent("conversation_append", { id: conversation.id, content: serializeMessage(message) });
    } catch {
      if (conversation.dead) return;
      conversation.failed = true;
      if (current === conversation) set({ unsaved: true });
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
    const items = await invokeAgent("conversations_list");
    if (mine === listSeq) set({ list: { status: "ready", items } });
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
    current = { id, scope: summary.scope, title: summary.title, chain: Promise.resolve(), dead: false, failed: false };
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
  const clean = [...title.replace(/\s+/g, " ").trim()].slice(0, TITLE_MAX).join("");
  if (!clean) return false;
  try {
    await invokeAgent("conversation_rename", { id, title: clean });
  } catch {
    notify(i18n.t("agent.history.renameFailed"));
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

/** 清空全部会话。失败时拒绝。也供独立设置窗口使用。 */
export async function clearConversations(): Promise<void> {
  const doomed = current;
  if (doomed) doomed.dead = true;
  detachRun();
  try {
    await invokeAgent("conversations_clear");
  } catch (e) {
    if (doomed) doomed.dead = false;
    throw e;
  }
  if (current === doomed) resetChat({ view: get().view });
  listSeq += 1;
  set({ list: { status: "ready", items: [] } });
}

/** 另一个窗口可能清空了会话：当前对话已不存在时回到新对话。 */
export async function syncConversations(): Promise<void> {
  const id = get().conversation?.id;
  if (!id && get().list.status === "idle") return;
  await loadConversations();
  const { status, items } = get().list;
  if (status === "ready" && !items.length && id && get().conversation?.id === id) {
    if (current) current.dead = true;
    resetChat({ view: get().view });
  }
}

// ───────────── 提问 ─────────────

interface Run {
  answerId: number;
  conversation: Conversation;
  handle: AgentRun | null;
  cancelled: boolean;
  insecure: boolean;
  /** 等待确认或已被拒绝的请求，不计入“已发往”。 */
  held: OutgoingRequest | null;
  last: Answer;
}

let run: Run | null = null;

function show(r: Run, answer: Answer) {
  r.last = answer;
  if (run !== r) return;
  const message: StoredMessage = { v: 1, role: "assistant", answer: withoutRequest(answer, r.held) };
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
  run = null;
  set({ running: null, confirm: null });
}

function askConfirm(r: Run, request: OutgoingRequest): Promise<boolean> {
  if (run !== r || r.cancelled) return Promise.resolve(false);
  // 以当前设置为准，回答途中开启也立即生效。
  if (useAiConfig.getState().config?.confirmBeforeSend === false) return Promise.resolve(true);
  return new Promise((resolve) => {
    r.held = request;
    show(r, r.last);
    let settled = false;
    const answer = (ok: boolean) => {
      if (settled) return;
      settled = true;
      if (ok) r.held = null;
      if (get().confirm?.request === request) set({ confirm: null });
      resolve(ok);
      show(r, r.last);
    };
    set({ confirm: { request, insecure: r.insecure, answer } });
  });
}

async function ask(question: string, context: ContextItem[], before: ChatMessage[], user: ChatMessage, isRetry: boolean): Promise<void> {
  const provider = activeProvider(useAiConfig.getState().config);
  const target = currentTarget();
  if (!provider || target.state !== "ready") return;
  const previous = get();
  const answer = chat({ v: 1, role: "assistant", answer: emptyAnswer });
  const conversation = current ?? (current = { id: null, scope: target.stored, title: conversationTitle(question), chain: Promise.resolve(), dead: false, failed: false });
  const r: Run = { answerId: answer.id, conversation, handle: null, cancelled: false, insecure: provider.insecure, held: null, last: emptyAnswer };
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
    if (!isRetry && user.message) save(conversation, user.message);
    if (r.cancelled) final = { ...emptyAnswer, status: "cancelled" };
    else {
      try {
        r.handle = runtime.ask(
          {
            provider,
            scope: target.scope,
            locale: i18n.language,
            history: before.flatMap((m) => (m.message ? [m.message] : [])),
            question,
            context,
          },
          {
            onUpdate: (next) => show(r, next),
            confirm: (request) => askConfirm(r, request),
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
  // 配置在别处改过。先读到新的去向再由用户决定，不自动重发。
  if (final.error === "provider_changed") await loadAiConfig();
  show(r, final);
  save(conversation, { v: 1, role: "assistant", answer: withoutRequest(final, r.held) });
  if (run === r) {
    run = null;
    set({ running: null, confirm: null });
  }
}

/** 能否提问：已启用、已选择服务，且没有进行中的回答。 */
function ready(): boolean {
  const config = useAiConfig.getState().config;
  return !run && Boolean(config?.enabled) && activeProvider(config) !== null && currentTarget().state === "ready";
}

/** 发送输入框中的问题。 */
export async function sendQuestion(): Promise<void> {
  const s = get();
  const question = s.draft.trim();
  if (!question || !ready()) return;
  const context = attachedContext(availableContext(currentTarget(), activeTab(), useLibrary.getState().books), s);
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

/** 停用问答或换掉服务时停止进行中的回答。返回注销函数。 */
export function watchAgentConfig(): () => void {
  return useAiConfig.subscribe((s, prev) => {
    if (s.config === prev.config || !run) return;
    if (!s.config?.enabled || s.config.activeProvider !== prev.config?.activeProvider) stopAnswer();
  });
}

/** 测试用。 */
export function resetAgent() {
  detachRun();
  current = null;
  openSeq += 1;
  listSeq += 1;
  shell = wideShell;
  chatScroll.top = 0;
  chatScroll.pinned = true;
  set(initial());
}
