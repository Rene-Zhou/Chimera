/**
 * 内置问答的界面（WP5.3、WP5.5）。多数用例用替身运行时逐步推进回答，最后一组用真实运行时，只模拟 IPC。
 * 所有内容均为合成样本。
 */
import { test, expect, type Page } from "@playwright/test";
import { PREFERENCES_AGENT_COMMANDS } from "../../../ipc/agent";
import { read, search, sse, type Turn } from "../agent/fixtures";
import { setup, openToc, MOD, type Harness, type SetupOptions } from "./harness";
import * as m from "./agentMock";

// worker 级选项与其他文件不同，Playwright 会为本文件另起浏览器进程，不与阅读器用例累积 WebKit 上下文：
// 同一 WebKit 进程的第 64 个上下文会在 page.goto 卡到超时，因此本文件的用例数也要保持在 63 以内。
test.use({ launchOptions: { timeout: 60_000 } });

const box = (page: Page) => page.getByRole("textbox", { name: "提问" });
const sendButton = (page: Page) => page.getByRole("button", { name: "发送", exact: true });
const answer = (page: Page) => page.getByTestId("agent-answer").last();
const provider = (page: Page) => page.getByTestId("provider");
const password = (page: Page) => page.locator('input[type="password"]');

async function openPanel(page: Page, mock: m.AgentMockOptions = {}, opts: SetupOptions = {}): Promise<Harness> {
  await m.prepareAgent(page, mock);
  await page.setViewportSize({ width: 1400, height: 820 });
  const h = await setup(page, opts);
  await page.getByRole("button", { name: "问答栏" }).click();
  return h;
}

async function ask(page: Page, text = "第二个快门在哪里？", n = 1) {
  await box(page).fill(text);
  await sendButton(page).click();
  await m.waitForRun(page, n);
}

