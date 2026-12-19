/**
 * 阅读功能（WP2.5）：历史与横滑、缩放、Aa 书页配色与重映射、目录同步、位置与标签恢复、页内查找、
 * 逐处命中、书签备注、ALink、v1 导入引导。书页是 A 层样本，经真实 bridge.js 握手。
 */
import { expect, test, type Page } from "@playwright/test";
import { presetSchemes, readingSchemes } from "../../src/design/schemes";
import { BOOKS, MOD, openToc, setup, type Harness } from "./harness";

const rgb = (hex: string) => {
  const n = parseInt(hex.slice(1), 16);
  return `rgb(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255})`;
};
const scrollY = (h: Harness) => h.frame().locator("body").evaluate(() => window.scrollY);
const backButton = (page: Page) => page.getByRole("button", { name: "后退", exact: true });
const forwardButton = (page: Page) => page.getByRole("button", { name: "前进", exact: true });

test("历史：同文档锚点与跨文档都入栈，后退回到离开时的位置，前进恢复", async ({ page }) => {
  const h = await setup(page);
  await expect(backButton(page)).toBeDisabled();
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await expect(backButton(page)).toBeEnabled();
  await h.frame().locator("#a2").click();
  await expect.poll(() => scrollY(h)).toBeGreaterThan(3000);
  await page.waitForTimeout(500);
  // 不滚动地点“Beacon page”链接：离开时的位置是 #second 处
  await h.frame().locator("#beacon").evaluate((el) => (el as HTMLElement).click());
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(forwardButton(page)).toBeDisabled();
  // 后退：回到 Links，位置是离开时的 #second 处（跨文档，按 Locator 定位）
  await backButton(page).click();
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await expect.poll(() => scrollY(h)).toBeGreaterThan(3000);
  // 再后退：同一文档的前一项（页首，reveal 不重新加载）
  const loads = (await h.ipc()).filter((c) => c.command === "resolve_page_target").length;
  await page.keyboard.press(`${MOD}+BracketLeft`);
  await expect.poll(() => scrollY(h)).toBeLessThan(200);
  await expect(h.frame().locator("h1")).toHaveText("Links");
  expect((await h.ipc()).filter((c) => c.command === "resolve_page_target").length).toBe(loads + 1);
  await page.keyboard.press("Alt+ArrowLeft");
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  await expect(backButton(page)).toBeDisabled();
  // 前进三次回到 Beacon
  await forwardButton(page).click();
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await expect.poll(() => scrollY(h)).toBeLessThan(200);
  await page.keyboard.press(`${MOD}+BracketRight`);
  await expect.poll(() => scrollY(h)).toBeGreaterThan(3000);
  await page.keyboard.press("Alt+ArrowRight");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(forwardButton(page)).toBeDisabled();
});

test("历史：同路径不同查询的页面分别入栈，前进时保留查询串和锚点", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  // 读 Playwright 已提交的导航地址，避免在旧文档销毁时执行脚本。最后还要验证新会话中的实际滚动。
  const queries = () => page.frames().filter((frame) => frame.url().includes("/links.htm")).map((frame) => new URL(frame.url()).search);
  const query = "?view=2&source=a%23b";
  const second = h.frame().locator("#second");
  await expect(h.frame().locator("body")).toHaveCSS("font-size", "17px");
  await h.frame().locator("#query").click();
  await expect.poll(queries).toEqual([query]);
  await expect(second).toBeInViewport();
  await backButton(page).click();
  await expect.poll(queries).toEqual([""]);
  await expect(h.frame().locator("#query")).toBeInViewport();
  await expect(h.frame().locator("body")).toHaveCSS("font-size", "17px");
  await forwardButton(page).click();
  await expect.poll(queries).toEqual([query]);
  await expect(second).toBeInViewport();
  await page.getByRole("button", { name: "更多", exact: true }).click();
  await page.getByRole("menuitem", { name: "在新标签中打开" }).click();
  await expect(page.getByRole("tab")).toHaveCount(2);
  await expect.poll(queries).toEqual([query, query]);
  await expect(second).toBeInViewport();
});

test("书页脚本自行切换同路径查询后，历史、快照和返回旧查询都使用实际文档", async ({ page }) => {
  // 模拟没有可拦截 navigate 事件的 WebView，脚本导航直接加载新文档。
  await page.addInitScript(() => {
    if (window !== window.top) window.navigation?.addEventListener("navigate", (event) => event.stopImmediatePropagation(), true);
  });
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  const queryLink = h.frame().locator("#query");
  await queryLink.click();
  await expect(h.frame().locator("#second")).toBeInViewport();
  const query = () => page.frames().find((f) => f.url().includes("/links.htm"))?.url().split("?")[1]?.split("#")[0];
  const resolves = async () => (await h.ipc()).filter((c) => c.command === "resolve_page_target").length;
  const before = await resolves();
  await h.frame().locator("body").evaluate(() => { location.search = "?view=3&source=x%23y"; });
  await expect.poll(query).toBe("view=3&source=x%23y");
  await expect(h.frame().locator("body")).toHaveCSS("font-size", "17px");
  expect(await resolves()).toBe(before);
  await expect.poll(() => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]?.tabs[0]?.query))
    .toBe("view=3&source=x%23y");
  await queryLink.click();
  await expect.poll(query).toBe("view=2&source=a%23b");
  await expect(h.frame().locator("#second")).toBeInViewport();
  await backButton(page).click();
  await expect.poll(query).toBe("view=3&source=x%23y");
});

test("重启后用新会话恢复原始查询串与页内位置", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  await h.frame().locator("#query").click();
  await expect(h.frame().locator("#second")).toBeInViewport();
  // 双缓冲切换期间同一路径的旧页可能还在，精确读取当前书页的地址。
  const frameUrl = () => h.frame().locator("body").evaluate(() => location.href);
  const before = await frameUrl();
  const query = "?view=2&source=a%23b";
  expect(new URL(before).search).toBe(query);
  await expect.poll(() => page.evaluate(() => {
    const settings = JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}");
    return settings["session.tabs"]?.tabs[0];
  })).toMatchObject({ query: query.slice(1), locator: { path: "/links.htm", progress: expect.any(Number) } });
  expect(await page.evaluate(() => sessionStorage.getItem("mock-settings"))).not.toContain("TOKEN");
  await page.reload();
  await expect(h.frame().locator("#second")).toBeVisible();
  const after = new URL(await frameUrl());
  expect(after.search).toBe(query);
  expect(after.pathname).not.toBe(new URL(before).pathname);
  await expect(h.frame().locator("#second")).toBeInViewport();
});

