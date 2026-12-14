import { expect, test, type Page } from "@playwright/test";
import { MOD, openToc, setup } from "./harness";

const frames = (page: Page) => page.locator('iframe[data-testid="content-frame"]');
const tokenOf = (src: string) => src.split("/")[4] ?? "";

test("同书新标签取得独立会话：凭证不复用，各自关闭", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon", [MOD]);
  await expect(page.getByRole("tab")).toHaveCount(2);
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  const srcs = await frames(page).evaluateAll((els) => els.map((e) => (e as HTMLIFrameElement).src));
  const tokens = srcs.map(tokenOf);
  expect(new Set(tokens).size).toBe(2);
  expect((await h.ipc()).filter((c) => c.command === "fork_session")).toHaveLength(1);
  // 先关第一个（来源）标签，第二个仍可正常导航
  await page.getByRole("tab", { name: /Signal Station/ }).getByRole("button", { name: /关闭标签/ }).click({ force: true });
  await expect(page.getByRole("tab")).toHaveCount(1);
  expect(h.revoked.has(tokens[0]!)).toBe(true);
  await openToc(page, "Signal Station", "Logbook");
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  // 已撤销的凭证不再提供内容
  await page.evaluate((src) => {
    const f = document.createElement("iframe");
    f.src = src;
    document.body.append(f);
  }, srcs[0]!);
  await expect.poll(() => h.served.some((r) => r.token === tokens[0] && r.status === 403)).toBe(true);
});

test("两个标签按另一种顺序关闭：后开的先关，来源标签不受影响", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon", [MOD]);
  await expect(page.getByRole("tab")).toHaveCount(2);
  const srcs = await frames(page).evaluateAll((els) => els.map((e) => (e as HTMLIFrameElement).src));
  await page.getByRole("tab", { name: /Beacon/ }).getByRole("button", { name: /关闭标签/ }).click({ force: true });
  await expect(page.getByRole("tab")).toHaveCount(1);
  expect(h.revoked.has(tokenOf(srcs[1]!))).toBe(true);
  expect(h.active.has(tokenOf(srcs[0]!))).toBe(true);
  await openToc(page, "Signal Station", "Logbook");
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  await page.getByRole("tab").getByRole("button", { name: /关闭标签/ }).click({ force: true });
  await expect(page.getByRole("heading", { name: "打开一本 CHM 开始阅读" })).toBeVisible();
  expect(h.active.size).toBe(0);
});

test("跨书结果返回较晚而用户已跳到别的页：不替换，目标会话被关闭", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await h.frame().locator("#slow").click();
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "resolve_open_book").length).toBe(1);
  await page.waitForTimeout(1200);
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(page.getByRole("tab")).toHaveCount(1);
  await expect(page.getByRole("button", { name: "切换书" })).toContainText("Signal Station");
  expect(h.active.size).toBe(1);
  expect((await h.ipc()).filter((c) => c.command === "close_session")).toHaveLength(1);
});

test("旧端口重放：离开页面时经旧端口发出的请求被忽略", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Evil page");
  await expect(page.getByRole("tab", { selected: true })).toContainText("EVIL-OK");
  await page.waitForTimeout(1200);
  await h.frame().locator("#go").click();
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await page.waitForTimeout(400);
  const calls = (await h.ipc()).map((c) => c.command);
  expect(calls).not.toContain("prepare_external_link");
  expect(calls).not.toContain("fork_session");
  await expect(page.getByRole("tab")).toHaveCount(1);
});

test("9000 项目录：键盘导航、当前行始终挂载、Tab 回到树后继续", async ({ page }) => {
  const h = await setup(page);
  await page.keyboard.press(`${MOD}+Shift+L`);
  await page.getByRole("button", { name: /^Big Contents/ }).click();
  await expect(page.getByRole("tab", { selected: true })).toContainText("Signal Station");
  await page.keyboard.press(`${MOD}+Shift+E`);
  const tree = page.getByRole("tree", { name: "目录" });
  await expect(page.getByPlaceholder("筛选目录（9000 项）")).toBeVisible();
  // 展开全部章节以得到 9000 行
  // 从最后一章往前展开，前面的章节一直在视口内
  for (let c = 9; c >= 0; c -= 1) await tree.getByRole("treeitem", { name: `Chapter ${c}`, exact: true }).locator(".tw").click();
  await tree.focus();
  const active = async () => {
    const id = await tree.getAttribute("aria-activedescendant");
    return id ? page.locator(`#${id}`).textContent() : null;
  };
  await page.keyboard.press("End");
  await expect.poll(active).toBe("Entry 9-898");
  await page.keyboard.press("Home");
  await expect.poll(active).toBe("Chapter 0");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect.poll(active).toBe("Entry 0-1");
  // 滚到远处，当前行仍挂载在 DOM 中
  await page.locator(".pbody").first().evaluate((el) => (el.scrollTop = el.scrollHeight / 2));
  await expect(page.locator(`#${await tree.getAttribute("aria-activedescendant")}`)).toHaveCount(1);
  // 焦点离开后 Tab 回来，键盘继续从当前行开始
  await page.getByPlaceholder("筛选目录（9000 项）").focus();
  await page.keyboard.press("Tab");
  await expect(tree).toBeFocused();
  await page.keyboard.press("ArrowDown");
  await expect.poll(active).toBe("Entry 0-2");
  await page.keyboard.press("Enter");
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  await page.keyboard.press("PageDown");
  await expect.poll(active).toBe("Entry 0-12");
});

test("中屏浮层：Esc 关闭并把焦点还给活动栏按钮", async ({ page }) => {
  await page.setViewportSize({ width: 760, height: 700 });
  await setup(page);
  const button = page.getByRole("button", { name: "搜索", exact: true });
  // 用键盘打开（WebKit 点击按钮不会让它获得焦点）
  await button.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("left-panel")).toHaveClass(/overlay/);
  await page.getByPlaceholder("搜索全文").fill("abc");
  // 输入框有内容时 Esc 先交给输入框
  await page.getByPlaceholder("搜索全文").fill("");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("left-panel")).toHaveCount(0);
  await expect(button).toBeFocused();
});

test("中屏鼠标打开索引：Esc 先清空筛选，再关闭浮层并恢复按钮焦点", async ({ page }) => {
  await page.setViewportSize({ width: 760, height: 700 });
  await setup(page);
  const button = page.getByRole("button", { name: "关键词", exact: true });
  await button.click();
  const panel = page.getByTestId("left-panel");
  const input = panel.getByRole("textbox");
  await input.fill("Beacon");
  await expect(input).toHaveCSS("outline-style", "none");
  await expect(panel.locator(".kw .m")).toHaveText("");
  await expect(panel.getByRole("listitem").getByRole("button", { name: "Beacon" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(input).toHaveValue("");
  await page.keyboard.press("Escape");
  await expect(panel).toHaveCount(0);
  await expect(button).toBeFocused();
});

test("书签面板的加号只添加：当前页已有书签时禁用", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await page.keyboard.press(`${MOD}+Shift+D`);
  const plus = page.getByRole("button", { name: "为当前页添加书签" });
  await expect(plus).toBeEnabled();
  await plus.click();
  await expect(page.locator("li.bm")).toHaveCount(1);
  await expect(plus).toBeDisabled();
  expect((await h.ipc()).filter((c) => c.command === "bookmark_remove")).toHaveLength(0);
});
