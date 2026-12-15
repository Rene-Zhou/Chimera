import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { bestQuote } from "../bridge/src/search.ts";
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
  const { matches, matches_total, ...summary } = hit;
  assert.deepEqual(Object.keys(summary).sort(), [...search.$defs.hit.required].sort());
  assert.deepEqual(Object.keys(hit.snippet).sort(), [...search.$defs.snippet.required].sort());
  assert.equal(hit.snippet.text.slice(...hit.snippet.highlights[0]), "word");
  assert.equal(matches_total, 2);
  for (const { snippet } of matches) {
    assert.equal(snippet.text.slice(...snippet.highlights[0]), "word");
  }
  const page = "中😀word甲🦀word";
  assert.deepEqual(matches.map(({ locator }) => bestQuote(page, locator.quote)), [
    { start: 3, end: 7 },
    { start: 10, end: 14 },
  ]);
});

test("relocation and default-page retry forward the original BookId", async () => {
  const calls = [];
  globalThis.window = {
    chimeraInvoke(command, args) {
      calls.push([command, args]);
      if (command === "pick_book") return "moved.chm";
      if (command === "library_add") return { book: args.expectedBook };
      if (args.locator) throw { code: "not_found" };
      throw { code: "invalid_input" };
    },
  };
  try {
    const path = await invokeCommand("pick_book");
    const expectedBook = wire.opened.info.book;
    await invokeCommand("library_add", { path, expectedBook });
    const locator = wire.open_book[2].locator;
    await assert.rejects(invokeCommand("open_book", { path, expectedBook, locator }), { code: "not_found" });
    await assert.rejects(invokeCommand("open_book", { path, expectedBook }), { code: "invalid_input" });
    assert.deepEqual(calls, [
      ["pick_book", undefined],
      ["library_add", wire.library_add[1]],
      ["open_book", wire.open_book[2]],
      ["open_book", wire.open_book[3]],
    ]);
  } finally {
    delete globalThis.window;
  }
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

test("preview retry keeps the identity and only the first visible position names the session", async () => {
  const calls = [];
  globalThis.window = {
    chimeraInvoke(command, args) {
      calls.push([command, args]);
      if (command === "open_book" && args.locator) throw { code: "not_found" };
      return command === "open_book" ? wire.opened : null;
    },
  };
  try {
    const { path, expectedBook, locator } = wire.open_book[2];
    const preview = { path, expectedBook, recordOpen: false };
    await assert.rejects(invokeCommand("open_book", { ...preview, locator }), { code: "not_found" });
    const { session } = await invokeCommand("open_book", preview);
    await invokeCommand("position_set", { locator, firstReadSession: session });
    await invokeCommand("position_set", { locator });
    assert.deepEqual(calls, [
      ["open_book", wire.open_book[5]],
      ["open_book", wire.open_book[6]],
      ["position_set", wire.position_set[1]],
      ["position_set", wire.position_set[0]],
    ]);
  } finally {
    delete globalThis.window;
  }
});