test.describe("问答栏", () => {
  test("默认停用：说明用途并通向设置，状态栏声明离线，不提供输入框", async ({ page }) => {
    await page.setViewportSize({ width: 1400, height: 820 });
    const h = await setup(page);
    await expect(page.getByTestId("network-status")).toHaveText("离线，无网络请求");
    await page.getByRole("button", { name: "问答栏" }).click();
    await expect(page.getByTestId("agent-setup")).toHaveAttribute("data-kind", "disabled");
    await expect(box(page)).toHaveCount(0);
    await page.getByRole("button", { name: "配置 AI 服务" }).click();
    await expect(page.getByTestId("settings").getByRole("switch", { name: "启用问答" })).not.toBeChecked();
    expect((await h.ipc()).filter((c) => c.command.startsWith("ai_fetch"))).toEqual([]);
  });

  test("启用后状态栏不再声明离线，提问时说明通信对象", async ({ page }) => {
    await openPanel(page);
    const status = page.getByTestId("network-status");
    await expect(status).toHaveText("问答已启用，提问时发往 api.example.com");
    await expect(page.getByTestId("agent-dest")).toHaveText("将发往 api.example.com");
    await ask(page);
    await expect(status).toHaveText("正在与 api.example.com 通信");
    await m.finish(page, { text: "好" });
    await expect(status).toHaveText("问答已启用，提问时发往 api.example.com");
  });

  test("流式回答：过程、正文、引用、数据去向，并写入本机", async ({ page }) => {
    const h = await openPanel(page);
    await ask(page);
    const { input } = (await m.runs(page))[0]!;
    expect(input).toMatchObject({ question: "第二个快门在哪里？", locale: "zh-CN", history: [], scope: { type: "session" }, context: [{ kind: "page", title: "Signal Station" }] });
    await m.update(page, { steps: [{ id: "s1", tool: "search", state: "running", label: "brass shutter" }] });
    await expect(answer(page).locator('.step[data-state="running"]')).toContainText("brass shutter");
    await m.finish(page, m.citedAnswer);
    await expect(answer(page)).toHaveAttribute("data-status", "complete");
    await expect(answer(page).locator("strong")).toHaveText("黄铜快门");
    await expect(answer(page).locator("table tr")).toHaveCount(3);
    await expect(answer(page).locator(".card")).toHaveCount(2);
    await expect(page.getByTestId("agent-uncited")).toHaveCount(0);
    await expect(page.getByTestId("agent-egress")).toContainText("已发往 api.example.com，含原文 2 段（80 字）");
    await page.getByRole("button", { name: "查看", exact: true }).click();
    await expect(page.locator(".egress-detail .excerpts > li")).toHaveCount(2);
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "conversation_append").length).toBe(2);
    await expect(page.getByTestId("agent-live")).toContainText("回答完成，2 条引用");
  });

  test("随请求重发的历史对话计入数据去向与确认清单", async ({ page }) => {
    await openPanel(page, { config: m.enabledConfig({ confirmBeforeSend: true }) });
    await ask(page);
    const request = { ...m.request([m.excerpt()]), history: { messages: 4, chars: 321 } };
    await m.requestConfirm(page, request);
    await expect(page.getByTestId("agent-confirm")).toContainText("共 48 字。另含历史对话 4 条（321 字）。");
    await page.getByTestId("agent-confirm").getByRole("button", { name: "发送", exact: true }).click();
    await m.finish(page, { text: "好", requests: [request] });
    await expect(page.getByTestId("agent-egress")).toContainText("另含历史对话 4 条（321 字）");
  });

  test("模型输出不产生 HTML、图片或链接，未核验的标记不显示", async ({ page }) => {
    await openPanel(page);
    await ask(page);
    await m.finish(page, { text: '<img src=x onerror="window.__xss=1"><script>window.__xss=1</script> [点我](https://evil.example/) ![图](https://evil.example/a.png) 猜测[^7]' });
    const body = answer(page).locator(".answer");
    await expect(body).toContainText("<img src=x");
    await expect(body).toContainText("点我 图 猜测");
    await expect(body.locator("img, a, script, .cite-n")).toHaveCount(0);
    expect(await page.evaluate(() => (window as unknown as { __xss?: number }).__xss)).toBeUndefined();
    await expect(page.getByTestId("agent-uncited")).toBeVisible();
  });

  test("标记与卡片联动高亮，点击在当前标签定位并闪烁，修饰键开新标签", async ({ page }) => {
    const h = await openPanel(page);
    await ask(page);
    await m.finish(page, m.citedAnswer);
    const marker = answer(page).locator(".answer .cite-n").first();
    const card = answer(page).locator(".card").first();
    await marker.hover();
    await expect(card).toHaveAttribute("data-hl", "true");
    await card.hover();
    await expect(marker).toHaveAttribute("data-hl", "true");
    await card.click();
    await expect(h.frame().locator("h1")).toHaveText("Many shutters");
    await expect(page.getByRole("tab")).toHaveCount(1);
    await expect.poll(() => h.frame().locator("p").nth(1).evaluate((e) => Math.round(e.getBoundingClientRect().top))).toBeLessThan(700);
    await answer(page).locator(".card").nth(1).click({ modifiers: [MOD] });
    await expect(page.getByRole("tab")).toHaveCount(2);
    await expect(h.frame().locator("h1")).toHaveText("Beacon");
    await expect(answer(page)).toBeVisible();
  });

  test("引用所在的书已移出书库时提示，不跳转", async ({ page }) => {
    await openPanel(page);
    await ask(page);
    const gone = { ...m.beaconCitation, number: 1, locator: { book: "9".repeat(64), path: "/x.htm" } };
    await m.finish(page, { text: "甲[^1]", citations: [gone], grounding: "cited" });
    await answer(page).locator(".card").click();
    await expect(page.getByText("引用所在的书已不在书库中")).toBeVisible();
    await expect(page.getByRole("tab")).toHaveCount(1);
  });

  test("上下文胶囊：选中文字与当前页可移除，发送后不重复附带", async ({ page }) => {
    const h = await openPanel(page);
    await h.frame().locator("h1").selectText();
    const chips = page.getByRole("group", { name: "随提问发送的内容" });
    await expect(chips.locator(".ctx-chip")).toHaveCount(2);
    await chips.getByRole("button", { name: "不附上当前页" }).click();
    await expect(chips).toContainText("附上当前页");
    await expect(box(page)).toBeFocused();
    await ask(page);
    expect((await m.runs(page))[0]!.input.context).toMatchObject([{ kind: "selection", text: "Signal Station" }]);
    await m.finish(page, { text: "好" });
    await expect(chips.locator(".ctx-chip:not(.add)")).toHaveCount(0);
  });

  test("切换到书库范围：空对话直接切换，已有内容则开始新对话", async ({ page }) => {
    await openPanel(page);
    const scope = page.getByRole("group", { name: "提问范围" });
    await scope.getByRole("button", { name: "书库" }).click();
    await ask(page);
    expect((await m.runs(page))[0]!.input.scope).toEqual({ type: "library" });
    await m.finish(page, { text: "好" });
    await scope.getByRole("button", { name: "本书" }).click();
    await expect(page.getByTestId("agent-answer")).toHaveCount(0);
    await expect(page.getByText("已开始新对话")).toBeVisible();
  });

  test("停止保留已有内容，重试沿用原问题", async ({ page }) => {
    await openPanel(page);
    await ask(page);
    await m.update(page, { text: "写到一半" });
    await page.getByRole("button", { name: "停止回答" }).click();
    await expect(answer(page)).toHaveAttribute("data-status", "cancelled");
    await expect(answer(page)).toContainText("写到一半");
    await expect(answer(page)).toContainText("已停止。");
    await answer(page).getByRole("button", { name: "重试" }).click();
    await m.waitForRun(page, 2);
    await m.finish(page, m.citedAnswer);
    await expect(page.getByTestId("agent-answer")).toHaveCount(1);
    expect((await m.runs(page))[1]!.input.question).toBe("第二个快门在哪里？");
  });

  test("输入法组字时的 Enter 不发送，Shift+Enter 换行，Enter 发送", async ({ page }) => {
    await openPanel(page);
    await box(page).fill("kuaimen");
    await box(page).dispatchEvent("keydown", { key: "Enter", isComposing: true, bubbles: true, cancelable: true });
    await box(page).dispatchEvent("keydown", { key: "Enter", keyCode: 229, bubbles: true, cancelable: true });
    await expect(box(page)).toHaveValue("kuaimen");
    expect(await m.runs(page)).toEqual([]);
    await box(page).press("Shift+Enter");
    await expect(box(page)).toHaveValue("kuaimen\n");
    await box(page).press("Enter");
    await m.waitForRun(page);
    await expect(box(page)).toBeFocused();
  });

  test("流式更新不抢滚动位置与焦点", async ({ page }) => {
    await openPanel(page);
    await ask(page);
    const lines = (n: number) => Array.from({ length: n }, (_, i) => `第 ${i} 行`).join("\n\n");
    const log = page.getByTestId("agent-messages");
    const gap = () => log.evaluate((e) => e.scrollHeight - e.clientHeight - e.scrollTop);
    await m.update(page, { text: lines(60) });
    await expect.poll(gap).toBeLessThan(2);
    await log.evaluate((e) => { e.scrollTop = 100; });
    await expect(page.getByRole("button", { name: "回到最新内容" })).toBeVisible();
    await box(page).fill("下一个问题");
    await m.update(page, { text: lines(90) });
    await expect(answer(page)).toContainText("第 89 行");
    expect(await log.evaluate((e) => e.scrollTop)).toBe(100);
    await expect(box(page)).toBeFocused();
    await page.getByRole("button", { name: "回到最新内容" }).click();
    await expect.poll(gap).toBeLessThan(2);
    await m.finish(page, { text: lines(95) });
    await expect.poll(gap).toBeLessThan(2);
    await expect(box(page)).toHaveValue("下一个问题");
  });

  for (const [name, patch, text, action] of [
    ["401", { error: "network_error", httpStatus: 401 }, "没有接受 API Key", "去设置 Key"],
    ["429", { error: "network_error", httpStatus: 429 }, "请求过于频繁", "重试"],
    ["503", { error: "network_error", httpStatus: 503 }, "服务暂时出错（503）", "重试"],
    ["缺 Key", { error: "credential_missing" }, "还没有保存这项服务的 API Key", "去设置 Key"],
    ["断网", { error: "network_error" }, "无法连接到服务", "重试"],
    ["内容过长", { error: "request_too_large" }, "太长，无法发送", "新对话"],
  ] as const) {
    test(`错误说明：${name}`, async ({ page }) => {
      await openPanel(page);
      await ask(page);
      await m.finish(page, { status: "error", ...patch });
      await expect(answer(page).getByRole("alert")).toContainText(text);
      await expect(answer(page).getByRole("button", { name: action, exact: true })).toBeVisible();
    });
  }

  test("不能确定是否送达的请求写成可能已发往，未交付时不列出", async ({ page }) => {
    await openPanel(page);
    await ask(page);
    const lost = { ...m.request([m.excerpt()]), uncertain: true as const };
    const line = page.getByTestId("agent-egress").last();
    await m.finish(page, { status: "error", error: "timeout", requests: [lost] });
    await expect(line).toContainText("可能已发往 api.example.com，含原文 1 段");
    await answer(page).getByRole("button", { name: "重试" }).click();
    await m.waitForRun(page, 2);
    await m.finish(page, { status: "error", error: "timeout", requests: [m.request([]), lost] });
    await expect(line).toContainText("最后一次请求中断，不能确定是否送达");
    await answer(page).getByRole("button", { name: "重试" }).click();
    await m.waitForRun(page, 3);
    await m.finish(page, { status: "error", error: "not_delivered" });
    await expect(answer(page).getByRole("alert")).toContainText("内容没有发出");
    await expect(page.getByTestId("agent-egress")).toHaveCount(0);
  });

  test("服务配置已变化：列出新的去向，用户点击才重新发送", async ({ page }) => {
    await openPanel(page);
    await ask(page);
    await page.evaluate(() => {
      const w = window as unknown as { __agentHandlers: Record<string, (a: object) => unknown> };
      w.__agentHandlers.ai_provider_save!({ id: "p1", provider: { name: "Example AI", endpoint: "chat", baseUrl: "http://10.0.0.2:8080/v1", model: "example-2" } });
    });
    await m.finish(page, { status: "error", error: "provider_changed" });
    await expect(answer(page).getByRole("alert")).toContainText("地址、接口或模型已被修改，这次回答已终止");
    await expect(page.getByTestId("agent-new-dest")).toHaveText("新的去向：http://10.0.0.2:8080（example-2），以明文发送");
    await expect(page.getByTestId("agent-dest")).toHaveText("将以明文发往 10.0.0.2:8080");
    await expect(page.getByTestId("agent-egress")).toHaveCount(0);
    expect(await m.runs(page)).toHaveLength(1);
    await answer(page).getByRole("button", { name: "按新去向重新发送" }).click();
    await m.waitForRun(page, 2);
    const [before, after] = (await m.runs(page)).map((r) => r.input.provider);
    expect(after).toMatchObject({ origin: "http://10.0.0.2:8080", model: "example-2" });
    expect(after!.revision).not.toBe(before!.revision);
  });

  for (const [error, text] of [["not_found", "书已不在提问范围内"], ["session_closed", "这本书的标签已关闭"]] as const) {
    test(`范围失效：${error}`, async ({ page }) => {
      await openPanel(page);
      await ask(page);
      await m.finish(page, { status: "error", error });
      await expect(answer(page).getByRole("alert")).toContainText(text);
      expect(await m.runs(page)).toHaveLength(1);
    });
  }

  test("模型建议打开原文时只显示按钮，点击才跳转", async ({ page }) => {
    const h = await openPanel(page);
    await ask(page);
    await m.finish(page, { ...m.citedAnswer, suggested: 1 });
    const button = answer(page).getByRole("button", { name: "打开原文", exact: true });
    await expect(button).toBeVisible();
    await expect(h.frame().locator("h1")).toHaveText("Signal Station");
    await button.click();
    await expect(h.frame().locator("h1")).toHaveText("Many shutters");
    await expect(page.getByRole("tab")).toHaveCount(1);
  });

  test("步数上限与书中未找到", async ({ page }) => {
    await openPanel(page);
    await ask(page);
    await m.finish(page, { text: "不全", status: "step_limit" });
    await expect(answer(page)).toContainText("查阅步数已达上限");
    await ask(page, "再问", 2);
    await m.finish(page, { text: "书中未找到", grounding: "not_found" });
    await expect(page.getByTestId("agent-not-found")).toBeVisible();
    await expect(answer(page).getByTestId("agent-uncited")).toHaveCount(0);
  });

  test("运行时加载失败：说明原因并恢复草稿", async ({ page }) => {
    await m.prepareAgent(page);
    await page.route("**/assets/runtime-*.js", (route) => route.abort());
    await page.setViewportSize({ width: 1400, height: 820 });
    await setup(page);
    await page.getByRole("button", { name: "问答栏" }).click();
    await box(page).fill("留着");
    await sendButton(page).click();
    await expect(page.getByText("问答组件无法在当前系统上运行")).toBeVisible();
    await expect(box(page)).toHaveValue("留着");
  });

  test("书页消息不能触发问答命令", async ({ page }) => {
    const h = await openPanel(page);
    await openToc(page, "Tests", "Evil page");
    await expect(page.getByRole("tab", { name: "EVIL-OK" })).toBeVisible();
    const commands = (await h.ipc()).map((c) => c.command);
    // 只有主窗口自己预取的一次历史代次。
    expect(commands.filter((c) => /^(ai_(?!config_get)|agent_|conversation)/.test(c))).toEqual(["conversations_list"]);
    expect(await m.runs(page)).toEqual([]);
  });
});