test("历史：每个标签独立；书页获得焦点时 ⌘[ 经 bridge 转发", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await openToc(page, "Signal Station", "Logbook", [MOD]);
  await expect(page.getByRole("tab")).toHaveCount(2);
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  // 新标签没有历史
  await expect(backButton(page)).toBeDisabled();
  await page.getByRole("tab", { name: /Beacon/ }).click();
  await expect(backButton(page)).toBeEnabled();
  // 焦点在书页里：按键经 bridge key 消息转发
  await h.frame().locator("h1").click();
  await page.keyboard.press(`${MOD}+BracketLeft`);
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
});

test("横滑：越过阈值才翻页，边缘箭头给出反馈；没有历史的方向不反馈", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  // h1 出现时新页可能仍在阅读区旁完成配色，等实际可交互再读取屏幕坐标。
  const current = page.locator('iframe[data-testid="content-frame"]:not([hidden])');
  await expect(current).toHaveCSS("opacity", "1");
  const box = (await current.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  // 前进方向没有历史：没有反馈
  for (let i = 0; i < 3; i += 1) await page.mouse.wheel(60, 0);
  await page.waitForTimeout(80);
  await expect(page.getByTestId("swipe-indicator")).toHaveCount(0);
  await page.waitForTimeout(300);
  // 后退方向小幅滑动：有反馈但不翻页
  await page.mouse.wheel(-40, 0);
  await expect(page.getByTestId("swipe-indicator")).toBeVisible();
  await expect(page.getByTestId("swipe-indicator")).toHaveAttribute("data-ready", "false");
  await page.waitForTimeout(400);
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  // 越过阈值：松手后退
  for (let i = 0; i < 4; i += 1) await page.mouse.wheel(-60, 0);
  await expect(page.getByTestId("swipe-indicator")).toHaveAttribute("data-ready", "true");
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  await expect(page.getByTestId("swipe-indicator")).toHaveCount(0);
});

test("缩放：⌘+ / ⌘- / ⌘0 写入书页主题，状态栏显示比例并持久化", async ({ page }) => {
  const h = await setup(page);
  const font = () => h.frame().locator("body").evaluate((el) => parseFloat(getComputedStyle(el).fontSize));
  await expect(page.getByTestId("zoom-status")).toHaveText("缩放 100%");
  await page.keyboard.press(`${MOD}+Equal`);
  await expect(page.getByTestId("zoom-status")).toHaveText("缩放 110%");
  await expect.poll(font).toBeCloseTo(18.7);
  await expect.poll(() => h.frame().locator("html").evaluate((el) => getComputedStyle(el).zoom)).toBe("1");
  await page.keyboard.press(`${MOD}+Minus`);
  await page.keyboard.press(`${MOD}+Minus`);
  await expect(page.getByTestId("zoom-status")).toHaveText("缩放 90%");
  await expect.poll(font).toBeCloseTo(15.3);
  const savedZoom = async () => (await h.ipc()).filter((c) => c.command === "settings_merge" && JSON.stringify(c.args).includes('"reading.zoom"'));
  await expect.poll(async () => JSON.stringify(await savedZoom())).toContain('"reading.zoom":90');
  // 书页获得焦点时同样可用（bridge 转发）
  await h.frame().locator("h1").click();
  await page.keyboard.press(`${MOD}+Digit0`);
  await expect(page.getByTestId("zoom-status")).toHaveText("缩放 100%");
  await expect.poll(font).toBe(17);
  await page.keyboard.press(`${MOD}+Equal`);
  await expect(page.getByTestId("zoom-status")).toHaveText("缩放 110%");
  // 新页面加载后仍按当前比例
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect.poll(font).toBeCloseTo(18.7);
  await expect.poll(() => h.frame().locator("html").evaluate((el) => getComputedStyle(el).zoom)).toBe("1");
  expect(JSON.stringify(await savedZoom())).not.toContain('"reading.zoom":110');
  await page.reload();
  await expect(page.getByTestId("zoom-status")).toHaveText("缩放 90%");
});

test("Aa：书页配色、排版即时生效，颜色重映射按方案开关；iframe 底色跟随书页", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Colors");
  await expect(h.frame().locator("h1")).toHaveText("Colors");
  const color = (sel: string, prop: "color" | "backgroundColor") => h.frame().locator(sel).evaluate((el, p) => getComputedStyle(el)[p as "color"], prop);
  const frameBg = () => page.locator('iframe[data-testid="content-frame"]:not([hidden])').evaluate((el) => getComputedStyle(el).backgroundColor);
  await page.getByRole("button", { name: "字号与主题" }).click();
  const pop = page.getByTestId("reading-popover");
  await expect(pop).toBeVisible();
  // 米黄：纸色非白，需要重映射：显式黑字 → 墨色，白底单元格 → 纸色
  await pop.getByRole("button", { name: /米黄/ }).click();
  const sepia = readingSchemes.sepia.page;
  await expect.poll(() => color("html", "backgroundColor")).toBe(rgb(sepia.paper));
  await expect.poll(() => color("#black", "color")).toBe(rgb(sepia.ink));
  await expect.poll(() => color("#white", "backgroundColor")).toBe(rgb(sepia.paper));
  await expect.poll(frameBg).toBe(rgb(sepia.paper));
  // 白纸：与书原色一致，remap 为 null，撤销重映射
  await pop.getByRole("button", { name: /白纸/ }).click();
  await expect.poll(() => color("#black", "color")).toBe("rgb(0, 0, 0)");
  await expect.poll(() => color("html", "backgroundColor")).toBe(rgb(readingSchemes.paper.page.paper));
  // 墨黑：深色重映射，彩色单元格压暗而不是保持原色
  await pop.getByRole("button", { name: /墨黑/ }).click();
  await expect.poll(() => color("#black", "color")).toBe(rgb(readingSchemes.black.page.ink));
  await expect.poll(() => color("#tinted", "backgroundColor")).not.toBe("rgb(255, 204, 0)");
  // 书的原样：不注入颜色，iframe 底色为白纸
  await pop.getByRole("button", { name: /原样/ }).click();
  await expect.poll(() => color("#black", "color")).toBe("rgb(0, 0, 0)");
  await expect.poll(frameBg).toBe("rgb(255, 255, 255)");
  // 字号、行宽、优化排版
  await pop.getByRole("slider", { name: "正文字号" }).fill("22");
  await expect.poll(() => h.frame().locator("body").evaluate((el) => getComputedStyle(el).fontSize)).toBe("22px");
  await pop.getByRole("group", { name: "行宽" }).getByRole("button", { name: "窄" }).click();
  await expect.poll(() => h.frame().locator("body").evaluate((el) => getComputedStyle(el).maxWidth)).toBe(`${22 * 32}px`);
  await pop.getByRole("switch", { name: "优化排版" }).click();
  await expect.poll(() => h.frame().locator("body").evaluate((el) => getComputedStyle(el).maxWidth)).toBe("none");
  // Esc 关闭，焦点回到 Aa 按钮
  await page.keyboard.press("Escape");
  await expect(pop).toHaveCount(0);
  await expect(page.getByRole("button", { name: "字号与主题" })).toBeFocused();
  // “界面配色方案 ›”打开设置的外观页
  await page.getByRole("button", { name: "字号与主题" }).click();
  await pop.getByRole("button", { name: /界面配色方案/ }).click();
  await expect(page.getByRole("heading", { name: "外观" })).toBeVisible();
});

