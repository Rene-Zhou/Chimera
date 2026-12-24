import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConfig, ConversationSummary } from "../../../ipc/agent";
import type { AgentRuntime, Answer, AskHandlers, AskInput, OutgoingRequest, StoredMessage } from "../agent/types";
import { installIpc, type IpcMock } from "../test/ipc";
import {
  attachedContext, availableContext, clearConversations, collapseRetries, loadOlderMessages, conversationTitle, newConversation, openConversation, removeConversation, resetAgent, resolveTarget, retryAnswer,
  sendQuestion, setAgentScope, stopAnswer, useAgent, watchAgentConfig, type Target,
} from "./agent";
import { emptyAnswer } from "./agentAnswer";
import { setRuntimeLoader } from "./agentRuntime";
import { resetAiConfig, useAiConfig } from "./aiConfig";
import { useBooks, type OpenSession } from "./books";
import { useLibrary } from "./library";
import { makeTab, useTabs } from "./tabs";

const A = "a".repeat(64), B = "b".repeat(64);
const config: AiConfig = {
  schema_version: 1, enabled: true, activeProvider: "p", confirmBeforeSend: false,
  providers: [{ id: "p", name: "P", endpoint: "chat", baseUrl: "https://api.example.com/v1", model: "m", revision: "r1", host: "api.example.com", origin: "https://api.example.com", insecure: false, hasKey: true, keyStatus: "present" }],
};
const session = (book: string) => ({ info: { book } }) as unknown as OpenSession;
const row = (book: string) => ({ book, file: `/${book[0]}.chm`, title: book[0]! }) as never;
const flush = () => vi.waitFor(() => new Promise<void>((r) => setTimeout(r, 0)));

interface Fake { input: AskInput; handlers: AskHandlers; cancelled: boolean; end(a: Partial<Answer>): void }
let asks: Fake[];
let ipc: IpcMock;
let stored: Record<string, StoredMessage[]>;
const runtime: AgentRuntime = {
  ask(input, handlers) {
    let end = (_: Answer) => {};
    const done = new Promise<Answer>((r) => { end = r; });
    const fake: Fake = { input, handlers, cancelled: false, end: (a) => end({ ...emptyAnswer, ...a }) };
    asks.push(fake);
    return { done, cancel: () => { fake.cancelled = true; fake.end({ status: "cancelled" }); } };
  },
};
const request: OutgoingRequest = { host: "api.example.com", model: "m", excerpts: [{ book: A, path: "/a.htm", title: "A", text: "原文", source: "read" }], fresh: [0], chars: 2 };
const state = useAgent.getState;
const lastAnswer = () => {
  const m = state().messages.at(-1)?.message;
  return m?.role === "assistant" ? m.answer : null;
};
async function send(text = "问题") {
  useAgent.setState({ draft: text });
  void sendQuestion();
  await flush();
}

beforeEach(() => {
  resetAgent();
  resetAiConfig();
  asks = [];
  stored = {};
  setRuntimeLoader(async () => runtime);
  useAiConfig.setState({ status: "ready", config });
  useBooks.setState({ sessions: { SA: session(A), SB: session(B) } });
  useLibrary.setState({ books: [row(A), row(B)] });
  const tab = { ...makeTab({ kind: "page", session: "SA", bookId: A, title: "页 A" }), ready: true, path: "/a.htm" };
  useTabs.setState({ tabs: [tab], activeId: tab.id });
  let n = 0;
  ipc = installIpc({
    conversation_create: (a) => {
      const id = `c${(n += 1)}`;
      stored[id] = [];
      return { id, ...(a as object), created_at: 1, updated_at: 1 } as ConversationSummary;
    },
    conversation_append: (a) => {
      const { id, content } = a as { id: string; content: string };
      return stored[id]!.push(JSON.parse(content) as StoredMessage);
    },
    conversation_remove: (a) => { delete stored[(a as { id: string }).id]; return null; },
    conversations_clear: () => { stored = {}; return null; },
    conversations_list: () => [],
  });
});
afterEach(() => {
  resetAgent();
  setRuntimeLoader(null);
});

