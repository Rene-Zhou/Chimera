/**
 * 问答测试支架：模拟 docs/WP5_AGENT.md §2 的后端命令，并用由测试逐步推进的替身换掉按需加载的运行时。
 * 全部内容为合成文字。API Key 不进入 IPC 记录：只记下长度与提交时的配置版本。
 */
import { expect, type Page } from "@playwright/test";
import type { Answer, AskInput, Citation, OutgoingRequest, SentExcerpt, StoredMessage } from "../../src/agent/types";
import type { AgentCommands, AiConfig, AiModel, ConversationMessage, ConversationSummary, Provider, ProviderInput } from "../../../ipc/agent";
import { BOOKS } from "./harness";

export const SIGNAL = BOOKS[0]!.id;
export const ANCHORS = BOOKS[1]!.id;

/** origin、host、insecure 与 hasKey 由 baseUrl 和 keyStatus 得出，与 Rust 一致。 */
export function provider(patch: Partial<Pick<Provider, "id" | "name" | "endpoint" | "baseUrl" | "model" | "models" | "keyStatus" | "revision">> = {}): Provider {
  const input = { id: "p1", name: "Example AI", endpoint: "chat" as const, baseUrl: "https://api.example.com/v1", model: patch.models ? patch.models[0]?.id ?? "" : "example-1", keyStatus: "present" as const, revision: "r1", ...patch };
  const url = new URL(input.baseUrl);
  return { ...input, host: url.host, origin: url.origin, insecure: url.protocol === "http:", hasKey: input.keyStatus === "present" };
}

export const enabledConfig = (patch: Partial<AiConfig> = {}): AiConfig => ({
  schema_version: 1, enabled: true, activeProvider: "p1", providers: [provider()], ...patch,
});

export interface AgentMockOptions {
  config?: AiConfig;
  /** conversation_get 每页的消息数，默认全部在一页。 */
  pageSize?: number;
  conversations?: { summary: ConversationSummary; messages: StoredMessage[] }[];
}

