/** 从真实设置入口操作，仅替换 IPC。服务、模型、Key 均为合成数据。 */
import { expect, test, type Page } from "@playwright/test";
import type { AiConfig } from "../../../ipc/agent";
import { enabledConfig, keySets, prepareAgent, provider } from "./agentMock";
import { setup } from "./harness";

// 独立浏览器进程，避免 macOS WebKit 累计到第 64 个上下文。
test.use({ launchOptions: { timeout: 61_000 } });

const original = [{ id: "manual", favorite: true, effort: "high" as const }, { id: "second", effort: "low" as const }];
const initial = enabledConfig({ providers: [provider({ models: original })] });
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const radio = (page: Page, name: string) => page.getByRole("radio", { name, exact: true });
const checked = (page: Page, name: string) => page.getByRole("checkbox", { name, exact: true });
const textbox = (page: Page, name: string) => page.getByRole("textbox", { name, exact: true });

type Browser = {
  __agentHandlers: Record<string, (args: object) => unknown>;
  __release: () => void;
};

async function settings(page: Page, config = initial, native = false) {
  await prepareAgent(page, { config });
  if (native) await page.addInitScript(() => Object.assign(window, { chimeraMacWindow: "preferences", chimeraSection: "agent" }));
  const h = await setup(page, { open: !native });
  if (!native) {
    await button(page, "设置").click();
    await page.getByTestId("settings").getByRole("button", { name: "问答", exact: true }).click();
  }
  await expect(page.getByRole("switch", { name: "启用问答" })).toBeVisible();
  return h;
}

const catalog = (page: Page, models: string[], truncated = false, status = 200) => page.evaluate((result) => {
  (window as unknown as Browser).__agentHandlers.ai_models_list = () => result;
}, { status, models, truncated });

const hold = (page: Page, command: "ai_model_test" | "ai_models_list") => page.evaluate((name) => {
  const w = window as unknown as Browser;
  w.__agentHandlers[name] = () => new Promise((resolve) => {
    w.__release = () => resolve(name === "ai_model_test" ? { ok: true, status: 200 } : { models: ["late"], truncated: false, status: 200 });
  });
}, command);
const release = (page: Page) => page.evaluate(() => (window as unknown as Browser).__release());
const snapshot = (page: Page) => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-ai")!) as AiConfig);

test("主窗口可先保存空服务，录入一次 Key，启用后才按需获取和测试", async ({ page }) => {
  const h = await settings(page, enabledConfig({ enabled: false, activeProvider: null, providers: [] }));
  await button(page, "添加服务").click();
  await button(page, "OpenAI 兼容接口").click();
  const first = textbox(page, "模型");
  await expect(first).toHaveAttribute("placeholder", "可留空，保存后获取列表");
  await first.fill("example");
  await expect(first).not.toHaveAttribute("placeholder");
  await first.clear();
  await textbox(page, "名称").fill("我的服务");
  await textbox(page, "接口地址").fill("https://service.example/v1");
  await button(page, "保存").click();
  const password = page.locator('input[type="password"]');
  await expect(password).toBeFocused();
  const key = "test-" + "a".repeat(20);
  await password.fill(key);
  await password.press("Enter");
  await expect(password).toHaveCount(0);
  const service = (await snapshot(page)).providers[0]!;
  expect(service).toMatchObject({ model: "", models: [], keyStatus: "present" });
  await expect(button(page, "获取模型")).toBeDisabled();
  await page.getByRole("switch", { name: "启用问答" }).click();
  await expect(button(page, "获取模型")).toBeEnabled();
  const probes = async () => (await h.ipc()).filter((c) => c.command.startsWith("ai_model"));
  expect(await probes()).toEqual([]);
  await catalog(page, ["remote-a", "remote-b"]);
  await button(page, "获取模型").click();
  await checked(page, "remote-b").check();
  await button(page, "加入所选（1）").click();
  await expect(radio(page, "remote-b")).toBeChecked();
  await button(page, "测试 remote-b").click();
  await expect(page.getByText("模型可用")).toBeVisible();
  expect(await probes()).toEqual([
    { command: "ai_models_list", args: { id: service.id, revision: service.revision } },
    { command: "ai_model_test", args: { id: service.id, revision: (await snapshot(page)).providers[0]!.revision, model: "remote-b" } },
  ]);
  await page.getByRole("switch", { name: "启用问答" }).click();
  await expect(button(page, "测试 remote-b")).toBeDisabled();
  await expect(page.getByText("模型可用")).toHaveCount(0);
  expect(await keySets(page)).toHaveLength(1);
  expect(JSON.stringify([await snapshot(page), await h.ipc()])).not.toContain(key);
});