test.describe("发送前确认", () => {
  const config = m.enabledConfig({ confirmBeforeSend: true });

  test("只列出首次发送的片段，后续轮次有新片段时再次确认，Esc 等于不发送", async ({ page }) => {
    await openPanel(page, { config });
    await ask(page);
    const dialog = page.getByTestId("agent-confirm");
    const first = m.excerpt({ title: "Beacon", text: "A brass shutter controls the hilltop beacon." });
    await m.requestConfirm(page, m.request([first]));
    await expect(dialog).toContainText("将发往 api.example.com（example-1）：1 段原文，共 44 字。");
    await expect(dialog.locator(".x")).toBeVisible();
    // 焦点在对话框容器上，打字中的 Enter 不会误确认。
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "发送", exact: true }).click();
    await expect.poll(() => m.confirmed(page)).toEqual(["confirmed"]);
    await m.requestConfirm(page, m.request([first, m.excerpt()], [1]));
    await expect(dialog.locator(".excerpts > li")).toHaveCount(1);
    await expect(dialog).toContainText("之前已发送的 1 段");
    await page.keyboard.press("Escape");
    await expect.poll(() => m.confirmed(page)).toEqual(["confirmed", "declined"]);
    await m.finish(page, { status: "declined", requests: [m.request([first])] });
    await expect(answer(page)).toContainText("你没有同意发送");
    await expect(page.getByTestId("agent-egress")).toContainText("1 段（44 字）");
  });

  test("明文 http 在输入区与确认清单中提示", async ({ page }) => {
    const local = m.provider({ baseUrl: "http://192.168.1.8:11434/v1", keyStatus: "missing" });
    await openPanel(page, { config: { ...config, providers: [local] } });
    await expect(page.getByTestId("agent-dest")).toHaveText("将以明文发往 192.168.1.8:11434");
    await expect(page.getByTestId("agent-key-missing")).toHaveCount(0);
    await ask(page);
    await m.requestConfirm(page, m.request([m.excerpt()]));
    await expect(page.getByTestId("agent-confirm")).toContainText("明文 http");
  });

  test("回环地址注明本机，各处都不警告明文", async ({ page }) => {
    const local = m.provider({ baseUrl: "http://127.0.0.1:11434/v1", keyStatus: "missing" });
    await openPanel(page, { config: { ...config, providers: [local] } });
    const dest = page.getByTestId("agent-dest");
    await expect(dest).toHaveText("将发往 127.0.0.1:11434（本机）");
    await expect(dest).not.toHaveAttribute("data-insecure");
    await expect(page.getByTestId("network-status")).toHaveText("问答已启用，提问时发往 127.0.0.1:11434（本机）");
    await ask(page);
    await m.requestConfirm(page, { ...m.request([m.excerpt()]), host: local.host });
    const dialog = page.getByTestId("agent-confirm");
    await expect(dialog).toContainText("将发往 127.0.0.1:11434（本机）");
    await expect(dialog).not.toContainText("明文");
    await dialog.getByRole("button", { name: "不发送" }).click();
    await page.keyboard.press(`${MOD}+,`);
    await page.getByTestId("settings").getByRole("button", { name: "问答与隐私" }).click();
    await provider(page).getByRole("button", { name: "录入 Key" }).click();
    await expect(provider(page)).toContainText("Key 只会发往 http://127.0.0.1:11434");
    await expect(provider(page)).not.toContainText("明文");
    await provider(page).getByRole("button", { name: "编辑 Example AI" }).click();
    await expect(page.getByTestId("settings")).not.toContainText("明文");
    await page.getByRole("textbox", { name: "接口地址" }).fill("http://192.168.1.8:11434/v1");
    await expect(page.getByTestId("settings")).toContainText("使用明文 http");
  });
});