test("目录同步：书页内链接跳页后目录展开并高亮当前页；关闭自动定位时只高亮", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  const tree = page.getByRole("tree", { name: "目录" });
  const station = tree.getByRole("treeitem", { name: "Signal Station", exact: true });
  await expect(station).toHaveAttribute("aria-expanded", "false");
  await h.frame().locator("#beacon").click();
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(station).toHaveAttribute("aria-expanded", "true");
  await expect(tree.getByRole("treeitem", { name: "Beacon", exact: true })).toHaveAttribute("aria-selected", "true");
  // 关闭自动定位：只高亮，不展开
  await station.locator(".tw").click();
  await expect(station).toHaveAttribute("aria-expanded", "false");
  await page.keyboard.press(`${MOD}+Comma`);
  await page.getByRole("switch", { name: "目录自动定位" }).click();
  await page.keyboard.press("Escape");
  await page.keyboard.press(`${MOD}+BracketLeft`);
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await page.keyboard.press(`${MOD}+BracketRight`);
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(station).toHaveAttribute("aria-expanded", "false");
});

test("短页无需滚动也能更新书库的继续阅读位置", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect.poll(async () => {
    const call = (await h.ipc()).filter((item) => item.command === "position_set").at(-1);
    return (call?.args as { locator: { path: string } } | undefined)?.locator.path;
  }).toBe("/beacon.htm");
});

test("位置恢复：重启后恢复标签与段落；关闭再从书库打开回到同一段", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Many shutters");
  await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  await openToc(page, "Signal Station", "Logbook", [MOD]);
  await expect(page.getByRole("tab")).toHaveCount(2);
  await page.getByRole("tab", { name: /Many shutters/ }).click();
  await h.frame().locator("p").nth(2).scrollIntoViewIfNeeded();
  await expect.poll(() => scrollY(h)).toBeGreaterThan(2500);
  await expect.poll(async () => (await h.ipc()).some((c) => c.command === "position_set" && JSON.stringify(c.args).includes("many.htm"))).toBe(true);
  // 标签快照带上阅读位置（Locator，含结构路径与偏移）
  await expect.poll(async () => (await h.ipc()).some((c) => c.command === "settings_merge" && /"session\.tabs".*many\.htm","css":"[^"]+","progress":0\.[1-9]/.test(JSON.stringify(c.args)))).toBe(true);
  // 模拟重启：重新加载主界面
  await page.reload();
  await expect(page.getByRole("tab")).toHaveCount(2);
  await expect(page.getByRole("tab", { selected: true })).toContainText("Many shutters");
  await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  await expect.poll(() => scrollY(h)).toBeGreaterThan(2500);
  // 恢复的会话凭证全部是新的
  const opens = (await h.ipc()).filter((c) => c.command === "open_book");
  expect(opens).toHaveLength(2);
  for (const call of opens) expect(call.args).toMatchObject({ expectedBook: BOOKS[0]!.id });
  // 关闭再从书库打开：position_get → open_book 带位置
  await page.getByRole("tab", { name: /Logbook/ }).getByRole("button", { name: /关闭标签/ }).click({ force: true });
  await page.getByRole("tab", { name: /Many shutters/ }).getByRole("button", { name: /关闭标签/ }).click({ force: true });
  await expect(page.getByRole("tab")).toHaveCount(0);
  await page.keyboard.press(`${MOD}+Shift+L`);
  await page.getByRole("button", { name: /^Signal Station signal\.chm/ }).click();
  await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  await expect.poll(() => scrollY(h)).toBeGreaterThan(2500);
  const last = (await h.ipc()).filter((c) => c.command === "open_book").pop()!.args as { locator?: { path: string } };
  expect(last).toMatchObject({ expectedBook: BOOKS[0]!.id, locator: { path: "/many.htm" } });
});

test("页内查找：计数、上一个 / 下一个、Esc 关闭并清除高亮；换页后重新查找", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Many shutters");
  await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  await page.keyboard.press(`${MOD}+KeyF`);
  const input = page.getByPlaceholder("在本页中查找");
  await expect(input).toBeFocused();
  await input.fill("brass shutter");
  const count = page.getByTestId("find-count");
  await expect(count).toHaveText("1 / 3");
  await expect(h.frame().locator("mark[data-chimera-hit]")).toHaveCount(3);
  await page.keyboard.press("Enter");
  await expect(count).toHaveText("2 / 3");
  await expect(h.frame().locator('mark[data-chimera-hit="current"]')).toContainText("brass shutter");
  await expect(h.frame().locator("p", { has: h.frame().locator('mark[data-chimera-hit="current"]') })).toContainText("second");
  await page.keyboard.press("Enter");
  await page.keyboard.press("Enter");
  await expect(count).toHaveText("1 / 3");
  await page.keyboard.press("Shift+Enter");
  await expect(count).toHaveText("3 / 3");
  await page.getByRole("button", { name: "上一个（Shift+Enter）" }).click();
  await expect(count).toHaveText("2 / 3");
  // ⌘G 下一个
  await page.keyboard.press(`${MOD}+KeyG`);
  await expect(count).toHaveText("3 / 3");
  await input.fill("nothing-here");
  await expect(count).toHaveText("无结果");
  await input.fill("brass");
  await expect(count).toHaveText("1 / 3");
  // 换页：查找条仍打开，在新页上重新查找
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(count).toHaveText("1 / 1");
  await input.focus();
  await page.keyboard.press("Escape");
  await expect(page.getByPlaceholder("在本页中查找")).toHaveCount(0);
  await expect(h.frame().locator("mark[data-chimera-hit]")).toHaveCount(0);
});