test("独立设置窗口按搜索结果多选，刷新、失败和重复项不丢选择或手填项", async ({ page }) => {
  const h = await settings(page, initial, true);
  await catalog(page, ["extra-A", "manual", "extra-B", "extra-B", "extra-C"], true);
  await button(page, "获取模型").click();
  await expect(page.getByText(/仅显示部分结果/)).toBeVisible();
  await expect(checked(page, "manual")).toBeChecked();
  await expect(checked(page, "manual")).toBeDisabled();
  await expect(checked(page, "extra-B")).toHaveCount(1);
  const search = page.getByRole("searchbox", { name: "搜索模型" });
  await search.fill("extra-a");
  await checked(page, "extra-A").press("Space");
  await search.fill("-B");
  await checked(page, "extra-B").check();
  await search.clear();
  await catalog(page, [], false, 401);
  await button(page, "刷新列表").click();
  await expect(page.getByRole("alert")).toContainText("未获授权（401）");
  await expect(checked(page, "extra-A")).toBeChecked();
  await catalog(page, ["extra-B", "extra-D"]);
  await button(page, "刷新列表").click();
  await expect(checked(page, "extra-D")).toBeVisible();
  await expect(checked(page, "extra-A")).toBeChecked();
  await expect(checked(page, "extra-B")).toBeChecked();
  expect((await h.ipc()).filter((c) => c.command === "ai_provider_save")).toEqual([]);
  await button(page, "加入所选（2）").click();
  await expect(radio(page, "extra-A")).toBeVisible();
  await expect(radio(page, "manual")).toBeChecked();
  const models = [...original, { id: "extra-A" }, { id: "extra-B" }];
  expect((await snapshot(page)).providers[0]).toMatchObject({ model: "manual", models, keyStatus: "present" });
  expect((await h.ipc()).filter((c) => c.command === "ai_provider_save")).toMatchObject([{ args: { id: "p1", revision: "r1", provider: { models } } }]);
  expect(await keySets(page)).toEqual([]);
});

test("列表失败仍能手填，切换接口保留草稿，删除当前模型后保留其余档位和 Key", async ({ page }) => {
  const h = await settings(page);
  await catalog(page, [], false, 404);
  await button(page, "获取模型").click();
  await expect(page.getByRole("alert")).toContainText("手动添加");
  await button(page, "手动添加").click();
  await expect(textbox(page, "模型 3")).toBeFocused();
  await textbox(page, "模型 3").fill(" manual ");
  await button(page, "保存").click();
  await expect(page.getByRole("alert")).toContainText("重复");
  await textbox(page, "模型 3").fill(" custom ");
  await button(page, "添加模型").click();
  await textbox(page, "模型 4").fill("last");
  await button(page, "Responses").press("Enter");
  await radio(page, "选用模型 last").check();
  await button(page, "保存").click();
  await expect(radio(page, "last")).toBeChecked();
  expect((await snapshot(page)).providers[0]).toMatchObject({ endpoint: "responses", models: [...original, { id: "custom" }, { id: "last" }] });
  await button(page, "编辑 Example AI").click();
  await button(page, "移除模型 last").click();
  await button(page, "移除模型 custom").click();
  await button(page, "保存").click();
  await expect(radio(page, "manual")).toBeChecked();
  expect((await snapshot(page)).providers[0]).toMatchObject({ models: original, keyStatus: "present" });
  expect((await h.ipc()).filter((c) => c.command.startsWith("ai_key"))).toEqual([]);
});

test("测试其他模型不激活，失败可重试，切换后不显示旧结果", async ({ page }) => {
  const h = await settings(page);
  const check = button(page, "测试 second");
  await page.evaluate(() => { (window as unknown as Browser).__agentHandlers.ai_model_test = () => ({ status: 403, ok: false }); });
  await check.click();
  await expect(page.getByText(/未获授权（403）/)).toBeVisible();
  await expect(radio(page, "manual")).toBeChecked();
  await hold(page, "ai_model_test");
  await check.click();
  await expect(page.getByText("正在测试…")).toBeVisible();
  await expect(check).toBeDisabled();
  expect((await h.ipc()).filter((c) => c.command === "ai_model_test")).toEqual(Array(2).fill({ command: "ai_model_test", args: { id: "p1", revision: "r1", model: "second" } }));
  await radio(page, "second").check();
  await expect(page.getByText("正在测试…")).toHaveCount(0);
  await release(page);
  await expect(radio(page, "second")).toBeChecked();
  await expect(page.getByText("模型可用")).toHaveCount(0);
  expect((await snapshot(page)).providers[0]).toMatchObject({ keyStatus: "present", models: original, model: "second" });
});

