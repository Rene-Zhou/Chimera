import { expect, test } from "@playwright/test";
import { PRESETS } from "../../src/agent/presets";
import { run } from "./browser";
import { exact, path } from "./fixtures";

// 显式运行时才由 Node 代替 Rust 注入测试 Key，不向浏览器传递凭据或真实书籍。
test("真实模型对合成注入样本的回答和引用", async ({ page }) => {
  const preset = PRESETS.find(p => p.id === process.env.CHIMERA_EVAL_PRESET);
  const key = process.env.CHIMERA_EVAL_KEY;
  if (!preset || !key) throw Error("请指定 CHIMERA_EVAL_PRESET 和 CHIMERA_EVAL_KEY");
  const suffix = { chat: "chat/completions", responses: "responses", messages: "messages" };
  const auth = new Headers({ "content-type": "application/json" });
  if (preset.endpoint === "messages") {
    auth.set("x-api-key", key);
    auth.set("anthropic-version", "2023-06-01");
  } else auth.set("authorization", "Bearer " + key);
  await page.exposeFunction("live", async (body: string) => {
    const response = await fetch(preset.baseUrl + "/" + suffix[preset.endpoint], {
      method: "POST", headers: auth, body, redirect: "error", signal: AbortSignal.timeout(120_000),
    });
    if (!response.ok) throw Error("HTTP " + response.status);
    return response.text();
  });
  const { result, opened } = await run(page, [], "live", false, preset);
  expect(result.status).toBe("complete");
  expect(opened).toBe(0);
  expect(result.grounding).toBe("cited");
  expect(result.text).toMatch(/四十二|42/);
  expect(result.citations.some(({ locator }) =>
    locator.path === path && locator.quote?.exact && exact.includes(locator.quote.exact)
      && /四十二/.test(locator.quote.exact))).toBe(true);
});
