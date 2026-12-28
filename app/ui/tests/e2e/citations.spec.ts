import { expect, test, type Page } from "@playwright/test";
import { BOOKS, MOD, openToc, setup } from "./harness";
import { finish, prepareAgent, SIGNAL, waitForRun } from "./agentMock";

// 独立进程，避免与 webkit-other 的其他文件累计到 macOS WebKit 的第 64 个上下文。
test.use({ launchOptions: { timeout: 60_000 } });

const rows = '<tr><td bgcolor="white">沿岸记录</td><td>等候通行</td></tr>'.repeat(360);
const records = "沿岸记录 等候通行 ".repeat(360);
const citations = ["北港", "南港"].map((place, i) => {
  const title = "航行手册";
  const exact = `${place}水道的通行规则。${"涨潮前检查航标，按顺序通过船闸。".repeat(9)}`;
  // 与 agent_cite 一致，折叠空白后按 Unicode 字符计算位置，保留两侧各 32 个字符。
  const before = [...(title + " " + records)];
  const after = [...(" " + records.trimEnd())];
  return {
    number: i + 1, title,
    section_path: [place, title],
    locator: {
      book: SIGNAL, path: `/port-${i}/manual.htm`,
      progress: Math.fround(before.length / (before.length + [...exact].length + after.length)),
      quote: { prefix: before.slice(-32).join(""), exact, suffix: after.slice(0, 32).join("") },
    },
  };
});