test.describe("安全复审", () => {
  /** 主窗口与独立设置窗口并存。 */
  const asMain = (page: Page) => page.addInitScript(() => Object.assign(window, { chimeraMacWindow: "main" }));
  const emit = (page: Page, name: string) => page.evaluate((name) => void window.dispatchEvent(new Event(name)), name);
  const setGlobals = (page: Page, values: object) => page.evaluate((v) => void Object.assign(window, v), values);

  test("别处开启发送前确认：读到新配置之前就弹框，Rust 要求时也弹框", async ({ page }) => {
    await asMain(page);
    await openPanel(page);
    await ask(page);
    await m.requestConfirm(page, m.request([m.excerpt()]));
    await expect.poll(() => m.confirmed(page)).toEqual(["not_required"]);
    const dialog = page.getByTestId("agent-confirm");
    // 本地配置仍是关闭，Rust 已经拒绝过一次。
    await m.requestConfirm(page, m.request([m.excerpt()]), true);
    await dialog.getByRole("button", { name: "不发送" }).click();
    await setGlobals(page, { __failures: { ai_config_get: "storage" } });
    await emit(page, "chimera-preferences");
    await m.requestConfirm(page, m.request([m.excerpt()]));
    await expect(dialog).toBeVisible();
    await dialog.getByRole("button", { name: "不发送" }).click();
    await expect.poll(() => m.confirmed(page)).toEqual(["not_required", "declined", "declined"]);
  });

  test("设置窗口清空历史：取消回答，清空当前对话，不提示错误，之后可以继续提问", async ({ page }) => {
    await asMain(page);
    const h = await openPanel(page);
    // 首次提问尚未取得会话编号。
    await setGlobals(page, { __delays: { conversation_create: 400 } });
    await ask(page);
    await m.update(page, { text: "写到一半" });
    await expect(answer(page)).toContainText("写到一半");
    await page.evaluate(() => {
      const w = window as unknown as { __agentHandlers: Record<string, (a: object) => unknown> };
      w.__agentHandlers.conversations_clear!({});
    });
    await emit(page, "chimera-history-cleared");
    await expect(page.getByTestId("agent-answer")).toHaveCount(0);
    expect((await m.runs(page))[0]!.cancelled).toBe(true);
    await expect(page.getByTestId("network-status")).toHaveText("问答已启用，提问时发往 api.example.com");
    await page.waitForTimeout(600);
    await expect(page.locator(".agent [role=alert], .agent .a-note")).toHaveCount(0);
    expect((await h.ipc()).filter((c) => c.command === "conversation_append")).toEqual([]);
    await ask(page, "新的问题", 2);
    await m.finish(page, { text: "好" });
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "conversation_append").length).toBe(2);
    await page.getByRole("button", { name: "历史对话" }).click();
    await expect(page.locator(".conv .t")).toHaveText(["新的问题"]);
  });

  test("读不到历史代次时说明原因，不能发送，重新读取后恢复", async ({ page }) => {
    await page.addInitScript(() => Object.assign(window, { __failures: { conversations_list: "storage" } }));
    await openPanel(page);
    const note = page.getByTestId("agent-epoch-failed");
    await expect(note).toContainText("暂时不能提问");
    await box(page).fill("留着");
    await expect(sendButton(page)).toBeDisabled();
    await box(page).press("Enter");
    await expect(box(page)).toHaveValue("留着");
    expect(await m.runs(page)).toEqual([]);
    await setGlobals(page, { __failures: {} });
    await note.getByRole("button", { name: "重新读取" }).click();
    await expect(note).toHaveCount(0);
    await expect(box(page)).toBeFocused();
    await box(page).press("Enter");
    await m.waitForRun(page);
    expect((await m.runs(page))[0]!.input.epoch).toBe("e1");
  });

  test("回答被拒绝保存：只说明这一轮，后续照常保存，重新打开后说明只留下提问", async ({ page }) => {
    const h = await openPanel(page);
    await page.evaluate(() => {
      const { __agentHandlers: handlers } = window as unknown as { __agentHandlers: Record<string, (a: { content: string }) => unknown> };
      const append = handlers.conversation_append!;
      handlers.conversation_append = (a) => {
        if (a.content.includes("不能保存")) throw { code: "invalid_input" };
        return append(a);
      };
    });
    await ask(page);
    await m.finish(page, { text: "不能保存" });
    await expect(page.getByTestId("agent-unsaved-round")).toHaveText("这一轮没有保存到本机，关闭后无法找回。");
    await ask(page, "再问", 2);
    await m.finish(page, { text: "好" });
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "conversation_append").length).toBe(5);
    await expect(page.getByTestId("agent-unsaved-round")).toHaveCount(1);
    await page.getByRole("button", { name: "新对话" }).click();
    await page.getByRole("button", { name: "历史对话" }).click();
    await page.locator(".conv .o").click();
    await expect(page.getByTestId("agent-answer").first()).toContainText("这条回答当时没有保存到本机");
    await expect(answer(page)).toContainText("好");
  });

  test("附加内容的标题取自目录，不取书页上报的标题；凭证不进入选区", async ({ page }) => {
    const h = await openPanel(page);
    await openToc(page, "Tests", "Evil page");
    await expect(page.getByRole("tab", { name: "EVIL-OK" })).toBeVisible();
    await expect(page.locator(".ctx-chip")).toContainText("Evil page");
    await openToc(page, null, "Many shutters");
    await expect(h.frame().locator("h1")).toHaveText("Many shutters");
    const token = [...h.active.keys()][0]!;
    await h.frame().locator("h1").evaluate((e, token) => {
      document.title = token;
      e.textContent = `前 ${token} 后`;
    }, token);
    await h.frame().locator("h1").selectText();
    await expect(page.locator(".ctx-chip")).toHaveCount(2);
    await ask(page);
    const { input } = (await m.runs(page))[0]!;
    expect(input.context).toMatchObject([{ kind: "page", title: "Many shutters" }, { kind: "selection", title: "Many shutters" }]);
    expect(input.context[1]!.text).toMatch(/^前\s+后$/);
    expect(JSON.stringify(input)).not.toContain(token);
  });

  test("约 750 KB 的列表降级为纯文本，单条出错只影响这一条，阅读界面照常", async ({ page }) => {
    const h = await openPanel(page);
    await ask(page);
    await m.finish(page, { text: "- 首项\n" + "  - b\n".repeat(125_000) });
    await expect(answer(page).locator(".plain").first()).toContainText("- 首项");
    await expect(answer(page).locator("li")).toHaveCount(0);
    await ask(page, "再问", 2);
    // 其他版本保存的畸形引用。
    await m.finish(page, { text: "坏的一条[^1]", citations: [{ number: 1, title: "x" } as never], grounding: "cited" });
    await expect(page.getByTestId("agent-broken")).toContainText("坏的一条");
    await expect(page.getByTestId("agent-answer")).toHaveCount(1);
    await openToc(page, null, "Signal Station");
    await expect(h.frame().locator("h1")).toHaveText("Signal Station");
    await ask(page, "第三问", 3);
    await m.finish(page, m.citedAnswer);
    await expect(answer(page).locator(".card")).toHaveCount(2);
  });

  test("确认清单与已发内容可展开查看全部字段，说明略去的旧对话", async ({ page }) => {
    await openPanel(page, { config: m.enabledConfig({ confirmBeforeSend: true }) });
    await ask(page);
    const request = { ...m.request([m.excerpt()]), history: { messages: 2, chars: 30, omitted: 3 } };
    await m.requestConfirm(page, request);
    const dialog = page.getByTestId("agent-confirm");
    await expect(dialog.locator(".excerpts > li > details > summary")).toContainText("Signal StationMany shutters");
    await expect(dialog.getByTestId("agent-omitted")).toHaveText("有 3 轮旧对话因书已移出，没有发送。");
    await expect(dialog.getByText(m.SIGNAL)).toBeHidden();
    await dialog.getByText("书籍标识、路径与标题").click();
    await expect(dialog.locator(".fields dd")).toHaveText([m.SIGNAL, "/many.htm", "Many shutters"]);
    await expect(dialog.locator(".x")).toHaveText(m.excerpt().text);
    await dialog.getByRole("button", { name: "发送", exact: true }).click();
    await m.finish(page, { text: "好", requests: [request] });
    await expect(answer(page).getByTestId("agent-omitted")).toBeVisible();
    await page.getByRole("button", { name: "查看", exact: true }).click();
    await answer(page).locator(".excerpts > li > details > summary").click();
    await expect(answer(page).locator(".fields dd")).toHaveText([m.SIGNAL, "/many.htm", "Many shutters"]);
  });

  test("钥匙串尚未答复：不说没有保存，不能再次录入，定时重新读取，关闭设置后停止", async ({ page }) => {
    await m.prepareAgent(page, { config: m.enabledConfig({ providers: [m.provider({ keyStatus: "missing" })] }) });
    const h = await setup(page);
    const reads = async () => (await h.ipc()).filter((c) => c.command === "ai_config_get").length;
    await page.keyboard.press(`${MOD}+,`);
    await page.getByTestId("settings").getByRole("button", { name: "问答与隐私" }).click();
    await setGlobals(page, { __keychainStuck: true });
    await password(page).fill("sk-test-" + "1".repeat(24));
    await password(page).press("Enter");
    await expect(provider(page)).toContainText("系统钥匙串尚未答复，结果未定");
    await expect(provider(page)).not.toContainText("没有保存");
    await expect(password(page)).toHaveCount(0);
    await expect(page.getByTestId("key-status").getByRole("button")).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("settings")).toHaveCount(0);
    const closed = await reads();
    await page.waitForTimeout(2500);
    expect(await reads()).toBe(closed);
    await page.keyboard.press(`${MOD}+,`);
    await page.getByTestId("settings").getByRole("button", { name: "问答与隐私" }).click();
    await expect(provider(page)).toContainText("结果未定");
    await page.evaluate(() => (window as unknown as { __settleKeys(s: string): void }).__settleKeys("present"));
    await expect(provider(page)).toContainText("Key 已保存");
    await expect(provider(page).getByRole("button", { name: "替换" })).toBeVisible();
  });
});

