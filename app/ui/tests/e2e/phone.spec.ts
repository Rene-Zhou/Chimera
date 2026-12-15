/**
 * 手机外壳（PRD U2b、U6；DESIGN §5.3、§5.4）：导航栈、返回规则、搜索逐处回跳、页末导航、最近页面、书签、
 * 沉浸模式，以及宽窄外壳切换（折叠屏、分屏）时保持书、语义位置、标签、阅读历史与搜索。书页是 A 层样本，经真实 bridge.js 握手。
 */
import { expect, test, type Page } from "@playwright/test";
import { BOOKS, MOD, openToc, setup, type Harness } from "./harness";

const PHONE = { width: 390, height: 844 };
const signal = BOOKS[0]!;

/** 宿主转发系统返回：返回 true 表示界面没有处理（交给系统）。 */
function systemBack(page: Page): Promise<boolean> {
  return page.evaluate(() => window.dispatchEvent(new Event("chimera-back", { cancelable: true })));
}

/** 栈中同类整页可以有多层（目录层级），取最上面的一层。 */
const screen = (page: Page, kind: string) => page.locator(`[data-testid="phone-${kind}"]`).last();
const onTop = (page: Page, kind: string) => expect(page.locator(`[data-testid="phone-${kind}"][data-pos="top"]`)).toHaveCount(1);
const activity = (page: Page, name: string) => page.getByRole("navigation", { name: "侧栏视图" }).getByRole("button", { name, exact: true });
const toolbar = (page: Page) => page.getByRole("navigation", { name: "阅读工具" });

/** 书页已经显示（不在待显示状态）。 */
async function shown(h: Harness, title: string) {
  await expect(h.frame().locator("h1")).toHaveText(title);
  await expect(h.page.locator('iframe[data-testid="content-frame"]:not([hidden])')).not.toHaveAttribute("data-staged", /.*/);
}

/** iPadOS WebView 报告桌面版 MacIntel，以多点触控区分。 */
async function pretendIpad(page: Page) {
  await page.addInitScript(() => {
    Object.defineProperty(Navigator.prototype, "platform", { get: () => "MacIntel" });
    Object.defineProperty(Navigator.prototype, "userAgentData", { get: () => undefined });
    Object.defineProperty(Navigator.prototype, "maxTouchPoints", { get: () => 5 });
  });
}

async function pretendAndroid(page: Page) {
  await page.addInitScript(() => {
    Object.defineProperty(Navigator.prototype, "platform", { get: () => "Linux armv8l" });
    Object.defineProperty(Navigator.prototype, "userAgentData", { get: () => ({ platform: "Android", mobile: true }) });
    Object.defineProperty(Navigator.prototype, "maxTouchPoints", { get: () => 5 });
  });
}

async function pretendMac(page: Page) {
  await page.addInitScript(() => {
    Object.defineProperty(Navigator.prototype, "platform", { get: () => "MacIntel" });
    Object.defineProperty(Navigator.prototype, "userAgentData", { get: () => undefined });
    Object.defineProperty(Navigator.prototype, "maxTouchPoints", { get: () => 0 });
  });
}

