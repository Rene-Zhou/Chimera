import type { AgentCommands, AgentCommandError, AiModel } from "./agent";

const book = "00".repeat(32);
const path = "/sample.htm";
const id = "provider";
const scope = { type: "session", session: "tab" } as const;
const requestId = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const title = "Sample";
const section_path = [title];
const provider = { id, name: "Demo", baseUrl: "https://example.org/v1", host: "example.org",
  origin:"https://example.org", revision:"version", keyStatus:"present",
  endpoint: "messages", model: "sample", insecure: false, hasKey: true } as const;
const models = [
  { id: "sample", effort: "high", favorite: true },
  { id: "other", effort: "default", favorite: false },
] satisfies AiModel[];
const summary = { id: "chat", title, scope: { type: "book", book }, created_at: 10, updated_at: 11 } as const;

export const agentWire = {
  config: { schema_version: 1, enabled: true, activeProvider: id, providers: [{ ...provider, models }] },
  patch: { activeProvider: null, enabled: false },
  selection: { selection: { id, revision: provider.revision, model: "other", effort: "xhigh" } },
  favorite: { favorite: { id, revision: provider.revision, model: "other", favorite: true } },
  search: { scope, job: "search" },
  check: { scope, books: [book] },
  grantOpen: { scope, books: [book], epoch: "generation" },
  grant: { grant: "round", allowed: [book] },
  list: { epoch: "generation", items: [summary] },
  create: { epoch: "generation", title, scope: summary.scope },
  fetch: { grant: "round", books: [book], requestId, providerId: id, revision:provider.revision, endpoint: "messages", body: '{"model":"sample"}' },
  head: { status: 200, headers: { "content-type": "text/event-stream" }, host: provider.host },
  chunk: { data: "5Lit", done: false },
  read: { scope, book, path, fragment: "intro", offset: 1, maxChars: 2 },
  page: { schema_version: 1, book, path, title, section_path, text: "中😀", offset: 1, total_chars: 3, next_offset: null },
  cite: { scope: { type: "library" }, book, path, exact: "word", near: 5 },
  citation: { locator: { book, path, quote: { exact: "word" }, progress: 0.5 }, title, section_path },
  history: { summary, next_before: null, messages: [{ seq: 1, content: "{}" }] },
  errors: ([
    "ai_disabled", "provider_not_configured", "endpoint_denied", "credential_missing",
    "credential_unavailable", "network_error", "tls_error", "timeout", "stream_error",
    "request_too_large", "response_too_large", "request_expired", "provider_changed",
    "credential_pending", "history_cleared", "not_delivered",
  ] as const).map(code => ({code})),
} satisfies {
  config: AgentCommands["ai_config_get"]["result"];
  patch: AgentCommands["ai_config_set"]["args"]["patch"];
  selection: AgentCommands["ai_config_set"]["args"]["patch"];
  favorite: AgentCommands["ai_config_set"]["args"]["patch"];
  search: AgentCommands["agent_search_status"]["args"];
  check: AgentCommands["agent_scope_check"]["args"];
  grantOpen: AgentCommands["agent_grant_open"]["args"];
  grant: AgentCommands["agent_grant_open"]["result"];
  list: AgentCommands["conversations_list"]["result"];
  create: AgentCommands["conversation_create"]["args"];
  fetch: AgentCommands["ai_fetch_start"]["args"]["request"];
  head: AgentCommands["ai_fetch_start"]["result"];
  chunk: AgentCommands["ai_fetch_poll"]["result"];
  read: AgentCommands["agent_read"]["args"]["request"];
  page: AgentCommands["agent_read"]["result"];
  cite: AgentCommands["agent_cite"]["args"]["request"];
  citation: AgentCommands["agent_cite"]["result"];
  history: AgentCommands["conversation_get"]["result"];
  errors: AgentCommandError[];
};
