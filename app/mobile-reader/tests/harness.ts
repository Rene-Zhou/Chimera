/**
 * 原型测试替身：在进程内应答全部请求，不启动服务、不占端口、不访问网络。
 * - 父页使用 Android 的精确虚拟地址 `http://reader.localhost`，正文使用 `http://chm.localhost/<BookId>/<凭证>/`。
 * - iOS 模式：提供不含 page-world 脚本的 iOS 父页（仅把 CSP 中的 `chm://localhost` 换成测试可路由的内容源），
 *   用 messageHandlers 替身和仅主帧的注入脚本模拟 WKUserScript；浏览器测试无法隔离 content world。
 * - Android 模式：原样提供 Android 父页；浏览器不能产生 source 为 null 的可信原生消息，只能验证拒绝路径。
 * - 书页来自 A 层 anchors 样本和合成页，按 chimera-content 的方式在 head 起始注入 bridge。
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, type Page } from "@playwright/test";

const here = join(__dirname, "..");
const repo = join(here, "..", "..");

export const READER = "http://reader.localhost";
export const CONTENT = "http://chm.localhost";
export const BOOK = "0123456789abcdef".repeat(4);
export const TOKEN = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789-_AbCdE";
export const PREFIX = `${CONTENT}/${BOOK}/${TOKEN}/`;
export const BIND = "test-binding-000000000001";

export const files = {
  android: readFileSync(join(here, "www/index.android.html"), "utf8"),
  ios: readFileSync(join(here, "www/index.ios.html"), "utf8"),
  script: readFileSync(join(here, "www/reader.js"), "utf8"),
  style: readFileSync(join(here, "www/reader.css"), "utf8"),
};
const anchors = join(repo, "fixtures/chm-src/anchors");
const bridge = join(repo, "app/bridge/dist/_chimera/bridge.js");

/** 模拟原生响应头。Android 书页沿用 Chromium 的不透明祖先处理，不发送 frame-ancestors。 */
const readerHeaders = (csp: string) => ({
  "content-security-policy": csp.replace(/;?$/, "; frame-ancestors 'none'"),
  "cache-control": "no-store",
  "x-content-type-options": "nosniff",
  "referrer-policy": "no-referrer",
});
const CONTENT_CSP = `default-src ${PREFIX} data: blob: 'unsafe-inline' 'unsafe-eval'; connect-src 'none'; `
  + "object-src 'none'; form-action 'none'; base-uri 'none'; worker-src 'none'; sandbox allow-scripts";

function metaCsp(html: string) {
  return /http-equiv="Content-Security-Policy" content="([^"]+)"/.exec(html)![1];
}

/** 合成书页的替身 bridge：只握手并回报 ready，其余行为由页面脚本定义。 */
export function stubPage(path: string, behavior = "", query: string | null | "omit" = null) {
  const queryField = query === "omit" ? "" : `query: ${JSON.stringify(query)}, `;
  return `<!doctype html><html><head><meta charset="utf-8"><title>stub</title><script>
    addEventListener("message", e => {
      if (e.source !== parent || !e.data || e.data.chimera !== "hello" || e.ports.length !== 1) return;
      const port = e.ports[0];
      const self = { port, path: ${JSON.stringify(path)}, onMessage: () => {} };
      port.onmessage = m => self.onMessage(m.data);
      port.postMessage({ type: "ready", payload: { path: self.path, ${queryField}title: "stub", headings: [] } });
      (${behavior || "() => {}"})(self);
    });
  </script></head><body><p>stub</p></body></html>`;
}