test("原标签跨书后清空查找，重新打开时没有旧书查询", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  await page.keyboard.press(`${MOD}+KeyF`);
  const input = page.getByPlaceholder("在本页中查找");
  await input.fill("Beacon");
  await expect(page.getByTestId("find-count")).toHaveText("1 / 1");
  await h.frame().locator("#cross").click();
  await expect(h.frame().locator("#after-image")).toBeVisible();
  await expect(page.getByRole("tab")).toHaveCount(1);
  await expect(input).toHaveCount(0);
  await page.keyboard.press(`${MOD}+KeyF`);
  await expect(input).toHaveValue("");
});

test("页内查找保留查询词，跨页搜索定位优先，主动查找时再滚动", async ({ page }) => {
  const h = await setup(page);
  await page.keyboard.press(`${MOD}+KeyF`);
  const find = page.getByPlaceholder("在本页中查找");
  await find.fill("brass shutter");
  await page.getByRole("button", { name: "搜索", exact: true }).click();
  await page.getByPlaceholder("搜索全文").fill("brass shutter");
  await page.getByRole("button", { name: "Many shutters 第 3 处命中" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  await expect(h.frame().locator("p").nth(2)).toBeInViewport();
  await expect(h.frame().locator("p").nth(2).locator("[data-chimera-flash]")).toHaveCount(1);
  await expect(find).toHaveValue("brass shutter");
  await find.press("Enter");
  await expect(page.getByTestId("find-count")).toHaveText("1 / 3");
  await expect(h.frame().locator("p").first()).toBeInViewport();
});

test("搜索：每一处命中可单独点击定位（C10），其余处数有提示", async ({ page }) => {
  const h = await setup(page);
  await page.getByRole("button", { name: "搜索", exact: true }).click();
  await page.getByPlaceholder("搜索全文").fill("brass shutter");
  await expect(page.getByRole("button", { name: "Many shutters 第 3 处命中" })).toBeVisible();
  await expect(page.getByText("其余 1 处未列出")).toBeVisible();
  await page.getByRole("button", { name: "Many shutters 第 3 处命中" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  const flashed = h.frame().locator("[data-chimera-flash]");
  await expect(flashed).toHaveCount(1);
  await expect(h.frame().locator("p", { has: flashed })).toContainText("third brass shutter");
  await expect(page.getByRole("button", { name: "Many shutters 第 3 处命中" })).toHaveAttribute("aria-current", "true");
  // 同一页的另一处：同文档 reveal，不重新加载
  const loads = (await h.ipc()).length;
  await page.getByRole("button", { name: "Many shutters 第 1 处命中" }).click();
  await expect(h.frame().locator("p", { has: h.frame().locator("[data-chimera-flash]") })).toContainText("first brass shutter");
  expect((await h.ipc()).slice(loads).filter((c) => c.command === "resolve_page_target")).toHaveLength(1);
});

test("书签备注：bookmark_update 保存，重启后仍在；旧设置键中的备注迁移", async ({ page }) => {
  const h = await setup(page, { settings: { "bookmarks.notes": { "100": "旧备注" }, "toc.expanded": { ["1".repeat(64)]: [3] } } });
  // 旧的目录展开状态已迁移到 toc_expansion
  await expect.poll(async () => (await h.ipc()).some((c) => c.command === "toc_expansion_set" && JSON.stringify(c.args).includes("[3]"))).toBe(true);
  await expect.poll(async () => (await h.ipc()).some((c) => c.command === "settings_merge" && JSON.stringify(c.args).includes('"toc.expanded":null'))).toBe(true);
  await openToc(page, "Signal Station", "Logbook");
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  await page.keyboard.press(`${MOD}+KeyD`);
  await page.keyboard.press(`${MOD}+Shift+D`);
  const item = page.locator("li.bm").filter({ hasText: "Logbook" });
  await expect(item).toHaveCount(1);
  await item.hover();
  await item.getByRole("button", { name: "编辑备注" }).click();
  await page.getByRole("textbox", { name: "编辑备注" }).fill("黎明时的地平线");
  await page.keyboard.press("Enter");
  await expect(item).toContainText("黎明时的地平线");
  // 迁移时书签 100 还不存在（not_found）：旧备注被丢弃，不会写到之后新建的书签上
  const updates = (await h.ipc()).filter((c) => c.command === "bookmark_update").map((c) => c.args);
  expect(updates).toEqual([{ id: 100, patch: { note: "旧备注" } }, { id: 100, patch: { note: "黎明时的地平线" } }]);
  expect((await h.ipc()).some((c) => c.command === "settings_merge" && JSON.stringify(c.args).includes("黎明"))).toBe(false);
  await page.reload();
  await expect(page.getByRole("tab")).toHaveCount(1);
  await page.keyboard.press(`${MOD}+Shift+D`);
  await expect(page.locator("li.bm").filter({ hasText: "Logbook" })).toContainText("黎明时的地平线");
  // 清空备注 → note: null
  const again = page.locator("li.bm").filter({ hasText: "Logbook" });
  await again.hover();
  await again.getByRole("button", { name: "编辑备注" }).click();
  await page.getByRole("textbox", { name: "编辑备注" }).fill("");
  await page.keyboard.press("Enter");
  await expect(again).not.toContainText("黎明时的地平线");
  expect((await h.ipc()).filter((c) => c.command === "bookmark_update").pop()?.args).toEqual({ id: 100, patch: { note: null } });
});

test("ALink：有关联主题数据时用 alink_lookup，不可用时退回关键词索引", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await h.frame().locator("#alink").click();
  const dialog = page.getByRole("dialog", { name: "相关主题" });
  await expect(dialog).toBeVisible();
  // 结果按条目身份去重
  await expect(dialog.getByRole("button", { name: /Logbook entries/ })).toHaveCount(1);
  expect((await h.ipc()).find((c) => c.command === "alink_lookup")?.args).toEqual({ book: "1".repeat(64), keywords: ["Signals"] });
  expect((await h.ipc()).some((c) => c.command === "book_index")).toBe(false);
  await dialog.getByRole("button", { name: /Logbook entries/ }).click();
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  await page.keyboard.press(`${MOD}+BracketLeft`);
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await h.frame().locator("#alink-none").click();
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button")).toHaveCount(3); // 两个目标 + 关闭
  expect((await h.ipc()).some((c) => c.command === "book_index")).toBe(true);
});

/** 让 isMac() 为真：v1 只有 macOS 版，首次启动引导只在 macOS 出现。 */
async function pretendMac(page: Page) {
  await page.addInitScript(() => {
    Object.defineProperty(Navigator.prototype, "platform", { get: () => "MacIntel" });
    Object.defineProperty(Navigator.prototype, "userAgentData", { get: () => undefined });
  });
}

test("同名页面的书籍首页切换，读取新书位置失败也不显示旧书的继续阅读", async ({ page }) => {
  const first = BOOKS[0]!;
  await page.addInitScript((book) => {
    sessionStorage.setItem("mock-positions", JSON.stringify({ [book]: { book, path: "/index.htm", quote: { exact: "First book only" } } }));
  }, first.id);
  const tabs = BOOKS.slice(0, 2).map(({ id, file }) => ({ book: id, file, kind: "home", locator: null }));
  const h = await setup(page, { open: false, settings: { "session.tabs": { active: 0, tabs } } });
  await expect(page.locator("button.resume")).toBeVisible();
  await page.evaluate(() => { Object.assign(window, { __failures: { position_get: "storage" } }); });
  await page.getByRole("tab", { name: /Anchors/ }).click();
  await expect(page.getByRole("heading", { name: "Anchors" })).toBeVisible();
  await expect(page.locator("button.resume")).toHaveCount(0);
  await page.getByRole("button", { name: "打开首页" }).click();
  await expect(h.frame().locator("body")).toBeVisible();
  expect((await h.ipc()).some((c) => c.command === "resolve_page_target")).toBe(false);
});

test("当前页已收藏，手动导入 v1 后按钮仍显示移除书签", async ({ page }) => {
  await pretendMac(page);
  const h = await setup(page, { v1: "ok" });
  await page.getByRole("button", { name: "添加书签", exact: true }).click();
  const remove = page.getByRole("button", { name: "移除书签", exact: true });
  await expect(remove).toBeVisible();
  await page.getByRole("button", { name: "设置", exact: true }).click();
  await page.getByRole("button", { name: "导入…" }).click();
  const dialog = page.getByTestId("v1-import");
  await dialog.getByRole("button", { name: "导入", exact: true }).click();
  await expect(page.getByTestId("v1-import-report")).toBeVisible();
  await dialog.getByRole("button", { name: "关闭" }).last().click();
  await page.keyboard.press("Escape");
  await expect(remove).toBeEnabled();
  expect((await h.ipc()).some((c) => c.command === "bookmark_remove")).toBe(false);
});

test("v1 导入引导：首次启动询问，确认后导入并显示结果；之后不再询问", async ({ page }) => {
  await pretendMac(page);
  const h = await setup(page, { open: false, emptyLibrary: true, v1: "ok" });
  const dialog = page.getByTestId("v1-import");
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText("书签");
  await expect(dialog).toContainText("阅读位置");
  await dialog.getByRole("button", { name: "导入", exact: true }).click();
  await expect(page.getByTestId("v1-import-report")).toContainText("2 本书");
  await expect(page.getByTestId("v1-import-report")).toContainText("5 个书签");
  await expect(page.getByTestId("v1-import-report")).toContainText("3 个阅读位置");
  await expect(dialog).toContainText("1 项没有导入");
  expect((await h.ipc()).filter((c) => c.command === "import_v1")).toHaveLength(1);
  await dialog.getByRole("button", { name: "关闭" }).last().click();
  await expect(dialog).toHaveCount(0);
  await expect.poll(async () => (await h.ipc()).some((c) => c.command === "settings_merge" && JSON.stringify(c.args).includes('"onboarding.v1Import":"done"'))).toBe(true);
  await page.reload();
  await expect(page.getByRole("heading", { name: "打开一本 CHM 开始阅读" })).toBeVisible();
  await page.waitForTimeout(300);
  await expect(dialog).toHaveCount(0);
});

test("v1 导入引导：暂不导入后可在设置中再次打开；没有 v1 数据时说明", async ({ page }) => {
  await pretendMac(page);
  const h = await setup(page, { open: false, emptyLibrary: true, v1: "missing" });
  const dialog = page.getByTestId("v1-import");
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "暂不导入" }).click();
  await expect(dialog).toHaveCount(0);
  expect((await h.ipc()).some((c) => c.command === "import_v1")).toBe(false);
  // pretendMac 固定了浏览器平台，Linux runner 上也应使用 macOS 快捷键。
  await page.keyboard.press("Meta+Comma");
  await page.getByRole("button", { name: "导入…" }).click();
  await expect(dialog).toBeVisible();
  await dialog.getByRole("button", { name: "导入", exact: true }).click();
  await expect(dialog).toContainText("没有找到 Chimera v1 的数据");
});

test("慢页后退时保留不可交互的旧页，前进可中断尚未完成的切换", async ({ page }) => {
  const h = await setup(page, { settings: { "reading.pageScheme": "black" } });
  await openToc(page, "Signal Station", "Beacon");
  const active = page.locator('iframe[data-testid="content-frame"]');
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(active).toHaveCSS("opacity", "1");
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  await page.route("**/index.htm", async (route) => {
    await gate;
    await route.fallback();
  });
  try {
    await backButton(page).click();
    const previous = page.locator(".doc iframe:not([data-testid])");
    await expect(previous).toHaveCount(1);
    await expect(previous).toHaveCSS("opacity", "1");
    await expect(previous).toHaveAttribute("inert", "");
    await expect(active).toHaveCSS("opacity", "0");
    await forwardButton(page).click();
    await expect(active).toHaveCSS("opacity", "1");
    await expect(h.frame().locator("h1")).toHaveText("Beacon");
  } finally {
    release();
  }
  await expect(page.locator(".doc iframe")).toHaveCount(1);
});

// 只控制主界面本次换页的两个兜底期限。书页的分批配色、消息传递和两层 rAF 都走真实时钟。
function watchColorPresentation() {
  const { setTimeout, clearTimeout } = window;
  const pending = new Map<number, { delay: number; run: () => void }>();
  let nextId = 0, loaded = false;
  Object.assign(window, {
    setTimeout(handler: TimerHandler, delay?: number, ...args: unknown[]) {
      if (typeof handler !== "function" || (delay !== 350 && delay !== 3000)) return setTimeout(handler, delay, ...args);
      if (delay === 350) loaded = true;
      // 原生定时器编号为正数。
      pending.set(--nextId, { delay, run: () => handler(...args) });
      return nextId;
    },
    clearTimeout(id: number) {
      if (!pending.delete(id)) clearTimeout(id);
    },
  });

  // 在宿主收到消息时记录，避免只凭书页已发出错误回执就检查显示状态。
  const received = { position: false, wrongId: false, applied: false };
  const post = MessagePort.prototype.postMessage;
  MessagePort.prototype.postMessage = function (message, ...args: unknown[]) {
    if (message?.type === "theme") {
      MessagePort.prototype.postMessage = post;
      const { requestId } = message.payload;
      this.addEventListener("message", ({ data }) => {
        if (data.type === "position") received.position = true;
        if (data.type === "themeApplied") {
          if (data.payload.requestId === requestId + 1) received.wrongId = true;
          if (data.payload.requestId === requestId) received.applied = true;
        }
      });
    }
    Reflect.apply(post, this, [message, ...args]);
  };
  return {
    received,
    advanceToLoadDeadline() {
      for (const [id, timer] of pending) {
        if (timer.delay !== 350) continue;
        pending.delete(id);
        timer.run();
      }
      return { loaded, remaining: [...pending.values()].map(timer => timer.delay) };
    },
    restore() {
      Object.assign(window, { setTimeout, clearTimeout });
      return { applied: received.applied, pending: pending.size };
    },
  };
}

test("深色大表格等待首轮配色再显示，历史往返复用原文档且旧端口失效", async ({ page }) => {
  await page.addInitScript(() => {
    if (!location.pathname.endsWith("/colors.htm")) return;
    const post = MessagePort.prototype.postMessage;
    let hold = true;
    MessagePort.prototype.postMessage = function (message, ...args: unknown[]) {
      if (hold && message.type === "themeApplied") {
        post.call(this, { type: "themeApplied", payload: { large: true, requestId: message.payload.requestId + 1 } });
        Object.assign(window, { releaseColors: () => {
          hold = false;
          post.call(this, message);
        } });
        return;
      }
      Reflect.apply(post, this, [message, ...args]);
    };
    document.addEventListener("DOMContentLoaded", () => {
      document.querySelector("table")!.insertAdjacentHTML("beforeend", '<tr><td bgcolor="white">cell</td></tr>'.repeat(1200));
    });
  });
  const h = await setup(page, { settings: { "appearance.mode": "dark", "reading.pageScheme": "black", "reading.zoom": 140 } });
  const current = page.locator('iframe[data-testid="content-frame"]');
  await expect(current).toHaveCSS("opacity", "1");
  const presentation = await page.evaluateHandle(watchColorPresentation);
  await openToc(page, "Tests", "Colors");
  await expect(h.frame().locator("h1")).toHaveText("Colors");
  const table = page.frames().find((f) => f.url().endsWith("/colors.htm"))!;
  // 待显示 iframe（data-staged，left: 100%）在视口外会被 Chromium 暂停 rAF，不能用默认 raf 轮询。
  await table.waitForFunction(() => "releaseColors" in window, undefined, { polling: 50 });
  await expect.poll(() => presentation.evaluate(p => p.received)).toEqual({ position: true, wrongId: true, applied: false });
  // 越过 load 的 350ms 期限，但不推进握手后的 3s 异常兜底。
  expect(await presentation.evaluate(p => p.advanceToLoadDeadline())).toEqual({ loaded: true, remaining: [3000] });
  await expect(current).toHaveCSS("opacity", "0");
  await expect(current).toHaveAttribute("aria-hidden", "true");
  await expect(page.locator(".doc iframe:not([data-testid])")).toHaveCSS("opacity", "1");
  await table.evaluate(() => (window as unknown as { releaseColors(): void }).releaseColors());
  await expect(current).toHaveCSS("opacity", "1");
  expect(await presentation.evaluate(p => p.restore())).toEqual({ applied: true, pending: 0 });
  await presentation.dispose();
  await expect(table.locator("td").last()).toHaveCSS("background-color", "rgb(0, 0, 0)");
  await table.evaluate(() => window.scrollTo(0, 1000));
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(current).toHaveCSS("opacity", "1");
  await expect(page.locator(".doc iframe:not([data-testid])")).toHaveAttribute("inert", "");
  const count = () => h.served.filter((x) => x.path === "/colors.htm").length;
  const requests = async () => (await h.ipc()).filter((x) => x.command === "resolve_page_target").length;
  const before = await requests();
  await table.evaluate(() => {
    const link = document.createElement("a");
    link.href = "index.htm";
    document.body.append(link);
    link.click();
  });
  await backButton(page).click();
  await expect(h.frame().locator("h1")).toHaveText("Colors");
  await expect(current).toHaveCSS("opacity", "1");
  expect(await requests()).toBe(before + 1);
  expect(count()).toBe(1);
  expect(await table.evaluate(() => window.scrollY)).toBeGreaterThan(900);
  await forwardButton(page).click();
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(current).toHaveCSS("opacity", "1");
  await table.evaluate(() => location.reload());
  await expect(page.locator(".doc iframe")).toHaveCount(1);
});

test("横滑达到阈值后不等待惯性结束，下一页收到残余滚轮也不再后退", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await openToc(page, "Signal Station", "Logbook");
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  const current = page.locator('iframe[data-testid="content-frame"]');
  await expect(current).toHaveCSS("opacity", "1");
  // 连续产生滚轮事件。若仍等 150ms 静止计时器，这个手势将一直无法触发。
  await h.frame().locator("body").evaluate(() => {
    setInterval(() => document.body.dispatchEvent(new WheelEvent("wheel", { deltaX: -50, bubbles: true })), 16);
  });
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await h.frame().locator("body").evaluate(() => {
    for (let i = 0; i < 8; i++) document.body.dispatchEvent(new WheelEvent("wheel", { deltaX: -45, bubbles: true }));
  });
  await page.waitForTimeout(350);
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
});

