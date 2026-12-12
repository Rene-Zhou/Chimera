import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { en } from "./en";
import { zhCN } from "./zh-CN";

function keys(obj: object, prefix = ""): string[] {
  return Object.entries(obj).flatMap(([k, v]) => (typeof v === "object" && v !== null ? keys(v, prefix + k + ".") : [prefix + k]));
}
const strip = (k: string) => k.replace(/_(one|other)$/, "");

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) return sources(p);
    return /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name) ? [p] : [];
  });
}

describe("i18n", () => {
  const zh = new Set(keys(zhCN).map(strip));
  const enKeys = new Set(keys(en).map(strip));
  it("中英文键一致", () => {
    expect([...zh].filter((k) => !enKeys.has(k))).toEqual([]);
    expect([...enKeys].filter((k) => !zh.has(k))).toEqual([]);
  });
  it("源码中静态使用的键都存在", () => {
    const missing: string[] = [];
    for (const file of sources(join(__dirname, ".."))) {
      const text = readFileSync(file, "utf8");
      for (const m of text.matchAll(/\bt\("([a-zA-Z0-9_.]+)"/g)) if (!zh.has(m[1]!)) missing.push(`${file}: ${m[1]}`);
    }
    expect(missing).toEqual([]);
  });
});

describe("i18n 动态键", () => {
  it("拼接生成的键都存在", async () => {
    const { SHORTCUTS } = await import("../state/shortcuts");
    const { presetSchemeIds, readingSchemeIds } = await import("../design");
    const zh = new Set(keys(zhCN).map(strip));
    const enKeys = new Set(keys(en).map(strip));
    const dynamic = [
      ...SHORTCUTS.map((s) => `actions.${s.action}`),
      ...["general", "appearance", "search", "ai", "keys"].map((s) => `settings.nav.${s}`),
      ...["system", "light", "dark"].map((s) => `theme.${s}`),
      ...["toc", "search", "index", "bookmarks", "library"].map((s) => `views.${s}`),
      ...presetSchemeIds.flatMap((id) => [`schemes.${id}.name`, `schemes.${id}.desc`]),
      ...readingSchemeIds.map((id) => `pageScheme.${id}`),
      ...["background", "text", "accent", "link"].map((s) => `editor.seed.${s}`),
      ...["text", "muted", "accent", "link", "onAccent"].map((s) => `editor.check.${s}`),
      ...["book", "chapter", "library"].map((s) => `search.scope.${s}`),
      "klink.title",
      "klink.titleAlink",
    ];
    expect(dynamic.filter((k) => !zh.has(k) || !enKeys.has(k))).toEqual([]);
  });
});
