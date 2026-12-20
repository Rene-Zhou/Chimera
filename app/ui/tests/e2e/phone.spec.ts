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

type PositionCall = { locator: { book: string; path: string }; firstReadSession?: string };
async function positionCalls(h: Harness) {
  return (await h.ipc()).filter(c => c.command === "position_set").map(c => c.args as PositionCall);
}

async function previewHome(page: Page, title = "Anchors") {
  await onTop(page, "library");
  await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: new RegExp("^" + title) }).click();
  await onTop(page, "book");
  const resume = screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ });
  await expect(resume).toBeEnabled();
  return resume;
}

async function holdPositions(page: Page) {
  await page.evaluate(() => {
    const w = window as unknown as Record<string, unknown>;
    w.__holdPosition = new Promise<void>(resolve => { w.__releasePosition = resolve; });
  });
  return () => page.evaluate(() => {
    const w = window as unknown as Record<string, unknown>;
    w.__holdPosition = null;
    (w.__releasePosition as () => void)();
  });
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
  // 各用例独享上下文。将长套件分配给现有 worker，避免后续 WebKit 用例集中在同一进程。
  test.describe.configure({ mode: "parallel" });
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

  test("书库搜索打开结果后再从阅读页搜索，底层的书库搜索页不抢跑覆盖范围", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await page.getByRole("button", { name: "返回书库" }).click();
    await onTop(page, "library");
    await screen(page, "library").getByRole("button", { name: "搜索" }).click();
    await onTop(page, "search");
    const libSearch = screen(page, "search");
    await libSearch.getByRole("searchbox", { name: "搜索" }).fill("shutter");
    await expect(libSearch.getByRole("status")).toContainText("5 处");
    await libSearch.getByRole("button", { name: "Many shutters 第 1 处命中" }).click();
    await onTop(page, "reader");
    await shown(h, "Many shutters");
    // 栈内此时同时挂载底层书库搜索（book=null）和顶层阅读页搜索（book=signal）。
    await toolbar(page).getByRole("button", { name: "搜索" }).click();
    await onTop(page, "search");
    const bookSearch = screen(page, "search");
    await bookSearch.getByRole("button", { name: "本书", exact: true }).click();
    await expect(bookSearch.getByRole("button", { name: "本书", exact: true })).toHaveAttribute("aria-pressed", "true");
    await bookSearch.getByRole("searchbox", { name: "搜索" }).fill("brass shutter");
    await expect(bookSearch.getByRole("status")).toContainText("处");
    await expect(bookSearch.getByRole("button", { name: "本书", exact: true })).toHaveAttribute("aria-pressed", "true");
    const calls = (await h.ipc()).filter((c) => c.command === "search_start");
    expect(calls.at(-1)?.args).toMatchObject({ request: { query: "brass shutter", scope: { type: "session" } } });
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

  test("页末卡片“目录”选另一篇后返回阅读页：恢复的点按焦点不能让卡片留在未到页末的新页面上", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await screen(page, "book").getByRole("button", { name: /^Tests/ }).click();
    await screen(page, "toc").getByRole("button", { name: "Links" }).click();
    await shown(h, "Links");
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight));
    const end = page.getByTestId("phone-endnav");
    await expect(end).toHaveAttribute("data-show", "true");
    await end.getByRole("button", { name: "目录" }).click();
    await onTop(page, "toc");
    await page.locator('[data-testid="phone-toc"][data-pos="top"]').getByRole("button", { name: "Long reading" }).click();
    await onTop(page, "reader");
    await shown(h, "Long reading");
    await expect(end).toHaveAttribute("data-show", "false");
    await expect.poll(() => end.evaluate((el) => getComputedStyle(el).opacity)).toBe("0");
    await expect.poll(() => end.evaluate((el) => getComputedStyle(el).pointerEvents)).toBe("none");
    // 硬件键盘 Tab 进入卡片时仍然显示。
    await end.getByRole("button", { name: "目录" }).focus();
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.press("Tab");
    await expect.poll(() => end.evaluate((el) => el.matches(":has(:focus-visible)"))).toBe(true);
    // 显隐与遮挡登记共用同一属性。
    await expect(end).toHaveAttribute("data-focus-visible", "true");
    await expect.poll(() => end.evaluate((el) => getComputedStyle(el).opacity)).toBe("1");
  });

  test("沉浸模式：连续长页首个向下滚动立即隐藏界面，向上滚动显示；隐藏时底部标题行与百分比可恢复界面", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await screen(page, "book").getByRole("button", { name: /^Tests/ }).click();
    await screen(page, "toc").getByRole("button", { name: "Long reading" }).click();
    await shown(h, "Long reading");
    const reader = page.locator(".ph-reader");
    await expect(reader).toHaveAttribute("data-chrome", "true");
    // 不加固定等待：页面就绪后用户立刻向下滚动，首个滚动即可进入沉浸模式。
    await h.frame().locator("body").evaluate(async () => {
      for (let y = 100; y <= 900; y += 100) {
        window.scrollTo(0, y);
        await new Promise((r) => requestAnimationFrame(r));
      }
    });
    await expect(reader).toHaveAttribute("data-chrome", "false");
    // 确认视口中央有连续可见正文而非空白占位。
    await expect(h.frame().locator("p").filter({ hasText: /Paragraph \d+/ }).first()).toBeAttached();
    const visibleText = await h.frame().locator("body").evaluate(() => {
      const mid = document.elementFromPoint(window.innerWidth / 2, window.innerHeight / 2);
      return mid?.textContent?.trim() ?? "";
    });
    expect(visibleText.length).toBeGreaterThan(20);
    const foot = page.getByRole("button", { name: "显示工具栏" });
    await expect(foot).toContainText("Long reading");
    await expect(foot).toContainText(/%/);
    await foot.click();
    await expect(reader).toHaveAttribute("data-chrome", "true");
    // 向上滚动保持显示，再向下滚动隐藏，回顶显示。
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, 500));
    await expect(reader).toHaveAttribute("data-chrome", "true");
    await h.frame().locator("body").evaluate(async () => {
      for (let y = 600; y <= 1200; y += 100) {
        window.scrollTo(0, y);
        await new Promise((r) => requestAnimationFrame(r));
      }
    });
    await expect(reader).toHaveAttribute("data-chrome", "false");
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, 0));
    await expect(reader).toHaveAttribute("data-chrome", "true");
  });

  test("沉浸模式：点按底部标题行恢复界面时，点按前滚动的节流尾部位置迟到也不会再次隐藏；继续下滑仍隐藏", async ({ page }) => {
    // 在 bridge 取得 MessagePort.postMessage 之前包装它：按需扣住书页发出的 position，保持先后顺序后放行。
    // 这样可确定地复现“下滑隐藏界面后 400ms 节流尾部还没送达，用户已点按恢复界面”的时序。
    await page.addInitScript(() => {
      if (!location.pathname.endsWith("/long.htm")) return;
      const post = MessagePort.prototype.postMessage;
      const held: [MessagePort, unknown][] = [];
      const hooks = { hold: false, held: () => held.length, release: () => { for (const [port, m] of held.splice(0)) post.call(port, m); } };
      Object.assign(window, { __positions: hooks });
      MessagePort.prototype.postMessage = function (this: MessagePort, message: unknown, ...rest: never[]) {
        if (hooks.hold && (message as { type?: string } | null)?.type === "position") held.push([this, message]);
        else post.call(this, message, ...rest);
      };
    });
    type Hooks = { hold: boolean; held(): number; release(): void };
    /**
     * 逐帧向下滚到段落 `id` 内 `ratio` 处，返回底部标题行应显示的百分比（位置进度是视口顶端所在段落内的比例）。
     * `hold` 为 true 时扣住 position，并一帧滚到位：bridge 最多积压一条节流尾部。
     */
    const scrollInto = (id: string, ratio: number, hold = false) => body.evaluate(async (_, [id, ratio, hold]) => {
      (window as unknown as { __positions: Hooks }).__positions.hold = hold;
      const p = document.getElementById(id)!;
      const target = Math.round(p.getBoundingClientRect().top + scrollY + p.offsetHeight * ratio);
      for (let y = hold ? target : scrollY + 100; ; y += 100) {
        window.scrollTo(0, Math.min(y, target));
        await new Promise((r) => requestAnimationFrame(r));
        if (y >= target) break;
      }
      const { top, height } = p.getBoundingClientRect();
      return `${Math.round(Math.max(0, Math.min(1, -top / height)) * 100)}%`;
    }, [id, ratio, hold] as const);
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await screen(page, "book").getByRole("button", { name: /^Tests/ }).click();
    await screen(page, "toc").getByRole("button", { name: "Long reading" }).click();
    await shown(h, "Long reading");
    const reader = page.locator(".ph-reader");
    const foot = page.getByRole("button", { name: "显示工具栏" });
    const body = h.frame().locator("body");
    await expect(reader).toHaveAttribute("data-chrome", "true");
    // 首个下滑隐藏界面，滚到第 8 段开头并等它的位置送达；随后一帧滚到第 8 段中部，扣住这次滚动的节流尾部。
    await expect(foot).toContainText(await scrollInto("p3", 0.3));
    await expect(reader).toHaveAttribute("data-chrome", "false");
    const before = await scrollInto("p8", 0.1);
    await expect(foot).toContainText(before);
    const after = await scrollInto("p8", 0.5, true);
    await expect.poll(() => body.evaluate(() => (window as unknown as { __positions: Hooks }).__positions.held())).toBeGreaterThan(0);
    await foot.click();
    await expect(reader).toHaveAttribute("data-chrome", "true");
    // 放行点按前的尾部（以及点按后才发出的位置），主界面进度更新到第 8 段中部后界面仍然显示。
    await body.evaluate(() => {
      const hooks = (window as unknown as { __positions: Hooks }).__positions;
      hooks.hold = false;
      hooks.release();
    });
    expect(after).not.toBe(before);
    await expect(foot).toContainText(after);
    await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(r, 50)))));
    expect(await reader.getAttribute("data-chrome")).toBe("true");
    // 恢复界面后继续下滑（方向未变、没有新的滚动边沿）仍按进度增量隐藏。
    await scrollInto("p8", 0.9);
    await expect(reader).toHaveAttribute("data-chrome", "false");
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
    await onTop(page, "recent");
    await screen(page, "recent").getByRole("button", { name: /^Signal Station/ }).click();
    await onTop(page, "reader");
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

  test("评审回归 1：手机跨书链接保留独立来源会话、位置与历史，延迟跨书离页释放会话", async ({ page }) => {
    const anchors = BOOKS[1]!;
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await screen(page, "book").getByRole("button", { name: /^Tests/ }).click();
    await screen(page, "toc").getByRole("button", { name: "Links" }).click();
    await shown(h, "Links");
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, 1200));
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeGreaterThan(1000);
    // 在非页首位置触发普通跨书链接 #cross（去 Anchors），检验返回时仍回到 Links 原滚动位置。
    await h.frame().locator("#cross").evaluate((el) => (el as HTMLAnchorElement).click());
    await shown(h, "Chapter");
    // 来源与目标均保留独立会话。
    expect([...new Set(h.active.values())].sort()).toEqual([anchors.id, signal.id].sort());
    // 系统返回回到 Links 原位置。
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "reader");
    await shown(h, "Links");
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeGreaterThan(1000);
    await expect(page.locator(".ph-reader")).toHaveAttribute("data-chrome", "true");
    // 延迟跨书 #slow：触发后立刻点左上角离开阅读页回 Tests，迟到的目标会话必须释放且不抢回阅读页。
    const closesBefore = (await h.ipc()).filter((c) => c.command === "close_session").length;
    const resolvesBefore = (await h.ipc()).filter((c) => c.command === "resolve_open_book").length;
    await h.frame().locator("#slow").evaluate((el) => (el as HTMLAnchorElement).click());
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "resolve_open_book").length).toBeGreaterThan(resolvesBefore);
    await page.getByRole("button", { name: "返回Tests" }).click();
    await onTop(page, "toc");
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "close_session").length).toBeGreaterThan(closesBefore);
    await onTop(page, "toc");
    // 原目录层级与书籍主页仍完全可操作。
    await screen(page, "toc").getByRole("button", { name: "Colors" }).click();
    await onTop(page, "reader");
    await shown(h, "Colors");
  });

  test("评审回归 2：读 A → 书库继续 B → 最近页面切 A → 左上回 B 主页 → 搜本书绑定 B 会话", async ({ page }) => {
    const anchors = BOOKS[1]!;
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await page.getByRole("button", { name: "返回书库" }).click();
    await screen(page, "library").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await shown(h, "Anchors");
    // 经最近页面切到 Signal Station（A）。
    await page.getByRole("button", { name: /最近页面/ }).click();
    await onTop(page, "recent");
    await screen(page, "recent").getByRole("button", { name: /^Signal Station/ }).click();
    await onTop(page, "reader");
    await shown(h, "Signal Station");
    // 左上返回 B（Anchors）书籍主页并点“搜本书”。
    await page.getByRole("button", { name: "返回Anchors" }).click();
    await onTop(page, "book");
    await page.evaluate((bookId) => {
      (window as unknown as Record<string, unknown>).__report = {
        schema_version: 1,
        unavailable_books: [],
        groups: [
          {
            book: bookId,
            total_pages: 1,
            hits: [
              {
                book: bookId,
                path: "/chapter.htm",
                title: "Photo notes",
                section_path: ["Anchors", "Photo notes"],
                snippet: { text: "End of the chapter.", highlights: [[0, 3]] },
                locator: { book: bookId, path: "/chapter.htm", quote: { exact: "End of the chapter." } },
                match_count: 1,
                score: 1,
                matches: [{ snippet: { text: "End of the chapter.", highlights: [[0, 3]] }, locator: { book: bookId, path: "/chapter.htm", quote: { exact: "End of the chapter." } } }],
                matches_total: 1,
              },
            ],
          },
        ],
      };
    }, anchors.id);
    await screen(page, "book").getByRole("button", { name: "搜本书" }).click();
    await onTop(page, "search");
    await screen(page, "search").getByRole("searchbox", { name: "搜索" }).fill("chapter");
    await expect(screen(page, "search").getByRole("status")).toContainText("1 处，分布在 1 页");
    // 核对 search_start 传的 session 属于 Anchors（B）而不是 Signal Station（A）。
    const calls = await h.ipc();
    const opens = calls.filter((c) => c.command === "open_book");
    const lastSearch = calls.filter((c) => c.command === "search_start").pop()!.args as { request: { scope: { type: string; session?: string } } };
    expect(lastSearch.request.scope.type).toBe("session");
    expect(lastSearch.request.scope.session).toBeTruthy();
    expect(opens.length).toBeGreaterThanOrEqual(2);
    // 点命中后实际打开 Anchors 的 Chapter 页。
    await screen(page, "search").getByRole("button", { name: "Photo notes 第 1 处命中" }).click();
    await onTop(page, "reader");
    await shown(h, "Chapter");
  });

  test("评审回归 3：__holdOpen 挂起时取消全库搜索或切换书籍主页，释放后不抢页且关闭迟到会话", async ({ page }) => {
    const anchors = BOOKS[1]!;
    const h = await setup(page, { shell: "phone", open: false });
    await onTop(page, "library");
    // 3a：书库全局搜索点命中挂起 open_book，取消回书库后再释放。
    await page.evaluate(() => {
      const w = window as unknown as Record<string, unknown>;
      w.__holdOpen = new Promise<void>((r) => { w.__releaseOpen = r; });
    });
    await screen(page, "library").getByRole("button", { name: "搜索所有书" }).click();
    await onTop(page, "search");
    await screen(page, "search").getByRole("searchbox", { name: "搜索" }).fill("shutter");
    await expect(screen(page, "search").getByRole("status")).toContainText("5 处，分布在 2 页");
    await screen(page, "search").getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "open_book").length).toBe(1);
    await screen(page, "search").getByRole("button", { name: "取消" }).click();
    await onTop(page, "library");
    await page.evaluate(() => {
      const w = window as unknown as { __releaseOpen?: () => void; __holdOpen?: unknown };
      w.__holdOpen = undefined;
      w.__releaseOpen?.();
    });
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "close_session").length).toBe(1);
    await onTop(page, "library");
    expect(h.active.size).toBe(0);

    // 3b：书库点 A 挂起 open_book，返回书库再进 B，A 迟到释放不覆盖 B 且关闭迟到会话。
    await page.evaluate(() => {
      const w = window as unknown as Record<string, unknown>;
      w.__holdOpen = new Promise<void>((r) => { w.__releaseOpenA = r; });
    });
    await screen(page, "library").getByRole("button", { name: /^Signal Station/ }).click();
    await onTop(page, "book");
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "open_book").length).toBe(2);
    await page.evaluate(() => {
      (window as unknown as Record<string, unknown>).__holdOpen = undefined;
    });
    await page.getByRole("button", { name: "返回书库" }).click();
    await screen(page, "library").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await expect(screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ })).toBeEnabled();
    await page.evaluate(() => { (window as unknown as { __releaseOpenA?: () => void }).__releaseOpenA?.(); });
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "close_session").length).toBe(2);
    await onTop(page, "book");
    await expect(screen(page, "book").getByRole("heading", { name: "Anchors" })).toBeVisible();
    expect([...h.active.values()]).toEqual([anchors.id]);
  });

  test("评审回归其他项：①前进分支隔离 ②查找被遮挡返回优先级 ③未读主页不取代继续阅读 ④主页重定位重试 ⑤手机 Esc 路由", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    // ① A → B → 回 A → 左上退回主页 → 再继续：不应再能前进到 B。
    await h.frame().getByRole("link", { name: "Beacon" }).click();
    await shown(h, "Beacon");
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Signal Station");
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    await expect(page.getByTestId("phone-sheet").getByRole("button", { name: "前进" })).toBeDisabled();
    // ② 页内查找被“更多”与“目录”遮住时：先关顶层，再关查找条；Esc 路由同步验证。
    await page.getByTestId("phone-sheet").getByRole("button", { name: "查找" }).click();
    const find = page.getByRole("search", { name: "页内查找" });
    await find.getByRole("textbox").fill("station");
    await expect(page.getByTestId("find-count")).toHaveText("1 / 2");
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    await expect(page.getByTestId("phone-sheet")).toBeVisible();
    expect(await systemBack(page)).toBe(false);
    await expect(page.getByTestId("phone-sheet")).toHaveCount(0);
    await expect(find).toBeVisible();
    await toolbar(page).getByRole("button", { name: "目录" }).click();
    await onTop(page, "toc");
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "reader");
    await expect(find).toBeVisible();
    // 右滑在查找条打开时先关查找条，不直接离开阅读页。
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
    await expect(find).toHaveCount(0);
    await onTop(page, "reader");

    // ⑤ 手机 Esc 路由：非空搜索框先清空输入，再按 Esc 回到阅读页；再按 Esc 回到书籍主页。
    await toolbar(page).getByRole("button", { name: "搜索" }).click();
    await onTop(page, "search");
    const box = screen(page, "search").getByRole("searchbox", { name: "搜索" });
    await box.fill("shutter");
    await page.keyboard.press("Escape");
    await onTop(page, "search");
    await expect(box).toHaveValue("");
    await page.keyboard.press("Escape");
    await onTop(page, "reader");
    await page.keyboard.press("Escape");
    await onTop(page, "book");
    await page.keyboard.press("Escape");
    await onTop(page, "library");

    // ③ 只查看 Anchors（B）书籍主页不进阅读页，回书库时继续阅读卡仍保持 Signal Station（A）。
    await screen(page, "library").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await expect(screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ })).toBeEnabled();
    await page.getByRole("button", { name: "返回书库" }).click();
    await onTop(page, "library");
    await expect(screen(page, "library").getByTestId("phone-resume")).toContainText("Signal Station");
  });

  test("评审回归 ④：不可用书在书籍主页重定位成功后自动按 expectedBook 重试打开", async ({ page }) => {
    const big = BOOKS[2]!;
    const brokenPath = "/missing/big.chm";
    await page.addInitScript(({ books }) => {
      if (!sessionStorage.getItem("mock-library")) sessionStorage.setItem("mock-library", JSON.stringify(books));
    }, {
      books: [
        { book: big.id, file: brokenPath, title: big.title, size: 1, mtime: 1, added_at: 1, last_opened_at: null },
      ],
    });
    const h = await setup(page, { open: false, shell: "phone" });
    await onTop(page, "library");
    await screen(page, "library").getByRole("button", { name: /^Big Contents/ }).click();
    await onTop(page, "book");
    const book = screen(page, "book");
    await expect(book.getByRole("alert")).toContainText("不可用");
    await expect(book.getByRole("button", { name: "搜本书" })).toBeDisabled();
    await page.evaluate((p) => { (window as unknown as Record<string, unknown>).__pick = p; }, big.file);
    await book.getByRole("button", { name: "重新定位…" }).click();
    await expect(book.getByRole("button", { name: "搜本书" })).toBeEnabled();
    await expect(book.getByRole("button", { name: /Chapter 0/ })).toBeVisible();
    const calls = await h.ipc();
    expect(calls.filter((c) => c.command === "library_add").map((c) => c.args)).toEqual([{ path: big.file, expectedBook: big.id }]);
    expect(calls.filter((c) => c.command === "open_book").map((c) => c.args)).toEqual([
      { path: brokenPath, expectedBook: big.id, recordOpen: false },
      { path: big.file, expectedBook: big.id, recordOpen: false },
    ]);
    expect(calls.filter((c) => c.command === "position_set")).toHaveLength(0);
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

  test("二轮回归 1：延迟跨书后退出阅读再立即继续回到同一标签，旧请求因阅读代次过期被丢弃并释放会话", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station" }).click();
    await screen(page, "book").getByRole("button", { name: /^Tests/ }).click();
    await screen(page, "toc").getByRole("button", { name: "Links" }).click();
    await shown(h, "Links");
    await page.evaluate(() => { (window as unknown as Record<string, unknown>).__delays = { resolve_open_book: 1200 }; });
    await h.frame().locator("#slow").click();
    await expect.poll(async () => (await h.ipc()).some((c) => c.command === "resolve_open_book")).toBe(true);
    // 退出阅读至目录 → 主页，再立刻继续阅读回到同一 Links 标签。
    await page.getByRole("button", { name: "返回Tests", exact: true }).click();
    await onTop(page, "toc");
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await shown(h, "Links");
    // 等待迟到的跨书响应返回并被关闭，不得抢走当前 Links 会话。
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "close_session").length, { timeout: 6000 }).toBe(1);
    await expect.poll(() => h.revoked.size).toBe(1);
    await shown(h, "Links");
    expect(h.active.size).toBe(1);
  });

  test("二轮回归 3：阅读内搜 shutter 先后点同页第 1、2 处命中，系统返回先回第 1 处；重复同命中不增历史；搜索框清除按钮无双叉", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await toolbar(page).getByRole("button", { name: "搜索" }).click();
    await onTop(page, "search");
    const search = screen(page, "search");
    const input = search.getByRole("searchbox", { name: "搜索" });
    await input.fill("shutter");
    // 验证自定义清除按钮可用且原生搜索清除装饰已隐藏。
    const clearBtn = search.getByRole("button", { name: "清除" });
    await expect(clearBtn).toBeVisible();
    await clearBtn.click();
    await expect(input).toHaveValue("");
    await input.fill("shutter");
    await search.getByRole("button", { name: "Many shutters 第 1 处命中" }).click();
    await onTop(page, "reader");
    await shown(h, "Many shutters");
    await expect(h.frame().locator("p:has([data-chimera-flash])")).toContainText("first brass shutter");
    const y1 = await h.frame().locator("body").evaluate(() => window.scrollY);
    expect(y1).toBeLessThan(400);

    // 再点同页第 2 处命中。
    await toolbar(page).getByRole("button", { name: "搜索" }).click();
    await onTop(page, "search");
    await search.getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
    await onTop(page, "reader");
    await shown(h, "Many shutters");
    await expect(h.frame().locator("p:has([data-chimera-flash])")).toContainText("second brass shutter");
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeGreaterThan(1000);

    // 重复点击同一第 2 处命中不制造重复历史。
    await toolbar(page).getByRole("button", { name: "搜索" }).click();
    await onTop(page, "search");
    await search.getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
    await onTop(page, "reader");
    await shown(h, "Many shutters");

    // 首次系统返回回到第 1 处（仍在 Many shutters），二次系统返回回到 Signal Station。
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "reader");
    await shown(h, "Many shutters");
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeLessThan(400);
    expect(await systemBack(page)).toBe(false);
    await onTop(page, "reader");
    await shown(h, "Signal Station");
  });

  test("二轮回归 4：A→Beacon→后退→退出阅读→读 Anchors→最近切回 A，旧前进分支已清空", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await h.frame().getByRole("link", { name: "Beacon" }).click();
    await shown(h, "Beacon");
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Signal Station");
    // 离开阅读页至书库 → 进入 Anchors 阅读 → 最近页面切回 Signal Station。
    await page.getByRole("button", { name: "返回Signal Station", exact: true }).click();
    await onTop(page, "book");
    await page.getByRole("button", { name: "返回书库", exact: true }).click();
    await onTop(page, "library");
    await screen(page, "library").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await shown(h, "Anchors");
    await page.getByRole("button", { name: /最近页面/ }).click();
    await onTop(page, "recent");
    await screen(page, "recent").getByRole("button", { name: /^Signal Station/ }).click();
    await onTop(page, "reader");
    await shown(h, "Signal Station");
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    const sheet = page.getByTestId("phone-sheet");
    await expect(sheet).toBeVisible();
    await expect(sheet.getByRole("button", { name: "前进", exact: true })).toBeDisabled();
  });

  test("二轮回归 5：“更多”内 Shift+Tab/Tab 限制在弹层内，切至查找后直接输入保留焦点", async ({ page }) => {
    await setup(page, { shell: "phone" });
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    const sheet = page.getByTestId("phone-sheet");
    await expect(sheet).toBeVisible();
    // 等弹层初始聚焦落位后连续 Shift+Tab / Tab，焦点始终停留在 .ph-sheet 内。
    await expect.poll(() => page.evaluate(() => Boolean(document.activeElement?.closest(".ph-sheet")))).toBe(true);
    for (let i = 0; i < 4; i += 1) {
      await page.keyboard.press("Shift+Tab");
      expect(await page.evaluate(() => Boolean(document.activeElement?.closest(".ph-sheet")))).toBe(true);
    }
    await page.keyboard.press("Tab");
    expect(await page.evaluate(() => Boolean(document.activeElement?.closest(".ph-sheet")))).toBe(true);
    // 点“查找”关闭弹层并进入页内查找：越过弹层 240ms 收尾定时后，焦点仍在查找框且直接键入有效。
    await sheet.getByRole("button", { name: "查找", exact: true }).click();
    await expect(sheet).toHaveCount(0);
    const findInput = page.locator(".findbar input");
    await expect(findInput).toBeFocused();
    await page.keyboard.type("station");
    await expect(findInput).toHaveValue("station");
  });

  test("二轮回归 6：无历史新书库仅进书籍主页预加载再返回不产生继续阅读卡，真正阅读后才出现", async ({ page }) => {
    const h = await setup(page, { shell: "phone", open: false });
    await onTop(page, "library");
    await expect(page.getByTestId("phone-resume")).toHaveCount(0);
    await screen(page, "library").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await expect(screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ })).toBeEnabled();
    await page.getByRole("button", { name: "返回书库", exact: true }).click();
    await onTop(page, "library");
    await expect(page.getByTestId("phone-resume")).toHaveCount(0);
    await expect(screen(page, "library").getByRole("button", { name: /Anchors/ })).toContainText("还没有读过");
    expect((await h.ipc()).filter((c) => c.command === "position_set")).toHaveLength(0);
    // 真正点“开始阅读”进入阅读页后再返回书库：继续阅读卡出现。
    await screen(page, "library").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await shown(h, "Anchors");
    await page.getByRole("button", { name: "返回Anchors", exact: true }).click();
    await onTop(page, "book");
    await page.getByRole("button", { name: "返回书库", exact: true }).click();
    await onTop(page, "library");
    await expect(page.getByTestId("phone-resume")).toContainText("Anchors");
  });

  for (const hasInitial of [false, true]) {
    test(`三轮回归 1（initial=${hasInitial}）：仅预览书籍主页不写入 session.tabs，重启后不打开预览书，真正阅读就绪后立即落盘`, async ({ page }) => {
      const anchors = BOOKS[1]!;
      const h = await setup(page, { shell: "phone", open: hasInitial });
      if (hasInitial) {
        await page.getByRole("button", { name: "返回Signal Station", exact: true }).click();
        await onTop(page, "book");
        await page.getByRole("button", { name: "返回书库", exact: true }).click();
      }
      await onTop(page, "library");
      await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Anchors/ }).click();
      await onTop(page, "book");
      await expect(screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ })).toBeEnabled();
      // 预览打开必须带 expectedBook 与 recordOpen:false。
      const previewOpen = (await h.ipc()).find((c) => c.command === "open_book" && (c.args as { expectedBook?: string }).expectedBook === anchors.id);
      expect(previewOpen?.args).toMatchObject({ path: anchors.file, expectedBook: anchors.id, recordOpen: false });
      await page.getByRole("button", { name: "返回书库", exact: true }).click();
      await onTop(page, "library");
      // 仅预览不写 position_set，last_opened_at 保持 null，session.tabs 不得包含 Anchors。
      const anchorsOpenedBefore = await page.evaluate(
        (id) => (JSON.parse(sessionStorage.getItem("mock-library") ?? "[]") as { book: string; last_opened_at: number | null }[]).find((b) => b.book === id)?.last_opened_at ?? null,
        anchors.id,
      );
      expect(anchorsOpenedBefore).toBeNull();
      const saved = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]);
      if (hasInitial) {
        expect(saved?.tabs?.map((t: { book: string }) => t.book)).toEqual([signal.id]);
        expect(saved?.active).toBe(0);
      } else {
        expect(saved?.tabs ?? []).toEqual([]);
      }
      // 重载后不重新打开 Anchors；无历史时不出现继续阅读卡；展开宽屏只保留真实阅读的标签。
      await page.reload();
      await onTop(page, "library");
      if (hasInitial) {
        await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "open_book").map((c) => (c.args as { path: string }).path)).toEqual([signal.file]);
      } else {
        await expect(page.getByTestId("phone-resume")).toHaveCount(0);
        expect((await h.ipc()).filter((c) => c.command === "open_book")).toEqual([]);
      }
      await page.setViewportSize({ width: 1100, height: 800 });
      await expect(page.getByTestId("app")).toBeVisible();
      if (hasInitial) {
        await expect(page.getByRole("tab")).toHaveCount(1);
        await expect(page.getByRole("tab", { selected: true })).toContainText("Signal Station");
      } else {
        await expect(page.getByRole("tab")).toHaveCount(0);
      }
      // 回到手机（宽屏未导航，保留原书库栈顶），再真正点击“开始阅读”进入无滚动短页 Anchors：
      // 立即提交带 firstReadSession 的 position_set，更新 last_opened_at 与 session.tabs。
      await page.setViewportSize(PHONE);
      await expect(page.getByTestId("phone-shell")).toBeVisible();
      await onTop(page, "library");
      await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Anchors/ }).click();
      await onTop(page, "book");
      await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
      await onTop(page, "reader");
      await shown(h, "Anchors");
      await expect.poll(async () =>
        (await h.ipc()).some(
          (c) =>
            c.command === "position_set" &&
            (c.args as { locator?: { book?: string }; firstReadSession?: string }).locator?.book === anchors.id &&
            Boolean((c.args as { firstReadSession?: string }).firstReadSession),
        ),
      ).toBe(true);
      await expect.poll(() =>
        page.evaluate(() => (JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]?.tabs ?? []).map((t: { book: string }) => t.book)),
      ).toContain(anchors.id);
      const anchorsOpenedAfter = await page.evaluate(
        (id) => (JSON.parse(sessionStorage.getItem("mock-library") ?? "[]") as { book: string; last_opened_at: number | null }[]).find((b) => b.book === id)?.last_opened_at ?? null,
        anchors.id,
      );
      expect(anchorsOpenedAfter).not.toBeNull();
    });
  }

  test("WP4.2c 1：已有历史书籍仅预览主页不改 last_opened_at 与旧位置、重启保留原书；真正阅读短页立即提交首次阅读并可重启恢复", async ({ page }) => {
    const anchors = BOOKS[1]!;
    const h = await setup(page, { shell: "phone", open: false });
    await onTop(page, "library");
    // 先真正阅读 Anchors 至 Photo notes（/chapter.htm），建立旧历史。
    await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: "Photo notes" }).click();
    await onTop(page, "reader");
    await shown(h, "Chapter");
    await expect.poll(() =>
      page.evaluate((id) => (JSON.parse(sessionStorage.getItem("mock-positions") ?? "{}")[id] as { path?: string } | undefined)?.path ?? null, anchors.id),
    ).toBe("/chapter.htm");
    const anchorsOldTime = await page.evaluate(
      (id) => (JSON.parse(sessionStorage.getItem("mock-library") ?? "[]") as { book: string; last_opened_at: number | null }[]).find((b) => b.book === id)?.last_opened_at ?? null,
      anchors.id,
    );
    expect(anchorsOldTime).not.toBeNull();
    // 回到书库，再真正阅读 Signal Station 至 Beacon，使其成为更新的最近阅读。
    await page.getByRole("button", { name: "返回Anchors", exact: true }).click();
    await onTop(page, "book");
    await page.getByRole("button", { name: "返回书库", exact: true }).click();
    await onTop(page, "library");
    await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Signal Station/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /^Signal Station/ }).click();
    await onTop(page, "toc");
    await screen(page, "toc").getByRole("button", { name: "Beacon" }).click();
    await onTop(page, "reader");
    await shown(h, "Beacon");
    await expect.poll(() =>
      page.evaluate((id) => (JSON.parse(sessionStorage.getItem("mock-positions") ?? "{}")[id] as { path?: string } | undefined)?.path ?? null, signal.id),
    ).toBe("/beacon.htm");
    // 真正关闭后台 Chapter 标签，保留它的阅读记录和前台 Beacon。由应用自己写快照，
    // 避免先恢复两本书更新旧时间，或篡改 sessionStorage 后又被退出快照覆盖。
    await page.setViewportSize({ width: 1100, height: 800 });
    await shown(h, "Beacon");
    await page.getByRole("tab", { name: /Chapter/ }).getByRole("button", { name: /关闭标签/ }).click({ force: true });
    await expect(page.getByRole("tab")).toHaveCount(1);
    await expect(page.getByRole("tab", { selected: true })).toContainText("Beacon");
    await expect.poll(() => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]))
      .toMatchObject({ active: 0, tabs: [{ book: signal.id, locator: { path: "/beacon.htm" } }] });
    await page.setViewportSize(PHONE);
    await page.reload();
    await onTop(page, "library");
    expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["phone.recentPages"]?.[0]))
      .toMatchObject({ book: signal.id, path: "/beacon.htm" });
    await expect(page.getByTestId("phone-resume")).toContainText("Signal Station");
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "open_book").map((c) => (c.args as { path: string }).path)).toEqual([signal.file]);
    await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await expect(screen(page, "book").getByRole("button", { name: /继续阅读/ })).toBeEnabled();
    await page.getByRole("button", { name: "返回书库", exact: true }).click();
    await onTop(page, "library");
    const afterPreviewTime = await page.evaluate(
      (id) => (JSON.parse(sessionStorage.getItem("mock-library") ?? "[]") as { book: string; last_opened_at: number | null }[]).find((b) => b.book === id)?.last_opened_at ?? null,
      anchors.id,
    );
    expect(afterPreviewTime).toBe(anchorsOldTime);
    expect(await page.evaluate((id) => JSON.parse(sessionStorage.getItem("mock-positions") ?? "{}")[id]?.path, anchors.id)).toBe("/chapter.htm");
    expect((await h.ipc()).filter((c) => c.command === "open_book").at(-1)?.args).toMatchObject({
      expectedBook: anchors.id, recordOpen: false, path: anchors.file, locator: { book: anchors.id, path: "/chapter.htm" },
    });
    expect((await h.ipc()).filter((c) => c.command === "position_set")).toHaveLength(0);
    const savedBeforeEnter = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]);
    expect(savedBeforeEnter?.tabs?.map((t: { book: string }) => t.book)).toEqual([signal.id]);
    await expect(page.getByTestId("phone-resume")).toContainText("Signal Station");
    // 再真正进入 Anchors（无滚动短页 Introduction）：立即以 firstReadSession 提交并刷新时间与快照，重启恢复。
    await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: "Introduction" }).click();
    await onTop(page, "reader");
    await shown(h, "Anchors");
    await expect.poll(() =>
      page.evaluate((id) => (JSON.parse(sessionStorage.getItem("mock-library") ?? "[]") as { book: string; last_opened_at: number | null }[]).find((b) => b.book === id)?.last_opened_at ?? 0, anchors.id),
    ).toBeGreaterThan(anchorsOldTime!);
    expect((await h.ipc()).find((c) => c.command === "position_set")?.args).toMatchObject({
      firstReadSession: expect.any(String), locator: { book: anchors.id, path: "/index.htm" },
    });
    await expect.poll(() =>
      page.evaluate(() => (JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]?.tabs ?? []).map((t: { book: string }) => t.book)),
    ).toContain(anchors.id);
    await page.reload();
    await onTop(page, "library");
    await expect.poll(async () => (await h.ipc()).filter((c) => c.command === "open_book").map((c) => (c.args as { path: string }).path)).toContain(anchors.file);
  });

  test("WP4.2c 2：首次阅读 storage 失败重试、在途延迟切书不覆盖他书，且后续普通写省略 firstReadSession", async ({ page }) => {
    const anchors = BOOKS[1]!;
    const big = BOOKS[2]!;
    const h = await setup(page, { shell: "phone", open: false });
    await onTop(page, "library");
    // 1) 注入一次 storage 失败：首次阅读不得降级为普通写入，必须用原 firstReadSession 重试并成功。
    await page.evaluate(() => {
      (window as unknown as Record<string, unknown>).__failPositionQueue = ["storage"];
    });
    await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await shown(h, "Anchors");
    await expect.poll(async () =>
      (await h.ipc()).filter((c) => c.command === "position_set" && (c.args as { locator?: { book?: string } }).locator?.book === anchors.id).length,
    ).toBeGreaterThanOrEqual(2);
    const anchorPosCalls = (await h.ipc())
      .filter((c) => c.command === "position_set" && (c.args as { locator?: { book?: string } }).locator?.book === anchors.id)
      .map((c) => c.args as { firstReadSession?: string });
    expect(anchorPosCalls[0]?.firstReadSession).toBeTruthy();
    expect(anchorPosCalls[1]?.firstReadSession).toBe(anchorPosCalls[0]?.firstReadSession);
    // 成功后导航到下一页：后续普通写入必须省略 firstReadSession。
    await page.getByTestId("phone-endnav").getByRole("button", { name: /Photo notes/ }).click();
    await shown(h, "Chapter");
    await expect.poll(async () => {
      const writes = await page.evaluate(() => (window as unknown as { __positionWrites: { locator: { book: string; path: string }; firstReadSession: string | null }[] }).__positionWrites);
      return writes.find((w) => w.locator.book === anchors.id && w.locator.path === "/chapter.htm") ?? null;
    }).toMatchObject({ firstReadSession: null });
    // 2) 挂起第三本书 Big Contents 的首次提交，在途期间仍排除出 session.tabs，释放后提交且不影响 Anchors。
    await page.getByRole("button", { name: "返回Anchors", exact: true }).click();
    await onTop(page, "book");
    await page.getByRole("button", { name: "返回书库", exact: true }).click();
    await onTop(page, "library");
    const release = await holdPositions(page);
    await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Big Contents/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await shown(h, "Signal Station");
    await expect.poll(async () =>
      (await h.ipc()).some((c) => c.command === "position_set" && (c.args as { locator?: { book?: string }; firstReadSession?: string }).locator?.book === big.id && Boolean((c.args as { firstReadSession?: string }).firstReadSession)),
    ).toBe(true);
    // 在途尚未成功：Big Contents 不得进入 session.tabs，也不得覆盖 Anchors 的已存位置。
    const snapInFlight = await page.evaluate(() => (JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]?.tabs ?? []).map((t: { book: string }) => t.book));
    expect(snapInFlight).toEqual([anchors.id]);
    await release();
    await expect.poll(() =>
      page.evaluate(() => (JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]?.tabs ?? []).map((t: { book: string }) => t.book)),
    ).toEqual([anchors.id, big.id]);
    const anchorPosAfter = await page.evaluate((id) => (JSON.parse(sessionStorage.getItem("mock-positions") ?? "{}")[id] as { path?: string } | undefined)?.path ?? null, anchors.id);
    expect(anchorPosAfter).toBe("/chapter.htm");
  });

  test("WP4.2c 3：预览书籍主页后展开至宽屏，无滚动短页立即提交首次阅读，后续导航省略 firstReadSession 并支持重启恢复", async ({ page }) => {
    const anchors = BOOKS[1]!;
    const h = await setup(page, { shell: "phone", open: false });
    await onTop(page, "library");
    await screen(page, "library").getByLabel("全部书籍").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await expect(screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ })).toBeEnabled();
    expect((await h.ipc()).filter((c) => c.command === "position_set")).toHaveLength(0);
    // 直接展开至宽屏（未点“开始阅读”）：宽屏正文可见并就绪后立即无滚动提交首次阅读。
    await page.setViewportSize({ width: 1100, height: 800 });
    await expect(page.getByTestId("app")).toBeVisible();
    await shown(h, "Anchors");
    await expect.poll(async () => {
      const writes = await page.evaluate(() => (window as unknown as { __positionWrites: { locator: { book: string; path: string }; firstReadSession: string | null }[] }).__positionWrites);
      return writes.find((w) => w.locator.book === anchors.id && w.firstReadSession !== null) ?? null;
    }).not.toBeNull();
    await expect.poll(() =>
      page.evaluate(() => (JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]?.tabs ?? []).map((t: { book: string }) => t.book)),
    ).toEqual([anchors.id]);
    // 宽屏内继续导航：后续写入省略 firstReadSession，重启后恢复到新页面。
    await openToc(page, null, "Photo notes");
    await shown(h, "Chapter");
    await expect.poll(async () => {
      const writes = await page.evaluate(() => (window as unknown as { __positionWrites: { locator: { book: string; path: string }; firstReadSession: string | null }[] }).__positionWrites);
      return writes.find((w) => w.locator.book === anchors.id && w.locator.path === "/chapter.htm") ?? null;
    }).toMatchObject({ firstReadSession: null });
    await page.reload();
    await shown(h, "Chapter");
    await expect(page.getByRole("tab", { selected: true })).toHaveText("Chapter");
    await expect(page.getByRole("button", { name: "切换书" })).toContainText("Anchors");
    expect((await h.ipc()).filter((c) => c.command === "open_book").map((c) => c.args)).toEqual([
      { path: anchors.file, expectedBook: anchors.id, locator: expect.objectContaining({ book: anchors.id, path: "/chapter.htm" }) },
    ]);
  });

  test("WP4.2c 4：同书首次写挂起，另开 Beacon 再回原标签读 Logbook，旧位置不能抢回", async ({ page }) => {
    const h = await setup(page, { shell: "phone", open: false });
    await previewHome(page, "Signal Station");
    const release = await holdPositions(page);
    await page.setViewportSize({ width: 1100, height: 800 });
    await shown(h, "Signal Station");
    await expect.poll(() => positionCalls(h)).toMatchObject([
      { firstReadSession: expect.any(String), locator: { book: signal.id, path: "/index.htm" } },
    ]);
    await openToc(page, "Signal Station", "Beacon", [MOD]);
    await shown(h, "Beacon");
    // 等实际采集到 Beacon 的位置。此时快照只能包含普通标签，切换会触发该书立即写入。
    await expect.poll(() => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]))
      .toMatchObject({ tabs: [{ book: signal.id, locator: { path: "/beacon.htm", progress: expect.any(Number) } }] });
    await page.getByRole("tab", { name: /Signal Station/ }).click();
    await shown(h, "Signal Station");
    await openToc(page, "Signal Station", "Logbook");
    await shown(h, "Logbook");
    await expect(page.getByRole("tab", { selected: true })).toHaveText("Logbook");
    expect(await positionCalls(h)).toHaveLength(1);
    await release();
    await expect.poll(() => page.evaluate(id => JSON.parse(sessionStorage.getItem("mock-positions") ?? "{}")[id]?.path, signal.id))
      .toBe("/log.htm");
    const calls = await positionCalls(h);
    expect(calls.slice(1).every(c => !("firstReadSession" in c) && c.locator.path === "/log.htm")).toBe(true);
    await page.reload();
    await shown(h, "Logbook");
    await expect(page.getByRole("tab", { selected: true })).toHaveText("Logbook");
    await expect(page.getByRole("tab", { name: /Beacon/ })).toHaveCount(1);
  });

  for (const code of ["session_closed", "invalid_input", "not_found"]) {
    test(`WP4.2c 5：首次提交收到 ${code} 后，翻页、退出和重启都不重发或转为普通写`, async ({ page }) => {
      const h = await setup(page, { shell: "phone", open: false });
      const resume = await previewHome(page);
      await page.evaluate(error => { (window as unknown as Record<string, unknown>).__failPositionQueue = [error]; }, code);
      await resume.click();
      await shown(h, "Anchors");
      await expect.poll(() => positionCalls(h)).toHaveLength(1);
      await page.getByTestId("phone-endnav").getByRole("button", { name: /Photo notes/ }).click();
      await shown(h, "Chapter");
      await page.getByRole("button", { name: "返回Anchors", exact: true }).click();
      await page.getByRole("button", { name: "返回书库", exact: true }).click();
      await onTop(page, "library");
      await expect(page.getByTestId("phone-resume")).toHaveCount(0);
      await page.evaluate(() => window.dispatchEvent(new Event("pagehide")));
      expect(await positionCalls(h)).toMatchObject([{ firstReadSession: expect.any(String), locator: { path: "/index.htm" } }]);
      await page.reload();
      await onTop(page, "library");
      await expect(screen(page, "library").getByRole("button", { name: /^Anchors/ })).toContainText("还没有读过");
      expect((await h.ipc()).filter(c => c.command === "open_book")).toEqual([]);
      const settings = await page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}"));
      expect(settings["session.tabs"]?.tabs ?? []).toEqual([]);
      expect(settings["phone.recentPages"] ?? []).toEqual([]);
    });
  }

  for (const action of ["pagehide", "reload"]) {
    test(`WP4.2c 6：storage 回滚等待期触发 ${action}，同会话立即提交短页并恢复`, async ({ page }) => {
      const anchors = BOOKS[1]!;
      const h = await setup(page, { shell: "phone", open: false });
      const resume = await previewHome(page);
      await page.evaluate(event => {
        const w = window as unknown as {
          __failPositionQueue: string[];
          __ipcLog: { command: string; args: PositionCall }[];
          chimeraInvoke: (command: string, args: unknown) => Promise<unknown>;
        };
        w.__failPositionQueue = ["storage"];
        const invoke = w.chimeraInvoke;
        w.chimeraInvoke = async (command, args) => {
          try {
            return await invoke(command, args);
          } catch (error) {
            if (command === "position_set") {
              // 在回滚回执的下一轮事件中退出，早于首次重试定时器。
              setTimeout(() => {
                sessionStorage.setItem("rollback", event);
                if (event === "reload") location.reload();
                else {
                  window.dispatchEvent(new Event("pagehide"));
                  const calls = w.__ipcLog.filter(c => c.command === "position_set");
                  sessionStorage.setItem("same-session", String(calls.length === 2 &&
                    !!calls[0]?.args.firstReadSession && calls[0].args.firstReadSession === calls[1]?.args.firstReadSession));
                }
              }, 0);
            }
            throw error;
          }
        };
      }, action);
      if (action === "reload") {
        await Promise.all([page.waitForEvent("load"), resume.click()]);
      } else {
        await resume.click();
        await shown(h, "Anchors");
        await expect.poll(() => page.evaluate(() => sessionStorage.getItem("same-session"))).toBe("true");
        await page.reload();
      }
      await onTop(page, "library");
      expect(await page.evaluate(() => sessionStorage.getItem("rollback"))).toBe(action);
      await expect.poll(async () => (await h.ipc()).filter(c => c.command === "open_book").map(c => c.args)).toMatchObject([
        { path: anchors.file, expectedBook: anchors.id, locator: { book: anchors.id, path: "/index.htm" } },
      ]);
      expect(await page.evaluate(id => JSON.parse(sessionStorage.getItem("mock-positions") ?? "{}")[id]?.path, anchors.id))
        .toBe("/index.htm");
    });
  }

  test("WP4.2c 7：预载后登记另一本书不撤销原资格，直接选非默认页立即提交", async ({ page }) => {
    const h = await setup(page, { shell: "phone", open: false });
    await previewHome(page);
    await page.getByRole("button", { name: "返回书库", exact: true }).click();
    await screen(page, "library").getByRole("button", { name: "添加书籍", exact: true }).click();
    await expect.poll(async () => (await h.ipc()).find(c => c.command === "library_add")?.args).toEqual({ path: signal.file });
    await previewHome(page);
    await screen(page, "book").getByRole("button", { name: "Photo notes" }).click();
    await shown(h, "Chapter");
    await expect.poll(() => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]?.tabs), { timeout: 950 })
      .toMatchObject([{ book: BOOKS[1]!.id, locator: { path: "/chapter.htm" } }]);
    expect((await positionCalls(h))[0]).toMatchObject({ firstReadSession: expect.any(String), locator: { path: "/chapter.htm" } });
    expect((await h.ipc()).filter(c => c.command === "open_book")).toHaveLength(1);
  });

  test.describe("预载登记与活动阅读", () => {
    const anchors = BOOKS[1]!;
    const pick = async (page: Page, file: string) => page.evaluate(path => {
      (window as unknown as Record<string, unknown>).__pick = path;
    }, file);
    const snapshot = (page: Page) => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings") ?? "{}")["session.tabs"]);
    const opens = async (h: Harness) => (await h.ipc()).filter(c => c.command === "open_book").map(c => c.args);
    const closes = async (h: Harness) => (await h.ipc()).filter(c => c.command === "close_session").map(c => c.args);
    const saved = (page: Page) => page.evaluate(id => ({
      position: JSON.parse(sessionStorage.getItem("mock-positions") ?? "{}")[id]?.path,
      time: JSON.parse(sessionStorage.getItem("mock-library") ?? "[]").find((b: { book: string }) => b.book === id)?.last_opened_at,
    }), anchors.id);
    async function toLibrary(page: Page) {
      await page.getByRole("button", { name: /^返回(Anchors|Signal Station)$/ }).click();
      await onTop(page, "book");
      await page.getByRole("button", { name: "返回书库", exact: true }).click();
      await onTop(page, "library");
    }

    for (const change of ["新路径", "同路径", "移出后原址重加"]) {
      test(`主页预载后${change}，仅新会话可提交首次阅读，重启恢复 Chapter`, async ({ page }) => {
        const h = await setup(page, { shell: "phone", open: false });
        const resume = await previewHome(page);
        const file = change === "新路径" ? anchors.file.replace("/books/", "/moved/") : anchors.file;
        await pick(page, file);
        await page.getByRole("button", { name: "书的操作" }).click();
        if (change === "移出后原址重加") {
          await page.getByRole("button", { name: "从书库移出" }).click();
          await onTop(page, "library");
          await expect(screen(page, "library").getByRole("button", { name: /^Anchors/ })).toHaveCount(0);
          await page.getByRole("button", { name: "添加书籍", exact: true }).click();
          await previewHome(page);
        } else {
          await page.getByRole("button", { name: "重新定位…", exact: true }).click();
        }
        await expect.poll(() => opens(h)).toEqual([
          { expectedBook: anchors.id, path: anchors.file, recordOpen: false },
          { expectedBook: anchors.id, path: file, recordOpen: false },
        ]);
        await expect.poll(() => closes(h)).toEqual([{ session: "S1" }]);
        expect(await positionCalls(h)).toEqual([]);
        expect((await snapshot(page))?.tabs ?? []).toEqual([]);
        expect((await saved(page)).time).toBeNull();
        await resume.click();
        await shown(h, "Anchors");
        await expect.poll(() => positionCalls(h)).toMatchObject([{ firstReadSession: "S2", locator: { path: "/index.htm" } }]);
        await page.getByTestId("phone-endnav").getByRole("button", { name: /Photo notes/ }).click();
        await shown(h, "Chapter");
        await expect.poll(() => saved(page)).toEqual({ position: "/chapter.htm", time: expect.any(Number) });
        await toLibrary(page);
        await expect(page.getByTestId("phone-resume")).toContainText("Chapter");
        await expect.poll(() => snapshot(page)).toMatchObject({ active: 0, tabs: [{ book: anchors.id, file, locator: { path: "/chapter.htm" } }] });
        expect((await positionCalls(h)).filter(c => c.firstReadSession)).toHaveLength(1);
        await page.reload();
        await onTop(page, "library");
        await expect.poll(() => opens(h)).toEqual([
          { expectedBook: anchors.id, path: file, locator: expect.objectContaining({ path: "/chapter.htm" }) },
        ]);
        expect((await saved(page)).position).toBe("/chapter.htm");
        await page.getByTestId("phone-resume").click();
        await shown(h, "Chapter");
      });
    }

    test("首次提交挂起时同路径重登记，迟到回执不能提升旧预载或占用新会话", async ({ page }) => {
      const h = await setup(page, { shell: "phone", open: false });
      const resume = await previewHome(page);
      const release = await holdPositions(page);
      await resume.click();
      await shown(h, "Anchors");
      await expect.poll(() => positionCalls(h)).toMatchObject([{ firstReadSession: "S1" }]);
      await page.getByRole("button", { name: "返回Anchors" }).click();
      await onTop(page, "book");
      await pick(page, anchors.file);
      await page.getByRole("button", { name: "书的操作" }).click();
      await page.getByRole("button", { name: "重新定位…" }).click();
      await expect.poll(() => opens(h)).toHaveLength(2);
      await expect(resume).toBeEnabled();
      await screen(page, "book").getByRole("button", { name: "Photo notes" }).click();
      await shown(h, "Chapter");
      expect((await snapshot(page))?.tabs ?? []).toEqual([]);
      await release();
      await expect.poll(() => saved(page)).toEqual({ position: "/chapter.htm", time: expect.any(Number) });
      expect((await positionCalls(h)).map(c => c.firstReadSession)).toEqual(["S1", "S2"]);
      await expect.poll(() => closes(h)).toEqual([{ session: "S1" }]);
      await expect.poll(() => snapshot(page)).toMatchObject({ tabs: [{ book: anchors.id, locator: { path: "/chapter.htm" } }] });
    });

    test("重定位未返回时点章节，等待新登记后在新预载会话里阅读", async ({ page }) => {
      const h = await setup(page, { shell: "phone", open: false });
      await previewHome(page);
      const file = anchors.file.replace("/books/", "/moved/");
      await pick(page, file);
      await page.evaluate(() => {
        const w = window as unknown as Record<string, unknown>;
        w.__holdRegistration = new Promise<void>(resolve => { w.__finishRegistration = resolve; });
      });
      await page.getByRole("button", { name: "书的操作" }).click();
      await page.getByRole("button", { name: "重新定位…" }).click();
      await expect.poll(async () => (await h.ipc()).find(c => c.command === "library_add")?.args)
        .toEqual({ path: file, expectedBook: anchors.id });
      await screen(page, "book").getByRole("button", { name: "Photo notes" }).click();
      await page.evaluate(() => (window as unknown as { __finishRegistration(): void }).__finishRegistration());
      await onTop(page, "reader");
      await shown(h, "Chapter");
      expect(await opens(h)).toEqual([
        { expectedBook: anchors.id, path: anchors.file, recordOpen: false },
        { expectedBook: anchors.id, path: file, recordOpen: false },
      ]);
      await expect.poll(() => positionCalls(h)).toMatchObject([{ firstReadSession: "S2", locator: { path: "/chapter.htm" } }]);
      await expect.poll(() => snapshot(page)).toMatchObject({ tabs: [{ book: anchors.id, file, locator: { path: "/chapter.htm" } }] });
    });

    test("正式阅读后重定位保留标签和进度，移出重加原书也保留时间与位置", async ({ page }) => {
      const h = await setup(page, { shell: "phone", open: false });
      await previewHome(page);
      await screen(page, "book").getByRole("button", { name: "Photo notes" }).click();
      await shown(h, "Chapter");
      await expect.poll(() => saved(page)).toEqual({ position: "/chapter.htm", time: expect.any(Number) });
      const before = await saved(page);
      await page.getByRole("button", { name: "返回Anchors" }).click();
      await onTop(page, "book");
      const file = anchors.file.replace("/books/", "/moved/");
      await pick(page, file);
      await page.getByRole("button", { name: "书的操作" }).click();
      await page.getByRole("button", { name: "重新定位…" }).click();
      await expect.poll(() => snapshot(page)).toMatchObject({ tabs: [{ book: anchors.id, file, locator: { path: "/chapter.htm" } }] });
      await page.getByRole("button", { name: "书的操作" }).click();
      await page.getByRole("button", { name: "从书库移出" }).click();
      await onTop(page, "library");
      await expect.poll(async () => (await snapshot(page)).tabs).toEqual([]);
      await page.getByRole("button", { name: "添加书籍", exact: true }).click();
      await expect.poll(() => saved(page)).toEqual(before);
      await (await previewHome(page)).click();
      await shown(h, "Chapter");
      expect(await opens(h)).toHaveLength(1);
      expect(await closes(h)).toEqual([]);
      expect((await positionCalls(h)).filter(c => c.firstReadSession)).toHaveLength(1);
    });

    test("查看已有标签的书籍主页与搜本书不改变继续阅读和快照，真正阅读才切换", async ({ page }) => {
      const h = await setup(page, { shell: "phone", open: false });
      await (await previewHome(page)).click();
      await shown(h, "Anchors");
      await expect.poll(() => snapshot(page)).toMatchObject({ active: 0, tabs: [{ book: anchors.id }] });
      await toLibrary(page);
      await (await previewHome(page, signal.title)).click();
      await shown(h, "Signal Station");
      await expect.poll(() => snapshot(page)).toMatchObject({ active: 1, tabs: [{ book: anchors.id }, { book: signal.id }] });
      await toLibrary(page);
      await expect(page.getByTestId("phone-resume")).toContainText("Signal Station");
      await previewHome(page);
      await page.getByRole("button", { name: "返回书库", exact: true }).click();
      await onTop(page, "library");
      await expect(page.getByTestId("phone-resume")).toContainText("Signal Station");
      expect((await snapshot(page)).active).toBe(1);
      await page.setViewportSize({ width: 1100, height: 800 });
      await expect(page.getByTestId("app")).toBeVisible();
      await shown(h, "Signal Station");
      await expect(page.getByRole("tab", { selected: true })).toHaveText("Signal Station");
      await page.setViewportSize(PHONE);
      await onTop(page, "library");
      await previewHome(page);
      await screen(page, "book").getByRole("button", { name: "搜本书" }).click();
      await screen(page, "search").getByRole("searchbox").fill("chapter");
      await expect.poll(async () => (await h.ipc()).find(c => c.command === "search_start")?.args)
        .toMatchObject({ request: { scope: { type: "session", session: "S1" } } });
      await screen(page, "search").getByRole("button", { name: "取消" }).click();
      await onTop(page, "book");
      expect((await snapshot(page)).active).toBe(1);
      await screen(page, "book").getByRole("button", { name: "返回书库", exact: true }).click();
      await onTop(page, "library");
      await expect(page.getByTestId("phone-resume")).toContainText("Signal Station");
      await (await previewHome(page)).click();
      await onTop(page, "reader");
      await shown(h, "Anchors");
      await expect.poll(async () => (await snapshot(page)).active).toBe(0);
      expect(await opens(h)).toHaveLength(2);
      await toLibrary(page);
      await expect(page.getByTestId("phone-resume")).toContainText("Anchors");
    });

    test("后台恢复首个文档未就绪就展开，初始化后折回仍在书库，宽屏真实导航后折回显示新页", async ({ page }) => {
      const h = await setup(page, { shell: "phone", open: false, settings: {
        "session.tabs": { active: 0, tabs: [{ book: signal.id, file: signal.file, kind: "page", locator: { book: signal.id, path: "/index.htm" } }] },
      } });
      // 先确认初次启动的请求已完成，拦截的一定是随后重载的文档。
      await expect(h.frame().locator("h1")).toHaveText("Signal Station");
      let release!: () => void;
      const held = new Promise<void>(resolve => { release = resolve; });
      let blocked = false;
      await page.route("**/index.htm", async route => {
        blocked = true;
        await held;
        await route.fallback();
      }, { times: 1 });
      try {
        await page.reload({ waitUntil: "domcontentloaded" });
        await onTop(page, "library");
        await expect.poll(() => blocked).toBe(true);
        await page.setViewportSize({ width: 1100, height: 800 });
        await expect(page.getByTestId("app")).toBeVisible();
      } finally {
        release();
      }
      await shown(h, "Signal Station");
      await page.setViewportSize(PHONE);
      await expect(page.getByTestId("phone-shell")).toBeVisible();
      await onTop(page, "library");
      await page.setViewportSize({ width: 1100, height: 800 });
      await expect(page.getByTestId("app")).toBeVisible();
      await shown(h, "Signal Station");
      await openToc(page, "Signal Station", "Beacon");
      await shown(h, "Beacon");
      await page.setViewportSize(PHONE);
      await onTop(page, "reader");
      await shown(h, "Beacon");
    });
  });

  test("三轮回归 2：跨书连续系统返回裁掉 trail 后退出再重进，切回 Signal Station 前进不得回旧 Beacon", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station", exact: true }).click();
    await page.getByRole("button", { name: "返回书库", exact: true }).click();
    await onTop(page, "library");
    await screen(page, "library").getByRole("button", { name: /^Anchors/ }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await shown(h, "Anchors");
    // 最近页面回 Signal Station → 点 Beacon → 系统返回两次（Beacon→Signal Station→Anchors）。
    await page.getByRole("button", { name: /最近页面/ }).click();
    await onTop(page, "recent");
    await screen(page, "recent").getByRole("button", { name: /^Signal Station/ }).click();
    await onTop(page, "reader");
    await shown(h, "Signal Station");
    await h.frame().getByRole("link", { name: "Beacon" }).click();
    await shown(h, "Beacon");
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Signal Station");
    expect(await systemBack(page)).toBe(false);
    await shown(h, "Anchors");
    // 退出阅读至 Anchors 主页并重新继续阅读，再从最近页面切回 Signal Station：旧 Beacon 前进分支已清除。
    await page.getByRole("button", { name: "返回Anchors", exact: true }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
    await onTop(page, "reader");
    await shown(h, "Anchors");
    await page.getByRole("button", { name: /最近页面/ }).click();
    await onTop(page, "recent");
    await screen(page, "recent").getByRole("button", { name: /^Signal Station/ }).click();
    await onTop(page, "reader");
    await shown(h, "Signal Station");
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    const sheet = page.getByTestId("phone-sheet");
    await expect(sheet).toBeVisible();
    await expect(sheet.getByRole("button", { name: "前进", exact: true })).toBeDisabled();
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

  test("三轮回归 3：844×390 横屏“更多”内 Tab/Shift+Tab 每个焦点均在可视视口内，且不扰动底层书页滚动", async ({ page }) => {
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station", exact: true }).click();
    await screen(page, "book").getByRole("button", { name: /^Tests/ }).click();
    await screen(page, "toc").getByRole("button", { name: "Long reading" }).click();
    await onTop(page, "reader");
    await shown(h, "Long reading");
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, 500));
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeGreaterThanOrEqual(450);
    // scrollY 在 iframe 中同步变化。先确认外壳已收到向下滚动，避免两次滚动合并成一次。
    await expect(page.locator(".ph-reader")).toHaveAttribute("data-chrome", "false");
    // 向上轻滚显示工具栏再打开“更多”，记录底层滚动位置。
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, 440));
    await expect(page.locator(".ph-reader")).toHaveAttribute("data-chrome", "true");
    const scrollBefore = await h.frame().locator("body").evaluate(() => window.scrollY);
    await toolbar(page).getByRole("button", { name: "更多" }).click();
    const sheet = page.getByTestId("phone-sheet");
    await expect(sheet).toBeVisible();
    await expect.poll(() => page.evaluate(() => Boolean(document.activeElement?.closest(".ph-sheet")))).toBe(true);
    await expect.poll(() => sheet.evaluate((el) => el.getBoundingClientRect().bottom <= window.innerHeight + 1)).toBe(true);
    const checkVisible = () =>
      page.evaluate(() => {
        const el = document.activeElement;
        const box = el?.closest(".ph-sheet")?.getBoundingClientRect();
        if (!el || !box) return { inSheet: false, visible: false, label: "" };
        const rect = el.getBoundingClientRect();
        return {
          inSheet: true,
          visible: rect.top >= Math.max(0, box.top - 1) && rect.bottom <= Math.min(window.innerHeight, box.bottom + 1) && rect.height > 0,
          label: el.getAttribute("aria-label") || el.textContent?.trim() || "",
        };
      });
    // 正向 Tab 循环 24 步覆盖全部控件并回绕，每一步都留在弹层内且完全可见。
    for (let i = 0; i < 24; i += 1) {
      const cur = await checkVisible();
      expect(cur.inSheet, `Tab #${i} (${cur.label})`).toBe(true);
      expect(cur.visible, `Tab #${i} (${cur.label})`).toBe(true);
      await page.keyboard.press("Tab");
    }
    // 反向 Shift+Tab 循环 18 步同样留在弹层内且完全可见。
    for (let i = 0; i < 18; i += 1) {
      await page.keyboard.press("Shift+Tab");
      const cur = await checkVisible();
      expect(cur.inSheet, `Shift+Tab #${i} (${cur.label})`).toBe(true);
      expect(cur.visible, `Shift+Tab #${i} (${cur.label})`).toBe(true);
    }
    // 底层书页滚动位置未受影响。
    expect(await h.frame().locator("body").evaluate(() => window.scrollY)).toBe(scrollBefore);
    // 切至查找仍保持焦点交接。
    await sheet.getByRole("button", { name: "查找", exact: true }).click();
    await expect(sheet).toHaveCount(0);
    const findInput = page.locator(".findbar input");
    await expect(findInput).toBeFocused();
    await page.keyboard.type("watchkeeper");
    await expect(findInput).toHaveValue("watchkeeper");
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

  test("评审回归 4：脚本自导航改查询后跨 600px 与 480px 重挂保留新查询、位置与前后历史", async ({ page }) => {
    await page.addInitScript(() => {
      if (window !== window.top) window.navigation?.addEventListener("navigate", (event) => event.stopImmediatePropagation(), true);
    });
    await page.setViewportSize({ width: 1000, height: 800 });
    const h = await setup(page);
    await openToc(page, "Tests", "Links");
    await h.frame().locator("#query").click();
    await expect(h.frame().locator("#second")).toBeInViewport();
    const queryOf = () => h.frame().locator("body").evaluate(() => {
      const doc = location.href.split("#", 1)[0]!;
      const q = doc.indexOf("?");
      return q < 0 ? null : doc.slice(q + 1);
    });
    await h.frame().locator("body").evaluate(() => { location.search = "?view=3&source=x%23y"; });
    await expect.poll(queryOf).toBe("view=3&source=x%23y");
    await h.frame().locator("body").evaluate(() => window.scrollTo(0, 1650));
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeGreaterThan(1500);
    // 等待节流位置上报落地，再跨 600px 与 480px 切换外壳。
    await page.waitForTimeout(480);

    await page.setViewportSize({ width: 500, height: 800 });
    await onTop(page, "reader");
    await shown(h, "Links");
    expect(await queryOf()).toBe("view=3&source=x%23y");
    await expect.poll(() => h.frame().locator("body").evaluate(() => window.scrollY)).toBeGreaterThan(1400);

    // 切到横屏（高 < 480）再到宽屏：不回旧 ?view=2，且一次后退直接回 ?view=2（不增多余步），前进回 ?view=3。
    await page.setViewportSize({ width: 900, height: 420 });
    await onTop(page, "reader");
    await shown(h, "Links");
    expect(await queryOf()).toBe("view=3&source=x%23y");

    await page.setViewportSize({ width: 1000, height: 800 });
    await expect(page.getByTestId("app")).toBeVisible();
    await shown(h, "Links");
    expect(await queryOf()).toBe("view=3&source=x%23y");
    await page.getByRole("button", { name: "后退" }).click();
    await expect.poll(queryOf).toBe("view=2&source=a%23b");
    await page.getByRole("button", { name: "前进" }).click();
    await expect.poll(queryOf).toBe("view=3&source=x%23y");
  });

  test("评审回归 5：宽屏 A/B 全库搜索切到手机点 B 第 4 处命中，保留定位高亮与返回选中状态", async ({ page }) => {
    const anchors = BOOKS[1]!;
    await page.setViewportSize({ width: 1000, height: 800 });
    const h = await setup(page);
    // 先打开第二本书 B（Anchors），再切回 A（Signal Station）作为当前激活标签。
    await activity(page, "书库").click();
    await page.getByTestId("left-panel").getByRole("button", { name: "Anchors", exact: true }).click();
    await expect(page.getByRole("tab")).toHaveCount(2);
    await page.getByRole("tab", { name: /Signal Station/ }).click();
    await shown(h, "Signal Station");
    // 构造跨书全库报告：B 的 /notes.htm 有 5 处命中。
    await page.evaluate((bId) => {
      const matches = Array.from({ length: 5 }, (_, i) => ({
        snippet: { text: `Entry ${i + 1} records lantern mark #${i + 1} along the harbor pier.`, highlights: [[16, 23]] },
        locator: { book: bId, path: "/notes.htm", css: `#m${i + 1}`, quote: { prefix: `Entry ${i + 1} records `, exact: `lantern mark #${i + 1}`, suffix: " along" } },
      }));
      (window as unknown as Record<string, unknown>).__report = {
        schema_version: 1,
        unavailable_books: [],
        groups: [
          {
            book: bId,
            total_pages: 1,
            hits: [
              {
                book: bId,
                path: "/notes.htm",
                title: "Anchor notes",
                section_path: ["Anchors", "Anchor notes"],
                snippet: matches[0]!.snippet,
                locator: matches[0]!.locator,
                match_count: 5,
                score: 2,
                matches,
                matches_total: 5,
              },
            ],
          },
        ],
      };
    }, anchors.id);
    await activity(page, "搜索").click();
    await page.getByTestId("left-panel").locator(".sopts").getByRole("button", { name: "书库", exact: true }).click();
    await page.getByRole("textbox", { name: "搜索全文" }).fill("lantern");
    await expect(page.getByTestId("left-panel").getByRole("status")).toContainText("5 处");

    // 折叠到手机：展开剩余命中并点击 B 的第 4 处。
    await page.setViewportSize({ width: 500, height: 800 });
    await onTop(page, "search");
    const search = screen(page, "search");
    await search.getByRole("button", { name: /还有 2 处/ }).click();
    await search.getByRole("button", { name: "Anchor notes 第 4 处命中" }).click();
    await onTop(page, "reader");
    await shown(h, "Anchor notes");
    await expect(h.frame().locator("p:has([data-chimera-flash])")).toContainText("lantern mark #4");
    // 回到搜索页：第 4 处仍展开且保持选中。
    await toolbar(page).getByRole("button", { name: "搜索" }).click();
    await onTop(page, "search");
    await expect(search.getByRole("button", { name: "Anchor notes 第 4 处命中" })).toHaveAttribute("aria-current", "true");
    // 改变查询词仍正常清空旧结果。
    await search.getByRole("searchbox", { name: "搜索" }).fill("");
    await expect(search.getByRole("button", { name: "Anchor notes 第 4 处命中" })).toHaveCount(0);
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

  test("二轮回归 2：手机退至书籍主页→宽屏同书同会话导航至 Beacon→折回手机应进入新阅读页", async ({ page }) => {
    await page.setViewportSize(PHONE);
    const h = await setup(page, { shell: "phone" });
    await page.getByRole("button", { name: "返回Signal Station", exact: true }).click();
    await onTop(page, "book");
    // 未导航直接展开再折回：保留书籍主页。
    await page.setViewportSize({ width: 1000, height: 800 });
    await expect(page.getByTestId("app")).toBeVisible();
    await shown(h, "Signal Station");
    await page.setViewportSize(PHONE);
    await expect(page.getByTestId("phone-shell")).toBeVisible();
    await onTop(page, "book");
    // 再次展开并在同书同会话点击 Beacon，折回手机不得复用旧书籍主页栈。
    await page.setViewportSize({ width: 1000, height: 800 });
    await expect(page.getByTestId("app")).toBeVisible();
    await shown(h, "Signal Station");
    await h.frame().getByRole("link", { name: "Beacon" }).click();
    await shown(h, "Beacon");
    await page.setViewportSize(PHONE);
    await expect(page.getByTestId("phone-shell")).toBeVisible();
    await onTop(page, "reader");
    await shown(h, "Beacon");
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
    await screen(page, "toc").getByRole("button", { name: "Long reading" }).click();
    await shown(h, "Long reading");
    await snap(page, "phone-04-reader", browserName);
    await h.frame().locator("body").evaluate(async () => {
      for (let y = 100; y <= 900; y += 100) { window.scrollTo(0, y); await new Promise((r) => requestAnimationFrame(r)); }
    });
    await expect(page.locator(".ph-reader")).toHaveAttribute("data-chrome", "false");
    await snap(page, "phone-05-immersive", browserName);
    await page.getByRole("button", { name: "显示工具栏" }).click();
    await expect(page.locator(".ph-reader")).toHaveAttribute("data-chrome", "true");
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
    await shown(h, "Long reading");
    await page.getByRole("button", { name: "加入书签" }).click();
    await toolbar(page).getByRole("button", { name: "书签" }).click();
    await snap(page, "phone-10-bookmarks", browserName);
    await page.emulateMedia({ colorScheme: "dark" });
    await screen(page, "bookmarks").getByRole("button", { name: /^返回/ }).click();
    await onTop(page, "reader");
    await snap(page, "phone-11-dark-reader", browserName);
    await screen(page, "reader").getByRole("button", { name: "返回Tests" }).click();
    await onTop(page, "toc");
    await screen(page, "toc").getByRole("button", { name: "返回Signal Station" }).click();
    await onTop(page, "book");
    await screen(page, "book").getByRole("button", { name: "返回书库" }).click();
    await onTop(page, "library");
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