test.describe("历史对话", () => {
  const conversations = [
    m.conversation("c1", "快门的位置", [m.asked("快门在哪里？"), m.answered(m.citedAnswer)]),
    m.conversation("c2", "已移出的书", [m.asked("旧问题"), m.answered({ text: "旧回答" })], { scope: { type: "book", book: "9".repeat(64) }, updated_at: 1_790_000_100 }),
    m.conversation("c3", "锚点", [m.asked("锚点问题")], { scope: { type: "book", book: m.ANCHORS }, updated_at: 1_790_000_200 }),
  ];
  const openHistory = (page: Page) => page.getByRole("button", { name: "历史对话" }).click();

  test("打开、重命名、删除", async ({ page }) => {
    await openPanel(page, { conversations });
    await openHistory(page);
    const list = page.getByRole("list", { name: "历史对话" });
    await expect(list.locator(".conv .t")).toHaveText(["锚点", "已移出的书", "快门的位置"]);
    await list.getByRole("button", { name: "重命名 快门的位置" }).click();
    await page.getByRole("textbox", { name: "对话名称" }).fill("黄铜快门");
    await page.keyboard.press("Enter");
    await expect(list.locator(".conv .t").last()).toHaveText("黄铜快门");
    await list.getByRole("button", { name: /^黄铜快门/ }).click();
    await expect(answer(page).locator(".card")).toHaveCount(2);
    // 打开旧对话不朗读旧回答。
    await expect(page.getByTestId("agent-live")).toHaveCount(0);
    await ask(page, "继续");
    expect((await m.runs(page))[0]!.input.history).toHaveLength(2);
    await m.finish(page, { text: "好" });
    await openHistory(page);
    await list.getByRole("button", { name: "删除 黄铜快门" }).click();
    await list.getByRole("button", { name: "从 Chimera 中删除" }).click();
    await expect(list.locator(".conv")).toHaveCount(2);
    await openHistory(page);
    await expect(page.getByTestId("agent-answer")).toHaveCount(0);
  });

  test("长对话先显示最新一页，向上滚动或点击加载更早的消息，位置不变", async ({ page }) => {
    const messages = Array.from({ length: 30 }, (_, i) => [m.asked(`问题 ${i}`), m.answered({ text: `回答 ${i}\n\n第二段\n\n第三段` })]).flat();
    const h = await openPanel(page, { conversations: [m.conversation("long", "长对话", messages)], pageSize: 20 });
    await openHistory(page);
    await page.getByRole("button", { name: /^长对话/ }).click();
    const log = page.getByTestId("agent-messages");
    await expect(log.locator(".msg-u")).toHaveCount(10);
    await expect(log.getByText("回答 29")).toBeInViewport();
    const first = log.getByText("问题 20", { exact: true });
    const top = () => first.evaluate((e) => Math.round(e.getBoundingClientRect().top));
    // 滚到接近顶部时自动加载，正在看的消息不移动。
    await log.evaluate((e) => { e.scrollTop = 40; });
    const before = await top();
    await expect(log.locator(".msg-u")).toHaveCount(20);
    expect(Math.abs((await top()) - before)).toBeLessThanOrEqual(1);
    // 失败后由按钮重试，不随滚动反复请求。
    await page.evaluate(() => Object.assign(window, { __failures: { conversation_get: "storage" } }));
    await log.evaluate((e) => { e.scrollTop = 0; });
    await expect(log.getByRole("alert")).toContainText("没有读取到更早的消息");
    await page.evaluate(() => Object.assign(window, { __failures: {} }));
    await log.getByRole("button", { name: "重试" }).first().click();
    await expect(log.locator(".msg-u")).toHaveCount(30);
    await expect(log.locator(".older")).toHaveCount(0);
    await expect(log).toBeFocused();
    await expect(log.locator(".msg-u").first()).toContainText("问题 0");
    expect((await h.ipc()).filter((c) => c.command === "conversation_get")).toHaveLength(4);
  });

  test("书没有打开时可以打开后继续，已移出书库时只能查看", async ({ page }) => {
    await openPanel(page, { conversations });
    await openHistory(page);
    await page.getByRole("button", { name: /^已移出的书/ }).click();
    await expect(page.getByTestId("agent-book-state")).toContainText("已移出书库");
    await expect(box(page)).toHaveCount(0);
    await openHistory(page);
    await page.getByRole("button", { name: /^锚点/ }).click();
    await expect(page.getByTestId("agent-book-state")).toContainText("没有打开");
    await page.getByRole("button", { name: "打开这本书" }).click();
    await expect(box(page)).toBeVisible();
    await ask(page);
    expect((await m.runs(page))[0]!.input.scope.type).toBe("session");
  });
});