test("带锚点的大页重连超时后使用新 iframe 加载，保留定位和通信", async ({ page }) => {
  await page.addInitScript(() => {
    if (!location.pathname.endsWith("/links.htm") || !location.search) return;
    window.addEventListener("message", (e) => {
      if (e.data?.resumeOf) e.stopImmediatePropagation();
    }, true);
    document.addEventListener("DOMContentLoaded", () => {
      document.body.insertAdjacentHTML("beforeend", "<span>item</span>".repeat(600));
    });
  });
  const h = await setup(page);
  const current = page.locator('iframe[data-testid="content-frame"]');
  await openToc(page, "Tests", "Links");
  await h.frame().locator("#query").click();
  await expect(h.frame().locator("#second")).toBeInViewport();
  await expect(current).toHaveCSS("opacity", "1");
  const original = page.frames().find((f) => f.url().includes("/links.htm?"))!;
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(current).toHaveCSS("opacity", "1");
  expect(original.isDetached()).toBe(false);
  await backButton(page).click();
  await expect.poll(() => original.isDetached()).toBe(true);
  await expect(current).toHaveCSS("opacity", "1");
  await expect(h.frame().locator("#second")).toBeInViewport();
  await h.frame().locator("#beacon").click();
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
});

test("目录和关键词导航保留重复参数、空查询与锚点，回退时同步对应节点", async ({ page }) => {
  const path = "/links.htm";
  const query = "view=2&src=a%23b&src=c+d";
  const toc = [
    { title: "Plain", path, fragment: "second" },
    { title: "Variant", path, query, fragment: "second" },
    { title: "Empty query", path, query: "", fragment: "second" },
  ];
  const h = await setup(page, { metadata: { toc, index: [toc[1]!, toc[2]!] } });
  const row = (name: string) => page.getByRole("treeitem", { name, exact: true });
  const address = async () => h.frame().locator("body").evaluate(() => location.href.split("links.htm")[1]);
  await row("Variant").click();
  await expect(row("Variant")).toHaveAttribute("aria-selected", "true");
  await expect.poll(address).toBe("?" + query + "#second");
  await expect(h.frame().locator("#second")).toBeInViewport();
  await row("Empty query").click();
  await expect(row("Empty query")).toHaveAttribute("aria-selected", "true");
  await expect.poll(address).toBe("?#second");
  await backButton(page).click();
  await expect(row("Variant")).toHaveAttribute("aria-selected", "true");
  await expect.poll(address).toBe("?" + query + "#second");
  await page.getByRole("button", { name: "关键词", exact: true }).click();
  const keywords = page.getByRole("list", { name: "关键词" });
  await expect(keywords.getByRole("button", { name: "Variant" })).toHaveAttribute("aria-current", "true");
  await keywords.getByRole("button", { name: "Empty query" }).click({ modifiers: [MOD] });
  await expect(page.getByRole("tab")).toHaveCount(2);
  await expect.poll(address).toBe("?#second");
  await expect(h.frame().locator("#second")).toBeInViewport();
});

