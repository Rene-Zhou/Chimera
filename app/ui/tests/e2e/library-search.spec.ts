import { expect, test, type Page } from "@playwright/test";
import { BOOKS, MOD, openToc, setup } from "./harness";

const signal = BOOKS[0]!;
const anchors = BOOKS[1]!;
const panel = (p: Page) => p.getByTestId("left-panel");
const search = (p: Page) => p.getByPlaceholder("搜索全文");
const pick = (p: Page, path: string | null) => p.evaluate((__pick) => { Object.assign(window, { __pick }); }, path);

for (const source of ["打开", "添加"]) {
  for (const last of ["移出", "重新定位"]) {
    test(`首次移出挂起时从 Q ${source}，随后${last}同一本书，刷新和重启保留末次写入`, async ({ page }) => {
      const p = "/old/signal.chm";
      const q = "/moved/signal.chm";
      const r = signal.file;
      const initial = [signal, anchors].map(({ id, file, title }) => ({
        book: id, file: id === signal.id ? p : file, title, size: 1, mtime: 1, added_at: 1, last_opened_at: null,
      }));
      await page.addInitScript(books => {
        if (!sessionStorage.getItem("mock-library")) sessionStorage.setItem("mock-library", JSON.stringify(books));
      }, initial);
      const h = await setup(page, { open: false });
      // 无初始书时 setup 只等待页面加载，需等外壳装好快捷键并应用保存的面板状态。
      await expect.poll(async () => (await h.ipc()).some(c => c.command === "library_list")).toBe(true);
      await page.keyboard.press(`${MOD}+Shift+L`);
      await expect(panel(page).getByTitle(p)).toBeVisible();
      // 只在首次移出进入宿主前暂停。放行后仍由原 IPC 记录参数、写入并返回。
      await page.evaluate(() => {
        const host = window as unknown as { chimeraInvoke(command: string, args?: unknown): Promise<unknown> };
        const invoke = host.chimeraInvoke;
        host.chimeraInvoke = async (command, args) => {
          if (command === "library_remove") {
            host.chimeraInvoke = invoke;
            await new Promise(resolve => window.addEventListener("release-remove", resolve, { once: true }));
          }
          return invoke(command, args);
        };
      });
      const remove = panel(page).getByRole("button", { name: "从书库移出《Signal Station》" });
      await remove.click();
      await pick(page, q);
      await panel(page).getByRole("button", { name: source === "打开" ? "打开 CHM 文件…" : "添加书籍…" }).click();
      await pick(page, r);
      if (last === "移出") await remove.click();
      else await panel(page).getByRole("button", { name: /重新定位.*Signal Station/ }).click();
      const writes = async () => (await h.ipc()).filter(c => ["library_remove", "library_add", "open_book"].includes(c.command));
      expect(await writes()).toEqual([]);
      await page.evaluate(() => window.dispatchEvent(new Event("release-remove")));
      const removal = { command: "library_remove", args: { book: signal.id } };
      const expectedWrites = [
        removal,
        { command: source === "打开" ? "open_book" : "library_add", args: { path: q } },
        last === "移出" ? removal : { command: "library_add", args: { path: r, expectedBook: signal.id } },
      ];
      await expect.poll(writes).toEqual(expectedWrites);
      await expect(page.locator(".toast")).toHaveText(last === "移出" ? "已移出书库" : "已重新定位");
      if (last === "移出") await expect(panel(page).getByPlaceholder("筛选书名")).toBeFocused();
      expect((await h.ipc()).filter(c => c.command === "close_session").map(c => c.args))
        .toEqual(source === "打开" ? [{ session: "S1" }] : []);
      await expect.poll(() => h.active.size).toBe(0);
      const verify = async () => {
        const paths = await page.evaluate(() => {
          const books: { book: string; file: string }[] = JSON.parse(sessionStorage.getItem("mock-library")!);
          return books.map(b => [b.book, b.file]).sort();
        });
        const expected = [[anchors.id, anchors.file]];
        if (last === "重新定位") expected.push([signal.id, r]);
        expect(paths).toEqual(expected.sort());
        await expect(panel(page).getByTitle(anchors.file)).toBeVisible();
        await expect(panel(page).locator(".book-name")).toHaveCount(paths.length);
        if (last === "重新定位") await expect(panel(page).getByTitle(r)).toBeVisible();
        await expect(page.getByRole("tab")).toHaveCount(0);
      };
      await verify();
      await page.keyboard.press(`${MOD}+Shift+F`);
      await expect(search(page)).toBeVisible();
      await page.keyboard.press(`${MOD}+Shift+L`);
      await verify();
      expect(await writes()).toEqual(expectedWrites);
      await page.reload();
      await expect(page.getByRole("button", { name: "打开文件…", exact: true })).toBeVisible();
      await page.keyboard.press(`${MOD}+Shift+L`);
      await verify();
      expect(await writes()).toEqual([]);
    });
  }
}