test.describe("手机竖屏", () => {
  test.use({ viewport: PHONE, hasTouch: true });

  test("系统打开进入阅读页；系统返回先退阅读历史，退到头再逐层返回，书库首页交给系统", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await expect(page.getByRole("tab")).toHaveCount(0);
    await expect(page.getByRole("button", { name: "返回Signal Station" })).toBeVisible();
    await h.frame().getByRole("link", { name: "Beacon" }).click();
    await shown(h, "Beacon");
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Signal Station");
    await onTop(page, "reader");
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "book");
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "library");
    // 书库首页：交给系统（Android 退到后台）。
    expect(await systemBack(page)).toBe(true);
    await onTop(page, "library");
  });

  test("书籍主页的整页目录层层进入；左上角直接回上一层；阅读页工具栏目录打开当前页父级并标出在读", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await onTop(page, "book");
    const book = screen(page, "book");
    await expect(book.getByRole("heading", { name: "Signal Station" })).toBeVisible();
    await expect(book.getByRole("button", { name: /Signal Station.*在读/ })).toBeVisible();
    await book.getByRole("button", { name: /^Tests/ }).click();
    await onTop(page, "toc");
    const toc = screen(page, "toc");
    await expect(toc.getByRole("heading", { name: "Tests" })).toBeVisible();
    await toc.getByRole("button", { name: "Many shutters" }).click();
    await onTop(page, "reader");
    await shown(h, "Many shutters");
    // 左上角“‹ Tests”直接回到目录层级页，不逐页后退。
    await page.getByRole("button", { name: "返回Tests" }).click();
    await onTop(page, "toc");
    await toc.getByRole("button", { name: "Links" }).click();
    await shown(h, "Links");
    await toolbar(page).getByRole("button", { name: "目录" }).click();
    await onTop(page, "toc");
    const level = page.locator('[data-testid="phone-toc"][data-pos="top"]');
    await expect(level.getByRole("heading", { name: "Tests" })).toBeVisible();
    await expect(level.getByRole("button", { name: /Links.*在读/ })).toHaveAttribute("aria-current", "true");
    await level.getByRole("button", { name: "Colors" }).click();
    await onTop(page, "reader");
    await shown(h, "Colors");
    // 从阅读页打开的目录选中后回到阅读页，并增加一步阅读历史。
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Links");
    await onTop(page, "reader");
  });

  test("搜本书：按章节分组，点第 2 处跳到这一处并高亮；返回结果时选中项与滚动位置不变", async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 480 });
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await screen(page, "book").getByRole("button", { name: "搜本书" }).click();
    await onTop(page, "search");
    const search = screen(page, "search");
    const input = search.getByRole("searchbox", { name: "搜索" });
    await expect(input).toBeFocused();
    await input.fill("shutter");
    await expect(search.getByRole("status")).toContainText("5 处，分布在 2 页");
    await expect(search.locator(".ph-gh")).toHaveText([/Tests.*4/, /Signal Station.*1/]);
    const list = search.locator(".ph-body");
    await list.evaluate((el) => { el.scrollTop = 40; });
    expect(await list.evaluate((el) => el.scrollTop)).toBe(40);
    await search.getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
    await onTop(page, "reader");
    await expect(h.frame().locator("p:has([data-chimera-flash])")).toContainText("second brass shutter");
    await expect(page.getByRole("button", { name: "返回搜索" })).toBeVisible();
    await page.getByRole("button", { name: "返回搜索" }).click();
    await onTop(page, "search");
    await expect(search.getByRole("button", { name: "Many shutters 第 2 处命中" })).toHaveAttribute("aria-current", "true");
    expect(await list.evaluate((el) => el.scrollTop)).toBe(40);
    // 再点另一处：阅读页回到同一个阅读上下文，系统返回仍回到结果。
    await search.getByRole("button", { name: "Many shutters 第 3 处命中" }).click();
    await expect(h.frame().locator("p:has([data-chimera-flash])")).toContainText("third brass shutter");
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "search");
    expect((await h.ipc()).filter((c) => c.command === "search_start")).toHaveLength(1);
  });

  test("页末“上一篇 · 目录 · 下一篇”按目录顺序跨章节；首篇置灰；导航算一步阅读历史", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    const end = page.getByTestId("phone-endnav");
    await expect(end).toHaveAttribute("data-show", "true");
    await expect(end.getByRole("button", { name: "上一篇（已是第一篇）" })).toHaveAttribute("aria-disabled", "true");
    await end.getByRole("button", { name: "下一篇：Beacon" }).click();
    await shown(h, "Beacon");
    await end.getByRole("button", { name: "下一篇：Logbook" }).click();
    await shown(h, "Logbook");
    // 跨章节：Signal Station 章最后一篇的下一篇是 Tests 章的 Links。
    await expect(end.getByRole("button", { name: "下一篇：Links" })).toBeVisible();
    await expect(end.getByRole("button", { name: "上一篇：Beacon" })).toBeVisible();
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Beacon");
    // 页末空白：书页预留顶栏位移、工具栏、卡片与间隔。
    expect(await h.frame().locator("html").evaluate((el) => getComputedStyle(el).paddingBottom)).toBe("202px");
  });

  test("沉浸模式：向下滚动隐藏界面，向上滚动显示；隐藏时底部标题行可恢复界面", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await screen(page, "book").getByRole("button", { name: /^Tests/ }).click();
    await screen(page, "toc").getByRole("button", { name: "Links" }).click();
    await shown(h, "Links");
    const reader = page.locator(".ph-reader");
    await expect(reader).toHaveAttribute("data-chrome", "true");
    await page.waitForTimeout(1200);
    await h.frame().locator("body").evaluate(async () => {
      for (let y = 100; y <= 900; y += 100) {
        window.scrollTo(0, y);
        await new Promise((r) => requestAnimationFrame(r));
      }
    });
    await expect(reader).toHaveAttribute("data-chrome", "false");
    const foot = page.getByRole("button", { name: "显示工具栏" });
    await expect(foot).toContainText("Links");
    await expect(foot).toContainText(/%/);
    await foot.click();
    await expect(reader).toHaveAttribute("data-chrome", "true");
    // 向上滚动显示，再向下滚动隐藏。
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, 600));
    await expect(reader).toHaveAttribute("data-chrome", "true");
    await h.frame().locator("body").evaluate(async () => {
      for (let y = 700; y <= 1300; y += 100) {
        window.scrollTo(0, y);
        await new Promise((r) => requestAnimationFrame(r));
      }
    });
    await expect(reader).toHaveAttribute("data-chrome", "false");
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, 0));
    await expect(reader).toHaveAttribute("data-chrome", "true");
  });

  test("最近页面：自动形成并去重；点卡片回到那一页并增加一步；可移除单页", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    const end = page.getByTestId("phone-endnav");
    await end.getByRole("button", { name: "下一篇：Beacon" }).click();
    await shown(h, "Beacon");
    await end.getByRole("button", { name: "下一篇：Logbook" }).click();
    await shown(h, "Logbook");
    await end.getByRole("button", { name: "上一篇：Beacon" }).click();
    await shown(h, "Beacon");
    await page.getByRole("button", { name: "最近页面，共 3 页" }).click();
    await onTop(page, "recent");
    const recent = screen(page, "recent");
    await expect(recent.locator(".ph-rp .t")).toHaveText(["Beacon", "Logbook", "Signal Station"]);
    await expect(recent.locator('.ph-rp[aria-current="true"]')).toContainText("正在阅读");
    await recent.getByRole("button", { name: "移除 Signal Station" }).click();
    await expect(recent.locator(".ph-rp .t")).toHaveText(["Beacon", "Logbook"]);
    await recent.getByRole("button", { name: /^Logbook/ }).click();
    await onTop(page, "reader");
    await shown(h, "Logbook");
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Beacon");
  });

  test("最近页面切到另一本书算一个阅读上下文：系统返回回到原来的书页", async ({ page }) => {
    const anchors = BOOKS[1]!;
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await page.getByRole("button", { name: "返回书库" }).click();
    await onTop(page, "library");
    await screen(page, "library").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    const book = page.locator('[data-testid="phone-book"][data-pos="top"]');
    await expect(book.getByRole("heading", { name: "Anchors" })).toBeVisible();
    await book.getByRole("button", { name: "Photo notes" }).click();
    await onTop(page, "reader");
    await expect(h.frame().locator("body")).toContainText("Photo notes");
    await page.getByRole("button", { name: "最近页面，共 2 页" }).click();
    await screen(page, "recent").getByRole("button", { name: /^Signal Station/ }).click();
    await shown(h, "Signal Station");
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "reader");
    await expect(h.frame().locator("body")).toContainText("Photo notes");
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "book");
    expect([...new Set(h.active.values())].sort()).toEqual([anchors.id, signal.id].sort());
  });

  test("书签：右上角开关、书签页加入当前页、编辑名称与备注、删除", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    const mark = page.getByRole("button", { name: "加入书签" });
    await mark.click();
    await expect(page.getByRole("button", { name: "移除书签" })).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".toast")).toHaveText("已添加书签");
    await toolbar(page).getByRole("button", { name: "书签" }).click();
    await onTop(page, "bookmarks");
    const list = screen(page, "bookmarks");
    await expect(list.getByRole("button", { name: /当前页已加入书签/ })).toBeVisible();
    await list.getByRole("button", { name: "编辑书签 Signal Station" }).click();
    const sheet = page.getByTestId("phone-sheet");
    await sheet.getByPlaceholder("名称").fill("信号站入口");
    await sheet.getByPlaceholder("备注（可选）").fill("第一页");
    await sheet.getByRole("button", { name: "完成" }).click();
    await expect(list.getByRole("button", { name: /信号站入口.*第一页/ })).toBeVisible();
    const updates = (await h.ipc()).filter((c) => c.command === "bookmark_update").map((c) => c.args);
    expect(updates).toEqual([{ id: 100, patch: { title: "信号站入口" } }, { id: 100, patch: { note: "第一页" } }]);
    await list.getByRole("button", { name: "编辑书签 信号站入口" }).click();
    await sheet.getByRole("button", { name: "删除" }).click();
    await expect(list.getByText("还没有书签")).toBeVisible();
    // 系统返回先关闭弹出层。
    await list.getByRole("button", { name: /把当前页加入书签/ }).click();
    await list.getByRole("button", { name: /编辑书签/ }).click();
    await expect(sheet).toBeVisible();
    expect(await systemBack(page)).toBe(false);
    await expect(sheet).toHaveCount(0);
    await onTop(page, "bookmarks");
  });

  test("更多：字号与书页配色即时生效并保存；查找与后退按当前阅读", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await h.frame().getByRole("link", { name: "Beacon" }).click();
    await shown(h, "Beacon");
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    const sheet = page.getByTestId("phone-sheet");
    await expect(sheet.getByRole("heading", { name: "阅读设置" })).toBeVisible();
    await sheet.getByRole("slider", { name: "正文字号" }).fill("22");
    await sheet.getByRole("button", { name: "墨黑" }).click();
    await expect.poll(async () => (await h.ipc()).some((c) => c.command === "settings_merge" && JSON.stringify(c.args).includes('"fontSize":22'))).toBe(true);
    await expect.poll(() => h.frame().locator("p").evaluate((el) => getComputedStyle(el).fontSize)).toBe("22px");
    await sheet.getByRole("button", { name: "后退" }).click();
    await expect(sheet).toHaveCount(0);
    await shown(h, "Signal Station");
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    await sheet.getByRole("button", { name: "查找" }).click();
    const find = page.getByRole("search", { name: "页内查找" });
    await find.getByRole("textbox").fill("station");
    await expect(page.getByTestId("find-count")).toHaveText("1 / 2");
    expect(await systemBack(page)).toBe(false);
    await expect(find).toHaveCount(0);
  });

  test("关键词页：筛选、多目标展开并打开页面；页末末篇置灰", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await screen(page, "book").getByRole("button", { name: /关键词/ }).click();
    await onTop(page, "index");
    const idx = screen(page, "index");
    await idx.getByPlaceholder(/筛选/).fill("shut");
    const shutter = idx.getByRole("button", { name: /Shutter.*2 个页面/ });
    await expect(shutter).toHaveAttribute("aria-expanded", "false");
    await shutter.click();
    await expect(shutter).toHaveAttribute("aria-expanded", "true");
    await idx.getByRole("button", { name: "Many shutters" }).click();
    await onTop(page, "reader");
    await shown(h, "Many shutters");
    // 跳到目录最后一篇 Colors，确认“下一篇”置灰。
    await toolbar(page).getByRole("button", { name: "目录" }).click();
    await screen(page, "toc").getByRole("button", { name: "Colors" }).click();
    await shown(h, "Colors");
    const end = page.getByTestId("phone-endnav");
    await expect(end.getByRole("button", { name: "下一篇（已是最后一篇）" })).toHaveAttribute("aria-disabled", "true");
  });

  test("最近页面上限 12 页并可清空其他页面；正文横滑后退与前进", async ({ page }) => {
    const preset = Array.from({ length: 14 }, (_, i) => ({
      book: signal.id,
      path: `/extra-${i}.htm`,
      query: null,
      title: `Extra ${i}`,
      section: ["Tests"],
      locator: null,
      at: 1_700_000_000_000 + i * 1000,
    }));
    const h = await setup(page, { shell: "phone", settings: { "phone.recentPages": preset } });
    await page.getByRole("button", { name: "最近页面，共 12 页" }).click();
    await onTop(page, "recent");
    const recent = screen(page, "recent");
    await expect(recent.locator(".ph-rp")).toHaveCount(12);
    await recent.getByRole("button", { name: "清空其他页面" }).click();
    await expect(recent.locator(".ph-rp")).toHaveCount(1);
    await recent.getByRole("button", { name: "完成" }).click();
    await onTop(page, "reader");

    // 导航到 Beacon，再用正文触摸横滑后退、前进。
    await h.frame().getByRole("link", { name: "Beacon" }).click();
    await shown(h, "Beacon");
    await h.frame().locator("body").evaluate(() => {
      const target = document.body;
      const fire = (type: string, clientX: number) => {
        const ev = new Event(type, { bubbles: true });
        Object.defineProperty(ev, "touches", { value: type === "touchend" ? [] : [{ clientX, clientY: 200, target }] });
        target.dispatchEvent(ev);
      };
      fire("touchstart", 40);
      fire("touchmove", 160);
      fire("touchend", 160);
    });
    await shown(h, "Signal Station");
    await h.frame().locator("body").evaluate(() => {
      const target = document.body;
      const fire = (type: string, clientX: number) => {
        const ev = new Event(type, { bubbles: true });
        Object.defineProperty(ev, "touches", { value: type === "touchend" ? [] : [{ clientX, clientY: 200, target }] });
        target.dispatchEvent(ev);
      };
      fire("touchstart", 240);
      fire("touchmove", 100);
      fire("touchend", 100);
    });
    await shown(h, "Beacon");
  });

  test("书库首页：继续阅读进入“书库 › 书籍主页 › 阅读页”；手机平台不出现 v1 导入", async ({ page }) => {
    await pretendIpad(page);
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await page.getByRole("button", { name: "返回书库" }).click();
    const library = screen(page, "library");
    await expect(library.getByRole("heading", { name: "书库" })).toBeVisible();
    await expect(library.getByTestId("phone-resume")).toContainText("Signal Station");
    await library.getByTestId("phone-resume").click();
    await onTop(page, "reader");
    await shown(h, "Signal Station");
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "book");
    await expect(page.getByTestId("v1-import")).toHaveCount(0);
  });
});

