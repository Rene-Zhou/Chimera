import { test, expect, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { build } from "vite";
import { PRESETS, type ProviderPreset } from "../../src/agent/presets";
import type { StoredMessage } from "../../src/agent/types";
import type { Mode } from "./harness";
import { sse, type Turn } from "./fixtures";

const csp = JSON.parse(readFileSync("../src-tauri/tauri.conf.json", "utf8")).app.security.csp;
const assets = new Map<string, string>();
let entry: string;

test.beforeAll(async () => {
  const output = await build({
    logLevel: "error",
    build: { write: false, rolldownOptions: { input: "tests/agent/harness.ts" } },
  });
  for (const bundle of Array.isArray(output) ? output : [output]) {
    if (!("output" in bundle)) throw Error();
    for (const chunk of bundle.output) {
      if (chunk.type !== "chunk") continue;
      if (chunk.isEntry) entry = chunk.fileName;
      assets.set("/" + chunk.fileName, chunk.code);
    }
  }
});

/** 加载带正式 CSP 的独立测试页面，验证浏览器只访问构建资源。 */
export async function run(page: Page, turns: Turn[], mode: Mode = "normal", attach = false,
  preset: ProviderPreset = PRESETS.find(p => p.id === "deepseek")!, history: StoredMessage[] = []) {
  const unexpected: string[] = [];
  page.on("pageerror", () => unexpected.push("pageerror"));
  page.on("console", msg => { if (msg.type() === "error") unexpected.push("console.error"); });
  await page.route("**/*", route => {
    const url = new URL(route.request().url());
    if (url.origin === "https://app.invalid") {
      if (url.pathname === "/") return route.fulfill({
        contentType: "text/html", headers: { "Content-Security-Policy": csp },
        body: `<!doctype html><script type="module" src="/${entry}"></script>`,
      });
      const body = assets.get(url.pathname);
      if (body) return route.fulfill({ contentType: "text/javascript", body });
    }
    unexpected.push("network");
    return route.abort();
  });
  await page.goto("https://app.invalid/");
  const url = new URL(preset.baseUrl);
  const provider = { ...preset, host: url.host, origin: url.origin, revision: "initial",
    insecure: false, hasKey: true, keyStatus: "present" as const };
  const streams = turns.map((turn, i) => sse(provider.endpoint, i, turn));
  const out = await page.evaluate(({ provider, streams, mode, attach, history }) =>
    window.runAgent(provider, streams, mode, attach, history), { provider, streams, mode, attach, history });
  expect(unexpected).toEqual([]);
  expect(out.violations).toEqual([]);
  expect(out.updates.at(-1)).toEqual(out.result);
  expect(out.calls[0]).toBe("agent_grant_open");
  expect(out.grants).toHaveLength(1);
  expect(out.grantEpoch).toBe("epoch-at-click");
  expect(out.result.sources).toBeDefined();
  for (const attempt of out.attempts) {
    expect(attempt.grant).toBe("current-grant");
    expect(attempt.body).not.toContain(attempt.grant);
    expect(attempt.body).not.toContain(out.fields.contextTitle);
    expect(attempt.body).not.toContain("/dynamic-path");
  }
  expect(out.starts).toHaveLength(out.result.requests.length);
  for (const [i, start] of out.starts.entries()) {
    expect(Object.keys(start).sort()).toEqual([
      "body", "books", "confirmation", "endpoint", "grant", "providerId", "requestId", "revision",
    ]);
    expect(start.revision).toBe(provider.revision);
    expect(start.body).not.toMatch(/never-send-session|CHIMERA_PLACEHOLDER|<system>/);
    const body = JSON.parse(start.body);
    expect(body.model).toBe(provider.model);
    expect(body.stream).toBe(true);
    if (preset.endpoint === "responses") expect(body.store).toBe(false);
    expect(JSON.stringify(body.tools)).not.toContain('"scope"');
    const request = out.result.requests[i]!;
    expect(start.confirmation).toBe(mode === "stream_error" ? "not_required" : request.fresh.length ? "confirmed" : "none_new");
    expect(request.chars).toBe(request.excerpts.reduce((sum, e) => sum + Array.from(e.text).length, 0));
    for (const e of request.excerpts) {
      expect(start.body).toContain(JSON.stringify(e.text.replaceAll("<", "\\u003c")).slice(1, -1));
    }
  }
  return out;
}