const pages: Record<string, string | (() => string)> = {
  "index.htm": () => readFileSync(join(anchors, "index.htm"), "utf8"),
  "chapter.htm": () => readFileSync(join(anchors, "chapter.htm"), "utf8"),
  "next.htm": "<!doctype html><html><head><meta charset='utf-8'><title>Next</title></head><body><h1>Next</h1><p id='n'>Next page body</p></body></html>",
  "page.htm?view=2&x=a%23b": "<!doctype html><html><head><meta charset='utf-8'><title>Q</title></head><body><p>Query page</p></body></html>",
  "emptyq.htm?": "<!doctype html><html><head><meta charset='utf-8'><title>EmptyQ</title></head><body><p>Empty query</p></body></html>",
  "mismatch.htm": stubPage("/next.htm", `self => { self.onMessage = m => {
    if (m.type === "theme") self.port.postMessage({ type: "themeApplied", payload: { requestId: m.payload.requestId, large: false } });
    if (m.type === "reveal") {
      document.body.setAttribute("data-chimera-flash", "");
      self.port.postMessage({ type: "revealResult", payload: { requestId: m.payload.requestId, found: true, resolvedBy: "fragment" } });
    }
  } }`),
  "badquery.htm?view=2": stubPage("/badquery.htm", `self => { self.onMessage = m => {
    if (m.type === "theme") self.port.postMessage({ type: "themeApplied", payload: { requestId: m.payload.requestId, large: false } });
  } }`, "view=1"),
  "legacyready.htm": stubPage("/legacyready.htm", `self => { self.onMessage = m => {
    if (m.type === "theme") self.port.postMessage({ type: "themeApplied", payload: { requestId: m.payload.requestId, large: false } });
  } }`, "omit"),
  "slowreveal.htm": stubPage("/slowreveal.htm", `self => { self.onMessage = m => {
    if (m.type === "theme") self.port.postMessage({ type: "themeApplied", payload: { requestId: m.payload.requestId, large: false } });
    if (m.type === "reveal") setTimeout(() => {
      self.port.postMessage({ type: "revealResult", payload: { requestId: m.payload.requestId, found: true, resolvedBy: "fragment" } });
      self.port.postMessage({ type: "navigate", payload: { href: "${PREFIX}next.htm", newTab: false } });
    }, 50);
    if (m.type === "requestPosition") setTimeout(() => {
      self.port.postMessage({ type: "position", payload: { locator: { path: self.path, progress: 0.77 } } });
    }, 120);
  } }`),
  "staletheme.htm": stubPage("/staletheme.htm", `self => {
    let first = true;
    self.onMessage = m => {
      if (m.type === "theme") {
        const id = m.payload.requestId;
        if (first) {
          first = false;
          setTimeout(() => self.port.postMessage({ type: "themeApplied", payload: { requestId: id, large: false } }), 80);
        } else {
          setTimeout(() => {
            self.port.postMessage({ type: "themeApplied", payload: { requestId: id, large: false } });
            self.port.postMessage({ type: "themeApplied", payload: { requestId: id, large: false } });
          }, 120);
        }
      }
    };
  }`),
  // P1 四种组合：首个主题立即确认触发初始定位，第二个主题按模式延迟确认或永不确认；定位按模式成功或永不回执。
  "p1-ok-ack.htm": stubPage("/p1-ok-ack.htm", `self => {
    let themes = 0;
    self.onMessage = m => {
      if (m.type === "theme") {
        themes += 1;
        const id = m.payload.requestId;
        if (themes === 1) self.port.postMessage({ type: "themeApplied", payload: { requestId: id, large: false } });
        else setTimeout(() => self.port.postMessage({ type: "themeApplied", payload: { requestId: id, large: false } }), 220);
      }
      if (m.type === "reveal") {
        const id = m.payload.requestId;
        setTimeout(() => self.port.postMessage({ type: "revealResult", payload: { requestId: id, found: true, resolvedBy: "fragment" } }), 60);
      }
    };
  }`),
  "p1-ok-noack.htm": stubPage("/p1-ok-noack.htm", `self => {
    let themes = 0;
    self.onMessage = m => {
      if (m.type === "theme") {
        themes += 1;
        if (themes === 1) self.port.postMessage({ type: "themeApplied", payload: { requestId: m.payload.requestId, large: false } });
      }
      if (m.type === "reveal") {
        const id = m.payload.requestId;
        setTimeout(() => self.port.postMessage({ type: "revealResult", payload: { requestId: id, found: true, resolvedBy: "fragment" } }), 60);
      }
    };
  }`),
  "p1-timeout-ack.htm": stubPage("/p1-timeout-ack.htm", `self => {
    let themes = 0;
    self.onMessage = m => {
      if (m.type === "theme") {
        themes += 1;
        const id = m.payload.requestId;
        if (themes === 1) self.port.postMessage({ type: "themeApplied", payload: { requestId: id, large: false } });
        else setTimeout(() => self.port.postMessage({ type: "themeApplied", payload: { requestId: id, large: false } }), 320);
      }
    };
  }`),
  "p1-timeout-noack.htm": stubPage("/p1-timeout-noack.htm", `self => {
    let themes = 0;
    self.onMessage = m => {
      if (m.type === "theme") {
        themes += 1;
        if (themes === 1) self.port.postMessage({ type: "themeApplied", payload: { requestId: m.payload.requestId, large: false } });
      }
    };
  }`),
  // P2：首个定位延迟至超时后才返回成功；后续定位、位置请求与重载照常响应。
  "p2-late-reveal.htm": stubPage("/p2-late-reveal.htm", `self => {
    let firstReveal = true;
    self.onMessage = m => {
      if (m.type === "theme") self.port.postMessage({ type: "themeApplied", payload: { requestId: m.payload.requestId, large: false } });
      if (m.type === "reveal") {
        const id = m.payload.requestId;
        if (firstReveal) {
          firstReveal = false;
          setTimeout(() => self.port.postMessage({ type: "revealResult", payload: { requestId: id, found: true, resolvedBy: "fragment" } }), 260);
        } else {
          self.port.postMessage({ type: "revealResult", payload: { requestId: id, found: true, resolvedBy: "css" } });
        }
      }
      if (m.type === "requestPosition") {
        self.port.postMessage({ type: "position", payload: { locator: { path: self.path, progress: 0.88 } } });
      }
    };
  }`),
  // 正文自行导航：首个文档不含 bridge，脚本把 iframe 导航到另一页。
  "wander.htm": "<!doctype html><html><head><meta charset='utf-8'></head><body><script>setTimeout(() => { location.href = 'next.htm' }, 50)</script></body></html>",
  // 正文尝试越权：向父页发伪造的 init 和 bridge 消息，读取父页的原生入口。
  "forge.htm": `<!doctype html><html><head><meta charset='utf-8'><title>Forge</title></head><body><p>forge</p><script>
    addEventListener("load", () => {
      const results = [];
      const init = JSON.stringify({ r: 1, bind: "test-binding-000000000001", seq: 99, kind: "init", prefix: "${PREFIX}" });
      for (const attempt of [
        () => parent.postMessage(init, "*", [new MessageChannel().port2]),
        () => parent.postMessage({ type: "navigate", payload: { href: "${PREFIX}next.htm", newTab: false } }, "*"),
        () => top.postMessage({ r: 1, bind: "test-binding-000000000001", seq: 100, kind: "load", doc: 9, url: "${PREFIX}next.htm" }, "*"),
        () => parent.chimeraReaderReceive("{}"),
        () => parent.webkit.messageHandlers.chimeraReader.postMessage("{}"),
        () => parent.document.body.innerHTML,
      ]) {
        try { attempt(); results.push("ok"); } catch (e) { results.push(e && e.name || "error"); }
      }
      document.body.dataset.results = results.join(",");
    });
  </script></body></html>`,
  "nobridge.htm": "<!doctype html><html><head><meta charset='utf-8'></head><body><p>no bridge</p></body></html>",
  "noack.htm": stubPage("/noack.htm"),
  "silent.htm": stubPage("/silent.htm", `self => { self.onMessage = m => {
    if (m.type === "theme") self.port.postMessage({ type: "themeApplied", payload: { requestId: m.payload.requestId, large: false } });
  } }`),
  // 替身端口持续发送位置，并按需注入各类异常消息。
  "spam.htm": stubPage("/spam.htm", `self => {
    const position = progress => ({ type: "position", payload: { locator: { path: self.path, progress } } });
    self.onMessage = m => {
      const p = m.payload;
      if (m.type === "theme") self.port.postMessage({ type: "themeApplied", payload: { requestId: p.requestId, large: false } });
      if (m.type === "requestPosition") self.port.postMessage(position(0.99));
      if (m.type === "find" && p.query === "stream") {
        let i = 0;
        setInterval(() => self.port.postMessage(position(Math.min(0.5, (i++ % 100) / 1000))), 25);
        self.port.postMessage({ type: "findResult", payload: { requestId: p.requestId, index: 0, total: 0 } });
      }
      if (m.type === "find" && p.query === "burst") {
        const send = x => self.port.postMessage(x);
        for (let i = 0; i < 300; i++) send(position(i / 1000));
        for (let i = 0; i < 200; i++) send({ type: "scroll", payload: { atTop: i % 2 === 0, atEnd: false, direction: "down" } });
        for (let i = 0; i < 50; i++) send({ type: "navigate", payload: { href: self.path + "?n=" + i, newTab: false } });
        for (let i = 0; i < 100; i++) send({ type: "key", payload: { key: "f", meta: true, ctrl: false, shift: false, alt: false } });
        send({ type: "selection", payload: { text: "x".repeat(20000), locator: null } });
        send({ type: "navigate", payload: { href: "h".repeat(20000), newTab: false } });
        send({ type: "position", payload: { locator: new Map([["path", "/x"]]) } });
        const loop = { path: "/loop" }; loop.self = loop;
        send({ type: "position", payload: { locator: loop } });
        send({ type: "unknown", payload: {} });
        send({ type: "ready", payload: { path: self.path, query: null, title: "again", headings: [] } });
        send({ type: "themeApplied", payload: { requestId: 999, large: false } });
        send({ type: "revealResult", payload: { requestId: 777, found: true, resolvedBy: "css" } });
        send({ type: "findResult", payload: { requestId: 778, index: 1, total: 1 } });
        send({ type: "findResult", payload: { requestId: p.requestId, index: 0, total: 0 } });
      }
    };
  }`),
};