/** 浏览器中运行：把问答命令登记给 harness 的 IPC 替身，数据存在 sessionStorage 中。 */
function mockAgent(data: { config: AiConfig; pageSize: number; conversations: { summary: ConversationSummary; messages: ConversationMessage[] }[] }) {
  const w = window as unknown as Record<string, unknown>;
  const load = <T,>(key: string, fallback: T): T => JSON.parse(sessionStorage.getItem(key) ?? "null") ?? fallback;
  const save = () => {
    sessionStorage.setItem("mock-ai", JSON.stringify(config));
    sessionStorage.setItem("mock-conversations", JSON.stringify(conversations));
    sessionStorage.setItem("mock-epoch", JSON.stringify(epoch));
  };
  let config = load("mock-ai", data.config);
  let conversations = load("mock-conversations", data.conversations);
  let epoch = load("mock-epoch", 1);
  let seq = 0;
  const fail = (code: string): never => {
    throw { code };
  };
  const keys: { id: string; revision: string; length: number }[] = [];
  w.__keySets = keys;
  const setKey = (id: unknown, keyStatus: Provider["keyStatus"]) => {
    config = { ...config, providers: config.providers.map((p) => (p.id === id ? { ...p, hasKey: keyStatus === "present", keyStatus } : p)) };
  };
  // __keychainStuck：钥匙串不答复，写入与删除结果未定，直到测试调用 __settleKeys。
  const change = (id: unknown, keyStatus: Provider["keyStatus"]) => {
    setKey(id, w.__keychainStuck ? "pending" : keyStatus);
    return w.__keychainStuck ? fail("credential_pending") : null;
  };
  w.__settleKeys = (keyStatus: Provider["keyStatus"]) => {
    w.__keychainStuck = false;
    for (const p of config.providers) if (p.keyStatus === "pending") setKey(p.id, keyStatus);
  };
  const find = (id: unknown) => config.providers.find((p) => p.id === id) ?? fail("not_found");
  const current = (id: unknown, revision: unknown) => {
    const p = find(id);
    return p.revision === revision ? p : fail("provider_changed");
  };
  const modelsOf = (p: ProviderInput): AiModel[] => p.models ?? (p.model ? [{ id: p.model }] : []);
  const online = (a: Record<string, unknown>) => {
    if (!config.enabled) return fail("ai_disabled");
    return current(a.id, a.revision);
  };
  const conversation = (id: unknown) => conversations.find((c) => c.summary.id === id) ?? fail("not_found");
  const handlers: Record<string, (a: Record<string, unknown>) => unknown> = {
    ai_config_get: () => config,
    ai_config_set: (a) => {
      const { selection, favorite, ...patch } = a.patch as AgentCommands["ai_config_set"]["args"]["patch"];
      const change = selection ?? favorite;
      if (!change) return (config = { ...config, ...patch });
      const old = current(change.id, change.revision);
      const models = modelsOf(old);
      if (!models.some((m) => m.id === change.model)) return fail("invalid_input");
      const next = {
        ...old,
        revision: crypto.randomUUID(),
        model: selection?.model ?? old.model,
        models: models.map((m) => m.id !== change.model ? m : {
          ...m,
          ...(selection?.effort && { effort: selection.effort }),
          ...(favorite && { favorite: favorite.favorite }),
        }),
      };
      return (config = {
        ...config,
        activeProvider: selection?.id ?? config.activeProvider,
        providers: config.providers.map((p) => p.id === next.id ? next : p),
      });
    },
    ai_models_list: (a) => ({ status: 200, models: modelsOf(online(a)).map((m) => m.id), truncated: false }),
    ai_model_test: (a) => {
      if (!modelsOf(online(a)).some((m) => m.id === a.model)) return fail("invalid_input");
      return { status: 200, ok: true };
    },
    ai_provider_save: (a) => {
      const input = a.provider as ProviderInput;
      const url = new URL(input.baseUrl);
      const old = a.id === undefined ? null : find(a.id);
      if (old && a.revision !== undefined && old.revision !== a.revision) return fail("provider_changed");
      const models = modelsOf(input);
      if (models.length > 256 || new Set(models.map((m) => m.id)).size !== models.length ||
          (models.length ? !models.some((m) => m.id === input.model) : input.model !== "")) return fail("invalid_input");
      const keyStatus = old && old.origin === url.origin ? old.keyStatus : "missing";
      const saved: Provider = {
        ...input,
        id: old?.id ?? `new-${config.providers.length + 1}`,
        revision: crypto.randomUUID(),
        host: url.host,
        origin: url.origin,
        insecure: url.protocol === "http:",
        keyStatus,
        hasKey: keyStatus === "present",
      };
      config = { ...config, providers: old ? config.providers.map((p) => (p.id === old.id ? saved : p)) : [...config.providers, saved] };
      return saved;
    },
    ai_provider_remove: (a) => (config = { ...config, providers: config.providers.filter((p) => p.id !== a.id), activeProvider: config.activeProvider === a.id ? null : config.activeProvider }),
    ai_key_set: (a) => {
      const target = find(a.id);
      if (target.revision !== a.revision) return fail("provider_changed");
      keys.push({ id: target.id, revision: target.revision, length: (a.key as string).length });
      return change(target.id, "present");
    },
    ai_key_clear: (a) => change(a.id, "missing"),
    conversations_list: () => ({ epoch: `e${epoch}`, items: conversations.map((c) => c.summary).sort((a, b) => b.updated_at - a.updated_at) }),
    conversation_create: (a) => {
      if (a.epoch !== `e${epoch}`) return fail("history_cleared");
      seq += 1;
      const now = Math.floor(Date.now() / 1000);
      const summary = { id: `c-new-${seq}`, title: a.title, scope: a.scope, created_at: now, updated_at: now } as ConversationSummary;
      conversations = [...conversations, { summary, messages: [] }];
      return summary;
    },
    // 从最新消息往前分页，页内按 seq 升序。
    conversation_get: (a) => {
      const { summary, messages } = conversation(a.id);
      const rest = messages.filter((x) => a.before === undefined || x.seq < (a.before as number));
      const page = rest.slice(-data.pageSize);
      return { summary, messages: page, next_before: rest.length > page.length ? page[0]!.seq : null };
    },
    conversation_append: (a) => conversation(a.id).messages.push({ seq: conversation(a.id).messages.length + 1, content: a.content as string }),
    conversation_rename: (a) => {
      conversation(a.id).summary.title = a.title as string;
      return null;
    },
    conversation_remove: (a) => {
      conversation(a.id);
      conversations = conversations.filter((c) => c.summary.id !== a.id);
      return null;
    },
    conversations_clear: () => {
      conversations = [];
      epoch += 1;
      return null;
    },
  };
  w.__agentHandlers = Object.fromEntries(Object.entries(handlers).map(([name, run]) => [name, (a: Record<string, unknown>) => {
    const result = run(a);
    save();
    return result;
  }]));
}

/** 替身运行时：每次提问登记到 window.__asks，由测试推进。取消时以 cancelled 结束，与真实运行时一致。 */
const RUNTIME = `
const empty = { text: "", steps: [], citations: [], requests: [], status: "complete", grounding: "uncited" };
export function ask(input, handlers) {
  let finish, ended = false, last = empty;
  const done = new Promise((r) => { finish = r; });
  const run = {
    input: structuredClone(input), cancelled: false,
    update(answer) { if (!ended) { last = structuredClone(answer); handlers.onUpdate(last); } },
    end(answer) { if (!ended) { ended = true; finish(structuredClone(answer)); } },
  };
  (window.__asks ??= []).push(run);
  return { done, cancel() { run.cancelled = true; run.end({ ...last, status: "cancelled" }); } };
}`;

