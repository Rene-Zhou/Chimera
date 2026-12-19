import { expect, test, type Locator } from "@playwright/test";
import { contrastRatio } from "../../src/design/color";
import { MOD, setup } from "./harness";

const current = 'mark[data-chimera-hit="current"]';

interface Sample {
  flash: string | null;
  ink: string;
  background: string;
  outline: string;
  alpha: number;
}

// 在点击前安装探针。等到 Playwright 找到可见 iframe 才开始采样可能漏掉初始黄底。
function trackHighlight(selector: string) {
  if (!location.pathname.endsWith("/many.htm")) return;
  const highlight = new Promise<Sample[]>((resolve) => {
    const samples: Sample[] = [];
    // 引擎对 outline 简写、透明色的序列化不同，直接按计算颜色读取一个透明像素的 alpha。
    const pixel = document.createElement("canvas");
    pixel.width = pixel.height = 1;
    const ctx = pixel.getContext("2d", { willReadFrequently: true })!;
    ctx.globalCompositeOperation = "copy";
    let frame = 0;
    const changes = new MutationObserver(sample);
    changes.observe(document, { subtree: true, attributes: true, attributeFilter: ["data-chimera-flash"] });
    function sample() {
      cancelAnimationFrame(frame);
      const mark = document.querySelector(selector);
      if (mark && getComputedStyle(mark).getPropertyValue("--chimera-mark-current")) {
        const { webkitTextFillColor, backgroundColor, outlineStyle, outlineColor } = getComputedStyle(mark);
        ctx.fillStyle = outlineColor;
        ctx.fillRect(0, 0, 1, 1);
        const alpha = ctx.getImageData(0, 0, 1, 1).data[3]!;
        const flash = mark.getAttribute("data-chimera-flash");
        samples.push({ ink: webkitTextFillColor, background: backgroundColor, outline: outlineStyle, alpha, flash });
        if (flash === null) {
          changes.disconnect();
          return resolve(samples);
        }
      }
      frame = requestAnimationFrame(sample);
    }
    frame = requestAnimationFrame(sample);
  });
  Object.assign(window, { highlight });
}

async function checkHighlight(mark: Locator) {
  const samples = await mark.evaluate(() => (window as unknown as { highlight: Promise<Sample[]> }).highlight);
  expect(samples[0]?.flash).toBe("");
  expect(samples[0]).toMatchObject({ outline: "solid", alpha: 255 });
  const fading = samples.filter(s => s.flash === "done" && s.outline === "solid" && s.alpha > 0 && s.alpha < 255);
  expect(fading.length).toBeGreaterThan(1);
  expect(fading.at(-1)!.alpha).toBeLessThan(fading[0]!.alpha);
  expect(samples.at(-1)?.outline).toBe("none");
  expect(Math.min(...samples.map(s => contrastRatio(s.ink, s.background)))).toBeGreaterThanOrEqual(4.5);
  return new Set(samples.map(s => s.background));
}

test("跨页命中从主题注入首帧到定位淡出后始终可读", async ({ page }) => {
  await page.addInitScript(trackHighlight, current);
  const h = await setup(page, { settings: { "appearance.mode": "dark" } });
  await page.getByRole("button", { name: "搜索", exact: true }).click();
  await page.getByPlaceholder("搜索全文").fill("brass shutter");
  await page.getByRole("button", { name: "Many shutters 第 3 处命中" }).click();
  const mark = h.frame().locator(current);
  await expect(mark).toHaveAttribute("data-chimera-flash", "");
  await expect(mark).toBeInViewport({ ratio: 1 });
  await expect(mark).toHaveText("brass shutter");
  expect(await checkHighlight(mark)).toEqual(new Set(["rgb(112, 90, 44)"]));
  await expect(mark).toBeInViewport({ ratio: 1 });
});