/** 不注入 bridge 的书页。 */
const NO_BRIDGE = new Set(["nobridge.htm", "wander.htm"]);

export interface Up {
  r: number;
  bind?: string;
  seq?: number;
  kind: string;
  doc?: number;
  load?: number;
  phase?: string;
  reason?: string;
  reveal?: string;
  via?: string;
  match?: boolean;
  position?: string;
  message?: { type: string; payload: Record<string, unknown> };
}

declare global {
  interface Window {
    __native: string[];
    chimeraReaderReceive(text: string): boolean;
  }
}

/** 原生替身：记录上行信封，按序号发送下行信封。 */
export class Native {
  log: Up[] = [];
  seq = 0;
  requests: string[] = [];
  unexpected: string[] = [];

  constructor(readonly page: Page) {}

  /** 路由全部请求。未登记的地址一律中止并记为意外请求。 */
  async route(mode: "ios" | "android", extra: Record<string, string> = {}) {
    await this.page.route("**/*", route => {
      const url = route.request().url();
      this.requests.push(url);
      if (url === READER + "/index.html") {
        const html = mode === "ios" ? files.ios.replaceAll("chm://localhost", CONTENT) : files.android;
        return route.fulfill({ contentType: "text/html; charset=utf-8", headers: readerHeaders(metaCsp(html)), body: html });
      }
      if (url === READER + "/reader.css") return route.fulfill({ contentType: "text/css", body: files.style });
      if (url === READER + "/reader.js" && mode === "android") return route.fulfill({ contentType: "text/javascript", body: files.script });
      if (url === PREFIX + "_chimera/bridge.js") return route.fulfill({ contentType: "text/javascript", path: bridge });
      if (url === PREFIX + "tall.png") return route.fulfill({ contentType: "image/png", path: join(anchors, "tall.png") });
      if (url.startsWith(PREFIX)) {
        const name = url.slice(PREFIX.length).split("#", 1)[0];
        const page: string | (() => string) | undefined = Object.hasOwn(extra, name) ? extra[name] : pages[name];
        if (page !== undefined) {
          const html = typeof page === "string" ? page : page();
          const body = NO_BRIDGE.has(name) || html.includes("<title>stub</title>") ? html
            : html.replace(/<head>/i, `<head><script src="${PREFIX}_chimera/bridge.js"></script>`);
          return route.fulfill({ contentType: "text/html; charset=utf-8", headers: { "content-security-policy": CONTENT_CSP }, body });
        }
      }
      this.unexpected.push(url);
      return route.abort();
    });
    if (mode === "ios") {
      await this.page.addInitScript(() => {
        if (window !== window.top || location.origin !== "http://reader.localhost") return;
        const out: string[] = [];
        Object.defineProperty(window, "__native", { value: out });
        Object.defineProperty(window, "webkit", { value: { messageHandlers: { chimeraReader: { postMessage: (text: string) => out.push(text) } } } });
      });
      // WKUserScript(forMainFrameOnly: true) 的替身。
      await this.page.addInitScript({ content: `if (window === window.top) {\n${files.script}\n}` });
    }
    await this.page.goto(READER + "/index.html");
  }

