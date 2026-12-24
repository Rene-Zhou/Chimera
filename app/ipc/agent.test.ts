import type { AgentCommands, AgentCommandError } from "./agent";

const book = "00".repeat(32);
const path = "/sample.htm";
const id = "provider";
const scope = { type: "session", session: "tab" } as const;
const requestId = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const title = "Sample";
const section_path = [title];
const provider = { id, name: "Demo", baseUrl: "https://example.org/v1", host: "example.org",
  endpoint: "messages", model: "sample", insecure: false, hasKey: true } as const;
const summary = { id: "chat", title, scope: { type: "book", book }, created_at: 10, updated_at: 11 } as const;

export const agentWire = {
  config: { schema_version: 1, enabled: true, confirmBeforeSend: false, activeProvider: id, providers: [provider] },
  patch: { activeProvider: null, confirmBeforeSend: true },
  fetch: { requestId, providerId: id, endpoint: "messages", body: '{"model":"sample"}' },
  head: { status: 200, headers: { "content-type": "text/event-stream" }, host: provider.host },
  chunk: { data: "5Lit", done: false },
  read: { scope, book, path, fragment: "intro", offset: 1, maxChars: 2 },
  page: { schema_version: 1, book, path, title, section_path, text: "中😀", offset: 1, total_chars: 3, next_offset: null },
  cite: { scope: { type: "library" }, book, path, exact: "word", near: 5 },
  citation: { locator: { book, path, quote: { exact: "word" }, progress: 0.5 }, title, section_path },
  history: { summary, messages: [{ seq: 1, content: "{}" }] },
  errors: ([
    "ai_disabled", "provider_not_configured", "endpoint_denied", "credential_missing",
    "credential_unavailable", "network_error", "tls_error", "timeout", "stream_error",
    "request_too_large", "response_too_large", "request_expired",
  ] as const).map(code => ({code})),
} satisfies {
  config: AgentCommands["ai_config_get"]["result"];
  patch: AgentCommands["ai_config_set"]["args"]["patch"];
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