test.describe("设置 › 问答与隐私", () => {
  const empty = m.enabledConfig({ enabled: false, activeProvider: null, providers: [] });
  const KEY = "sk-test-" + "0".repeat(24);

  async function openAgentSettings(page: Page, mock: m.AgentMockOptions, native: boolean) {
    await m.prepareAgent(page, mock);
    if (native) await page.addInitScript(() => Object.assign(window, { chimeraMacWindow: "preferences", chimeraSection: "agent" }));
    const h = await setup(page, { open: !native });
    if (!native) {
      await page.keyboard.press(`${MOD}+,`);
      await page.getByTestId("settings").getByRole("button", { name: "问答与隐私" }).click();
    }
    await expect(page.getByRole("switch", { name: "启用问答" })).toBeVisible();
    return h;
  }

  for (const native of [false, true]) {
    test(`${native ? "macOS 设置窗口" : "主窗口"}：从预设新建后接着录入 Key，提交即清空`, async ({ page }) => {
      const h = await openAgentSettings(page, { config: empty }, native);
      await page.getByRole("switch", { name: "启用问答" }).click();
      await page.getByRole("button", { name: "添加服务" }).click();
      await page.getByRole("button", { name: /^OpenAI https/ }).click();
      await expect(page.getByRole("textbox", { name: "接口地址" })).toHaveValue("https://api.openai.com/v1");
      await expect(password(page)).toHaveCount(0);
      await page.getByRole("button", { name: "保存", exact: true }).click();
      await expect(provider(page)).toContainText("还没有 Key");
      await expect(password(page)).toBeFocused();
      await expect(provider(page)).toContainText("Key 只会发往 https://api.openai.com");
      for (const [name, value] of [["autocomplete", "off"], ["autocorrect", "off"], ["autocapitalize", "off"], ["spellcheck", "false"]] as const) await expect(password(page)).toHaveAttribute(name, value);
      await password(page).fill(KEY);
      await password(page).press("Enter");
      await expect(provider(page)).toContainText("Key 已保存");
      await expect(password(page)).toHaveCount(0);
      expect(await m.keySets(page)).toEqual([{ id: "new-1", revision: expect.any(String), length: KEY.length }]);
      await expect(provider(page).getByRole("button", { name: "替换" })).toBeVisible();
      // 界面、持久化存储与其余命令中都没有 Key。
      expect(await page.evaluate((key) => document.documentElement.outerHTML.includes(key) || JSON.stringify({ ...localStorage }).includes(key) || JSON.stringify({ ...sessionStorage }).includes(key), KEY)).toBe(false);
      const calls = await h.ipc();
      expect(JSON.stringify(calls)).not.toContain(KEY);
      if (native) {
        const allowed = new Set<string>(["settings_get", "settings_merge", ...PREFERENCES_AGENT_COMMANDS]);
        expect(calls.map((c) => c.command).filter((c) => !allowed.has(c))).toEqual([]);
      }
    });
  }

  test("保存失败：清空、说明原因、不恢复原值；切换页面也清空", async ({ page }) => {
    await openAgentSettings(page, { config: m.enabledConfig({ providers: [m.provider({ keyStatus: "missing" })] }) }, false);
    await page.evaluate(() => Object.assign(window, { __failures: { ai_key_set: "credential_unavailable" } }));
    await password(page).fill(KEY);
    await page.getByRole("button", { name: "保存 Key" }).click();
    await expect(provider(page).getByRole("alert")).toContainText("系统钥匙串不可用");
    await expect(password(page)).toHaveValue("");
    await expect(password(page)).toBeFocused();
    await password(page).fill("有 空格");
    await password(page).press("Enter");
    await expect(provider(page).getByRole("alert")).toContainText("中间不能有空格");
    await expect(password(page)).toHaveValue("");
    await password(page).fill(KEY);
    const nav = page.getByTestId("settings");
    await nav.getByRole("button", { name: "通用" }).click();
    await nav.getByRole("button", { name: "问答与隐私" }).click();
    await expect(password(page)).toHaveValue("");
    await password(page).fill(KEY);
    await page.keyboard.press("Escape");
    await expect(nav).toHaveCount(0);
    await page.keyboard.press(`${MOD}+,`);
    await nav.getByRole("button", { name: "问答与隐私" }).click();
    await expect(password(page)).toHaveValue("");
    expect(await m.keySets(page)).toEqual([]);
  });

  /** 模拟另一个窗口改了配置。 */
  const changeElsewhere = (page: Page, baseUrl: string, model = "example-1") =>
    page.evaluate(([baseUrl, model]) => {
      const w = window as unknown as { __agentHandlers: Record<string, (a: object) => unknown> };
      w.__agentHandlers.ai_provider_save!({ id: "p1", provider: { name: "Example AI", endpoint: "chat", baseUrl, model } });
    }, [baseUrl, model] as const);

  test("录入期间协议在别处被改：提交旧版本被拒绝，清空并按新地址重新录入", async ({ page }) => {
    await openAgentSettings(page, { config: m.enabledConfig({ providers: [m.provider({ keyStatus: "missing" })] }) }, false);
    await expect(provider(page)).toContainText("Key 只会发往 https://api.example.com");
    // host 不变，只降为 http：本窗口还没有收到通知。
    await changeElsewhere(page, "http://api.example.com/v1");
    await password(page).fill(KEY);
    await password(page).press("Enter");
    await expect(provider(page).getByRole("alert")).toContainText("服务地址已被修改");
    expect(await m.keySets(page)).toEqual([]);
    // 明文 http 可以不带 Key，因此收起录入框，由用户决定是否再录入。
    await expect(provider(page)).toContainText("使用明文 http");
    if ((await password(page).count()) === 0) await provider(page).getByRole("button", { name: "录入 Key" }).click();
    await expect(password(page)).toHaveValue("");
    await expect(provider(page).locator(".insecure")).toContainText("以明文 http 发往 http://api.example.com");
  });

  test("录入期间收到配置变化通知：立即清空并说明", async ({ page }) => {
    await page.addInitScript(() => Object.assign(window, { chimeraMacWindow: "preferences", chimeraSection: "agent" }));
    await m.prepareAgent(page, { config: m.enabledConfig({ providers: [m.provider({ keyStatus: "missing" })] }) });
    await setup(page, { open: false });
    await password(page).fill(KEY);
    await changeElsewhere(page, "https://other.example/v1");
    await page.evaluate(() => window.dispatchEvent(new Event("chimera-preferences")));
    await expect(provider(page)).toContainText("Key 只会发往 https://other.example");
    await expect(password(page)).toHaveValue("");
    await expect(provider(page).getByRole("alert")).toContainText("服务地址已被修改");
    // 名称等无关变化不影响录入。
    await password(page).fill(KEY);
    await page.evaluate(() => window.dispatchEvent(new Event("chimera-preferences")));
    await expect(password(page)).toHaveValue(KEY);
    await password(page).press("Enter");
    await expect(provider(page)).toContainText("Key 已保存");
    await expect(provider(page).getByRole("alert")).toHaveCount(0);
  });

  test("单项 Key 状态未知只影响该项，仍可停用与删除，重新检查后恢复", async ({ page }) => {
    const providers = [m.provider({ keyStatus: "unavailable" }), m.provider({ id: "p2", name: "Second", baseUrl: "https://second.example/v1" })];
    await openAgentSettings(page, { config: m.enabledConfig({ providers }) }, false);
    const [first, second] = [provider(page).first(), provider(page).nth(1)];
    await expect(first).toContainText("无法确认 Key 状态");
    await expect(second).toContainText("Key 已保存");
    await expect(page.getByTestId("ai-config-error")).toHaveCount(0);
    await expect(password(page)).toHaveCount(0);
    await page.getByRole("switch", { name: "启用问答" }).click();
    await expect(page.getByRole("switch", { name: "启用问答" })).not.toBeChecked();
    await page.evaluate(() => {
      const w = window as unknown as { __agentHandlers: Record<string, (a: object) => unknown> };
      w.__agentHandlers.ai_key_clear!({ id: "p1" });
    });
    await first.getByRole("button", { name: "重新检查" }).click();
    await expect(first).toContainText("还没有 Key");
    await first.getByRole("button", { name: "移除 Example AI" }).click();
    await first.getByRole("button", { name: "确认移除" }).click();
    await expect(provider(page)).toHaveCount(1);
  });

  test("更改地址使 Key 失效时事先提示，保存后要求重新录入；删除 Key 需要二次点击", async ({ page }) => {
    await openAgentSettings(page, {}, false);
    await expect(provider(page)).toContainText("Key 已保存");
    await provider(page).getByRole("button", { name: "删除 Key", exact: true }).click();
    await expect(provider(page)).toContainText("Key 已保存");
    await provider(page).getByRole("button", { name: "编辑 Example AI" }).click();
    await expect(page.getByTestId("loses-key")).toHaveCount(0);
    await page.getByRole("textbox", { name: "接口地址" }).fill("http://example.com/v1");
    await expect(page.getByText("http 只能用于本机或局域网，其他地址请改用 https")).toBeVisible();
    await page.getByRole("textbox", { name: "接口地址" }).fill("https://new.example.com/v1");
    await expect(page.getByTestId("loses-key")).toBeVisible();
    await page.getByRole("button", { name: "保存", exact: true }).click();
    await expect(provider(page)).toContainText("原来的 Key 已删除，请重新录入");
    await expect(password(page)).toBeFocused();
  });

  test("两类自定义接口、切换与移除服务", async ({ page }) => {
    const h = await openAgentSettings(page, {}, false);
    await page.getByRole("button", { name: "添加服务" }).click();
    await page.getByRole("button", { name: "Anthropic 兼容接口" }).click();
    await page.getByRole("button", { name: "保存", exact: true }).click();
    await expect(page.getByRole("alert")).toContainText("请填写名称和模型");
    await page.getByRole("textbox", { name: "名称" }).fill("自建");
    await page.getByRole("textbox", { name: "接口地址" }).fill("http://localhost:8080/v1");
    await page.getByRole("textbox", { name: "模型" }).fill("local-1");
    await page.getByRole("button", { name: "保存", exact: true }).click();
    await expect(provider(page)).toHaveCount(2);
    expect((await h.ipc()).find((c) => c.command === "ai_provider_save")!.args).toMatchObject({ provider: { endpoint: "messages", name: "自建" } });
    // 本机服务可以不填 Key。
    await expect(provider(page).nth(1)).toContainText("可以不填");
    await page.getByRole("radio", { name: /自建/ }).click();
    await expect(provider(page).nth(1)).toHaveAttribute("data-active", "true");
    await provider(page).nth(1).getByRole("button", { name: "移除 自建" }).click();
    await provider(page).nth(1).getByRole("button", { name: "确认移除" }).click();
    await expect(provider(page)).toHaveCount(1);
  });

  for (const native of [false, true]) {
    test(`${native ? "macOS 设置窗口" : "主窗口"}：钥匙串不可用时说明原因，重新读取后恢复`, async ({ page }) => {
      await page.addInitScript(() => Object.assign(window, { __failures: { ai_config_get: "credential_unavailable" } }));
      if (native) await page.addInitScript(() => Object.assign(window, { chimeraMacWindow: "preferences", chimeraSection: "agent" }));
      await m.prepareAgent(page);
      await setup(page, { open: !native });
      if (!native) {
        await expect(page.getByTestId("network-status")).toHaveCount(0);
        await page.keyboard.press(`${MOD}+,`);
        await page.getByTestId("settings").getByRole("button", { name: "问答与隐私" }).click();
      }
      const note = page.getByTestId("ai-config-error");
      await expect(note).toContainText("系统钥匙串不可用");
      await note.getByRole("button", { name: "重新读取" }).click();
      await expect(note).toBeVisible();
      await page.evaluate(() => Object.assign(window, { __failures: {} }));
      await note.getByRole("button", { name: "重新读取" }).click();
      await expect(provider(page)).toContainText("Key 已保存");
      await expect(note).toHaveCount(0);
    });
  }

  test("清空历史对话", async ({ page }) => {
    await openAgentSettings(page, { conversations: [m.conversation("c1", "旧", [m.asked("q")])] }, false);
    await page.getByRole("button", { name: "全部删除", exact: true }).click();
    await page.getByRole("button", { name: "确认从 Chimera 中全部删除" }).click();
    await expect(page.getByText("已从 Chimera 中删除全部对话")).toBeVisible();
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "问答栏" }).click();
    await page.getByRole("button", { name: "历史对话" }).click();
    await expect(page.getByText("还没有对话。")).toBeVisible();
  });
});