test.describe("手机横屏（宽 ≥ 600、高 < 480）", () => {
  test.use({ viewport: { width: 844, height: 390 }, hasTouch: true });

  test("仍使用手机外壳；工具栏与页末卡片可用", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await expect(page.getByTestId("phone-shell")).toBeVisible();
    await expect(page.getByTestId("app")).toHaveCount(0);
    await expect(toolbar(page).getByRole("button")).toHaveCount(4);
    await page.getByTestId("phone-endnav").getByRole("button", { name: "下一篇：Beacon" }).click();
    await shown(h, "Beacon");
    const box = await toolbar(page).boundingBox();
    expect(box && box.y + box.height).toBeLessThanOrEqual(390);
  });
});

test.describe("平台判断不按屏宽", () => {
  test("Android 手机空书库首次启动：不询问、不探测 v1 导入，设置中也没有入口", async ({ page }) => {
    await page.setViewportSize({ width: 412, height: 915 });
    await pretendAndroid(page);
    const h = await setup(page, { open: false, emptyLibrary: true, v1: "ok" });
    await onTop(page, "library");
    await expect(screen(page, "library").getByText("书库是空的")).toBeVisible();
    await page.waitForTimeout(300);
    await expect(page.getByTestId("v1-import")).toHaveCount(0);
    expect((await h.ipc()).some((c) => c.command === "import_v1")).toBe(false);
    await screen(page, "library").getByRole("button", { name: "设置" }).click();
    await page.getByTestId("phone-sheet").getByRole("button", { name: "全部设置…" }).click();
    await expect(page.getByTestId("settings")).toBeVisible();
    await expect(page.getByTestId("settings").getByText("从 Chimera v1 导入")).toHaveCount(0);
  });

  test("iPad 宽屏外壳：不询问、不探测 v1 导入，设置中也没有入口", async ({ page }) => {
    await page.setViewportSize({ width: 1180, height: 820 });
    await pretendIpad(page);
    const h = await setup(page, { open: false, emptyLibrary: true, v1: "ok" });
    await expect(page.getByTestId("app")).toBeVisible();
    await page.waitForTimeout(300);
    await expect(page.getByTestId("v1-import")).toHaveCount(0);
    expect((await h.ipc()).some((c) => c.command === "import_v1")).toBe(false);
    await page.evaluate(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: ",", code: "Comma", metaKey: true, bubbles: true })));
    await expect(page.getByTestId("settings")).toBeVisible();
    await expect(page.getByTestId("settings").getByText("从 Chimera v1 导入")).toHaveCount(0);
  });

  test("窄桌面 macOS（640×480）仍是宽屏外壳并保留 v1 导入引导与设置入口", async ({ page }) => {
    await page.setViewportSize({ width: 640, height: 480 });
    await pretendMac(page);
    await setup(page, { open: false, emptyLibrary: true, v1: "ok" });
    await expect(page.getByTestId("app")).toBeVisible();
    await expect(page.getByTestId("v1-import")).toBeVisible();
    await page.getByTestId("v1-import").getByRole("button", { name: "暂不导入" }).click();
    await expect(page.getByTestId("v1-import")).toHaveCount(0);
    await page.getByRole("button", { name: "设置", exact: true }).click();
    await expect(page.getByTestId("settings").getByText("从 Chimera v1 导入")).toBeVisible();
  });
});