  /** 拉取上行消息并校验信封：boot 之外都带 bind，seq 从 1 起逐条递增。 */
  async pull() {
    const texts = await this.page.evaluate(() => window.__native.splice(0));
    for (const text of texts) {
      const up = JSON.parse(text) as Up;
      expect(up.r).toBe(1);
      if (up.kind !== "boot") {
        expect(up.bind).toBe(BIND);
        const previous = this.log.filter(m => m.kind !== "boot").at(-1)?.seq ?? 0;
        expect(up.seq).toBe(previous + 1);
      }
      this.log.push(up);
    }
    return this.log;
  }

  async raw(text: string) {
    return this.page.evaluate(t => window.chimeraReaderReceive(t), text);
  }

  async send(kind: string, fields: Record<string, unknown> = {}, options: { seq?: number; bind?: string } = {}) {
    const seq = options.seq ?? ++this.seq;
    return this.raw(JSON.stringify({ r: 1, bind: options.bind ?? BIND, seq, kind, ...fields }));
  }

  async init(fields: Record<string, unknown> = {}) {
    expect(await this.send("init", { prefix: PREFIX, label: "正文", ...fields })).toBe(true);
    await this.wait(m => m.kind === "attached");
  }

  /** 等待满足条件的上行消息。 */
  async wait(match: (m: Up) => boolean, timeout = 8000) {
    const until = Date.now() + timeout;
    for (;;) {
      const found = (await this.pull()).find(match);
      if (found) return found;
      if (Date.now() > until) throw new Error("等待上行消息超时：" + JSON.stringify(this.log.slice(-8)));
      await this.page.waitForTimeout(20);
    }
  }

  state(doc: number, phase: string) {
    return this.wait(m => m.kind === "state" && m.doc === doc && m.phase === phase);
  }

  content(type: string, doc?: number) {
    return this.log.filter(m => m.kind === "content" && m.message?.type === type && (doc === undefined || m.doc === doc));
  }

  /** 正文 iframe 的数量、地址和可见状态。 */
  frames() {
    return this.page.evaluate(() => [...document.querySelectorAll("#stage > iframe")].map(f => ({
      src: f.getAttribute("src"),
      state: (f as HTMLElement).dataset.state,
      inert: f.hasAttribute("inert"),
      hidden: f.getAttribute("aria-hidden"),
      sandbox: f.getAttribute("sandbox"),
      referrer: f.getAttribute("referrerpolicy"),
      title: f.getAttribute("title"),
    })));
  }

  contentFrame() {
    const frame = this.page.frames().find(f => f.url().startsWith(PREFIX));
    if (!frame) throw new Error("没有正文 frame");
    return frame;
  }
}

export const dark = { paper: "#112233", ink: "#dddddd", link: "#99ccff", dark: true };
export const themeCss = "body{outline:3px solid rgb(1, 2, 3)}";
