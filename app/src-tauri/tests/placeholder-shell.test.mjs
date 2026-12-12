import assert from "node:assert/strict";
import { after, test } from "node:test";

const base = "chm://localhost/book/session/";
const book = { content_base: base, url: base + "index.htm", info: { title: "Anchors" }, session: "session" };
const reader = { replaceChildren(frame) { this.frame = frame; } };
const toc = { replaceChildren() {} };
let now = 1000;
let connection;
const browserTime = globalThis.performance;
const setTimer = globalThis.setTimeout;
globalThis.performance = { now: () => now };
globalThis.setTimeout = () => undefined;
globalThis.document = {
  querySelector(id) {
    if (id === "#reader") return reader;
    if (id === "#toc") return toc;
    return { addEventListener() {} };
  },
  createElement(tag) {
    assert.equal(tag, "iframe");
    return {
      src: "",
      contentWindow: {
        postMessage(_, __, [otherEnd]) {
          connection?.close();
          connection = otherEnd;
        },
      },
      setAttribute() {},
      addEventListener(type, callback) {
        assert.equal(type, "load");
        this.completeNavigation = callback;
      },
    };
  },
  createDocumentFragment() { return { hasChildNodes: () => false }; },
};
globalThis.window = {
  chimeraInvoke: async command => command === "book_toc" ? { nodes: [] } : [],
};
const { pageUrl, showOpenedBook } = await import("../placeholder-ui/shell.js");
globalThis.setTimeout = setTimer;

after(() => {
  connection?.close();
  delete globalThis.document;
  delete globalThis.window;
  globalThis.performance = browserTime;
});

test("consecutive anchors retain the bridge for the next document link", async () => {
  await showOpenedBook(book);
  const { frame } = reader;
  frame.completeNavigation();
  for (const path of ["index.htm#first", "index.htm#second", "chapter.htm"]) {
    now += 500;
    const href = base + path;
    connection.postMessage({ type: "navigate", payload: { href, newTab: false } });
    const deadline = browserTime.now() + 1000;
    while (frame.src !== href && browserTime.now() < deadline) {
      await new Promise(resolve => setTimer(resolve, 10));
    }
    assert.equal(frame.src, href);
  }
  frame.completeNavigation();
});

test("TOC URLs enforce Rust's UTF-8 percent-encoded budget", () => {
  assert.equal(pageUrl(book, "/a!'()*.htm", "章!"), base + "a%21%27%28%29%2A.htm#%E7%AB%A0%21");
  const path = "/" + "章".repeat(1820) + "aaaa";
  assert.equal(pageUrl(book, path).length - base.length, 16 * 1024);
  assert.equal(pageUrl(book, path + "a"), null);
  assert.equal(pageUrl(book, path, ""), null);
  assert.equal(pageUrl(book, "/index.htm", "😀".repeat(1024))?.length, base.length + 10 + 12 * 1024);
  assert.equal(pageUrl(book, "/index.htm", "😀".repeat(1025)), null);
});
