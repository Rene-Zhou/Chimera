import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { test } from "node:test";
import { bridge, samples } from "./mobile-reader.test.ts";

// 复用主窗口的纯校验函数。Node 直接加载 TS 时只为此模块补齐 Vite 省略的扩展名。
const validator = new URL("../ui/src/bridge/validate.ts", import.meta.url);
const hook = registerHooks({
  resolve(specifier, context, next) {
    if (context.parentURL === validator.href && specifier === "../lib/paths") return next("../lib/paths.ts", context);
    return next(specifier, context);
  },
});
const { parseContentMessage, parsePageLocator } = await import(validator.href).finally(() => hook.deregister());

test("mobile reader command samples match the Rust wire vectors", () => {
  const wire = JSON.parse(readFileSync(new URL("./mobile-reader-samples.json", import.meta.url), "utf8"));
  assert.deepEqual({ ...samples, bridge }, wire);
  for (const { request: { change } } of samples.reader_update.args) {
    if (change.kind === "load" && change.page.reveal === null) {
      assert.deepEqual(Object.keys(change.page.locator).sort(), ["book", "path"]);
    }
  }
});

test("the main window accepts the reader event and unload samples", () => {
  for (const event of samples.reader_poll.result.flat()) {
    if (event.kind === "content") assert.deepEqual(parseContentMessage(event.message), event.message);
  }
  for (const result of samples.reader_unmount.result) {
    if (result.position === "captured") assert.deepEqual(parsePageLocator(result.locator), result.locator);
  }
});

test("bridge v1 and the shared locator, heading and swipe boundaries agree", () => {
  for (const [key, { locators, headings, swipes }] of Object.entries(bridge)) {
    const valid = key === "valid";
    for (const locator of locators) {
      assert.equal(parsePageLocator(locator) !== null, valid);
      for (const message of [
        { type: "position", payload: { locator } },
        { type: "selection", payload: { text: "x", locator } },
        { type: "ready", payload: { path: "/index.htm", query: null, title: "", headings: [{ level: 1, text: "x", locator }] } },
      ]) {
        assert.equal(parseContentMessage(message) !== null, valid);
      }
    }
    for (const heading of headings) {
      const payload = { path: "/index.htm", query: null, title: "", headings: [heading] };
      assert.equal(parseContentMessage({ type: "ready", payload }) !== null, valid);
    }
    for (const payload of swipes) assert.equal(parseContentMessage({ type: "swipe", payload }) !== null, valid);
  }
  for (const progress of [NaN, Infinity, -Infinity]) assert.equal(parsePageLocator({ path: "/index.htm", progress }), null);
});