test("书页暂停渲染期间（待显示 iframe 在视口外）静置与淡出不按挂钟流逝，恢复渲染后仍完整淡出", async ({ page }) => {
  await page.addInitScript(trackHighlight, current);
  const h = await setup(page, { settings: { "appearance.mode": "dark" } });
  await page.getByRole("button", { name: "搜索", exact: true }).click();
  await page.getByPlaceholder("搜索全文").fill("brass shutter");
  await page.getByRole("button", { name: "Many shutters 第 3 处命中" }).click();
  const mark = h.frame().locator(current);
  await expect(mark).toHaveAttribute("data-chimera-flash", "");
  await expect(mark).toBeInViewport({ ratio: 1 });
  // 把书页移回待显示位置（视口外），时长超过静置与淡出的挂钟时长（700 + 1600ms）。引擎暂停它的渲染但定时器照常触发。
  const frame = page.locator('iframe[data-testid="content-frame"]:not([hidden])');
  await frame.evaluate((el) => el.setAttribute("data-staged", ""));
  await page.waitForTimeout(3000);
  await expect(mark).toHaveAttribute("data-chimera-flash", /^(done)?$/);
  await frame.evaluate((el) => el.removeAttribute("data-staged"));
  expect(await checkHighlight(mark)).toEqual(new Set(["rgb(112, 90, 44)"]));
});

test("减少动态效果下切换书页方案，链接、彩字与页内查找命中保持可读，清除后恢复原色", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(trackHighlight, current);
  await page.addInitScript(() => {
    if (!location.pathname.endsWith("/many.htm")) return;
    document.addEventListener("DOMContentLoaded", () => {
      const [first, second] = document.querySelectorAll("p");
      document.head.insertAdjacentHTML("beforeend", "<style>mark{background:yellow!important;transition:all 1s!important}</style>");
      first!.innerHTML = '<a href="links.htm">brass shutter</a>';
      second!.innerHTML = '<span style="color:white;background:navy;-webkit-text-fill-color:white">brass shutter</span>';
    });
  });
  const h = await setup(page, { settings: { "appearance.mode": "light" } });
  await page.getByRole("button", { name: "搜索", exact: true }).click();
  await page.getByPlaceholder("搜索全文").fill("brass shutter");
  await page.getByRole("button", { name: "Many shutters 第 1 处命中" }).click();
  const mark = h.frame().locator("a").locator(current);
  await expect(mark).toHaveAttribute("data-chimera-flash", "");
  await page.getByRole("button", { name: "字号与主题" }).click();
  const pop = page.getByTestId("reading-popover");
  const light = "rgb(235, 203, 139)", black = "rgb(101, 79, 32)";
  await expect(mark).toHaveCSS("background-color", light);
  await pop.getByRole("button", { name: /墨黑/ }).click();
  await expect(mark).toHaveCSS("background-color", black);
  await pop.getByRole("button", { name: /原样/ }).click();
  await expect(mark).toHaveCSS("background-color", light);
  expect(await checkHighlight(mark)).toEqual(new Set([light, black]));
  await page.keyboard.press("Escape");
  await page.keyboard.press(`${MOD}+KeyF`);
  await page.getByPlaceholder("在本页中查找").fill("brass shutter");
  await expect(page.getByTestId("find-count")).toHaveText("1 / 3");
  await page.keyboard.press("Enter");
  await expect(page.getByTestId("find-count")).toHaveText("2 / 3");
  await expect(h.frame().locator("span").locator(current)).toBeInViewport();
  const hits = await h.frame().locator("mark[data-chimera-hit]").evaluateAll(marks => marks.map(el => {
    const { webkitTextFillColor: color, backgroundColor } = getComputedStyle(el);
    return { color, backgroundColor };
  }));
  expect(hits).toHaveLength(3);
  expect(hits[0]?.backgroundColor).not.toEqual(hits[1]?.backgroundColor);
  for (const hit of hits) expect(contrastRatio(hit.color, hit.backgroundColor)).toBeGreaterThanOrEqual(4.5);
  await page.keyboard.press("Escape");
  await expect(h.frame().locator("mark")).toHaveCount(0);
  await expect(h.frame().locator("span")).toHaveCSS("color", "rgb(255, 255, 255)");
  await expect(h.frame().locator("a")).toHaveAttribute("href", "links.htm");
});