test.describe("宽窄切换（折叠屏、分屏）", () => {
  test("同一会话跨 600 宽与不足 480 高来回切换：书、语义位置、标签、阅读历史、搜索词与定位都保留", async ({ page }) => {
    await page.setViewportSize({ width: 1000, height: 800 });
    const h = await setup(page);
    // 宽屏：再开第二个标签，主标签浏览历史并跳到锚点，打开搜索并定位结果。
    await openToc(page, "Signal Station", "Logbook", [MOD]);
    await shown(h, "Logbook");
    await page.getByRole("tab", { name: /Signal Station/ }).click();
    await shown(h, "Signal Station");
    await h.frame().getByRole("link", { name: "Beacon" }).click();
    await shown(h, "Beacon");
    await page.getByRole("button", { name: "后退" }).click();
    await shown(h, "Signal Station");
    await openToc(page, "Tests", "Links");
    await shown(h, "Links");
    await h.frame().locator("#a2").click();
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeGreaterThan(3000);
    await activity(page, "搜索").click();
    await page.getByRole("textbox", { name: "搜索全文" }).fill("shutter");
    await expect(page.getByTestId("left-panel").getByRole("status")).toContainText("5 处");
    const tabsBefore = await page.getByRole("tab").count();
    expect(tabsBefore).toBe(2);

    // 折叠：窄于 600。
    await page.setViewportSize({ width: 500, height: 800 });
    await onTop(page, "search");
    const search = screen(page, "search");
    await expect(search.getByRole("searchbox", { name: "搜索" })).toHaveValue("shutter");
    await expect(search.getByRole("status")).toContainText("5 处，分布在 2 页");
    await search.getByRole("button", { name: "取消" }).click();
    await onTop(page, "reader");
    await shown(h, "Links");
    // 语义位置：回到“Second”附近，而不是页首。
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeGreaterThan(3000);
    // 阅读历史整段保留：后退回到 Links 页首，再回到 Signal Station 而不是直接离开阅读页。
    expect(await systemBack(page)).toBe(false);
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeLessThan(3000);
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Signal Station");

    // 展开到中屏（600–839）：浮层模式，标签数与当前书不变，前进仍可回到 Links。
    await page.setViewportSize({ width: 720, height: 800 });
    await expect(page.getByTestId("app")).toBeVisible();
    await expect(page.getByRole("tab")).toHaveCount(tabsBefore);
    await expect(page.getByRole("tab", { selected: true })).toContainText("Signal Station");
    await shown(h, "Signal Station");
    await page.getByRole("button", { name: "前进" }).click();
    await shown(h, "Links");
    await activity(page, "搜索").click();
    await expect(page.getByTestId("left-panel")).toHaveClass(/overlay/);
    await expect(page.getByRole("textbox", { name: "搜索全文" })).toHaveValue("shutter");
    await page.locator(".scrim").click({ position: { x: 600, y: 300 } });
    await expect(page.getByTestId("left-panel")).toHaveCount(0);

    // 宽但矮（手机横屏，高 < 480）：手机外壳，仍保留搜索与当前页。
    await page.setViewportSize({ width: 900, height: 420 });
    await expect(page.getByTestId("phone-shell")).toBeVisible();
    await onTop(page, "reader");
    await shown(h, "Links");
    await toolbar(page).getByRole("button", { name: "搜索" }).click();
    await onTop(page, "search");
    await expect(screen(page, "search").getByRole("searchbox", { name: "搜索" })).toHaveValue("shutter");
    await expect(screen(page, "search").getByRole("status")).toContainText("5 处，分布在 2 页");
  });

  test("平板中屏（600–839）用宽屏外壳浮层模式；在输入框中弹出软键盘不会切到手机外壳", async ({ page }) => {
    await page.setViewportSize({ width: 768, height: 1024 });
    const h = await setup(page);
    await activity(page, "搜索").click();
    const input = page.getByRole("textbox", { name: "搜索全文" });
    await input.click();
    await expect(input).toBeFocused();
    // 横置平板弹出键盘：高度低于 480，宽度类不变。
    await page.setViewportSize({ width: 1024, height: 400 });
    await page.waitForTimeout(400);
    await expect(page.getByTestId("app")).toBeVisible();
    await input.fill("shutter");
    await input.blur();
    await expect(page.getByTestId("phone-shell")).toBeVisible();
    await shown(h, "Signal Station");
  });
});