for (const navigation of ["按钮", "快捷键", "触控板"] as const) {
  test(`浏览第二个标签后切回第一个，${navigation}前进后退后首次滚动无需单击`, async ({ page }) => {
    // 同时覆盖重新加载、复杂文档复用和同一会话中未显示的备用帧。
    await page.addInitScript(() => {
      if (window !== window.top && location.pathname.endsWith("/many.htm")) {
        document.addEventListener("DOMContentLoaded", () => document.body.insertAdjacentHTML("beforeend", "<p>row</p>".repeat(600)));
      }
    });
    const h = await setup(page);
    const current = page.locator('iframe[data-testid="content-frame"]:not([hidden])');
    const ready = async (title: string) => {
      await expect(h.frame().locator("h1")).toHaveText(title);
      await expect(current).toHaveCSS("opacity", "1");
    };
    const hoverPage = async () => {
      const bounds = (await current.boundingBox())!;
      await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
    };
    const scrollOnce = async () => {
      // 样式已经改变时 Chromium 的合成帧仍可能指向上一页。等待新页实际绘制，
      // 不移动鼠标、不重发滚轮，确认测试点命中当前可交互的 iframe。
      await current.evaluate(() => new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))));
      expect(await current.evaluate((frame) => {
        const rect = frame.getBoundingClientRect();
        return !frame.hasAttribute("inert") && document.elementFromPoint(rect.x + rect.width / 2, rect.y + rect.height / 2) === frame;
      })).toBe(true);
      const before = await scrollY(h);
      await page.mouse.wheel(0, 320);
      await expect.poll(() => scrollY(h)).toBeGreaterThan(before + 100);
    };
    await openToc(page, "Tests", "Links");
    await ready("Links");
    await openToc(page, "Tests", "Many shutters");
    await ready("Many shutters");
    await openToc(page, "Tests", "Links", [MOD]);
    await ready("Links");
    await h.frame().locator("h1").click();
    await hoverPage();
    await scrollOnce();
    await page.getByRole("tab", { name: "Many shutters" }).click();
    await ready("Many shutters");
    await hoverPage();
    for (const back of [true, false]) {
      // 两次横滑是独立手势，第二次在上一轮反馈结束后发出。纵向滚动不等手势结束。
      if (!back && navigation === "触控板") await expect(page.getByTestId("swipe-indicator")).toHaveCount(0);
      if (navigation === "触控板") await page.mouse.wheel(back ? -220 : 220, 0);
      else if (navigation === "快捷键") await page.keyboard.press(MOD + (back ? "+BracketLeft" : "+BracketRight"));
      else await (back ? backButton(page) : forwardButton(page)).click();
      await ready(back ? "Links" : "Many shutters");
      if (navigation === "按钮") await hoverPage();
      await scrollOnce();
      await expect(current).toBeFocused();
      const beforeKey = await scrollY(h);
      await page.keyboard.press("PageDown");
      await expect.poll(() => scrollY(h)).toBeGreaterThan(beforeKey + 150);
    }
    expect(h.served.filter((r) => r.path === "/many.htm")).toHaveLength(1);
  });
}

