import { expect, test, type Page } from "@playwright/test";
import { BOOKS, openToc, setup } from "./harness";
import { finish, prepareAgent, SIGNAL, waitForRun } from "./agentMock";

// 独立进程，避免与 webkit-other 的其他文件累计到 macOS WebKit 的第 64 个上下文。
test.use({ launchOptions: { timeout: 60_000 } });

const citations = ["北港", "南港"].map((place, i) => ({
  number: i + 1,
  title: "航行手册",
  section_path: [place, "航行手册"],
  locator: {
    book: SIGNAL, path: `/port-${i}/manual.htm`,
    quote: { exact: `${place}水道的通行规则。${"涨潮前检查航标，按顺序通过船闸。".repeat(9)}` },
  },
}));

const extra = BOOKS[0]!.extra;
test.beforeEach(async ({ page }) => {
  const rows = '<tr><td bgcolor="white">沿岸记录</td><td>等候通行</td></tr>'.repeat(360);
  for (const { title, locator } of citations) {
    extra[locator.path] = `<!doctype html><html><head><meta charset="utf-8"><title>${title}</title></head><body>
      <h1>${title}</h1><table>${rows}</table><p>${locator.quote.exact}</p><table>${rows}</table></body></html>`;
  }
  await prepareAgent(page);
  await setup(page, {
    settings: { "appearance.mode": "dark", "reading.pageScheme": "black", "reading.zoom": 140 },
    metadata: { index: [], toc: [...BOOKS[0]!.toc, ...citations.map(c => ({ title: c.section_path[0]!, path: c.locator.path }))] },
  });
  await page.getByRole("button", { name: "问答栏" }).click();
  await page.getByRole("textbox", { name: "提问" }).fill("两港的通行规则？");
  await page.getByRole("button", { name: "发送", exact: true }).click();
  await waitForRun(page);
  await finish(page, { text: "北港[^1]，南港[^2]。", citations, grounding: "cited" });
});

test.afterEach(() => {
  for (const { locator } of citations) delete extra[locator.path];
});

const card = (page: Page, index: number) => page.getByTestId("agent-answer").locator(".card").nth(index);
const marker = (page: Page, index: number) => page.getByTestId("agent-answer").locator(".answer .cite-n").nth(index);
const shown = (page: Page) => page.locator(".doc iframe:not([hidden],[data-staged])");

async function checkPage(page: Page, index: number) {
  const frame = shown(page);
  const hit = frame.contentFrame().locator('mark[data-chimera-hit="current"]');
  await expect(hit).toHaveText(citations[index]!.locator.quote.exact);
  await expect(frame).toHaveCSS("opacity", "1");
  await expect(frame).not.toHaveAttribute("inert");
  await expect(hit).toBeInViewport();
  await expect(hit).toBeVisible();
  await expect(page.getByRole("treeitem", { name: citations[index]!.section_path[0]!, exact: true })).toHaveAttribute("aria-selected", "true");
}

test("深色 140% 同名大页交替点击编号和引用卡片，重复点击仍定位到原文", async ({ page }) => {
  let requests = 0;
  page.on("request", request => { if (request.url().endsWith("/manual.htm")) requests++; });
  for (const [i, index] of [0, 1, 0, 1, 0, 1, 1, 0, 0].entries()) {
    await (i % 3 ? card : marker)(page, index).click();
    await checkPage(page, index);
    await shown(page).contentFrame().locator("body").evaluate(() => window.scrollTo(0, 0));
  }
  await expect(page.getByRole("tab")).toHaveCount(1);
  expect(requests).toBe(2);
});

test("快速连点以最后一次为准", async ({ page }) => {
  await card(page, 0).click();
  await checkPage(page, 0);
  await shown(page).contentFrame().locator("body").evaluate(() => window.scrollTo(0, 0));
  await page.getByTestId("agent-answer").evaluate(el => {
    const markers = el.querySelectorAll<HTMLButtonElement>(".answer .cite-n");
    const cards = el.querySelectorAll<HTMLButtonElement>(".card");
    markers[1]!.click();
    cards[1]!.click();
    cards[0]!.click();
    markers[0]!.click();
  });
  await checkPage(page, 0);
});

test("引用页首次加载空白后能重新定位", async ({ page }) => {
  await marker(page, 0).click();
  await checkPage(page, 0);
  await page.route("**/port-1/manual.htm", route => route.fulfill({ contentType: "text/html", body: "" }), { times: 1 });
  await card(page, 1).click();
  await checkPage(page, 1);
});

test("引用页加载失败保留上一页，普通无桥页面仍可打开", async ({ page }) => {
  await marker(page, 0).click();
  await checkPage(page, 0);
  await page.route("**/port-1/manual.htm", route => route.fulfill({ contentType: "text/html", body: "" }));
  await card(page, 1).click();
  await expect(page.getByText("无法打开这个页面。")).toBeVisible();
  await expect(page.locator(".doc iframe")).toHaveCount(1);
  await checkPage(page, 0);
  await page.route("**/beacon.htm", route => route.fulfill({ contentType: "text/html; charset=utf-8", body: '<meta charset="utf-8"><p>无桥正文</p>' }));
  await openToc(page, "Signal Station", "Beacon");
  await expect(shown(page).contentFrame().locator("p")).toHaveText("无桥正文");
});

test("备用文档重连超时只重载目标，旧页仍可读", async ({ page }) => {
  const path = citations[0]!.locator.path;
  // 先于 harness 插入的 bridge 注册，丢弃仅用于恢复的握手。
  extra[path] = extra[path]!.replace("<head>", `<script>
    window.addEventListener("message", e => {
      if (e.data?.resumeOf) e.stopImmediatePropagation();
    }, true);
  </script><head>`);
  await card(page, 0).click();
  await checkPage(page, 0);
  await marker(page, 1).click();
  await checkPage(page, 1);
  const reload = page.waitForRequest("**/port-0/manual.htm", { timeout: 5000 });
  await marker(page, 0).click();
  await reload;
  await checkPage(page, 0);
});

test("目标地址正确但正文为空，真实 bridge 握手不能替代定位成功", async ({ page }) => {
  await card(page, 0).click();
  await checkPage(page, 0);
  extra[citations[1]!.locator.path] = "<html><head></head><body></body></html>";
  await marker(page, 1).click();
  await expect(page.getByText("无法打开这个页面。")).toBeVisible();
  await checkPage(page, 0);
});

test("上一条引用的迟到响应不会覆盖更近的同页定位或污染历史", async ({ page }) => {
  await marker(page, 0).click();
  await checkPage(page, 0);
  let release!: () => void;
  const gate = new Promise<void>(resolve => { release = resolve; });
  await page.route("**/port-1/manual.htm", async route => {
    await gate;
    await route.fallback();
  });
  const loading = page.waitForRequest("**/port-1/manual.htm");
  await card(page, 1).click();
  try {
    await loading;
    await checkPage(page, 0);
    await shown(page).contentFrame().locator("body").evaluate(() => window.scrollTo(0, 0));
    await card(page, 0).click();
    await checkPage(page, 0);
  } finally {
    release();
  }
  await expect(page.locator(".doc iframe")).toHaveCount(1);
  await checkPage(page, 0);
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(shown(page).contentFrame().locator("h1")).toHaveText("Signal Station");
});
