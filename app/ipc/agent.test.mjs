import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { PREFERENCES_AGENT_COMMANDS, invokeAgent } from "./agent.ts";
import { agentWire } from "./agent.test.ts";

const load = path => JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
test("agent Rust wire samples satisfy the typed contract", () => {
  assert.deepEqual(agentWire, load("./agent-samples.json"));
});

test("only the nine preferences commands are shared, with no key reader", () => {
  const main = load("../src-tauri/capabilities/main.json");
  const prefs = load("../src-tauri/tauri.conf.json").app.security.capabilities[1];
  const commands = cap => cap.permissions.filter(s => /^allow-(ai|agent|conversations?)-/.test(s))
    .map(s => s.slice(6).replaceAll("-", "_"));
  assert.deepEqual(commands(prefs), PREFERENCES_AGENT_COMMANDS);
  const shared = [
    "ai_config_get", "ai_config_set", "ai_provider_save", "ai_provider_remove",
    "ai_key_set", "ai_key_clear", "conversations_clear", "ai_models_list", "ai_model_test",
  ];
  assert.deepEqual(commands(prefs), shared);
  assert.deepEqual(commands(main).filter(name => shared.includes(name)), shared);
  assert.equal(commands(main).length, 24);
  assert.equal(new Set(commands(main)).size, 24);
  assert.deepEqual(prefs.platforms, ["macOS"]);
  for (const cap of [main, prefs]) {
    assert.equal(cap.local, true);
    assert.ok(!("windows" in cap || "remote" in cap));
  }
  assert.deepEqual(commands(main).filter(s => s.startsWith("ai_key_")), ["ai_key_set", "ai_key_clear"]);
  assert.deepEqual(main.webviews, ["main"]);
  assert.deepEqual(prefs.webviews, ["preferences"]);
});

test("only error codes reach the caller", async () => {
  try {
    for (const {code} of agentWire.errors) {
      globalThis.window = { chimeraInvoke: () => Promise.reject({code, detail: "internal text"}) };
      await assert.rejects(invokeAgent("ai_config_get"), {code});
    }
    globalThis.window = { chimeraInvoke: () => Promise.reject("invalid args `key` for command `ai_key_set`: ignored") };
    await assert.rejects(invokeAgent("ai_key_set", {id:"demo",revision:"version",key:""}), {code:"invalid_input"});
  } finally {
    delete globalThis.window;
  }
});

test("agent-only result delivery and send-time scope check are main-only", () => {
  const main = load("../src-tauri/capabilities/main.json");
  for (const name of ["agent-search-status", "agent-scope-check", "agent-grant-open"]) {
    assert.ok(main.permissions.includes("allow-" + name));
    assert.ok(!PREFERENCES_AGENT_COMMANDS.includes(name.replaceAll("-", "_")));
  }
});

test("TLS roots pin covers RUSTSEC-2026-0381", () => {
  const manifest = readFileSync(new URL("../src-tauri/Cargo.toml", import.meta.url), "utf8");
  const pin = manifest.match(/^webpki-roots = "=1\.0\.(\d+)"/m);
  assert.ok(pin && Number(pin[1]) >= 10);
});