test("后退不抢走正在使用的筛选框焦点", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  const input = page.getByPlaceholder(/筛选目录/);
  await input.focus();
  await page.keyboard.press(MOD + "+BracketLeft");
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  await expect(page.locator("iframe[data-testid=content-frame]")).toHaveCSS("opacity", "1");
  await expect(input).toBeFocused();
});

test("正文滚动条底色与轨道跟随纸色，切回原样时撤销", async ({ page }) => {
  const h = await setup(page, { settings: { "appearance.mode": "dark", "reading.zoom": 140 } });
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  // WebKit 可能使用外层 iframe 绘制滚动条，仅检查书页内的 html/body 会漏掉白色轨道。
  const colors = (el: Element) => {
    const parts = ["::-webkit-scrollbar", "::-webkit-scrollbar-track", "::-webkit-scrollbar-corner"];
    return parts.map((part) => getComputedStyle(el, part).backgroundColor);
  };
  const owner = page.locator('iframe[data-testid="content-frame"]:not([hidden])');
  const check = async (paper: string, ink: string, original = false) => {
    await expect.poll(() => owner.evaluate(colors)).toEqual(Array(3).fill(rgb(paper)));
    expect(await owner.evaluate((el) => getComputedStyle(el).getPropertyValue("--chimera-scroll-ink").trim())).toBe(ink);
    for (const tag of ["html", "body"]) {
      await expect.poll(() => h.frame().locator(tag).evaluate(colors)).toEqual(Array(3).fill(original ? "rgba(0, 0, 0, 0)" : rgb(paper)));
    }
  };
  const dark = presetSchemes.nord.dark.page;
  await check(dark.paper, dark.ink);
  await page.getByRole("button", { name: "字号与主题" }).click();
  const pop = page.getByTestId("reading-popover");
  await pop.getByRole("button", { name: /米黄/ }).click();
  await check(readingSchemes.sepia.page.paper, readingSchemes.sepia.page.ink);
  await pop.getByRole("button", { name: /原样/ }).click();
  await check("#ffffff", "#000000", true);
});