test("独立添加、取消、错书与重新定位都不打开标签，打开文件仍可用", async ({ page }) => {
  const h = await setup(page, { open: false, emptyLibrary: true, settings: { "onboarding.v1Import": "dismissed" } });
  await expect.poll(async () => (await h.ipc()).some(c => c.command === "library_list")).toBe(true);
  await page.keyboard.press(`${MOD}+Shift+L`);
  const add = panel(page).getByRole("button", { name: "添加书籍…" });
  await add.press("Enter");
  const locate = panel(page).getByRole("button", { name: /重新定位.*Signal Station/ });
  await expect(locate).toBeVisible();
  await pick(page, null);
  await locate.press("Enter");
  await expect.poll(async () => (await h.ipc()).filter(c => c.command === "pick_book").length).toBe(2);
  await pick(page, anchors.file);
  await locate.press("Enter");
  await expect(panel(page).getByRole("alert")).toContainText("不是原书");
  await expect(locate).toBeFocused();
  const path = "/moved/signal.chm";
  await pick(page, path);
  await locate.press("Enter");
  await expect(panel(page).getByTitle(path)).toBeVisible();
  await expect(panel(page).getByRole("alert")).toHaveCount(0);
  const calls = await h.ipc();
  expect(calls.filter(c => c.command === "library_add").map(c => c.args)).toEqual([
    { path: signal.file }, { path: anchors.file, expectedBook: signal.id }, { path, expectedBook: signal.id },
  ]);
  expect(calls.some(c => c.command === "open_book")).toBe(false);
  expect(h.active.size).toBe(0);
  await panel(page).getByRole("button", { name: "打开 CHM 文件…" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  expect((await h.ipc()).find(c => c.command === "open_book")?.args).toEqual({ path });
});

test("书库身份打开失败可重新定位，恢复标签跳过已隐藏的书", async ({ page }) => {
  const removed = "4".repeat(64);
  const tabs = [{ file: anchors.file, book: removed, kind: "home", locator: null }];
  const h = await setup(page, { open: false, settings: { "session.tabs": { active: 0, tabs } } });
  await expect.poll(async () => (await h.ipc()).some(c => c.command === "library_list")).toBe(true);
  await page.keyboard.press(`${MOD}+Shift+L`);
  await page.evaluate(() => { Object.assign(window, { __failures: { open_book: "io" } }); });
  await panel(page).locator(".book").filter({ hasText: "Anchors" }).getByRole("button", { name: /^Anchors/ }).click();
  await expect(panel(page).getByText("文件不可用").first()).toBeVisible();
  expect((await h.ipc()).filter(c => c.command === "open_book").map(c => c.args)).toEqual([{ path: anchors.file, expectedBook: anchors.id }]);
  await expect(page.getByRole("tab")).toHaveCount(0);
  await expect(panel(page).getByRole("button", { name: /重新定位.*Anchors/ })).toBeVisible();
});

test("仍可见的原书已被替换，恢复和书库回退始终绑定原身份，不登记替换书", async ({ page }) => {
  const stale = { book: anchors.id, file: signal.file, title: anchors.title, size: 1, mtime: 1, added_at: 1, last_opened_at: 2 };
  const locator = { book: stale.book, path: "/index.htm" };
  await page.addInitScript(({ stale, locator }) => {
    sessionStorage.setItem("mock-library", JSON.stringify([stale]));
    sessionStorage.setItem("mock-positions", JSON.stringify({ [stale.book]: locator }));
  }, { stale, locator });
  const saved = { book: stale.book, file: stale.file, locator, kind: "page" };
  const h = await setup(page, { open: false, settings: { "session.tabs": { active: 0, tabs: [saved] } } });
  await expect.poll(async () => (await h.ipc()).some(c => c.command === "library_list")).toBe(true);
  await page.keyboard.press(`${MOD}+Shift+L`);
  const args = { path: signal.file, expectedBook: anchors.id };
  const opens = async () => (await h.ipc()).filter(c => c.command === "open_book").map(c => c.args);
  await expect.poll(opens).toEqual([{ ...args, locator }, args]);
  await panel(page).getByRole("button", { name: /^Anchors/ }).click();
  await expect.poll(opens).toEqual([{ ...args, locator }, args, { ...args, locator }, args]);
  await expect(panel(page).getByText("文件不可用")).toBeVisible();
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-library")!))).toEqual([stale]);
  expect(h.active.size).toBe(0);
});

for (const source of ["文件选择器", "系统关联"]) {
  test(`${source} 按路径打开替换书，不传旧书位置或原文`, async ({ page }) => {
    const stale = { book: anchors.id, file: signal.file, title: anchors.title, size: 1, mtime: 1, added_at: 1, last_opened_at: 2 };
    const saved = { book: anchors.id, path: "/index.htm", quote: { exact: "old book only" } };
    await page.addInitScript(({ stale, saved }) => {
      sessionStorage.setItem("mock-library", JSON.stringify([stale]));
      sessionStorage.setItem("mock-positions", JSON.stringify({ [saved.book]: saved }));
    }, { stale, saved });
    const h = await setup(page, { open: source === "系统关联" });
    if (source === "文件选择器") {
      await page.getByRole("button", { name: "打开文件…", exact: true }).click();
      await expect(h.frame().locator("h1")).toHaveText(signal.title);
    }
    const calls = await h.ipc();
    expect(calls.filter(c => c.command === "open_book").map(c => c.args)).toEqual([{ path: signal.file }]);
    expect(calls.filter(c => c.command === "position_get").map(c => c.args)).toEqual([{ book: signal.id }]);
    expect(JSON.stringify(calls)).not.toContain(saved.quote.exact);
    expect([...h.active.values()]).toEqual([signal.id]);
    await page.keyboard.press(`${MOD}+Shift+L`);
    await expect(panel(page).locator(".book-name")).toHaveText([/Signal Station/]);
  });
}

test("移出后可继续阅读和派生标签，重启不重新登记，显式打开文件恢复原位置", async ({ page }) => {
  const h = await setup(page);
  await openToc(page, "Signal Station", "Beacon");
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await page.keyboard.press(`${MOD}+Shift+L`);
  await panel(page).getByRole("button", { name: "从书库移出《Signal Station》" }).click();
  await expect(panel(page).getByTitle(signal.file)).toHaveCount(0);
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect.poll(() => page.evaluate(book => JSON.parse(sessionStorage.getItem("mock-positions") ?? "{}")[book]?.path, signal.id)).toBe("/beacon.htm");
  await page.getByRole("button", { name: "新建标签" }).click();
  await expect(page.getByRole("button", { name: "搜本书" })).toBeVisible();
  expect(h.active.size).toBe(2);
  await page.reload();
  await expect(page.getByRole("button", { name: "打开文件…", exact: true })).toBeVisible();
  await page.keyboard.press(`${MOD}+Shift+L`);
  await expect(panel(page).getByTitle(anchors.file)).toBeVisible();
  await expect(panel(page).getByTitle(signal.file)).toHaveCount(0);
  expect((await h.ipc()).filter(c => c.command === "open_book")).toEqual([]);
  await page.getByRole("button", { name: "打开文件…", exact: true }).click();
  await expect(h.frame().locator("h1")).toHaveText("Beacon");
  await expect(panel(page).getByTitle(signal.file)).toBeVisible();
});

test("新书登记后的列表仍挂起，移出旧书后立即重启只恢复新书", async ({ page }) => {
  const h = await setup(page, { emptyLibrary: true, settings: { "onboarding.v1Import": "dismissed" } });
  await page.keyboard.press(`${MOD}+Shift+L`);
  await expect(panel(page).getByTitle(signal.file)).toBeVisible();
  await page.evaluate(() => { Object.assign(window, { __holdList: new Promise(() => {}) }); });
  await pick(page, anchors.file);
  await panel(page).getByRole("button", { name: "打开 CHM 文件…" }).click();
  await expect(h.frame().locator("h1")).toHaveText("Anchors");
  await panel(page).getByRole("button", { name: "从书库移出《Signal Station》" }).click();
  await expect(panel(page).getByTitle(signal.file)).toHaveCount(0);
  await expect(panel(page).getByTitle(anchors.file)).toBeVisible();
  await expect(page.getByRole("tab")).toHaveCount(2);
  await page.reload();
  await expect(h.frame().locator("h1")).toHaveText("Anchors");
  await expect(page.getByRole("tab")).toHaveCount(1);
  expect((await h.ipc()).filter(c => c.command === "open_book").map(c => c.args)).toMatchObject([
    { path: anchors.file, expectedBook: anchors.id },
  ]);
});

test("精确短语、零号节点和任意深度目录，方向键选择与跳转", async ({ page }) => {
  const h = await setup(page, { metadata: { index: [], toc: [
    { title: "Root", path: "/index.htm", children: [
      { title: "Branch", path: null, children: [{ title: "Deep", path: null, children: [{ title: "Shutters", path: "/many.htm" }] }] },
    ] },
  ] } });
  await page.keyboard.press(`${MOD}+Shift+F`);
  await expect(search(page)).toBeFocused();
  await panel(page).getByRole("button", { name: "精确短语" }).click();
  await panel(page).getByRole("button", { name: "章节", exact: true }).click();
  const query = "  brass shutter ";
  await search(page).fill(query);
  const request = async () => (await h.ipc()).filter(c => c.command === "search_start").at(-1)?.args;
  await expect.poll(request).toEqual({ request: { query, exact: true, limit: 200, scope: { type: "session", session: "S1", toc_node: 0 } } });
  await panel(page).getByRole("button", { name: /选择目录范围/ }).click();
  const filter = page.getByRole("combobox", { name: "筛选目录" });
  await expect(filter).toBeFocused();
  await filter.fill("Deep");
  await filter.press("Enter");
  await expect.poll(request).toMatchObject({ request: { scope: { toc_node: 2 } } });
  await expect(panel(page).getByText("Root › Branch › Deep")).toBeVisible();
  await expect(panel(page).getByText("5 处，分布在 2 页")).toBeVisible();
  await search(page).press("ArrowDown");
  await expect(panel(page).locator(".hit").first()).toBeFocused();
  await page.keyboard.press("ArrowUp");
  await expect(search(page)).toBeFocused();
  await search(page).press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect(h.frame().locator("p:has([data-chimera-flash])")).toContainText("second brass shutter");
});

function report() {
  const locator = { book: anchors.id, path: "/CHAPTER.htm", quote: { exact: "Chapter" } };
  const snippet = { text: "中😀End of the chapter.", highlights: [[3, 6]] };
  const hit = { book: anchors.id, path: locator.path, title: "Notes", locator, snippet, score: 0, section_path: ["Part", "Notes"],
    match_count: 77, matches_total: 23, matches: Array.from({ length: 20 }, (_, i) => ({
      locator: { ...locator, quote: { exact: i === 3 ? "Photo notes" : i === 19 ? "End of the chapter." : "Legacy target" } },
      snippet: i === 3 ? { text: "Photo notes", highlights: [[0, 5]] } : i === 19 ? snippet : { text: "Legacy target", highlights: [[0, 6]] },
    })) };
  const other = { book: signal.id, path: "/beacon.htm" };
  return { schema_version: 1, unavailable_books: [BOOKS[2]!.id], groups: [
    { book: anchors.id, total_pages: 201, hits: [hit] },
    { book: signal.id, total_pages: 1, hits: [{ ...hit, book: signal.id, path: other.path, locator: other, title: "Beacon",
      matches_total: 1, matches: [{ locator: other, snippet }] }] },
  ] };
}

test("无标签全库计数、按书和章节分组、逐页截断、不可用书及跨书会话", async ({ page }) => {
  const h = await setup(page, { open: false });
  await page.evaluate((__report) => { Object.assign(window, { __report }); }, report());
  await page.keyboard.press(`${MOD}+Shift+F`);
  await panel(page).getByRole("button", { name: "只计页数" }).click();
  await search(page).fill("End");
  await expect(panel(page).getByRole("status")).toContainText("202 页");
  expect((await h.ipc()).find(c => c.command === "search_start")?.args).toEqual({ request: {
    query: "End", exact: false, limit: 0, scope: { type: "library" },
  } });
  await expect(panel(page).locator(".hit")).toHaveCount(0);
  await panel(page).getByRole("button", { name: "只计页数" }).click();
  await expect(panel(page).getByRole("status")).toContainText("24 处");
  await expect(panel(page).locator(".sbook:has(.count)")).toHaveText([/Anchors.*201 页/, /Signal Station.*1 页/]);
  await expect(panel(page).locator(".sgh")).toHaveText([/Part.*23/, /Part.*1/]);
  await expect(panel(page).getByRole("button", { name: /重新定位.*Big Contents/ })).toBeVisible();
  await panel(page).getByRole("button", { name: "还有 17 处" }).click();
  await expect(panel(page).getByText("其余 3 处未列出")).toBeVisible();
  const last = page.getByRole("button", { name: "Notes 第 20 处命中" });
  await expect(last.locator("mark")).toHaveText("End");
  await last.press("Enter");
  await expect(h.frame().locator("[data-chimera-flash]")).toContainText("End of the chapter.");
  expect((await h.ipc()).find(c => c.command === "open_book")?.args).toEqual({
    path: anchors.file, expectedBook: anchors.id, locator: { book: anchors.id, path: "/CHAPTER.htm", quote: { exact: "End of the chapter." } },
  });
  await page.getByRole("button", { name: "Beacon 第 1 处命中" }).click();
  await expect(h.frame().locator("h1")).toContainText("Beacon");
  await page.getByRole("button", { name: "Notes 第 1 处命中" }).click();
  await expect(page.getByRole("tab")).toHaveCount(3);
  expect((await h.ipc()).filter(c => c.command === "fork_session").map(c => c.args)).toEqual([{ session: "S1" }]);
  expect([...h.active.values()]).toEqual([anchors.id, signal.id, anchors.id]);
});

test("展开后的第 4 处使用该处引用，采用宿主返回的规范路径", async ({ page }) => {
  const h = await setup(page, { open: false });
  await page.evaluate((__report) => { Object.assign(window, { __report }); }, report());
  await page.keyboard.press(`${MOD}+Shift+F`);
  await search(page).fill("End");
  await panel(page).getByRole("button", { name: "还有 17 处" }).click();
  await expect(page.getByRole("button", { name: "Notes 第 4 处命中" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(h.frame().locator("[data-chimera-flash]")).toContainText("Photo notes");
  expect((await h.ipc()).find(c => c.command === "open_book")?.args).toEqual({
    path: anchors.file, expectedBook: anchors.id, locator: { book: anchors.id, path: "/CHAPTER.htm", quote: { exact: "Photo notes" } },
  });
  await expect(page.getByTestId("content-frame")).toHaveAttribute("src", /\/chapter\.htm$/);
});

test("展开后在下一帧前选中第 20 处，Enter 保留该处焦点与原文引用", async ({ page }) => {
  const h = await setup(page, { open: false });
  await page.evaluate((__report) => { Object.assign(window, { __report }); }, report());
  await page.keyboard.press(`${MOD}+Shift+F`);
  await search(page).fill("End");
  const more = panel(page).getByRole("button", { name: "还有 17 处" });
  await more.evaluate(button => {
    const group = button.parentElement!;
    const observer = new MutationObserver(() => {
      const last = group.querySelector<HTMLButtonElement>('[aria-label="Notes 第 20 处命中"]');
      if (!last) return;
      observer.disconnect();
      last.focus();
    });
    observer.observe(group, { childList: true });
  });
  await more.press("Enter");
  const last = page.getByRole("button", { name: "Notes 第 20 处命中" });
  const focused = await last.evaluate(el => new Promise<boolean>(resolve => {
    requestAnimationFrame(() => resolve(document.activeElement === el));
  }));
  expect(focused).toBe(true);
  await page.keyboard.press("Enter");
  await expect(h.frame().locator("[data-chimera-flash]")).toContainText("End of the chapter.");
  expect((await h.ipc()).find(c => c.command === "open_book")?.args).toEqual({
    path: anchors.file, expectedBook: anchors.id, locator: { book: anchors.id, path: "/CHAPTER.htm", quote: { exact: "End of the chapter." } },
  });
});

test("全库打开途中移出，旧会话释放，刷新和重启后仍隐藏，显式添加才恢复", async ({ page }) => {
  const h = await setup(page);
  await page.evaluate((__report) => {
    const __holdOpen = new Promise(resolve => window.addEventListener("release-open", resolve, { once: true }));
    Object.assign(window, { __report, __holdOpen });
  }, report());
  await page.keyboard.press(`${MOD}+Shift+F`);
  await panel(page).getByRole("button", { name: "书库", exact: true }).click();
  await search(page).fill("End");
  await page.getByRole("button", { name: "Notes 第 1 处命中" }).click();
  await expect.poll(async () => (await h.ipc()).filter(c => c.command === "open_book").length).toBe(2);
  await page.keyboard.press(`${MOD}+Shift+L`);
  await panel(page).getByRole("button", { name: "从书库移出《Anchors》" }).click();
  await page.evaluate(() => window.dispatchEvent(new Event("release-open")));
  await expect(panel(page).getByTitle(anchors.file)).toHaveCount(0);
  await expect.poll(async () => (await h.ipc()).filter(c => c.command === "close_session").length).toBe(1);
  expect([...h.active.values()]).toEqual([signal.id]);
  const visible = () => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-library") ?? "[]").map((b: { book: string }) => b.book));
  expect(await visible()).toEqual(expect.arrayContaining([signal.id, BOOKS[2]!.id]));
  expect(await visible()).not.toContain(anchors.id);
  await page.reload();
  await expect(page.getByTestId("left-panel")).toBeVisible();
  await page.keyboard.press(`${MOD}+Shift+L`);
  await expect(panel(page).getByTitle(signal.file)).toBeVisible();
  await expect(panel(page).getByTitle(anchors.file)).toHaveCount(0);
  await pick(page, anchors.file);
  await panel(page).getByRole("button", { name: "添加书籍…" }).click();
  await expect(panel(page).getByTitle(anchors.file)).toBeVisible();
  expect(await visible()).toContain(anchors.id);
});

for (const mode of ["light", "dark"]) {
  test(`最窄侧栏与单一搜索焦点环 · ${mode}`, async ({ page }) => {
    await page.setViewportSize({ width: 640, height: 480 });
    await setup(page, { settings: { "appearance.mode": mode, "layout.panels": { leftWidth: 220 } } });
    await page.keyboard.press(`${MOD}+Shift+F`);
    await expect(page.locator("html")).toHaveAttribute("data-theme", mode);
    await expect(search(page)).toBeFocused();
    await expect(search(page)).toHaveCSS("outline-style", "none");
    await expect(panel(page).locator(".field")).not.toHaveCSS("box-shadow", "none");
    await search(page).fill("shutter");
    await expect(panel(page).locator(".hit").first()).toBeVisible();
    const fits = () => panel(page).evaluate(el => el.clientWidth === 220 && [...el.querySelectorAll(".sopts,.pbody,.ph")].every(x => x.scrollWidth <= x.clientWidth));
    expect(await fits()).toBe(true);
    await page.keyboard.press(`${MOD}+Shift+L`);
    await expect(panel(page).locator(".book").first()).toBeVisible();
    expect(await fits()).toBe(true);
  });
}

test("书库保存位置失效只移除 Locator，查询串不进入默认页", async ({ page }) => {
  const locator = { book: signal.id, path: "/missing.htm" };
  const other = { ...locator, book: anchors.id };
  await page.addInitScript(loc => sessionStorage.setItem("mock-positions", JSON.stringify({ [loc.book]: loc })), other);
  const saved = { book: signal.id, file: signal.file, locator, query: "mode=old", kind: "page" };
  const h = await setup(page, { open: false, settings: { "session.tabs": { active: 0, tabs: [saved] } } });
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  await expect(page.getByTestId("content-frame")).not.toHaveAttribute("src", /mode=old/);
  await page.keyboard.press(`${MOD}+Shift+L`);
  await panel(page).getByRole("button", { name: /^Anchors/ }).click();
  await expect(page.getByRole("tab")).toHaveCount(2);
  const args = { path: signal.file, expectedBook: signal.id };
  const target = { path: anchors.file, expectedBook: anchors.id };
  expect((await h.ipc()).filter(c => c.command === "open_book").map(c => c.args)).toEqual([
    { ...args, locator }, args, { ...target, locator: other }, target,
  ]);
});

test("Enter 后取消未返回的任务，迟到的任务号只用于取消", async ({ page }) => {
  const h = await setup(page);
  await page.evaluate(() => { Object.assign(window, { __delays: { search_start: 550 } }); });
  await page.keyboard.press(`${MOD}+Shift+F`);
  await search(page).fill("shutter");
  await search(page).press("Enter");
  await panel(page).getByRole("button", { name: "取消", exact: true }).click();
  await expect(search(page)).toBeFocused();
  await expect.poll(async () => (await h.ipc()).filter(c => c.command === "search_cancel").length).toBe(1);
  expect((await h.ipc()).filter(c => c.command === "search_start")).toHaveLength(1);
  await expect(panel(page).getByRole("status")).toHaveText("已取消搜索");
  await expect(panel(page).locator(".hit")).toHaveCount(0);
});

test("点击全库命中后改词，迟到的新会话立即释放", async ({ page }) => {
  const h = await setup(page);
  await page.evaluate((__report) => { Object.assign(window, { __report, __delays: { open_book: 450 } }); }, report());
  await page.keyboard.press(`${MOD}+Shift+F`);
  await panel(page).getByRole("button", { name: "书库", exact: true }).click();
  await search(page).fill("End");
  await page.getByRole("button", { name: "Notes 第 1 处命中" }).click();
  await search(page).fill("");
  await expect.poll(async () => (await h.ipc()).filter(c => c.command === "close_session").length).toBe(1);
  await expect(page.getByRole("tab")).toHaveCount(1);
  expect([...h.active.values()]).toEqual([signal.id]);
});

test("每书独立限制 200 页，移出书后不复用旧结果", async ({ page }) => {
  const h = await setup(page);
  const data = report();
  const [first, second] = data.groups;
  const seed = first!.hits[0]!;
  first!.hits = Array.from({ length: 201 }, (_, i) => {
    const path = "/page-" + i + ".htm";
    return { ...seed, path, locator: { ...seed.locator, path }, matches: [], matches_total: 1 };
  });
  data.unavailable_books = [];
  await page.evaluate((__report) => { Object.assign(window, { __report }); }, data);
  await page.keyboard.press(`${MOD}+Shift+F`);
  await panel(page).getByRole("button", { name: "书库", exact: true }).click();
  await search(page).fill("End");
  await expect(panel(page).locator(".sbook")).toHaveText([/Anchors.*200 \/ 201 页/, /Signal Station.*1 页/]);
  await expect(panel(page).locator(".hit-page")).toHaveCount(201);
  await page.keyboard.press(`${MOD}+Shift+L`);
  await panel(page).getByRole("button", { name: "从书库移出《Anchors》" }).click();
  await expect(panel(page).getByTitle(anchors.file)).toHaveCount(0);
  await page.evaluate((__report) => { Object.assign(window, { __report }); }, { ...data, groups: [second] });
  await page.getByRole("button", { name: "搜索", exact: true }).click();
  await expect(panel(page).locator(".sbook")).toHaveText([/Signal Station.*1 页/]);
  expect((await h.ipc()).filter(c => c.command === "search_start")).toHaveLength(2);
});