test("取消获取、取消手填和停用问答都不写入或显示迟到列表", async ({ page }) => {
  const h = await settings(page);
  for (const cancel of [true, false]) {
    await hold(page, "ai_models_list");
    await button(page, "获取模型").click();
    await expect(page.getByText("正在获取…")).toBeVisible();
    if (cancel) await button(page, "取消").click();
    else await page.getByRole("switch", { name: "启用问答" }).click();
    await expect(page.getByText("正在获取…")).toHaveCount(0);
    await release(page);
    await expect(checked(page, "late")).toHaveCount(0);
  }
  await button(page, "手动添加").click();
  await textbox(page, "模型 3").fill("discard");
  await button(page, "取消").click();
  await expect(radio(page, "manual")).toBeChecked();
  expect((await h.ipc()).filter((c) => c.command === "ai_provider_save")).toEqual([]);
});

test("另一窗口更新收藏后，旧编辑不能覆盖新版本", async ({ page }) => {
  const h = await settings(page, initial, true);
  await button(page, "编辑 Example AI").click();
  await textbox(page, "名称").fill("旧窗口");
  await page.evaluate(() => {
    (window as unknown as Browser).__agentHandlers.ai_config_set!({ patch: { favorite: { id: "p1", model: "second", revision: "r1", favorite: true } } });
    window.dispatchEvent(new Event("chimera-preferences"));
  });
  await button(page, "保存").click();
  await expect(page.getByRole("alert")).toContainText("请返回并重新编辑");
  expect((await h.ipc()).find((c) => c.command === "ai_provider_save")?.args).toMatchObject({ revision: "r1" });
  await button(page, "取消").click();
  await expect(button(page, "编辑 Example AI")).toBeVisible();
  expect((await snapshot(page)).providers[0]?.models?.[1]).toMatchObject({ id: "second", favorite: true });
});

test("超过 256 项时仍可撤回选择，加入后手填和获取都遵守上限", async ({ page }) => {
  const models = Array.from({ length: 255 }, (_, i) => ({ id: `saved-${i}` }));
  await settings(page, enabledConfig({ providers: [provider({ models, model: "saved-254" })] }));
  await expect(radio(page, "saved-254")).toBeInViewport();
  await catalog(page, ["a", "b", "a"]);
  await button(page, "获取模型").click();
  await checked(page, "a").check();
  await expect(checked(page, "b")).toBeDisabled();
  await expect(page.getByText(/最多可添加 256/)).toBeVisible();
  await checked(page, "a").uncheck();
  await checked(page, "b").check();
  await button(page, "加入所选（1）").click();
  await expect(button(page, "手动添加")).toBeDisabled();
  await expect(button(page, "获取模型")).toBeDisabled();
  await expect(radio(page, "saved-254")).toBeChecked();
  expect((await snapshot(page)).providers[0]?.models).toEqual([...models, { id: "b" }]);
});

test("英文窄屏从书库打开设置，长模型可选可测，取消不会写入", async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await prepareAgent(page, { config: initial });
  const h = await setup(page, { open: false, shell: "phone", settings: { "ui.language": "en" } });
  await button(page, "Settings").click();
  await button(page, "All settings…").click();
  const dialog = page.getByTestId("settings");
  await dialog.getByRole("button", { name: "Ask", exact: true }).click();
  const name = "model-" + "Z".repeat(194);
  await catalog(page, [name]);
  await button(page, "Fetch models").click();
  await checked(page, name).check();
  await expect(button(page, "Add selected (1)")).toBeVisible();
  const fits = () => dialog.locator(".dbody").evaluate((el) => el.scrollWidth === el.clientWidth);
  expect(await fits()).toBe(true);
  await button(page, "Cancel").click();
  await expect(checked(page, name)).toHaveCount(0);
  await button(page, "Test second").click();
  await expect(page.getByText("Model available")).toBeVisible();
  await button(page, "Add manually").click();
  await expect(textbox(page, "Model 3")).toBeFocused();
  expect(await fits()).toBe(true);
  await button(page, "Cancel").click();
  expect((await h.ipc()).filter((c) => c.command === "ai_provider_save")).toEqual([]);
});

test("切换模型不误报地址变更，正在录入的 Key 则清空并提醒", async ({ page }) => {
  await settings(page, enabledConfig({ providers: [provider({ models: original, keyStatus: "missing" })] }));
  await radio(page, "second").check();
  await expect(page.getByTestId("key-status").getByRole("alert")).toHaveCount(0);
  const password = page.locator('input[type="password"]');
  await password.fill("example-only");
  await radio(page, "manual").check();
  await expect(password).toHaveValue("");
  await expect(page.getByTestId("key-status").getByRole("alert")).toContainText("服务设置已变更");
  expect(await keySets(page)).toEqual([]);
});