const extra = BOOKS[0]!.extra;
test.beforeEach(async ({ page }) => {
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

for (const [kind, body] of [["为空", ""], ["不含引文", "<p>此页记录气象数据。</p>".repeat(240)]] as const) {
  test(`目标地址正确但正文${kind}，进度兜底不能替代引文命中`, async ({ page }) => {
    await card(page, 0).click();
    await checkPage(page, 0);
    extra[citations[1]!.locator.path] = `<html><head><meta charset="utf-8"></head><body>${body}</body></html>`;
    let attempts = 0;
    page.on("request", r => { if (r.url().endsWith("/port-1/manual.htm")) attempts++; });
    await marker(page, 1).click();
    await expect(page.getByText("无法打开这个页面。")).toBeVisible();
    expect(attempts).toBe(2);
    await checkPage(page, 0);
  });
}

for (const missing of [false, true]) {
  test(`旧引用迟到且${missing ? "定位失败" : "定位成功"}，保留新的同页定位和历史`, async ({ page }) => {
    await marker(page, 0).click();
    await checkPage(page, 0);
    if (missing) extra[citations[1]!.locator.path] = "<html><head></head><body><p>Unrelated</p></body></html>";
    let attempts = 0;
    let release!: () => void;
    const gate = new Promise<void>(resolve => { release = resolve; });
    await page.route("**/port-1/manual.htm", async route => {
      attempts++;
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
    expect(attempts).toBe(1);
    await expect(page.getByText("无法打开这个页面。")).toHaveCount(0);
    await page.getByRole("button", { name: "后退", exact: true }).click();
    await expect(shown(page).contentFrame().locator("h1")).toHaveText("Signal Station");
  });
}

test("同一阅读器的普通搜索仍可按结构路径定位", async ({ page }) => {
  const original = extra["/many.htm"]!;
  extra["/many.htm"] = original.replaceAll("brass shutter", "bronze panel");
  try {
    await page.getByRole("button", { name: "搜索", exact: true }).click();
    await page.getByPlaceholder("搜索全文").fill("brass shutter");
    await page.getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
    const hit = shown(page).contentFrame().locator("p[data-chimera-flash]");
    await expect(hit).toContainText("second bronze panel");
    await expect(hit).toBeInViewport();
  } finally {
    extra["/many.htm"] = original;
  }
});

async function holdSouth(page: Page) {
  let release!: () => void;
  const gate = new Promise<void>(resolve => { release = resolve; });
  await page.route("**/port-1/manual.htm", async route => {
    await gate;
    await route.fallback();
  });
  const loading = page.waitForRequest("**/port-1/manual.htm");
  await card(page, 1).click();
  await loading;
  return release;
}

test("目录重新打开无锚点的当前页时取消更早的跨页引用", async ({ page }) => {
  await marker(page, 0).click();
  await checkPage(page, 0);
  const release = await holdSouth(page);
  const heading = shown(page).contentFrame().locator("h1");
  try {
    await openToc(page, null, "北港");
    await expect(heading).toBeInViewport();
  } finally {
    release();
  }
  await expect(page.locator(".doc iframe")).toHaveCount(1);
  await expect(heading).toBeInViewport();
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(heading).toHaveText("Signal Station");
});

async function twoTabs(page: Page) {
  await openToc(page, "Signal Station", "Beacon", [MOD]);
  await expect(shown(page).contentFrame().locator("h1")).toHaveText("Beacon");
  await page.getByRole("tab", { name: /Signal Station/ }).click();
  await card(page, 0).click();
  await checkPage(page, 0);
}

function holdResolution(page: Page) {
  return page.evaluateHandle(() => {
    const invoke = window.chimeraInvoke!;
    let release!: () => void, started = false;
    const gate = new Promise<void>(resolve => { release = resolve; });
    window.chimeraInvoke = async (command, args) => {
      const result = await invoke(command, args);
      if (command === "resolve_page_target") {
        started = true;
        await gate;
      }
      return result;
    };
    return { started: () => started, release };
  });
}

test("引用目标解析期间切换标签，迟到的解析不会在后台打开空页", async ({ page }) => {
  await twoTabs(page);
  const held = await holdResolution(page);
  let attempts = 0;
  await page.route("**/port-1/manual.htm", route => {
    attempts++;
    return route.fulfill({ contentType: "text/html", body: "" });
  });
  await marker(page, 1).click();
  try {
    await expect.poll(() => held.evaluate(h => h.started())).toBe(true);
    await page.getByRole("tab", { name: /Beacon/ }).click();
    await expect(shown(page).contentFrame().locator("h1")).toHaveText("Beacon");
  } finally {
    await held.evaluate(h => h.release());
    await held.dispose();
  }
  // 越过离页位置采集期限和普通无桥页面的 load 兜底。
  await page.waitForTimeout(650);
  await page.getByRole("tab", { name: /航行手册/ }).click();
  expect(attempts).toBe(0);
  await checkPage(page, 0);
});

test("试载时切走又切回，旧引用不会因来源重新激活而接管正文", async ({ page }) => {
  await twoTabs(page);
  const release = await holdSouth(page);
  try {
    await page.getByRole("tab", { name: /Beacon/ }).click();
    await expect(shown(page).contentFrame().locator("h1")).toHaveText("Beacon");
    await page.getByRole("tab", { name: /航行手册/ }).click();
    await checkPage(page, 0);
  } finally {
    release();
  }
  await expect(page.locator(".doc iframe")).toHaveCount(2);
  await checkPage(page, 0);
});

test("目标解析期间来源重载，同地址的新文档不接收旧引用", async ({ page }) => {
  await marker(page, 0).click();
  await checkPage(page, 0);
  const held = await holdResolution(page);
  let attempts = 0;
  page.on("request", r => { if (r.url().endsWith("/port-1/manual.htm")) attempts++; });
  await card(page, 1).click();
  try {
    await expect.poll(() => held.evaluate(h => h.started())).toBe(true);
    const reload = page.waitForEvent("framenavigated", f => f.url().endsWith("/port-0/manual.htm"));
    await shown(page).contentFrame().locator("body").evaluate(() => location.reload());
    await reload;
    // WebKit 重载可保留先前滚动位置，等新文档的配色回执生效。
    await expect(shown(page).contentFrame().locator("td").first()).toHaveCSS("background-color", "rgb(0, 0, 0)");
  } finally {
    await held.evaluate(h => h.release());
    await held.dispose();
  }
  await page.waitForTimeout(300);
  expect(attempts).toBe(0);
  await marker(page, 0).click();
  await checkPage(page, 0);
});

test("同页书签取消试载中的引用，后退仍回到离开前的引文", async ({ page }) => {
  await openToc(page, null, "北港");
  await expect(shown(page).contentFrame().locator("h1")).toHaveText("航行手册");
  await page.getByRole("button", { name: "添加书签", exact: true }).click();
  await expect(page.getByRole("button", { name: "移除书签", exact: true })).toBeVisible();
  await marker(page, 0).click();
  await checkPage(page, 0);
  const release = await holdSouth(page);
  try {
    await page.getByRole("button", { name: "书签", exact: true }).click();
    await page.locator("li.bm").getByRole("button", { name: "航行手册" }).click();
    await expect(shown(page).contentFrame().locator("h1")).toBeInViewport();
  } finally {
    release();
  }
  await expect(page.locator(".doc iframe")).toHaveCount(1);
  await page.getByRole("button", { name: "后退", exact: true }).click();
  await expect(shown(page).contentFrame().locator("p")).toBeInViewport();
  await expect(shown(page).contentFrame().locator("p")).toHaveText(citations[0]!.locator.quote.exact);
});
