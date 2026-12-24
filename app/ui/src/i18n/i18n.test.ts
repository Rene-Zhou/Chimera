import { describe, expect, it } from "vitest";
import { en } from "./en";
import { zhCN } from "./zh-CN";

function keys(obj: object, prefix = ""): string[] {
  return Object.entries(obj).flatMap(([k, v]) => (typeof v === "object" && v !== null ? keys(v, prefix + k + ".") : [prefix + k]));
}
const strip = (k: string) => k.replace(/_(one|other)$/, "");

/** 源码文本（Vite 的 import.meta.glob，以 ?raw 读入）。 */
const sources = import.meta.glob<string>(["../**/*.ts", "../**/*.tsx", "!../**/*.test.ts", "!../**/*.test.tsx"], { query: "?raw", import: "default", eager: true });

describe("i18n", () => {
  const zh = new Set(keys(zhCN).map(strip));
  const enKeys = new Set(keys(en).map(strip));
  it("中英文键一致", () => {
    expect([...zh].filter((k) => !enKeys.has(k))).toEqual([]);
    expect([...enKeys].filter((k) => !zh.has(k))).toEqual([]);
  });
  it("源码中静态使用的键都存在", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(40);
    const missing: string[] = [];
    for (const [file, text] of Object.entries(sources)) {
      for (const m of text.matchAll(/\bt\("([a-zA-Z0-9_.]+)"/g)) if (!zh.has(m[1]!)) missing.push(`${file}: ${m[1]}`);
    }
    expect(missing).toEqual([]);
  });
});

describe("i18n 动态键", () => {
  it("拼接生成的键都存在", async () => {
    const { SHORTCUTS } = await import("../state/shortcuts");
    const { errorKeys } = await import("../state/agentAnswer");
    const { presetSchemeIds, readingSchemeIds } = await import("../design");
    const zh = new Set(keys(zhCN).map(strip));
    const enKeys = new Set(keys(en).map(strip));
    const dynamic = [
      ...SHORTCUTS.map((s) => `actions.${s.action}`),
      ...["general", "appearance", "agent", "keys"].map((s) => `settings.nav.${s}`),
      ...["system", "light", "dark"].map((s) => `theme.${s}`),
      ...["toc", "search", "index", "bookmarks", "library"].map((s) => `views.${s}`),
      ...presetSchemeIds.map((id) => `schemes.${id}.name`),
      ...readingSchemeIds.map((id) => `pageScheme.${id}`),
      ...["background", "text", "accent", "link"].map((s) => `editor.seed.${s}`),
      ...["text", "muted", "accent", "link", "onAccent"].map((s) => `editor.check.${s}`),
      ...["book", "chapter", "library"].map((s) => `search.scope.${s}`),
      ...errorKeys.map((k) => `agent.error.${k}`),
      ...["step_limit", "length", "cancelled", "declined"].map((s) => `agent.status.${s}`),
      ...["search", "read", "toc", "cite", "open"].map((s) => `agent.step.${s}`),
      ...["context", "search", "read", "toc"].map((s) => `agent.source.${s}`),
      ...["chat", "responses", "messages"].map((s) => `agent.endpoint.${s}`),
      ...["name", "baseUrl", "model"].map((s) => `agent.form.${s}`),
      ...["book", "library"].map((s) => `agent.scope.${s}`),
      ...["disabled", "unconfigured"].map((s) => `agent.setup.${s}`),
      ...["changed", "format", "gone", "unavailable", "failed"].map((s) => `agent.key.error.${s}`),
      "klink.title",
      "klink.titleAlink",
    ];
    expect(dynamic.filter((k) => !zh.has(k) || !enKeys.has(k))).toEqual([]);
  });
});
