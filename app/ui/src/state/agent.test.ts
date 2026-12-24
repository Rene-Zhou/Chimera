import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AiConfig, ConversationSummary } from "../../../ipc/agent";
import type { AgentRuntime, Answer, AskHandlers, AskInput, OutgoingRequest, StoredMessage } from "../agent/types";
import { installIpc, type IpcMock } from "../test/ipc";
import {
  attachedContext, availableContext, clearConversations, collapseRetries, historyClearedElsewhere, loadConversations, loadOlderMessages, conversationTitle, newConversation, openConversation, prepareEpoch, removeConversation, renameConversation, resetAgent, resolveTarget, retryAnswer,
  sendQuestion, setAgentScope, stopAnswer, useAgent, watchAgentConfig, type Target,
} from "./agent";
import { egressOf, emptyAnswer, explainError, parseMessage } from "./agentAnswer";
import { setRuntimeLoader } from "./agentRuntime";
import { refreshAiConfig, resetAiConfig, useAiConfig } from "./aiConfig";
import { treeFrom, useBooks, type OpenSession } from "./books";
import { useLibrary } from "./library";
import { makeTab, useTabs } from "./tabs";

const A = "a".repeat(64), B = "b".repeat(64);
/** 合成的书页会话凭证，与 Rust 的长度相同。 */
const CREDENTIAL = "Synthetic-credential_".padEnd(43, "0");
const config: AiConfig = {
  schema_version: 1, enabled: true, activeProvider: "p", confirmBeforeSend: false,
  providers: [{ id: "p", name: "P", endpoint: "chat", baseUrl: "https://api.example.com/v1", model: "m", revision: "r1", host: "api.example.com", origin: "https://api.example.com", insecure: false, hasKey: true, keyStatus: "present" }],
};
const session = (book: string) => ({ info: { book, title: `书 ${book[0]}` }, contentBase: `https://chm.test/${book}/${CREDENTIAL}/` }) as unknown as OpenSession;
const row = (book: string) => ({ book, file: `/${book[0]}.chm`, title: book[0]! }) as never;
const flush = () => vi.waitFor(() => new Promise<void>((r) => setTimeout(r, 0)));

interface Fake { input: AskInput; handlers: AskHandlers; cancelled: boolean; end(a: Partial<Answer>): void }
let asks: Fake[];
let ipc: IpcMock;
let unwatch: () => void;
let stored: Record<string, StoredMessage[]>;
/** 模拟 Rust 的历史代次：清空后换新值，旧值不能再创建会话。 */
let epoch: string;
const clearStored = () => {
  stored = {};
  epoch += "'";
};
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