test.describe("命令与快捷键", () => {
  test("命令面板打开问答设置，快捷键开始新对话", async ({ page }) => {
    await openPanel(page);
    await ask(page);
    await m.finish(page, { text: "好" });
    await expect(answer(page)).toBeVisible();
    await page.keyboard.press(`${MOD}+Alt+KeyN`);
    await expect(page.getByTestId("agent-answer")).toHaveCount(0);
    await expect(box(page)).toBeFocused();
    await page.keyboard.press(`${MOD}+k`);
    await page.getByRole("option", { name: "问答：服务与隐私设置" }).click();
    await expect(page.getByRole("switch", { name: "启用问答" })).toBeVisible();
  });
});

test.describe("手机", () => {
  test.use({ viewport: { width: 393, height: 852 } });

  test("整页问答：引用打开阅读页，可返回对话；离开后对话保留", async ({ page }) => {
    await m.prepareAgent(page);
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "问答", exact: true }).click();
    const screen = page.locator('[data-testid="phone-agent"][data-pos="top"]');
    await expect(screen).toBeVisible();
    await ask(page);
    await m.finish(page, m.citedAnswer);
    await answer(page).locator(".card").first().click();
    await expect(page.locator('[data-testid="phone-reader"][data-pos="top"]')).toBeVisible();
    await expect(h.frame().locator("h1")).toHaveText("Many shutters");
    await page.getByRole("button", { name: "返回对话" }).click();
    await expect(answer(page).locator(".card")).toHaveCount(2);
    await screen.getByRole("button", { name: "完成" }).click();
    await expect(screen).toHaveCount(0);
    await expect(page.getByRole("button", { name: "返回对话" })).toHaveCount(0);
  });

  test("界面元素不超出屏幕，触摸目标足够大", async ({ page }) => {
    await m.prepareAgent(page);
    await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "问答", exact: true }).click();
    await ask(page, "长".repeat(200));
    await m.finish(page, { ...m.citedAnswer, text: "x".repeat(400) + "\n\n" + m.citedAnswer.text });
    const log = page.getByTestId("agent-messages");
    expect(await log.evaluate((e) => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(0);
    for (const name of ["发送", "完成", "历史对话"]) {
      const b = (await page.getByRole("button", { name, exact: true }).boundingBox())!;
      expect(b.height).toBeGreaterThanOrEqual(36);
      expect(b.x + b.width).toBeLessThanOrEqual(393);
    }
  });
});