test("正文和内嵌滚动容器与外壳共用同一尺寸的滚动条", async ({ page }) => {
  const h = await setup(page, { settings: { "appearance.mode": "dark", "reading.pageScheme": "black" } });
  await expect(page.locator("iframe[data-testid=content-frame]")).toHaveCSS("opacity", "1");
  const metrics = (element: Element) => {
    const bar = getComputedStyle(element, "::-webkit-scrollbar");
    const thumb = getComputedStyle(element, "::-webkit-scrollbar-thumb");
    return [bar.width, bar.height, thumb.borderRadius, thumb.borderWidth];
  };
  const expected = ["9px", "9px", "8px", "2px"];
  await expect.poll(() => h.frame().locator("html").evaluate(metrics)).toEqual(expected);
  await expect.poll(() => h.frame().locator("body").evaluate(metrics)).toEqual(expected);
  expect(await page.locator(".tabs-scroll").evaluate(metrics)).toEqual(expected);
  await page.getByRole("button", { name: "设置", exact: true }).click();
  expect(await page.locator(".dbody").evaluate(metrics)).toEqual(expected);
});

test("同路径书签区分查询、空查询与无查询，重启后按原查询恢复并可在新标签打开", async ({ page }) => {
  const path = "/links.htm";
  const query = "view=2&source=a%23b&source=c+d";
  // 模拟由查询参数决定内容的书页。用实际书页标题选择，避免依赖列表排序。
  await page.addInitScript(() => {
    if (location.pathname.endsWith("/links.htm")) document.addEventListener("DOMContentLoaded", () => {
      document.title = location.search ? "Variant" : location.href.split("#")[0]!.endsWith("?") ? "Empty" : "Plain";
    });
  });
  const h = await setup(page, { metadata: { toc: [
    { path, title: "Variant", query, fragment: "second" },
    { path, title: "Empty", query: "" },
    { path, title: "Plain" },
  ], index: [] } });
  const currentQuery = () => h.frame().locator("body").evaluate(() => location.href.split("#")[0]!.split("links.htm")[1]);
  const add = page.getByRole("button", { name: "添加书签", exact: true });
  const remove = page.getByRole("button", { name: "移除书签", exact: true });
  for (const title of ["Variant", "Empty", "Plain"]) {
    await openToc(page, null, title);
    await expect(page.getByRole("treeitem", { name: title, exact: true })).toHaveAttribute("aria-selected", "true");
    if (title === "Variant") await expect(h.frame().locator("#second")).toBeInViewport();
    await add.click();
    await expect(remove).toBeEnabled();
  }
  const saved = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-bookmarks")!));
  expect(saved.map((b: {query?: string}) => b.query)).toEqual([query, "", undefined]);
  expect(JSON.stringify(saved)).not.toContain("TOKEN");
  expect((await h.ipc()).some((c) => c.command === "bookmark_remove")).toBe(false);
  await page.reload();
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await page.getByRole("button", { name: "书签", exact: true }).click();
  const rows = page.locator("li.bm");
  await expect(rows).toHaveCount(3);
  await expect(page.locator('li.bm[aria-current="true"]')).toHaveCount(1);
  await rows.getByRole("button", { name: "Variant", exact: true }).click();
  await expect.poll(currentQuery).toBe("?" + query);
  await expect(h.frame().locator("#second")).toBeInViewport();
  await rows.getByRole("button", { name: "Empty", exact: true }).click({ modifiers: [MOD] });
  await expect(page.getByRole("tab")).toHaveCount(2);
  await expect.poll(currentQuery).toBe("?");
  await remove.click();
  await expect(rows).toHaveCount(2);
  await expect(add).toBeEnabled();
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-bookmarks")!).map((b: {query?: string}) => b.query ?? null))).toEqual([query, null]);
});