beforeEach(async () => {
  resetAgent();
  resetAiConfig();
  asks = [];
  stored = {};
  epoch = "e1";
  setRuntimeLoader(async () => runtime);
  useAiConfig.setState({ status: "ready", config });
  useBooks.setState({ sessions: { SA: session(A), SB: session(B) }, data: {} });
  useLibrary.setState({ books: [row(A), row(B)] });
  const tab = { ...makeTab({ kind: "page", session: "SA", bookId: A, title: "页 A" }), ready: true, path: "/a.htm" };
  useTabs.setState({ tabs: [tab], activeId: tab.id });
  let n = 0;
  ipc = installIpc({
    conversation_create: (a) => {
      const { epoch: asked, ...rest } = a as { epoch: string };
      if (asked !== epoch) throw { code: "history_cleared" };
      const id = `c${(n += 1)}`;
      stored[id] = [];
      return { id, ...rest, created_at: 1, updated_at: 1 } as ConversationSummary;
    },
    conversation_append: (a) => {
      const { id, content } = a as { id: string; content: string };
      return stored[id]!.push(JSON.parse(content) as StoredMessage);
    },
    conversation_remove: (a) => { delete stored[(a as { id: string }).id]; return null; },
    conversations_clear: () => { clearStored(); return null; },
    conversations_list: () => ({ epoch, items: [] }),
  });
  unwatch = watchAgentConfig();
  await flush();
});
afterEach(() => {
  unwatch();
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
    expect(ipc.calls.map((c) => c.command).filter((c) => c !== "conversations_list")).toEqual([]);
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
  const confirm = (required = false) => asks[0]!.handlers.confirm(request, required);

  it("关闭时直接放行，回答途中开启后立即生效", async () => {
    await send();
    expect(await confirm()).toBe("not_required");
    useAiConfig.setState({ config: { ...config, confirmBeforeSend: true } });
    const pending = confirm();
    expect(state().confirm?.request).toEqual(request);
    state().confirm!.answer(true);
    expect(await pending).toBe("confirmed");
    expect(state().confirm).toBeNull();
  });

  it("设置在别处改变后，读到新配置之前一律弹框，读取失败也保持", async () => {
    ipc.handlers.ai_config_get = () => { throw { code: "storage" }; };
    await send();
    const refreshing = refreshAiConfig();
    const first = confirm();
    expect(state().confirm).not.toBeNull();
    state().confirm!.answer(true);
    expect(await first).toBe("confirmed");
    await refreshing;
    const second = confirm();
    expect(state().confirm).not.toBeNull();
    state().confirm!.answer(false);
    expect(await second).toBe("declined");
    ipc.handlers.ai_config_get = () => config;
    await refreshAiConfig();
    expect(await confirm()).toBe("not_required");
  });

  it("Rust 要求确认时必须弹框，不看本地配置，并重新读取配置", async () => {
    ipc.handlers.ai_config_get = () => ({ ...config, confirmBeforeSend: true });
    await send();
    const pending = confirm(true);
    expect(state().confirm?.request).toEqual(request);
    await flush();
    expect(useAiConfig.getState().config?.confirmBeforeSend).toBe(true);
    expect(state().confirm).not.toBeNull();
    state().confirm!.answer(true);
    expect(await pending).toBe("confirmed");
  });

  it("首轮已发、次轮等待确认或被拒：已发记录由运行时判定，显示与读回一致", async () => {
    useAiConfig.setState({ config: { ...config, confirmBeforeSend: true } });
    await send();
    const pending = confirm(true);
    // 待确认的请求与已发出的内容完全相同，也不能扣掉已发的一条。
    asks[0]!.handlers.onUpdate({ ...emptyAnswer, requests: [structuredClone(request)] });
    expect(lastAnswer()?.requests).toEqual([request]);
    state().confirm!.answer(false);
    expect(await pending).toBe("declined");
    asks[0]!.end({ status: "declined", requests: [structuredClone(request)] });
    await flush();
    expect(lastAnswer()).toMatchObject({ status: "declined", requests: [request] });
    void retryAnswer();
    await flush();
    asks[1]!.end({ status: "error", error: "provider_changed", requests: [structuredClone(request)] });
    await flush();
    const saved = stored.c1!.at(-1)!;
    for (const m of [state().messages.at(-1)!.message, parseMessage(JSON.stringify(saved))]) {
      expect(m?.role === "assistant" && egressOf(m.answer)).toMatchObject({ requests: 1, chars: 2 });
    }
  });

  it("等待确认时停止算作停止，不说成拒绝", async () => {
    useAiConfig.setState({ config: { ...config, confirmBeforeSend: true } });
    await send();
    const pending = confirm();
    // 真实运行时先收到拒绝，再处理取消，最终状态可能是 declined。
    const { end } = asks[0]!;
    asks[0]!.end = () => end({ status: "declined" });
    stopAnswer();
    expect(await pending).toBe("declined");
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
    expect(await pending).toBe("declined");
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

  /** 另一个窗口清空：Rust 先换代次，事件随后到达。 */
  const clearElsewhere = () => {
    clearStored();
    historyClearedElsewhere();
  };
  const deferred = <T,>() => {
    let resolve!: (value: T) => void;
    const promise = new Promise<T>((r) => { resolve = r; });
    return { promise, resolve };
  };

  it("首次提问尚未取得会话编号时另一窗口清空：取消回答，不留下任何会话", async () => {
    const reply = deferred<void>();
    const create = ipc.handlers.conversation_create!;
    ipc.handlers.conversation_create = async (a) => {
      await reply.promise;
      return create(a);
    };
    await send();
    asks[0]!.handlers.onUpdate({ ...emptyAnswer, text: "半句" });
    expect(state().conversation).toBeNull();
    clearElsewhere();
    expect(asks[0]!.cancelled).toBe(true);
    expect(state()).toMatchObject({ messages: [], running: null, bound: null });
    reply.resolve();
    await flush();
    expect(stored).toEqual({});
    expect(state()).toMatchObject({ messages: [], conversation: null, unsaved: false });
    // 清空后的提问使用新代次，照常保存。
    ipc.handlers.conversation_create = create;
    await send("新的");
    asks[1]!.end({ text: "答" });
    await flush();
    expect(Object.values(stored).map((m) => m.length)).toEqual([2]);
  });

  it("运行时尚未加载完时新建对话再清空：旧提问不再写入", async () => {
    const loading = deferred<AgentRuntime>();
    setRuntimeLoader(() => loading.promise);
    await send("旧提问");
    newConversation();
    await clearConversations();
    loading.resolve(runtime);
    await flush();
    expect(asks).toHaveLength(0);
    expect(stored).toEqual({});
    expect(ipc.calls.some((c) => c.command === "conversation_create")).toBe(false);
    expect(state()).toMatchObject({ messages: [], unsaved: false });
  });

  it("清空前发出的历史读取迟到返回时作废", async () => {
    const summary: ConversationSummary = { id: "old", title: "旧", scope: { type: "book", book: A }, created_at: 1, updated_at: 1 };
    const list = deferred<unknown>(), page = deferred<unknown>();
    ipc.handlers.conversations_list = () => list.promise;
    ipc.handlers.conversation_get = () => page.promise;
    const listing = loadConversations();
    const opening = openConversation("old");
    ipc.handlers.conversations_list = () => ({ epoch, items: [] });
    clearElsewhere();
    list.resolve({ epoch: "e1", items: [summary] });
    page.resolve({ summary, messages: [{ seq: 1, content: '{"v":1,"role":"user","text":"q","context":[]}' }], next_before: null });
    await Promise.all([listing, opening]);
    await flush();
    expect(state()).toMatchObject({ messages: [], conversation: null, opening: null, list: { status: "ready", items: [] } });
    // 迟到的旧代次也不会被后续提问使用。
    await send();
    await flush();
    expect(Object.keys(stored)).toHaveLength(1);
  });

  it("没有收到事件时，创建返回 history_cleared 也按清空处理，不提示错误", async () => {
    await loadConversations();
    clearStored();
    await send();
    await flush();
    expect(asks[0]!.cancelled).toBe(true);
    expect(state()).toMatchObject({ messages: [], running: null, unsaved: false });
    expect(stored).toEqual({});
  });

  it("清空失败时保留当前对话", async () => {
    await send();
    asks[0]!.end({ text: "答" });
    await flush();
    ipc.handlers.conversations_clear = () => { throw { code: "storage" }; };
    await expect(clearConversations()).rejects.toEqual({ code: "storage" });
    expect(state().messages).toHaveLength(2);
  });

  it("回答途中清空失败：中断的回答标为已停止，结果未定时不能提问，之后用原代次继续", async () => {
    await send("第一问");
    asks[0]!.end({ text: "完整" });
    await flush();
    await send("第二问");
    asks[1]!.handlers.onUpdate({ ...emptyAnswer, text: "半句" });
    let fail!: () => void;
    ipc.handlers.conversations_clear = () => new Promise((_, reject) => { fail = () => reject({ code: "storage" }); });
    const cleared = clearConversations();
    const rejected = expect(cleared).rejects.toEqual({ code: "storage" });
    expect(lastAnswer()).toMatchObject({ text: "半句", status: "cancelled" });
    // 其他读取也不能提前恢复提问。
    await loadConversations();
    void prepareEpoch();
    await send("抢先");
    expect(asks).toHaveLength(2);
    expect(state()).toMatchObject({ draft: "抢先", epoch: null });
    fail();
    await rejected;
    expect(state().epoch).toBe(epoch);
    await send("第三问");
    const history = asks[2]!.input.history.flatMap((m) => (m.role === "assistant" ? [[m.answer.text, m.answer.status]] : []));
    expect(history).toEqual([["完整", "complete"], ["半句", "cancelled"]]);
  });

  it("清空通知附带的代次已经持有时，不打断新的提问", async () => {
    clearStored();
    await loadConversations();
    expect(state().epoch).toBe(epoch);
    await send("新问题");
    historyClearedElsewhere(epoch);
    expect(asks[0]!.cancelled).toBe(false);
    expect(state().running).not.toBeNull();
    historyClearedElsewhere("更新的代次");
    expect(asks[0]!.cancelled).toBe(true);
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

describe("历史代次", () => {
  const release = () => {
    const waiting: (() => void)[] = [];
    ipc.handlers.conversations_list = () => new Promise((resolve) => waiting.push(() => resolve({ epoch, items: [] })));
    return () => waiting.splice(0).forEach((r) => r());
  };

  it("尚未取得代次时不能发送，草稿保留，取得后可以发送", async () => {
    const reply = release();
    historyClearedElsewhere();
    await send("旧问题");
    expect(asks).toHaveLength(0);
    expect(state()).toMatchObject({ draft: "旧问题", messages: [], epoch: null, epochFailed: false });
    // 另一窗口清空，排队的查询取得新代次，清空通知最后到达。
    clearStored();
    reply();
    await flush();
    historyClearedElsewhere();
    reply();
    await flush();
    expect(stored).toEqual({});
    await send("新问题");
    expect(asks[0]!.input).toMatchObject({ question: "新问题", epoch });
  });

  it("点击发送 → 另一窗口清空 → 排队的查询返回新代次 → 通知最后到达：旧问题没有写入", async () => {
    const reply = release();
    let load!: (r: AgentRuntime) => void;
    setRuntimeLoader(() => new Promise((r) => { load = r; }));
    void loadConversations();
    await send("旧问题");
    clearStored();
    load(runtime);
    await flush();
    reply();
    await flush();
    historyClearedElsewhere();
    reply();
    await flush();
    for (const a of asks) expect(a).toMatchObject({ cancelled: true, input: { epoch: "e1" } });
    const created = ipc.calls.filter((c) => c.command === "conversation_create");
    expect(created.map((c) => (c.args as { epoch: string }).epoch)).toEqual(["e1"]);
    expect(stored).toEqual({});
    expect(state()).toMatchObject({ messages: [], running: null, unsaved: false, epoch });
  });

  it("重试也在点击时固定代次，运行时返回 history_cleared 时不提示错误并重新预取", async () => {
    await send();
    asks[0]!.end({ text: "答" });
    await flush();
    clearStored();
    void retryAnswer();
    await flush();
    expect(asks[1]!.input.epoch).toBe("e1");
    asks[1]!.end({ status: "error", error: "history_cleared" });
    await flush();
    expect(state()).toMatchObject({ messages: [], running: null, unsaved: false, epoch });
    expect(stored).toEqual({});
  });

  it("读取失败时说明，重试后恢复；停用时不读取", async () => {
    ipc.handlers.conversations_list = () => { throw { code: "storage" }; };
    historyClearedElsewhere();
    await flush();
    expect(state()).toMatchObject({ epoch: null, epochFailed: true });
    ipc.handlers.conversations_list = () => ({ epoch, items: [] });
    await prepareEpoch();
    expect(state()).toMatchObject({ epoch, epochFailed: false });
    useAiConfig.setState({ config: { ...config, enabled: false } });
    ipc.calls.length = 0;
    historyClearedElsewhere();
    await flush();
    expect(ipc.calls).toEqual([]);
    useAiConfig.setState({ config });
    await flush();
    expect(state().epoch).toBe(epoch);
  });
});

describe("无法保存的一轮", () => {
  const refuse = (command: string, bad: (json: string) => boolean) => {
    const real = ipc.handlers[command]!;
    ipc.handlers[command] = (a) => {
      if (bad(JSON.stringify(a))) throw { code: "invalid_input" };
      return real(a);
    };
  };
  const roles = () => stored.c1?.map((m) => m.role);
  const flags = () => state().messages.map((m) => m.unsaved ?? false);
  async function round(question: string, text: string) {
    await send(question);
    asks.at(-1)!.end({ text });
    await flush();
  }

  it("回答被拒：留下占位使问答成对，后续照常保存，读回后说明没有保存", async () => {
    refuse("conversation_append", (json) => json.includes("坏"));
    await round("一", "坏");
    expect(state().unsaved).toBe(false);
    expect(flags()).toEqual([false, true]);
    await round("二", "好");
    expect(flags()).toEqual([false, true, false, false]);
    expect(roles()).toEqual(["user", "assistant", "user", "assistant"]);
    const back = parseMessage(JSON.stringify(stored.c1![1]));
    expect(back?.role === "assistant" && explainError(back.answer)).toEqual({ key: "notSaved", action: "retry" });
    expect(JSON.stringify(stored)).not.toContain("坏");
  });

  it("问题被拒：回答也不保存，重试仍不留半轮，下一轮照常保存", async () => {
    refuse("conversation_append", (json) => json.includes("坏"));
    await round("坏", "一答");
    void retryAnswer();
    await flush();
    asks[1]!.end({ text: "再答" });
    await flush();
    expect(roles()).toEqual([]);
    expect(flags()).toEqual([false, true]);
    await round("二", "二答");
    expect(roles()).toEqual(["user", "assistant"]);
  });

  it("重试的回答被拒时保留先前已保存的回答", async () => {
    refuse("conversation_append", (json) => json.includes("坏"));
    await round("一", "好");
    void retryAnswer();
    await flush();
    asks[1]!.end({ text: "坏" });
    await flush();
    expect(stored.c1).toMatchObject([{ role: "user" }, { answer: { text: "好" } }]);
    expect(flags()).toEqual([false, true]);
  });

  it("创建被拒：下一轮以自己的标题创建会话", async () => {
    refuse("conversation_create", (json) => json.includes("坏"));
    await round("坏", "一答");
    expect(stored).toEqual({});
    await round("二", "二答");
    expect(state()).toMatchObject({ unsaved: false, conversation: { title: "二" } });
    expect(roles()).toEqual(["user", "assistant"]);
  });

  it("重命名前去除凭证，只含凭证时不改名", async () => {
    ipc.handlers.conversation_rename = () => null;
    expect(await renameConversation("c1", `新名 ${CREDENTIAL}`)).toBe(true);
    expect(await renameConversation("c1", CREDENTIAL)).toBe(false);
    expect(ipc.calls.filter((c) => c.command === "conversation_rename").map((c) => c.args)).toEqual([{ id: "c1", title: "新名" }]);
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
    const got = availableContext(target, tab, [], useBooks.getState());
    expect(attachedContext(got, { dismissedPage: null, dismissedSelection: null }).map((c) => c.kind)).toEqual(["page", "selection"]);
    expect(attachedContext(got, { dismissedPage: `${A}:/a.htm`, dismissedSelection: "选中" })).toEqual([]);
    const other: Target = { state: "ready", scope: { type: "session", session: "SB" }, stored: { type: "book", book: B } };
    expect(availableContext(other, tab, [], useBooks.getState())).toEqual({ page: null, selection: null });
    expect(availableContext(target, { ...tab, ready: false }, [], useBooks.getState())).toEqual({ page: null, selection: null });
  });

  it("附加内容的标题不取自书页，凭证从选区与位置中去除", () => {
    const evil = { ...useTabs.getState().tabs[0]!, title: `T ${CREDENTIAL}`, selection: { text: `前${CREDENTIAL}后`, locator: { book: A, path: "/a.htm", fragment: CREDENTIAL, css: `[id="${CREDENTIAL}"]`, quote: { exact: `前${CREDENTIAL}后`, prefix: CREDENTIAL } } } };
    const books = () => useBooks.getState();
    const got = availableContext(resolveTarget(input()), evil, [], books());
    expect(got.page?.title).toBe("a.htm");
    expect(got.selection).toMatchObject({ title: "a.htm", text: "前 后", locator: { path: "/a.htm", quote: { exact: "前 后" } } });
    expect(JSON.stringify(got)).not.toContain(CREDENTIAL);
    const node = { id: 0, parent_id: null, title: "目录标题", path: "/a.htm", fragment: null, href: null, query: null, image_number: null };
    useBooks.getState().setData(A, "toc", { status: "ready", value: treeFrom({ schema_version: 1, book: A, nodes: [node] }) });
    expect(availableContext(resolveTarget(input()), evil, [], books()).page?.title).toBe("目录标题");
    // 路径也由书页上报。含凭证时不附加，只含凭证的选区视为空。
    expect(availableContext(resolveTarget(input()), { ...evil, path: `/${CREDENTIAL}.htm` }, [], books())).toEqual({ page: null, selection: null });
    expect(availableContext(resolveTarget(input()), { ...evil, selection: { text: CREDENTIAL, locator: null } }, [], books()).selection).toBeNull();
  });

  it("提问文字中的凭证不进入请求、会话标题与存储", async () => {
    await send(`看 ${CREDENTIAL}`);
    await flush();
    expect(asks[0]!.input.question).toBe("看");
    expect(JSON.stringify([stored, ipc.calls, asks[0]!.input])).not.toContain(CREDENTIAL);
  });

  it("标题取自提问，过长时截断", () => {
    expect(conversationTitle(" a\n b ")).toBe("a b");
    expect([...conversationTitle("📚".repeat(100))]).toHaveLength(60);
  });
});