describe("提问与保存", () => {
  it("提交范围、上下文与历史，完成后按顺序写入本机", async () => {
    await send("  第一问 ");
    expect(asks[0]!.input).toMatchObject({ question: "第一问", scope: { type: "session", session: "SA" }, history: [], context: [{ kind: "page", book: A, locator: { path: "/a.htm" } }] });
    expect(state()).toMatchObject({ draft: "", running: { host: "api.example.com" } });
    asks[0]!.end({ text: "答", grounding: "cited" });
    await flush();
    expect(state()).toMatchObject({ running: null, conversation: { id: "c1", title: "第一问", scope: { type: "book", book: A } } });
    expect(stored.c1!.map((m) => m.role)).toEqual(["user", "assistant"]);
    await send("第二问");
    expect(asks[1]!.input.history.map((m) => m.role)).toEqual(["user", "assistant"]);
    expect(Object.keys(stored)).toEqual(["c1"]);
  });

  it("停用、没有服务、空问题或回答进行中都不会提问", async () => {
    await send("   ");
    useAiConfig.setState({ config: { ...config, enabled: false } });
    await send();
    useAiConfig.setState({ config: { ...config, activeProvider: null } });
    await send();
    expect(asks).toHaveLength(0);
    useAiConfig.setState({ config });
    await send();
    await send("又一问");
    expect(asks).toHaveLength(1);
    expect(state().draft).toBe("又一问");
  });

  it("停止后保留已收到的内容，重试沿用原问题并替换回答", async () => {
    await send();
    asks[0]!.handlers.onUpdate({ ...emptyAnswer, text: "半句" });
    expect(lastAnswer()?.text).toBe("半句");
    stopAnswer();
    await flush();
    expect(asks[0]!.cancelled).toBe(true);
    expect(lastAnswer()?.status).toBe("cancelled");
    void retryAnswer();
    await flush();
    expect(asks[1]!.input).toMatchObject({ question: "问题", history: [] });
    asks[1]!.end({ text: "完整" });
    await flush();
    expect(state().messages).toHaveLength(2);
    expect(stored.c1!.map((m) => m.role)).toEqual(["user", "assistant", "assistant"]);
    expect(collapseRetries(stored.c1!).map((m) => (m?.role === "assistant" ? m.answer.text : m?.text))).toEqual(["问题", "完整"]);
  });

  it("运行时无法加载时恢复草稿，不留下对话，也不写入", async () => {
    setRuntimeLoader(() => Promise.reject(new Error("x")));
    await send("留着");
    expect(state()).toMatchObject({ draft: "留着", messages: [], bound: null, running: null, unavailable: true, conversation: null });
    expect(ipc.calls).toEqual([]);
  });

  it("写入失败只提示，不影响继续提问", async () => {
    ipc.handlers.conversation_append = () => { throw { code: "storage" }; };
    await send();
    asks[0]!.end({ text: "答" });
    await flush();
    expect(state()).toMatchObject({ unsaved: true, running: null });
    await send("再问");
    expect(asks).toHaveLength(2);
  });
});

describe("发送前确认", () => {
  const confirm = () => asks[0]!.handlers.confirm!(request);

  it("关闭时直接放行，回答途中开启后立即生效", async () => {
    await send();
    expect(await confirm()).toBe(true);
    useAiConfig.setState({ config: { ...config, confirmBeforeSend: true } });
    const pending = confirm();
    expect(state().confirm?.request).toEqual(request);
    state().confirm!.answer(true);
    expect(await pending).toBe(true);
    expect(state().confirm).toBeNull();
  });

  it("拒绝的请求不计入去向，也不写入已发送记录", async () => {
    useAiConfig.setState({ config: { ...config, confirmBeforeSend: true } });
    await send();
    const pending = confirm();
    asks[0]!.handlers.onUpdate({ ...emptyAnswer, requests: [request] });
    expect(lastAnswer()?.requests).toEqual([]);
    state().confirm!.answer(false);
    expect(await pending).toBe(false);
    asks[0]!.end({ status: "declined", requests: [request] });
    await flush();
    expect(lastAnswer()).toMatchObject({ status: "declined", requests: [] });
    expect(stored.c1!.at(-1)).toMatchObject({ answer: { requests: [] } });
  });

  it("等待确认时停止算作停止，不说成拒绝", async () => {
    useAiConfig.setState({ config: { ...config, confirmBeforeSend: true } });
    await send();
    const pending = confirm();
    // 真实运行时先收到拒绝，再处理取消，最终状态可能是 declined。
    const { end } = asks[0]!;
    asks[0]!.end = () => end({ status: "declined" });
    stopAnswer();
    expect(await pending).toBe(false);
    expect(state().confirm).toBeNull();
    await flush();
    expect(lastAnswer()?.status).toBe("cancelled");
  });

  it("确认期间停用问答会取消", async () => {
    const off = watchAgentConfig();
    useAiConfig.setState({ config: { ...config, confirmBeforeSend: true } });
    await send();
    const pending = confirm();
    useAiConfig.setState({ config: { ...config, enabled: false } });
    expect(await pending).toBe(false);
    expect(asks[0]!.cancelled).toBe(true);
    off();
  });
});