// ───────────── 可核验截图（仅合成书；设置 CHIMERA_PHONE_EVIDENCE 时生成） ─────────────

const EVIDENCE = process.env.CHIMERA_PHONE_EVIDENCE;

test.describe("截图", () => {
  test.skip(!EVIDENCE, "只在生成验收截图时运行");

  async function snap(page: Page, name: string, browser: string) {
    await page.waitForTimeout(450);
    await page.screenshot({ path: `${EVIDENCE}/${browser}-${name}.png` });
  }

  test("手机竖屏：书库、书籍主页、目录、搜索、阅读、页末、最近页面、更多、书签、深色", async ({ page, browserName }) => {
    await page.setViewportSize(PHONE);
    const h = await setup(page, { shell: "phone" });
    await shown(h, "Signal Station");
    await snap(page, "phone-01-reader-end", browserName);
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await snap(page, "phone-02-book-home", browserName);
    await screen(page, "book").getByRole("button", { name: /^Tests/ }).click();
    await snap(page, "phone-03-toc-level", browserName);
    await screen(page, "toc").getByRole("button", { name: "Links" }).click();
    await shown(h, "Links");
    await snap(page, "phone-04-reader", browserName);
    await h.frame().locator("body").evaluate(async () => {
      for (let y = 100; y <= 900; y += 100) { window.scrollTo(0, y); await new Promise((r) => requestAnimationFrame(r)); }
    });
    await snap(page, "phone-05-immersive", browserName);
    await page.getByRole("button", { name: "显示工具栏" }).click();
    await toolbar(page).getByRole("button", { name: "搜索" }).click();
    await screen(page, "search").getByRole("searchbox", { name: "搜索" }).fill("shutter");
    await expect(screen(page, "search").getByRole("status")).toContainText("5 处");
    await snap(page, "phone-06-search", browserName);
    await screen(page, "search").getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
    await expect(h.frame().locator("p:has([data-chimera-flash])")).toContainText("second brass shutter");
    await snap(page, "phone-07-hit", browserName);
    await page.getByRole("button", { name: /最近页面/ }).click();
    await snap(page, "phone-08-recent", browserName);
    await screen(page, "recent").getByRole("button", { name: "完成" }).click();
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    await snap(page, "phone-09-more", browserName);
    await page.getByTestId("phone-sheet").getByRole("button", { name: "后退" }).click();
    await page.getByRole("button", { name: "加入书签" }).click();
    await toolbar(page).getByRole("button", { name: "书签" }).click();
    await snap(page, "phone-10-bookmarks", browserName);
    await page.emulateMedia({ colorScheme: "dark" });
    await page.getByRole("button", { name: /^返回/ }).first().click();
    await snap(page, "phone-11-dark-reader", browserName);
    await page.getByRole("button", { name: /^返回/ }).first().click();
    await page.getByRole("button", { name: "返回书库" }).click();
    await snap(page, "phone-12-dark-library", browserName);
  });

  test("横屏手机、平板、折叠屏展开、英文界面", async ({ page, browserName }) => {
    await page.setViewportSize({ width: 844, height: 390 });
    const h = await setup(page, { shell: "phone" });
    await shown(h, "Signal Station");
    await snap(page, "landscape-reader", browserName);
    await page.setViewportSize({ width: 768, height: 1024 });
    await expect(page.getByTestId("app")).toBeVisible();
    await shown(h, "Signal Station");
    await snap(page, "tablet-medium", browserName);
    await page.setViewportSize({ width: 1180, height: 820 });
    await shown(h, "Signal Station");
    await snap(page, "tablet-landscape", browserName);
    await page.setViewportSize({ width: 600, height: 900 });
    await snap(page, "fold-600", browserName);
    await page.setViewportSize({ width: 599, height: 900 });
    await onTop(page, "reader");
    await shown(h, "Signal Station");
    await snap(page, "fold-599", browserName);
  });

  test("英文界面", async ({ page, browserName }) => {
    await page.setViewportSize(PHONE);
    const h = await setup(page, { shell: "phone", settings: { "ui.language": "en" } });
    await shown(h, "Signal Station");
    await snap(page, "phone-en-reader", browserName);
    await page.getByRole("button", { name: "Back to Signal Station" }).click();
    await snap(page, "phone-en-book", browserName);
  });
});