interface FakeRun {
  input: AskInput;
  cancelled: boolean;
  update(answer: Answer): void;
  end(answer: Answer): void;
}
type Win = { __asks?: FakeRun[]; __keySets?: { id: string; revision: string; length: number }[] };

/** 在 setup 之前调用。 */
export async function prepareAgent(page: Page, opts: AgentMockOptions = {}) {
  await page.route("**/assets/runtime-*.js", (route) => route.fulfill({ contentType: "text/javascript", body: RUNTIME }));
  await page.addInitScript(mockAgent, {
    config: opts.config ?? enabledConfig(),
    pageSize: opts.pageSize ?? 1000,
    conversations: (opts.conversations ?? []).map((c) => ({ summary: c.summary, messages: c.messages.map((m, i) => ({ seq: i + 1, content: JSON.stringify(m) })) })),
  });
}

export const runs = (page: Page) => page.evaluate(() => ((window as unknown as Win).__asks ?? []).map((r) => ({ input: r.input, cancelled: r.cancelled })));
export const keySets = (page: Page) => page.evaluate(() => (window as unknown as Win).__keySets ?? []);

/** 等到第 n 次提问已交给运行时（从 1 起）。 */
export async function waitForRun(page: Page, n = 1) {
  await expect.poll(async () => (await runs(page)).length).toBe(n);
}
export const update = (page: Page, answer: Partial<Answer>) =>
  page.evaluate((a) => (window as unknown as Win).__asks!.at(-1)!.update(a), makeAnswer(answer));
export const finish = (page: Page, answer: Partial<Answer>) =>
  page.evaluate((a) => (window as unknown as Win).__asks!.at(-1)!.end(a), makeAnswer(answer));
export const makeAnswer = (patch: Partial<Answer> = {}): Answer => ({ text: "", steps: [], citations: [], requests: [], status: "complete", grounding: "uncited", ...patch });

export const excerpt = (patch: Partial<SentExcerpt> = {}): SentExcerpt => ({
  book: SIGNAL, path: "/many.htm", title: "Many shutters", text: "Then a second brass shutter here, near the lamp.", source: "read", ...patch,
});
export const request = (excerpts: SentExcerpt[], fresh = excerpts.map((_, i) => i)): OutgoingRequest => ({
  host: "api.example.com", model: "example-1", excerpts, fresh, chars: excerpts.reduce((n, e) => n + [...e.text].length, 0),
});

export const shutterCitation: Citation = {
  number: 1,
  title: "Many shutters",
  section_path: ["Tests", "Many shutters"],
  locator: { book: SIGNAL, path: "/many.htm", css: "body>p:nth-of-type(2)", quote: { prefix: "Then a second ", exact: "brass shutter", suffix: " here, near the lamp." } },
};
export const beaconCitation: Citation = {
  number: 2,
  title: "Beacon",
  section_path: ["Signal Station", "Beacon"],
  locator: { book: SIGNAL, path: "/beacon.htm", quote: { prefix: "A ", exact: "brass shutter", suffix: " controls" } },
};

export const citedAnswer: Answer = makeAnswer({
  text: "第二个**黄铜快门**在灯旁。[^1] 山顶信标也由快门控制。[^2]\n\n| 位置 | 数量 |\n| --- | --- |\n| 地窖 | 1 |\n| 灯旁 | 1 |",
  steps: [
    { id: "s1", tool: "search", state: "done", label: "brass shutter", count: 2 },
    { id: "s2", tool: "read", state: "done", label: "Many shutters" },
    { id: "s3", tool: "cite", state: "done", label: "Many shutters" },
  ],
  citations: [shutterCitation, beaconCitation],
  requests: [
    request([excerpt({ source: "search", text: "Then a second brass shutter here" })]),
    request([excerpt({ source: "search", text: "Then a second brass shutter here" }), excerpt()], [1]),
  ],
  grounding: "cited",
});

export const conversation = (id: string, title: string, messages: StoredMessage[], patch: Partial<ConversationSummary> = {}) => ({
  summary: { id, title, scope: { type: "book" as const, book: SIGNAL }, created_at: 1_790_000_000, updated_at: 1_790_000_000, ...patch },
  messages,
});
export const asked = (text: string): StoredMessage => ({ v: 1, role: "user", text, context: [] });
export const answered = (answer: Partial<Answer>): StoredMessage => ({ v: 1, role: "assistant", answer: makeAnswer(answer) });