describe("对话切换", () => {
  it("新对话立即取消旧回答，迟到的更新只写回旧会话", async () => {
    await send();
    newConversation();
    expect(state()).toMatchObject({ messages: [], running: null });
    asks[0]!.handlers.onUpdate({ ...emptyAnswer, text: "迟到" });
    await flush();
    expect(state().messages).toEqual([]);
    expect(stored.c1!.map((m) => m.role)).toEqual(["user", "assistant"]);
  });

  it("已有内容时切换范围会开始新对话", async () => {
    await send();
    asks[0]!.end({ text: "答" });
    await flush();
    setAgentScope("library");
    expect(state()).toMatchObject({ messages: [], scope: "library", bound: null });
    await send();
    expect(asks[1]!.input.scope).toEqual({ type: "library" });
  });

  it("删除或清空后，进行中的回答不会把内容写回来", async () => {
    await send();
    await removeConversation("c1");
    await flush();
    expect(stored).toEqual({});
    await send();
    await clearConversations();
    await flush();
    expect(stored).toEqual({});
    expect(state().messages).toEqual([]);
  });

  it("清空失败时保留当前对话", async () => {
    await send();
    asks[0]!.end({ text: "答" });
    await flush();
    ipc.handlers.conversations_clear = () => { throw { code: "storage" }; };
    await expect(clearConversations()).rejects.toEqual({ code: "storage" });
    expect(state().messages).toHaveLength(2);
  });

  it("打开历史：恢复范围，认不出的消息单独说明，后到的打开结果作废", async () => {
    const summary: ConversationSummary = { id: "old", title: "旧", scope: { type: "book", book: B }, created_at: 1, updated_at: 1 };
    ipc.handlers.conversation_get = () => ({ summary, messages: [{ seq: 1, content: '{"v":1,"role":"user","text":"q","context":[]}' }, { seq: 2, content: "坏" }], next_before: null });
    await openConversation("old");
    expect(state()).toMatchObject({ bound: { type: "book", book: B }, conversation: { id: "old" } });
    expect(state().messages.map((m) => m.message?.role ?? null)).toEqual(["user", null]);
    newConversation();
    const slow = openConversation("old");
    newConversation();
    await slow;
    expect(state().messages).toEqual([]);
  });

  const user = (text: string) => JSON.stringify({ v: 1, role: "user", text, context: [] });
  const reply = (text: string) => JSON.stringify({ v: 1, role: "assistant", answer: { ...emptyAnswer, text } });
  const texts = () => state().messages.map(({ message: m }) => (m?.role === "user" ? m.text : m?.answer.text));

  it("分页读取：跨页的重试只留最后一条，切换对话后到的一页作废", async () => {
    const all = [user("一"), reply("旧"), reply("新"), user("二"), reply("二答")];
    const summary: ConversationSummary = { id: "old", title: "旧", scope: { type: "book", book: A }, created_at: 1, updated_at: 1 };
    const sizes = [3, 2];
    ipc.handlers.conversation_get = (a) => {
      const { before = 6 } = a as { before?: number };
      const size = sizes[before === 6 ? 0 : 1]!;
      const from = Math.max(1, before - size);
      return { summary, messages: all.slice(from - 1, before - 1).map((content, i) => ({ seq: from + i, content })), next_before: from > 1 ? from : null };
    };
    await openConversation("old");
    expect(texts()).toEqual(["新", "二", "二答"]);
    expect(state().older).toEqual({ before: 3, status: "idle" });
    const beforeInsert = vi.fn(() => expect(texts()).toHaveLength(3));
    await loadOlderMessages(beforeInsert);
    expect(beforeInsert).toHaveBeenCalledTimes(1);
    expect(texts()).toEqual(["一", "新", "二", "二答"]);
    expect(state().older.before).toBeNull();
    newConversation();
    await openConversation("old");
    const late = loadOlderMessages();
    newConversation();
    await late;
    expect(state()).toMatchObject({ messages: [], older: { before: null, status: "idle" } });
  });

  it("最新一页没有提问时继续往前读，使重试可用", async () => {
    const summary: ConversationSummary = { id: "old", title: "旧", scope: { type: "book", book: A }, created_at: 1, updated_at: 1 };
    ipc.handlers.conversation_get = (a) => (a as { before?: number }).before ? { summary, messages: [{ seq: 1, content: user("问") }], next_before: null } : { summary, messages: [{ seq: 2, content: reply("答") }], next_before: 2 };
    await openConversation("old");
    expect(texts()).toEqual(["问", "答"]);
    void retryAnswer();
    await flush();
    expect(asks[0]!.input.question).toBe("问");
  });

  it("provider_changed 后重新读取配置，不自动重发", async () => {
    const changed = { ...config, providers: [{ ...config.providers[0]!, revision: "r2", origin: "https://new.example" }] };
    ipc.handlers.ai_config_get = () => changed;
    await send();
    asks[0]!.end({ status: "error", error: "provider_changed", requests: [request] });
    await flush();
    expect(asks).toHaveLength(1);
    expect(useAiConfig.getState().config).toEqual(changed);
    expect(lastAnswer()?.error).toBe("provider_changed");
    void retryAnswer();
    await flush();
    expect(asks[1]!.input.provider.revision).toBe("r2");
  });
});

