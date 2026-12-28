/** 合成服务与模型。除最后一例外由测试控制运行时，最后一例运行 SDK，只在 IPC 层模拟应答。 */
import { expect, test, type Page } from "@playwright/test";
import type { AiConfig, AiFetchStart } from "../../../ipc/agent";
import { sse } from "../agent/fixtures";
import * as m from "./agentMock";
import { MOD, setup } from "./harness";

// 单独启动浏览器，不与其他用例合计 WebKit 的 64 个上下文。
test.use({ launchOptions: { timeout: 57_000 } });

const model = "deepseek-v4-pro";
const alpha = m.provider({ name: "Alpha", models: [{ id: model }, { id: "local-small" }] });
const beta = m.provider({ id: "p2", name: "Beta", revision: "r2", baseUrl: "https://api.deepseek.com", models: [{ id: model }, { id: "deepseek-flash" }] });
const config = m.enabledConfig({ providers: [alpha, beta] });
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const input = (page: Page) => page.getByRole("textbox", { name: "提问" });
const picker = (page: Page) => page.getByRole("button", { name: /^选择模型/ });
const effort = (page: Page) => page.getByRole("button", { name: /^思考强度/ });
const search = (page: Page) => page.getByRole("combobox", { name: "搜索模型或服务" });
const rows = (page: Page) => page.getByRole("grid", { name: "选择模型" }).getByRole("row");
const back = (page: Page) => page.evaluate(() => !window.dispatchEvent(new Event("chimera-back", { cancelable: true })));

async function open(page: Page, initial: AiConfig = config) {
  await m.prepareAgent(page, { config: initial });
  const h = await setup(page, { settings: { "layout.panels": { rightWidth: 300 } } });
  await button(page, "问答栏").click();
  await expect(input(page)).toBeVisible();
  return h;
}

test("跨服务搜索与收藏同名模型，快捷键选择、档位和收藏在刷新后保留", async ({ page }) => {
  const h = await open(page);
  await expect(effort(page)).toHaveCount(0);
  await input(page).fill("草稿");
  await input(page).press(`${MOD}+Shift+M`);
  await expect(search(page)).toBeFocused();
  await search(page).fill("v4-pro");
  await expect(rows(page)).toHaveCount(2);
  await search(page).fill("BETA pro");
  await expect(rows(page)).toHaveCount(1);
  await button(page, "收藏 · " + model + " · Beta").click();
  await expect(button(page, "取消收藏 · " + model + " · Beta")).toBeVisible();
  await expect(picker(page)).toHaveAccessibleName(/Alpha$/);
  await search(page).fill("");
  await expect(rows(page).first()).toContainText("Beta");
  await search(page).press("ArrowDown");
  await search(page).press("ArrowUp");
  await search(page).press("Enter");
  await expect(input(page)).toBeFocused();
  await expect(input(page)).toHaveValue("草稿");
  await expect(picker(page)).toHaveAccessibleName(/Beta$/);
  await effort(page).click();
  await expect(page.getByRole("menuitemradio")).toHaveText(["默认", "关闭", "低", "高", "最高"]);
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("Enter");
  await expect(effort(page)).toHaveText("最高");
  await expect(effort(page)).toBeFocused();
  expect(await m.runs(page)).toHaveLength(0);
  const writes = (await h.ipc()).filter((c) => c.command === "ai_config_set");
  expect(writes).toHaveLength(3);
  expect(writes[0]!.args).toEqual({ patch: { favorite: { id: "p2", revision: "r2", model, favorite: true } } });
  expect(writes[1]!.args).toEqual({ patch: { selection: { id: "p2", revision: expect.any(String), model } } });
  expect(writes[2]!.args).toEqual({ patch: { selection: { id: "p2", revision: expect.any(String), model, effort: "max" } } });
  await page.reload();
  await expect(page.getByRole("tab", { name: "Signal Station" })).toBeVisible();
  if (!await picker(page).count()) await button(page, "问答栏").click();
  await expect(effort(page)).toHaveText("最高");
  await picker(page).click();
  await expect(rows(page).first()).toHaveAttribute("aria-selected", "true");
  await button(page, "取消收藏 · " + model + " · Beta").click();
  await expect(rows(page).first()).toContainText("Alpha");
  await search(page).fill("不存在");
  await expect(rows(page)).toHaveCount(0);
  await search(page).press("Enter");
  await search(page).press("Escape");
  await expect(picker(page)).toBeFocused();
  await expect(picker(page)).toHaveAccessibleName(/Beta$/);
});

