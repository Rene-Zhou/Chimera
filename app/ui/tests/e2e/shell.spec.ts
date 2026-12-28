import { expect, test } from "@playwright/test";
import { BOOKS, MOD, openToc, setup } from "./harness";

test("打开书 → 目录 → 点击条目显示页面", async ({ page }) => {
  const h = await setup(page, { open: false });
  await expect(page.getByRole("heading", { name: "打开一本 CHM 开始阅读" })).toBeVisible();
  await page.getByRole("button", { name: "打开文件…" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(page.getByRole("tab", { selected: true })).toContainText("Beacon");
  await expect(page.getByRole("treeitem", { name: "Beacon", exact: true }).locator("[data-toc-icon]")).toHaveAttribute("data-toc-icon", "9");
  await expect(page.getByRole("treeitem", { name: "Logbook", exact: true }).locator("[data-toc-icon]")).toHaveAttribute("data-toc-icon", "11");
  // 当前页在目录中高亮，章节路径显示祖先
  await expect(page.getByRole("treeitem", { name: "Beacon", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("navigation", { name: "章节路径" })).toContainText("Signal Station");
  // 键盘：↓ 移动到 Logbook，Enter 打开
  await page.getByRole("treeitem", { name: "Beacon", exact: true }).focus();
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  expect(h.dialogs).toEqual([]);
});

test("目录筛选与记住展开状态", async ({ page }) => {
  const h = await setup(page);
  await page.getByPlaceholder(/筛选目录/).fill("many");
  await expect(page.getByRole("treeitem")).toHaveCount(2);
  await page.getByRole("treeitem", { name: "Many shutters" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  await page.getByPlaceholder(/筛选目录/).fill("zzz");
  await expect(page.getByText("目录中没有“zzz”。")).toBeVisible();
  await page.getByPlaceholder(/筛选目录/).fill("");
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  const tests = page.getByRole("treeitem", { name: "Tests" });
  await expect(tests).toHaveAttribute("aria-expanded", "true");
  // C8 自动展开祖先只改界面状态；用户的展开、收起才写回
  expect((await h.ipc()).some((c) => c.command === "toc_expansion_set")).toBe(false);
  await tests.locator(".tw").click();
  await expect(tests).toHaveAttribute("aria-expanded", "false");
  await tests.locator(".tw").click();
  await expect(tests).toHaveAttribute("aria-expanded", "true");
  // 展开状态经 toc_expansion_set 持久化（不再写入设置键 toc.expanded）
  await expect.poll(async () => (await h.ipc()).some((c) => c.command === "toc_expansion_set" && (c.args as { ids: number[] }).ids.includes(3))).toBe(true);
  expect((await h.ipc()).some((c) => c.command === "settings_merge" && JSON.stringify(c.args).includes("toc.expanded"))).toBe(false);
});

test("搜索 → 点击命中跳到这一处（C10）", async ({ page }) => {
  const h = await setup(page);
  await page.getByRole("button", { name: "搜索", exact: true }).click();
  await page.getByPlaceholder("搜索全文").fill("brass shutter");
  await expect(page.getByText("5 处，分布在 2 页")).toBeVisible();
  await expect(page.locator(".sgh").first()).toContainText("Tests");
  // 每一处命中是独立按钮：点第二处
  await page.getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Many shutters");
  // bridge 闪烁的是第二处命中所在段落，而不是页面上的第一处
  const flashed = h.frame().locator("[data-chimera-flash]");
  await expect(flashed).toHaveCount(1);
  await expect(flashed).toContainText("brass shutter");
  await expect(h.frame().locator("p", { has: flashed })).toContainText("second brass shutter");
  const args = (await h.ipc()).filter((c) => c.command === "search_start").pop()!.args as { request: { scope: { type: string } } };
  expect(args.request.scope.type).toBe("session");
  // 范围切换为书库
  await page.locator(".sopts").getByRole("button", { name: "书库", exact: true }).click();
  await expect.poll(async () => ((await h.ipc()).filter((c) => c.command === "search_start").pop()!.args as { request: { scope: { type: string } } }).request.scope.type).toBe("library");
});

test("书签：添加、编辑备注、删除", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Logbook");
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  await page.getByRole("button", { name: "添加书签" }).click();
  await expect(page.getByRole("status").filter({ hasText: "已添加书签" })).toBeVisible();
  await expect(page.getByRole("button", { name: "移除书签" })).toHaveAttribute("aria-pressed", "true");
  const added = (await h.ipc()).find((c) => c.command === "bookmark_add")!.args as { locator: { book: string; path: string }; title: string };
  expect(added.locator).toMatchObject({ book: BOOKS[0]!.id, path: "/log.htm" });
  expect(added.title).toBe("Logbook");
  await page.getByRole("button", { name: "书签", exact: true }).click();
  const item = page.locator("li.bm", { hasText: "Logbook" });
  await expect(item).toBeVisible();
  await item.hover();
  await item.getByRole("button", { name: "编辑备注" }).click();
  await page.getByRole("textbox", { name: "编辑备注" }).fill("黎明时的地平线");
  await page.keyboard.press("Enter");
  await expect(item).toContainText("黎明时的地平线");
  // 回到书签位置
  await openToc(page, "Signal Station", "Beacon");
  await page.keyboard.press(`${MOD}+Shift+D`);
  await item.getByRole("button", { name: "Logbook" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  await item.hover();
  await item.getByRole("button", { name: "删除书签" }).click();
  await expect(page.locator("li.bm")).toHaveCount(0);
  await expect(page.getByText(/还没有书签/)).toBeVisible();
});

test("标签：新标签打开、切换、关闭、新建书籍首页", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon", [MOD]);
  await expect(page.getByRole("tab")).toHaveCount(2);
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await page.getByRole("tab", { name: /Signal Station/ }).click();
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  await expect(page.locator('iframe[data-testid="content-frame"]')).toHaveCount(2);
  await page.getByRole("button", { name: "新建标签" }).click();
  await expect(page.getByRole("tab")).toHaveCount(3);
  await expect(page.getByRole("heading", { name: "Signal Station", level: 1 })).toBeVisible();
  await expect(page.getByRole("button", { name: "搜本书" })).toBeVisible();
  await page.getByRole("button", { name: /^Tests/ }).click();
  await expect(page.getByRole("treeitem", { name: "Links" })).toBeVisible();
  await page.getByRole("button", { name: "打开首页" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  // 关闭标签
  await page.getByRole("tab", { name: /Beacon/ }).getByRole("button", { name: /关闭标签/ }).click({ force: true });
  await expect(page.getByRole("tab")).toHaveCount(2);
  // ⌘1 切换到第一个标签
  await page.keyboard.press(`${MOD}+1`);
  await expect(page.getByRole("tab").first()).toHaveAttribute("aria-selected", "true");
});

test("同文档锚点跳转后端口仍连通，可以继续点击链接", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  const nav = await h.page.locator('iframe[data-testid="content-frame"]:not([hidden])').evaluate((f) => (f as HTMLIFrameElement).src);
  await h.frame().locator("#a1").click();
  await expect.poll(() => h.frame().locator("html").evaluate(() => scrollY)).toBeGreaterThan(1000);
  await h.frame().locator("#a2").click();
  await expect.poll(() => h.frame().locator("html").evaluate(() => scrollY)).toBeGreaterThan(3000);
  // src 未改动（没有发生跨文档导航）
  expect(await h.page.locator('iframe[data-testid="content-frame"]:not([hidden])').evaluate((f) => (f as HTMLIFrameElement).src)).toBe(nav);
  await h.frame().locator("#beacon").click();
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
});

test("跨书链接经 resolve_open_book 打开；外链只走 Rust 确认流程", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Tests", "Links");
  await expect(h.frame().locator("h1")).toHaveText("Links");
  await h.frame().locator("#ext").click();
  await expect.poll(async () => (await h.ipc()).map((c) => c.command).filter((c) => c.includes("external"))).toEqual(["prepare_external_link", "open_external_link"]);
  const ext = await h.ipc();
  expect(ext.find((c) => c.command === "prepare_external_link")!.args).toMatchObject({ url: "https://example.com/rules?x=1", session: expect.any(String) });
  expect(ext.find((c) => c.command === "open_external_link")!.args).toEqual({ token: "ext-token" });
  expect(h.dialogs).toEqual([]);
  // 保留地址被拒绝
  await h.frame().locator("#reserved").click();
  // klink：列出索引中的页面供选择
  await h.frame().locator("#klink").click();
  const dialog = page.getByRole("dialog", { name: "相关页面（关键词链接）" });
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole("button", { name: /Shutter/ })).toHaveCount(2);
  await dialog.getByRole("button", { name: "关闭" }).click();
  // 跨书
  const before = (await h.ipc()).length;
  await h.frame().locator("#cross").click();
  await expect(h.frame().locator("h1")).toHaveText("Chapter");
  const calls = (await h.ipc()).slice(before);
  const resolve = calls.find((c) => c.command === "resolve_open_book")!.args as { session: string; href: string };
  expect(resolve.href).toContain("/_chimera/open-book?file=anchors.chm");
  expect(calls.map((c) => c.command)).not.toContain("open_book");
  expect(calls.map((c) => c.command)).toContain("close_session");
  await expect(page.getByRole("button", { name: "切换书" })).toContainText("Anchors");
  expect((await h.ipc()).some((c) => c.command === "prepare_external_link" && JSON.stringify(c.args).includes("bridge.js"))).toBe(false);
});

test("非法内容消息被丢弃，合法消息仍被处理", async ({ page }) => {
  const h = await setup(page);
  const before = (await h.ipc()).length;
  await openToc(page, "Tests", "Evil page");
  await expect(h.frame().locator("body")).toHaveAttribute("data-connected", "1");
  await expect(page.getByRole("tab", { selected: true })).toContainText("EVIL-OK");
  await page.waitForTimeout(300);
  const calls = (await h.ipc()).slice(before).map((c) => c.command);
  for (const forbidden of ["resolve_open_book", "open_book", "prepare_external_link", "open_external_link", "pick_book", "library_add"]) expect(calls).not.toContain(forbidden);
  await expect(page.getByRole("tab")).toHaveCount(1);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  // 合法的 navigate 仍然有效（先等限流令牌恢复：恶意页面一次发了 6 条 navigate）
  await page.waitForTimeout(1200);
  await h.frame().locator("#go").click();
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
});

test("设置：切换配色方案与自定义方案", async ({ page }) => {
  const h = await setup(page);
  await page.getByRole("button", { name: "设置", exact: true }).click();
  const dialog = page.getByTestId("settings");
  await dialog.getByRole("button", { name: "外观与阅读" }).click();
  await dialog.locator('[data-scheme-card="github"]').click();
  await expect(page.locator("html")).toHaveAttribute("data-scheme", "github");
  await expect.poll(async () => (await h.ipc()).some((c) => c.command === "settings_merge" && JSON.stringify(c.args).includes('"appearance.scheme":"github"'))).toBe(true);
  await dialog.getByRole("button", { name: "深色" }).first().click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  // 自定义
  await dialog.getByRole("button", { name: /自定义…/ }).click();
  await expect(dialog.getByRole("heading", { name: "新建配色方案" })).toBeVisible();
  const accent = dialog.getByRole("textbox", { name: "强调色（#rrggbb）" });
  await accent.fill("#bf616a");
  await accent.press("Enter");
  await expect(page.locator("html")).toHaveAttribute("data-scheme", /^custom:/);
  await expect(dialog.locator(".ce-checks")).toContainText("强调色作文字");
  await dialog.getByRole("button", { name: "保存" }).click();
  await expect(dialog.getByRole("heading", { name: "外观与阅读" })).toBeVisible();
  await expect(page.locator("html")).toHaveAttribute("data-scheme", /^custom:/);
  await expect.poll(async () => (await h.ipc()).some((c) => c.command === "settings_merge" && JSON.stringify(c.args).includes("appearance.customSchemes"))).toBe(true);
  // 语言
  await dialog.getByRole("button", { name: "通用" }).click();
  await dialog.getByRole("combobox", { name: "界面语言" }).selectOption("en");
  await expect(dialog.getByRole("heading", { name: "Settings" })).toBeVisible();
});

test("命令面板：标题栏入口与 ⌘K，跳到页面并执行命令", async ({ page }) => {
  const h = await setup(page);
  await page.getByTestId("palette-entry").click();
  const input = page.getByPlaceholder("跳到页面、执行命令…");
  await input.fill("logbook");
  await page.keyboard.press("Enter");
  await expect(h.frame().locator("h1")).toHaveText("Logbook");
  await page.keyboard.press(`${MOD}+k`);
  await input.fill("专注");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("app")).toHaveAttribute("data-focus", "true");
  await expect(page.getByRole("tablist")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("app")).toHaveAttribute("data-focus", "false");
  await page.keyboard.press(`${MOD}+k`);
  await input.fill("shutter");
  await page.getByRole("option", { name: /在全书中搜索/ }).click();
  await expect(page.getByPlaceholder("搜索全文")).toHaveValue("shutter");
});

test("中屏：左右栏改为浮层，同一时间最多一个", async ({ page }) => {
  await page.setViewportSize({ width: 760, height: 700 });
  await setup(page);
  const left = page.getByTestId("left-panel");
  await expect(left).toHaveCount(0);
  await page.getByRole("button", { name: "目录", exact: true }).click();
  await expect(left).toHaveClass(/overlay/);
  await page.getByRole("button", { name: "问答栏" }).click();
  await expect(page.getByTestId("agent-panel")).toHaveClass(/overlay/);
  await expect(left).toHaveCount(0);
  await page.locator(".scrim").click({ position: { x: 20, y: 300 } });
  await expect(page.getByTestId("agent-panel")).toHaveCount(0);
  // 窗口变宽到可以停靠时转为停靠
  await page.getByRole("button", { name: "目录", exact: true }).click();
  await page.setViewportSize({ width: 1300, height: 700 });
  await expect(left).not.toHaveClass(/overlay/);
});

test("宽屏：问答栏在文档区 ≥ 560 时停靠，提供问答设置入口", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 800 });
  await setup(page);
  await page.getByRole("button", { name: "问答栏" }).click();
  const agent = page.getByTestId("agent-panel");
  await expect(agent).not.toHaveClass(/overlay/);
  await expect(agent.getByRole("button", { name: "问答设置" })).toBeVisible();
  await expect(agent).not.toContainText("chimera search");
  await page.setViewportSize({ width: 1100, height: 800 });
  await expect(agent).toHaveCount(0);
});

test("macOS 原生设置窗口只加载偏好，不启动阅读器，书页配色保持横排", async ({ page }) => {
  await page.setViewportSize({ width: 740, height: 540 });
  await page.addInitScript(() => Object.assign(window, { chimeraMacWindow: "preferences", chimeraSection: "appearance" }));
  const h = await setup(page, { open: false });
  const dialog = page.getByTestId("settings");
  await expect(dialog).toHaveClass(/native/);
  await expect(dialog.locator(".dclose")).toHaveCount(0);
  await expect(dialog.locator(".dnav button")).toHaveCount(4);
  const swatches = dialog.locator(".swatches .sw");
  await expect(swatches).toHaveCount(6);
  expect(await swatches.evaluateAll((nodes) => new Set(nodes.map((node) => node.getBoundingClientRect().top)).size)).toBe(1);
  await dialog.locator('[data-scheme-card="github"]').click();
  await expect.poll(async () => (await h.ipc()).some((call) => call.command === "settings_merge")).toBe(true);
  expect((await h.ipc()).every((call) => ["settings_get", "settings_merge"].includes(call.command))).toBe(true);
});