describe("范围与上下文", () => {
  const input = () => ({ bound: null, scope: "book" as const, tabs: useTabs.getState().tabs, activeId: useTabs.getState().activeId, sessions: useBooks.getState().sessions, library: useLibrary.getState().books });
  it("会话所属的书关闭或移出书库时说明原因", () => {
    const bound = { type: "book" as const, book: B };
    expect(resolveTarget({ ...input(), bound })).toEqual({ state: "closed", book: B });
    expect(resolveTarget({ ...input(), bound, library: [] })).toEqual({ state: "missing", book: B });
    expect(resolveTarget({ ...input(), tabs: [], library: [] })).toEqual({ state: "none" });
    expect(resolveTarget({ ...input(), tabs: [] })).toMatchObject({ scope: { type: "library" } });
  });

  it("只附加范围内且已就绪的页面，移除的胶囊不发送", () => {
    const target = resolveTarget(input());
    const tab = { ...useTabs.getState().tabs[0]!, selection: { text: " 选中 ", locator: null } };
    const got = availableContext(target, tab, []);
    expect(attachedContext(got, { dismissedPage: null, dismissedSelection: null }).map((c) => c.kind)).toEqual(["page", "selection"]);
    expect(attachedContext(got, { dismissedPage: `${A}:/a.htm`, dismissedSelection: "选中" })).toEqual([]);
    const other: Target = { state: "ready", scope: { type: "session", session: "SB" }, stored: { type: "book", book: B } };
    expect(availableContext(other, tab, [])).toEqual({ page: null, selection: null });
    expect(availableContext(target, { ...tab, ready: false }, [])).toEqual({ page: null, selection: null });
  });

  it("标题取自提问，过长时截断", () => {
    expect(conversationTitle(" a\n b ")).toBe("a b");
    expect([...conversationTitle("📚".repeat(100))]).toHaveLength(60);
  });
});
