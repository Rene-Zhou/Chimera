/**
 * 触控设备的悬停陷阱（iPad、Android 平板与折叠屏的宽屏外壳）：靠 `:hover` 显示的操作按钮在触摸屏上必须始终可见，
 * 否则 iPadOS 会把第一下点按当成“悬停”只显示按钮，第二下才执行；也不能留下看不见却点得到的按钮。
 * 鼠标等可悬停的精细指针仍保持悬停才显示的清爽样式。书页是 A 层样本，经真实 bridge.js 握手。
 */
import { expect, test, type Locator, type Page } from "@playwright/test";
import { setup } from "./harness";

const opacity = (l: Locator) => l.evaluate((el) => getComputedStyle(el).opacity);
const tipOpacity = (l: Locator) => l.evaluate((el) => getComputedStyle(el, "::after").opacity);

/** 打开首本样本、加一个书签、新开第二个标签，并展开书签与书库面板所需的元素。 */
async function prepare(page: Page) {
  const h = await setup(page);
  await expect(h.frame().locator("h1")).toHaveText("Signal Station");
  await page.getByRole("button", { name: "添加书签", exact: true }).click();
  await expect(page.getByRole("button", { name: "移除书签", exact: true })).toBeEnabled();
  await page.locator(".tab-add").click();
  await expect(page.getByRole("tab")).toHaveCount(2);
  await page.getByRole("tab").first().click();
  await expect(page.getByRole("tab").first()).toHaveAttribute("aria-selected", "true");
  await page.getByRole("navigation", { name: "侧栏视图" }).getByRole("button", { name: "书签", exact: true }).click();
  const bookmark = page.locator("li.bm").first();
  await expect(bookmark).toBeVisible();
  return { h, bookmark, inactiveClose: page.getByRole("tab").nth(1).locator(".x") };
}

test.describe("触摸屏（iPad 宽屏外壳）", () => {
  test.use({ viewport: { width: 1180, height: 820 }, hasTouch: true });

  test("书签、标签和书库的操作按钮始终可见，首次点按直达；点按不弹出悬停提示", async ({ page }) => {
    const { bookmark, inactiveClose } = await prepare(page);
    expect(await page.evaluate(() => matchMedia("(hover: hover) and (pointer: fine)").matches)).toBe(false);
    await page.mouse.move(0, 0);
    expect(await opacity(bookmark.locator(".acts"))).toBe("1");
    expect(await opacity(inactiveClose)).toBe("1");

    // 第一下点按即进入备注编辑。
    await bookmark.getByRole("button", { name: "编辑备注" }).tap();
    await expect(page.getByRole("textbox", { name: "编辑备注" })).toBeVisible();
    await page.keyboard.press("Escape");

    // 非当前标签的关闭按钮可见，第一下点按就关闭该标签。
    await inactiveClose.tap();
    await expect(page.getByRole("tab")).toHaveCount(1);

    await page.getByRole("navigation", { name: "侧栏视图" }).getByRole("button", { name: "书库", exact: true }).click();
    const row = page.locator(".library-list .book").first();
    await expect(row).toBeVisible();
    expect(await opacity(row.locator(".acts"))).toBe("1");

    // 触摸后的粘滞悬停不显示提示气泡。
    const tip = page.locator(".tab-add");
    await tip.tap();
    await page.waitForTimeout(600);
    expect(await tipOpacity(tip)).toBe("0");
  });
});

test.describe("鼠标（可悬停的精细指针）", () => {
  test.use({ viewport: { width: 1180, height: 820 } });

  test("书签、非当前标签与书库的操作按钮悬停或聚焦时才显示，提示延时出现", async ({ page }) => {
    const { bookmark, inactiveClose } = await prepare(page);
    expect(await page.evaluate(() => matchMedia("(hover: hover) and (pointer: fine)").matches)).toBe(true);
    await page.mouse.move(0, 0);
    await expect.poll(() => opacity(bookmark.locator(".acts"))).toBe("0");
    await expect.poll(() => opacity(inactiveClose)).toBe("0");
    await bookmark.hover();
    await expect.poll(() => opacity(bookmark.locator(".acts"))).toBe("1");
    await page.getByRole("tab").nth(1).hover();
    await expect.poll(() => opacity(inactiveClose)).toBe("1");

    await page.getByRole("navigation", { name: "侧栏视图" }).getByRole("button", { name: "书库", exact: true }).click();
    const row = page.locator(".library-list .book").first();
    await page.mouse.move(0, 0);
    await expect.poll(() => opacity(row.locator(".acts"))).toBe("0");
    await row.hover();
    await expect.poll(() => opacity(row.locator(".acts"))).toBe("1");

    const tip = page.locator(".tab-add");
    await tip.hover();
    await expect.poll(() => tipOpacity(tip)).toBe("1");
  });
});