test("生成和保存期间互斥，切换后重试与下一问沿用对话、选区和范围", async ({ page }) => {
  const h = await open(page);
  await page.getByRole("group", { name: "提问范围" }).getByRole("button", { name: "书库" }).click();
  // 书页异步上报选区。必须先确认选中文字已附加，再移走书页焦点。当前页也叫 Signal Station。
  const selection = page.getByRole("group", { name: "随提问发送的内容" }).locator(".ctx-chip").filter({ has: button(page, "不附上选中文字") });
  await h.frame().locator("h1").selectText();
  await expect(selection).toContainText("Signal Station");
  await button(page, "不附上当前页").click();
  await input(page).fill("问题");
  await picker(page).click();
  await search(page).fill("Beta pro");
  await search(page).press("Enter");
  await expect(picker(page)).toHaveAccessibleName(/Beta$/);
  await expect(selection).toContainText("Signal Station");
  await effort(page).click();
  await page.getByRole("menuitemradio", { name: "高", exact: true }).click();
  await expect(effort(page)).toHaveText("高");
  await expect(selection).toContainText("Signal Station");
  await button(page, "发送").click();
  await m.waitForRun(page);
  await expect(picker(page)).toBeDisabled();
  await expect(effort(page)).toBeDisabled();
  const first = (await m.runs(page))[0]!.input;
  expect(first).toMatchObject({ question: "问题", scope: { type: "library" }, context: [{ kind: "selection", text: "Signal Station" }], provider: { id: "p2", model, models: [{ id: model, effort: "high" }, { id: "deepseek-flash" }] } });
  await button(page, "停止回答").click();
  await expect(button(page, "重试")).toBeEnabled();
  await input(page).fill("新问题");
  await page.evaluate(() => {
    const w = window as unknown as { __agentHandlers: Record<string, (a: unknown) => unknown>; resume: () => void };
    const save = w.__agentHandlers.ai_config_set!;
    const hold = new Promise<void>((resolve) => { w.resume = resolve; });
    w.__agentHandlers.ai_config_set = async (a) => { await hold; return save(a); };
  });
  await effort(page).click();
  await page.getByRole("menuitemradio", { name: "低" }).click();
  await expect(button(page, "发送")).toBeDisabled();
  await expect(button(page, "重试")).toBeDisabled();
  await input(page).press("Enter");
  await page.evaluate(() => (window as unknown as { resume(): void }).resume());
  await expect(effort(page)).toHaveText("低");
  expect(await m.runs(page)).toHaveLength(1);
  await button(page, "重试").click();
  await m.waitForRun(page, 2);
  const second = (await m.runs(page))[1]!.input;
  expect(second).toMatchObject({ question: first.question, context: first.context, scope: first.scope, provider: { id: "p2", models: [{ id: model, effort: "low" }, { id: "deepseek-flash" }] } });
  expect(second.provider.revision).not.toBe(first.provider.revision);
  await m.finish(page, { text: "回答" });
  await expect(input(page)).toHaveValue("新问题");
  await picker(page).click();
  await search(page).fill("local-small");
  await search(page).press("Enter");
  await expect(effort(page)).toHaveCount(0);
  await button(page, "发送").click();
  await m.waitForRun(page, 3);
  const third = (await m.runs(page))[2]!.input;
  expect(third).toMatchObject({ question: "新问题", scope: first.scope, context: [], provider: { id: "p1", model: "local-small" } });
  expect(third.history.map((entry) => entry.role)).toEqual(["user", "assistant"]);
});