/** 真实运行时：不替换 runtime 分包，只在 IPC 层应答。验证按需加载与整条链路。 */
test.describe("真实运行时", () => {
  const EXACT = "brass shutter here, near the lamp";

  async function mockBackend(page: Page, turns: Turn[]) {
    const streams = turns.map((turn, i) => sse("chat", i, turn));
    await page.addInitScript(({ streams, book, exact }) => {
      const w = window as unknown as { __agentHandlers: Record<string, (a: Record<string, never>) => unknown>; __bodies: string[] };
      w.__bodies = [];
      let data = new Uint8Array();
      Object.assign(w.__agentHandlers, {
        agent_read: ({ request }: { request: { path: string } }) => ({ schema_version: 1, book, path: request.path, title: "Many shutters", section_path: ["Tests"], text: `The first brass shutter is in the cellar. Then a second ${exact}.`, offset: 0, total_chars: 90, next_offset: null }),
        agent_cite: ({ request }: { request: { path: string; exact: string } }) => {
          if (!exact.includes(request.exact)) throw { code: "not_found" };
          return { locator: { book, path: request.path, css: "body>p:nth-of-type(2)", quote: { exact: request.exact } }, title: "Many shutters", section_path: ["Tests", "Many shutters"] };
        },
        ai_fetch_start: ({ request }: { request: { body: string } }) => {
          data = new TextEncoder().encode(streams[w.__bodies.length]);
          w.__bodies.push(request.body);
          return { status: 200, headers: { "content-type": "text/event-stream" }, host: "api.example.com" };
        },
        ai_fetch_poll: () => {
          const chunk = data.slice(0, 900);
          data = data.slice(900);
          return { data: btoa(String.fromCharCode(...chunk)), done: data.length === 0 };
        },
        ai_fetch_cancel: () => null,
      });
    }, { streams, book: m.SIGNAL, exact: EXACT });
  }

  async function open(page: Page, turns: Turn[], confirmBeforeSend: boolean) {
    const scripts: string[] = [];
    page.on("request", (r) => r.resourceType() === "script" && scripts.push(new URL(r.url()).pathname));
    await m.prepareAgent(page, { config: m.enabledConfig({ confirmBeforeSend }) });
    await page.unroute("**/assets/runtime-*.js");
    await mockBackend(page, turns);
    await page.setViewportSize({ width: 1400, height: 820 });
    const h = await setup(page);
    await page.getByRole("button", { name: "问答栏" }).click();
    await expect(box(page)).toBeVisible();
    // 打开面板、输入文字都不加载 SDK。
    await box(page).fill("第二个快门在哪里？");
    expect(scripts.filter((s) => /\/(runtime|sdk|compat)-/.test(s))).toEqual([]);
    await page.getByRole("button", { name: "不附上当前页" }).click();
    await sendButton(page).click();
    return { h, scripts };
  }

  const target = { book: m.SIGNAL, path: "/many.htm" };
  const turns: Turn[] = [
    { ...search, args: { query: "brass shutter" } },
    { ...read, args: target },
    { name: "cite", args: { ...target, exact: EXACT } },
    "第二个快门在灯旁。[^1] 伪造[^9]",
  ];

  test("检索、阅读、核对引文到跳转；SDK 在首次提问时才加载", async ({ page }) => {
    const { h, scripts } = await open(page, turns, false);
    await expect(answer(page)).toHaveAttribute("data-status", "complete");
    expect(scripts.some((s) => s.includes("/runtime-"))).toBe(true);
    expect(scripts.some((s) => s.includes("/sdk-"))).toBe(true);
    await expect(answer(page).locator(".answer")).toContainText("第二个快门在灯旁。");
    await expect(answer(page).locator(".answer .cite-n")).toHaveCount(1);
    // 运行时给出的是内部路径，界面显示页面标题。
    await expect(answer(page).locator(".step", { hasText: "阅读" })).toContainText("Many shutters");
    await expect(page.getByTestId("agent-egress")).toContainText("已发往 api.example.com，含原文");
    await expect(page.getByTestId("agent-uncited")).toHaveCount(0);
    await answer(page).locator(".card").click();
    await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  });

  test("每轮新原文都先确认；拒绝后不再发出请求", async ({ page }) => {
    await open(page, turns, true);
    const dialog = page.getByTestId("agent-confirm");
    const send = dialog.getByRole("button", { name: "发送", exact: true });
    const bodies = () => page.evaluate(() => (window as unknown as { __bodies: string[] }).__bodies.length);
    await expect(dialog).toContainText("段原文");
    expect(await bodies()).toBe(1);
    await send.click();
    await expect(dialog).toContainText("The first brass shutter is in the cellar.");
    await expect(dialog).toContainText("之前已发送的");
    expect(await bodies()).toBe(2);
    await dialog.getByRole("button", { name: "不发送" }).click();
    await expect(answer(page)).toHaveAttribute("data-status", "declined");
    expect(await bodies()).toBe(2);
  });

  test("等待确认时停止，显示为已停止", async ({ page }) => {
    await open(page, turns, true);
    await expect(page.getByTestId("agent-confirm")).toBeVisible();
    await page.evaluate(() => (document.querySelector(".send.stop") as HTMLButtonElement).click());
    await expect(answer(page)).toHaveAttribute("data-status", "cancelled");
    await expect(page.getByTestId("agent-confirm")).toHaveCount(0);
  });
});
