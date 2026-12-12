import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { invokeCommand } from "./commands.ts";
import { wire } from "./contract.test.ts";

function json(path) {
  return JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
}

test("production TypeScript types agree with Rust serialization and CLI field names", () => {
  assert.deepEqual(wire, json("./wire-samples.json"));
  const info = json("../../crates/chimera-cli/schema/info.schema.json");
  const search = json("../../crates/chimera-cli/schema/search.schema.json");
  const hit = wire.search[1].result.groups[0].hits[0];
  assert.deepEqual(Object.keys(wire.opened.info).sort(), [...info.required].sort());
  assert.deepEqual(Object.keys(hit).sort(), [...search.$defs.hit.required].sort());
  assert.deepEqual(Object.keys(hit.snippet).sort(), [...search.$defs.snippet.required].sort());
  assert.equal(hit.snippet.text.slice(...hit.snippet.highlights[0]), "word");
});

test("invokeCommand normalizes Tauri ACL, argument and transport failures", async () => {
  const examples = [
    [{ code: "session_closed" }, "session_closed"],
    ['invalid args `path` for command `open_book`: missing required key', "invalid_input"],
    ['open_book not allowed on window "main"', "forbidden"],
    [new TypeError("Failed to fetch"), "internal"],
    [{ code: "unknown" }, "internal"],
  ];
  try {
    for (const [error, code] of examples) {
      globalThis.window = { chimeraInvoke: () => Promise.reject(error) };
      await assert.rejects(invokeCommand("library_list"), { code });
    }
    globalThis.window = {};
    await assert.rejects(invokeCommand("library_list"), { code: "forbidden" });
  } finally {
    delete globalThis.window;
  }
});