test("空模型和未选服务不可提问，可以直接打开问答设置或切换", async ({ page }) => {
  await open(page, m.enabledConfig({ providers: [m.provider({ models: [] }), beta] }));
  await input(page).fill("留着");
  await input(page).press("Enter");
  await expect(button(page, "发送")).toBeDisabled();
  await picker(page).click();
  await button(page, "问答设置").click();
  await expect(page.getByTestId("settings").getByRole("heading", { name: "问答", exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await picker(page).click();
  await search(page).press("Enter");
  await expect(button(page, "发送")).toBeEnabled();
  await expect(input(page)).toHaveValue("留着");
  expect(await m.runs(page)).toHaveLength(0);
});

test("未选服务时可从已有列表选择模型，选择失败保留草稿", async ({ page }) => {
  await open(page, { ...config, activeProvider: null });
  await input(page).fill("留着");
  await expect(button(page, "发送")).toBeDisabled();
  await page.evaluate(() => Object.assign(window, { __failures: { ai_config_set: "storage" } }));
  await picker(page).click();
  await search(page).press("Enter");
  await expect(page.getByText("无法保存模型设置，请重新选择。")).toBeVisible();
  await expect(button(page, "发送")).toBeDisabled();
  await page.evaluate(() => Object.assign(window, { __failures: {} }));
  await picker(page).click();
  await search(page).press("Enter");
  await expect(button(page, "发送")).toBeEnabled();
  await expect(input(page)).toHaveValue("留着");
});

test("只复制可见回答，编辑上一问不覆盖草稿也不重发", async ({ page }) => {
  await open(page);
  await page.evaluate(() => Object.defineProperty(navigator, "clipboard", { value: {
    writeText: async (text: string) => { document.title = text; },
  } }));
  await input(page).fill("上一个问题");
  await button(page, "发送").click();
  await m.waitForRun(page);
  await m.finish(page, { text: "**正文**[^3]" });
  await button(page, "复制回答").click();
  await expect(page).toHaveTitle("正文");
  await input(page).fill("不要覆盖");
  await expect(button(page, "编辑上一条问题")).toBeDisabled();
  await input(page).clear();
  await button(page, "编辑上一条问题").click();
  await expect(input(page)).toBeFocused();
  await expect(input(page)).toHaveValue("上一个问题");
  expect(await m.runs(page)).toHaveLength(1);
});

test("英文手机 300px 显示长模型、思考档位、范围与发送，返回键先收起菜单", async ({ page }) => {
  await page.setViewportSize({ width: 300, height: 640 });
  const long = "gpt-6.3-astra-2026-12-27";
  await m.prepareAgent(page, { config: m.enabledConfig({ providers: [m.provider({ endpoint: "responses", models: [{ id: long, effort: "xhigh" }, { id: "x".repeat(200) }] })] }) });
  await setup(page, { shell: "phone", settings: { "ui.language": "en" } });
  await button(page, "Ask").click();
  const trigger = page.getByRole("button", { name: /^Choose model/ });
  const level = button(page, "Reasoning effort · Extra high");
  const bar = page.getByTestId("agent-composer");
  await expect(level).toBeVisible();
  await expect(trigger).toContainText(long);
  expect(await bar.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
  expect(await trigger.locator("span").evaluate((el) => el.scrollWidth > el.clientWidth && el.clientWidth > 20)).toBe(true);
  for (const control of [trigger, level, button(page, "Book"), button(page, "Library"), button(page, "Send")]) {
    await expect(control).toBeInViewport({ ratio: 1 });
    expect((await control.boundingBox())!.height).toBeGreaterThanOrEqual(36);
  }
  await trigger.click();
  await expect(page.getByRole("combobox", { name: "Search models or services" })).toBeVisible();
  expect(await back(page)).toBe(true);
  await expect(trigger).toBeFocused();
  await level.click();
  await expect(page.getByRole("menu")).toBeVisible();
  expect(await back(page)).toBe(true);
  await expect(level).toBeFocused();
  await page.getByRole("textbox", { name: "Question" }).fill("Hello");
  await button(page, "Send").click();
  await m.waitForRun(page);
  await expect(button(page, "Stop answering")).toBeInViewport({ ratio: 1 });
  await button(page, "Stop answering").click();
});

test("真实 SDK 发送使用所选思考强度，换服务重试时不沿用旧档位", async ({ page }) => {
  await m.prepareAgent(page, { config });
  await page.unroute("**/assets/runtime-*.js");
  await page.addInitScript((stream) => {
    const w = window as unknown as { __agentHandlers: Record<string, (a: { request: AiFetchStart }) => unknown> };
    w.__agentHandlers.ai_fetch_start = (a) => {
      const config = w.__agentHandlers.ai_config_get!(a) as AiConfig;
      const active = config.providers.find((p) => p.id === config.activeProvider)!;
      if (active.id !== a.request.providerId || active.revision !== a.request.revision) throw { code: "provider_changed" };
      return { status: 200, headers: { "content-type": "text/event-stream" }, host: active.host };
    };
    w.__agentHandlers.ai_fetch_poll = () => ({ data: btoa(stream), done: true });
    w.__agentHandlers.ai_fetch_cancel = () => null;
  }, sse("chat", 0, "Answer"));
  const h = await setup(page);
  const requests = async () => (await h.ipc()).filter((c) => c.command === "ai_fetch_start").map((c) => (c.args as { request: AiFetchStart }).request);
  await button(page, "问答栏").click();
  await button(page, "不附上当前页").click();
  await input(page).fill("问题");
  await picker(page).click();
  await search(page).fill("Beta flash");
  await search(page).press("Enter");
  await effort(page).click();
  await page.getByRole("menuitemradio", { name: "高", exact: true }).click();
  await expect(effort(page)).toHaveText("高");
  await button(page, "发送").click();
  await expect(page.getByTestId("agent-answer")).toHaveAttribute("data-status", "complete");
  const [first] = await requests();
  expect(first!.providerId).toBe("p2");
  expect(JSON.parse(first!.body)).toMatchObject({ model: "deepseek-flash", thinking: { type: "enabled" }, reasoning_effort: "high" });
  await picker(page).click();
  await search(page).fill("Alpha pro");
  await search(page).press("Enter");
  await expect(picker(page)).toHaveAccessibleName(/Alpha$/);
  expect(await requests()).toHaveLength(1);
  await button(page, "重试").click();
  await expect.poll(requests).toHaveLength(2);
  await expect(page.getByTestId("agent-answer")).toHaveAttribute("data-status", "complete");
  const [, second] = await requests();
  expect(second!.providerId).toBe("p1");
  expect(second!.revision).not.toBe(first!.revision);
  const body = JSON.parse(second!.body);
  expect(body.model).toBe(model);
  expect(body).not.toHaveProperty("thinking");
  expect(body).not.toHaveProperty("reasoning_effort");
});
