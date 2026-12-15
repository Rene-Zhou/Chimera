import { expect, test } from "@playwright/test";
import { BOOK, CONTENT, dark, files, Native, PREFIX, READER, themeCss, TOKEN, type Up } from "./harness";

const theme = (requestId: number) => ({ css: themeCss, remap: dark, requestId });

async function shown(native: Native, doc: number) {
  return native.wait(m => m.kind === "state" && m.doc === doc && (m.phase === "shown" || m.phase === "degraded" || m.phase === "failed"));
}

test.afterEach(async ({ page }, info) => {
  const native = (info as unknown as { native?: Native }).native;
  void page;
  if (native) expect(native.unexpected, "不得请求登记之外的地址").toEqual([]);
});

function setup(info: object, page: import("@playwright/test").Page) {
  const native = new Native(page);
  (info as { native?: Native }).native = native;
  return native;
}

test("iOS 替身：启动、加载 anchors 样本，主题与定位完成后揭页并高亮", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.wait(m => m.kind === "boot");
  expect(native.log[0]).toEqual({ r: 1, kind: "boot" });
  await native.init();
  expect(await native.frames()).toEqual([]);

  expect(await native.send("load", {
    doc: 1, url: PREFIX + "index.htm", theme: theme(41), background: "#112233",
    reveal: { requestId: 42, locator: { path: "/index.htm", fragment: "intro" }, highlight: true },
  })).toBe(true);
  const final = await shown(native, 1);
  expect(final).toMatchObject({ phase: "shown", load: 1, reveal: "found", via: "target" });

  // 顺序：loading → content:ready → state:ready → scroll → themeApplied → revealResult → shown。
  const trail = native.log.filter(m => m.doc === 1).map(m =>
    m.kind === "state" ? `state:${m.phase}` : `content:${m.message!.type}`);
  expect(trail).toEqual([
    "state:loading",
    "content:ready",
    "state:ready",
    "content:scroll",
    "content:themeApplied",
    "content:revealResult",
    "state:shown",
  ]);
  const ready = native.content("ready", 1)[0]!;
  expect(ready).toMatchObject({ load: 1, message: { payload: { path: "/index.htm", query: null, title: "Anchors" } } });
  expect(native.log.find(m => m.phase === "ready")).toMatchObject({ match: true });
  expect(native.content("themeApplied", 1).map(m => m.message!.payload.requestId)).toEqual([41]);
  expect(native.content("revealResult", 1)[0]!.message!.payload).toEqual({ requestId: 42, found: true, resolvedBy: "fragment" });
  const order = (type: string) => native.log.findIndex(m => m.message?.type === type);
  const shownAt = native.log.indexOf(final);
  expect(order("themeApplied")).toBeLessThan(shownAt);
  expect(order("revealResult")).toBeLessThan(shownAt);

  expect(await native.frames()).toEqual([{
    src: PREFIX + "index.htm", state: "shown", inert: false, hidden: null,
    sandbox: "allow-scripts", referrer: "no-referrer", title: "正文",
  }]);
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue("--chimera-reader-paper").trim())).toBe("#112233");
  const frame = native.contentFrame();
  await expect(frame.locator("#intro")).toHaveAttribute("data-chimera-flash", /^(|done)$/);
  await expect(frame.locator("#intro")).toBeInViewport();
  expect(await frame.evaluate(() => getComputedStyle(document.body).outlineColor)).toBe("rgb(1, 2, 3)");

  // 宿主后续经父页发 quote 定位与页内查找，只回传本端口未完成的请求。
  expect(await native.send("content", { doc: 1, load: 1, message: { type: "reveal", payload: { requestId: 43, locator: { path: "/index.htm", quote: { exact: "Introduction" } }, highlight: true } } })).toBe(true);
  await native.wait(m => m.message?.type === "revealResult" && m.message.payload.requestId === 43);
  await expect(frame.locator('mark[data-chimera-hit="current"]').first()).toHaveText("Introduction");
  expect(await native.send("content", { doc: 1, load: 1, message: { type: "find", payload: { requestId: 44, query: "Anchors", direction: "next" } } })).toBe(true);
  expect((await native.wait(m => m.message?.type === "findResult")).message!.payload).toMatchObject({ requestId: 44, total: 1, index: 1 });
  // 主题之外的消息不能经 content 下发；未知类型与多余字段都被拒绝。
  expect(await native.send("content", { doc: 1, load: 1, message: { type: "theme", payload: theme(45) } })).toBe(false);
  expect(await native.send("content", { doc: 1, load: 1, message: { type: "requestPosition", payload: { x: 1 } } })).toBe(false);
});

test("iOS 替身：init 只接受一次完整合法的信封，下行序号与绑定逐条复核", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.wait(m => m.kind === "boot");
  const bad: Record<string, unknown>[] = [
    { prefix: `chm://localhost/${BOOK}/${TOKEN}/` },
    { prefix: `${CONTENT}/${BOOK}/${TOKEN.slice(1)}/` },
    { prefix: `${CONTENT}/${BOOK.toUpperCase()}/${TOKEN}/` },
    { prefix: PREFIX + "sub/" },
    { prefix: PREFIX, extra: true },
    { prefix: PREFIX, timeouts: { readyMs: 10 } },
    { prefix: PREFIX, timeouts: { other: 100 } },
    { prefix: PREFIX, label: "" },
  ];
  for (const fields of bad) expect(await native.send("init", fields, { seq: 1 }), JSON.stringify(fields)).toBe(false);
  expect(await native.send("init", { prefix: PREFIX }, { seq: 2 })).toBe(false);
  expect(await native.send("init", { prefix: PREFIX }, { seq: 1, bind: "short" })).toBe(false);
  expect(await native.raw("not json")).toBe(false);
  expect(await native.raw(JSON.stringify({ r: 2, bind: "test-binding-000000000001", seq: 1, kind: "init", prefix: PREFIX }))).toBe(false);
  expect(await native.send("load", { doc: 1, url: PREFIX + "index.htm" }, { seq: 1 })).toBe(false);
  native.seq = 0;
  await native.init();
  expect(native.log.filter(m => m.kind === "attached")).toEqual([{ r: 1, bind: "test-binding-000000000001", seq: 1, kind: "attached", bridge: 1 }]);
  expect(await native.send("init", { prefix: PREFIX })).toBe(false);

  const seq = native.seq;
  expect(await native.send("unload", { doc: 0 }, { seq })).toBe(false);
  expect(await native.send("unload", { doc: 0 }, { bind: "test-binding-000000000002" })).toBe(false);
  expect(await native.send("mystery", {})).toBe(false);
  expect(await native.send("load", { doc: 1, url: PREFIX + "next.htm" }, { seq: native.seq + 5 })).toBe(true);
  native.seq += 5;
  expect(await native.send("load", { doc: 2, url: PREFIX + "next.htm" }, { seq: native.seq - 1 })).toBe(false);
  await shown(native, 1);
  expect(await native.frames()).toHaveLength(1);
});

test("切页：先销毁旧 iframe 与端口，旧代次的下行请求与上行回执一律丢弃", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init();
  await native.send("load", { doc: 1, url: PREFIX + "index.htm", theme: theme(41) });
  expect(await shown(native, 1)).toMatchObject({ phase: "shown", reveal: "none" });

  // 同一同步任务内：先给旧文档发主题，再切到新文档。旧主题的回执不能再到达。
  native.seq += 2;
  const accepted = await page.evaluate(([a, b]) => [window.chimeraReaderReceive(a), window.chimeraReaderReceive(b)], [
    JSON.stringify({ r: 1, bind: "test-binding-000000000001", seq: native.seq - 1, kind: "theme", doc: 1, theme: theme(51) }),
    JSON.stringify({ r: 1, bind: "test-binding-000000000001", seq: native.seq, kind: "load", doc: 2, url: PREFIX + "chapter.htm", theme: theme(52),
      reveal: { requestId: 53, locator: { path: "/chapter.htm", fragment: "after-image" }, highlight: false } }),
  ]);
  expect(accepted).toEqual([true, true]);
  expect(await native.frames()).toMatchObject([{ src: PREFIX + "chapter.htm", state: "hidden", inert: true, hidden: "true" }]);
  expect(await shown(native, 2)).toMatchObject({ phase: "shown", reveal: "found" });
  const switchedAt = native.log.findIndex(m => m.kind === "state" && m.doc === 2 && m.phase === "loading");

  // 旧代次下行全部拒绝，新代次正常。
  const reveal = (requestId: number) => ({ type: "reveal", payload: { requestId, locator: { path: "/chapter.htm", fragment: "legacy-name" }, highlight: true } });
  expect(await native.send("content", { doc: 1, load: 1, message: reveal(60) })).toBe(false);
  expect(await native.send("content", { doc: 2, load: 2, message: reveal(60) })).toBe(false);
  expect(await native.send("theme", { doc: 1, theme: theme(54) })).toBe(false);
  expect(await native.send("load", { doc: 2, url: PREFIX + "index.htm" })).toBe(false);
  expect(await native.send("load", { doc: 1, url: PREFIX + "index.htm" })).toBe(false);
  expect(await native.send("content", { doc: 2, load: 1, message: reveal(61) })).toBe(true);
  expect((await native.wait(m => m.message?.type === "revealResult" && m.doc === 2 && m.message.payload.requestId === 61)).message!.payload.found).toBe(true);

  await page.waitForTimeout(500);
  await native.pull();
  const after = native.log.slice(switchedAt);
  expect(after.filter(m => m.doc === 1), "切页后不得再有旧文档消息").toEqual([]);
  expect(native.content("themeApplied").map(m => m.message!.payload.requestId)).toEqual([41, 52]);
  expect(await native.frames()).toHaveLength(1);
});

test("目标不符：ready 的 path 与宿主目标不同则保持隐藏，确认后揭页，不重放旧 reveal", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init();
  await native.send("load", { doc: 1, url: PREFIX + "mismatch.htm", theme: theme(71),
    reveal: { requestId: 72, locator: { path: "/next.htm", fragment: "n" }, highlight: true } });
  expect(await native.wait(m => m.phase === "ready")).toMatchObject({ doc: 1, load: 1, match: false });
  expect(native.content("ready", 1)[0]!.message!.payload).toMatchObject({ path: "/next.htm" });
  // 主题可以先行下发，但不能凭旧请求揭页。
  await native.wait(m => m.message?.type === "themeApplied" && m.message.payload.requestId === 71);
  await page.waitForTimeout(400);
  await native.pull();
  expect(native.log.some(m => m.phase === "shown" || m.phase === "degraded")).toBe(false);
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);

  expect(await native.send("confirm", { doc: 1, load: 2 })).toBe(false);
  expect(await native.send("confirm", { doc: 1, load: 1 })).toBe(true);
  expect(await shown(native, 1)).toMatchObject({ phase: "shown", reveal: "none", via: "confirm" });
  expect(await native.send("confirm", { doc: 1, load: 1 })).toBe(false);
  await page.waitForTimeout(300);
  await native.pull();
  expect(native.content("revealResult")).toEqual([]);
  await expect(native.contentFrame().locator("[data-chimera-flash]")).toHaveCount(0);
});

test("查询串参与匹配：原始转义与空查询精确匹配，不符或缺失则待宿主确认", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init();
  await native.send("load", { doc: 1, url: PREFIX + "page.htm?view=2&x=a%23b" });
  expect(await shown(native, 1)).toMatchObject({ phase: "shown", via: "target" });
  expect(native.content("ready", 1)[0]!.message!.payload).toMatchObject({ path: "/page.htm", query: "view=2&x=a%23b" });

  // 末尾带问号的空查询与 null 分开匹配。
  await native.send("load", { doc: 2, url: PREFIX + "emptyq.htm?" });
  expect(await shown(native, 2)).toMatchObject({ phase: "shown", via: "target" });
  expect(native.content("ready", 2)[0]!.message!.payload).toMatchObject({ path: "/emptyq.htm", query: "" });

  // query 不符时不能自动揭页，确认后才显示。
  await native.send("load", { doc: 3, url: PREFIX + "badquery.htm?view=2", theme: theme(73) });
  expect(await native.wait(m => m.doc === 3 && m.phase === "ready")).toMatchObject({ load: 1, match: false });
  await native.wait(m => m.doc === 3 && m.message?.type === "themeApplied" && m.message.payload.requestId === 73);
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  expect(await native.send("confirm", { doc: 3, load: 1 })).toBe(true);
  expect(await shown(native, 3)).toMatchObject({ phase: "shown", via: "confirm" });

  // 未报告 query 的旧式 ready 也不能自动确认文档身份。
  await native.send("load", { doc: 4, url: PREFIX + "legacyready.htm", theme: theme(74) });
  expect(await native.wait(m => m.doc === 4 && m.phase === "ready")).toMatchObject({ load: 1, match: false });
  await native.wait(m => m.doc === 4 && m.message?.type === "themeApplied" && m.message.payload.requestId === 74);
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  expect(await native.send("confirm", { doc: 4, load: 1 })).toBe(true);
  expect(await shown(native, 4)).toMatchObject({ phase: "shown", via: "confirm" });
});

test("文档内重新加载与主题回执匹配：重握手、重发最新主题、不重放旧请求，过期主题回执被丢弃", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init();
  // 揭页前连续下发两个主题：旧 requestId 的回执必须丢弃，只认最新 requestId。
  await native.send("load", { doc: 1, url: PREFIX + "staletheme.htm", theme: theme(141) });
  await native.wait(m => m.doc === 1 && m.phase === "ready");
  expect(await native.send("theme", { doc: 1, theme: theme(142), background: "#223344" })).toBe(true);
  expect(await shown(native, 1)).toMatchObject({ phase: "shown", via: "target" });
  await page.waitForTimeout(150);
  await native.pull();
  expect(native.content("themeApplied", 1).map(m => m.message!.payload.requestId)).toEqual([142]);

  // 真实 bridge 页面揭页后更新主题，再由文档自身调用 location.reload()：
  // 重新握手并重发最新主题（144），不重放旧 reveal（145），需宿主确认 load 2 才揭页。
  await native.send("load", {
    doc: 2, url: PREFIX + "index.htm", theme: theme(143),
    reveal: { requestId: 145, locator: { path: "/index.htm", fragment: "intro" }, highlight: true },
  });
  expect(await shown(native, 2)).toMatchObject({ phase: "shown", load: 1, reveal: "found", via: "target" });
  expect(await native.send("theme", { doc: 2, theme: theme(144), background: "#334455" })).toBe(true);
  await native.wait(m => m.doc === 2 && m.message?.type === "themeApplied" && m.message.payload.requestId === 144);

  await native.contentFrame().evaluate(() => location.reload());
  expect(await native.wait(m => m.doc === 2 && m.load === 2 && m.phase === "loading")).toBeTruthy();
  expect(await native.wait(m => m.doc === 2 && m.load === 2 && m.phase === "ready")).toMatchObject({ match: false });
  await native.wait(m => m.doc === 2 && m.load === 2 && m.message?.type === "themeApplied" && m.message.payload.requestId === 144);
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  expect(await native.send("content", { doc: 2, load: 1, message: { type: "requestPosition", payload: {} } })).toBe(false);
  expect(await native.send("confirm", { doc: 2, load: 2 })).toBe(true);
  expect(await native.wait(m => m.doc === 2 && m.load === 2 && m.phase === "shown")).toMatchObject({ via: "confirm", reveal: "none" });
  expect(native.content("revealResult", 2).filter(m => m.load === 2)).toEqual([]);
});

test("书页自行导航：新加载重新握手并重发主题，宿主确认前保持隐藏，超时则销毁", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init({ timeouts: { confirmMs: 600 } });
  await native.send("load", { doc: 1, url: PREFIX + "wander.htm", theme: theme(81),
    reveal: { requestId: 82, locator: { path: "/wander.htm" }, highlight: false } });
  expect(await native.wait(m => m.phase === "loading" && m.load === 2)).toMatchObject({ doc: 1 });
  expect(await native.wait(m => m.phase === "ready")).toMatchObject({ doc: 1, load: 2, match: false });
  await native.wait(m => m.message?.type === "themeApplied" && m.load === 2 && m.message.payload.requestId === 81);
  expect(await native.frames()).toMatchObject([{ state: "hidden" }]);
  expect(await native.send("content", { doc: 1, load: 1, message: { type: "requestPosition", payload: {} } })).toBe(false);
  expect(await native.send("confirm", { doc: 1, load: 2 })).toBe(true);
  expect(await shown(native, 1)).toMatchObject({ phase: "shown", load: 2, via: "confirm", reveal: "none" });
  expect(native.content("revealResult")).toEqual([]);

  // 已揭页后再次自行导航：立即隐藏，等待确认；未确认则超时销毁。
  await native.contentFrame().goto(PREFIX + "next.htm");
  expect(await native.wait(m => m.phase === "loading" && m.load === 3)).toMatchObject({ doc: 1 });
  expect(await native.wait(m => m.phase === "ready" && m.load === 3)).toMatchObject({ match: false });
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  expect(await native.wait(m => m.phase === "failed")).toMatchObject({ doc: 1, load: 3, reason: "confirm-timeout" });
  expect(await native.frames()).toEqual([]);
});

test("失败隐藏：无 bridge、主题无回执和不合法目标都不显示正文，之后仍可正常加载", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init({ timeouts: { readyMs: 500, themeMs: 500 } });

  await native.send("load", { doc: 1, url: PREFIX + "nobridge.htm" });
  expect(await native.state(1, "failed")).toMatchObject({ load: 1, reason: "ready-timeout" });
  expect(await native.frames()).toEqual([]);

  await native.send("load", { doc: 2, url: PREFIX + "noack.htm", theme: theme(91) });
  expect(await native.state(2, "failed")).toMatchObject({ load: 1, reason: "theme-timeout" });
  expect(await native.frames()).toEqual([]);
  expect(native.log.some(m => m.phase === "shown")).toBe(false);

  const other = `${CONTENT}/${BOOK}/${"Z".repeat(43)}/`;
  const targets = [
    other + "index.htm",
    "https://example.com/index.htm",
    PREFIX + `../${"Z".repeat(43)}/index.htm`,
    PREFIX + "%2e%2e/%2e%2e/index.htm",
    PREFIX + "..\\index.htm",
    PREFIX + "a b.htm",
    `http://user:pw@chm.localhost/${BOOK}/${TOKEN}/index.htm`,
    PREFIX + "_chimera/bridge.js",
    PREFIX + "_CHIMERA/open-book?file=x",
    PREFIX,
    "javascript:alert(1)",
    PREFIX + "x".repeat(20000),
    READER + "/index.html",
  ];
  let doc = 3;
  for (const url of targets) {
    expect(await native.send("load", { doc, url }), url).toBe(true);
    expect(await native.state(doc, "failed"), url).toMatchObject({ reason: "bad-load" });
    doc += 1;
  }
  for (const extra of [
    { theme: { css: "", remap: { ...dark, paper: "red" }, requestId: 1 } },
    { theme: { css: "", remap: null } },
    { reveal: { requestId: 1, locator: { path: "/index.htm", book: BOOK }, highlight: false } },
    { background: "url(x)" },
    { unexpected: 1 },
  ]) {
    expect(await native.send("load", { doc, url: PREFIX + "index.htm", ...extra })).toBe(true);
    expect(await native.state(doc, "failed"), JSON.stringify(extra)).toMatchObject({ reason: "bad-load" });
    doc += 1;
  }
  expect(await native.frames()).toEqual([]);
  expect(native.requests.filter(u => !u.startsWith(READER) && !u.startsWith(PREFIX))).toEqual([]);
  expect(native.requests.some(u => u.includes("Z".repeat(43)) || u.includes("example.com"))).toBe(false);

  await native.send("load", { doc, url: PREFIX + "index.htm", theme: theme(99) });
  expect(await shown(native, doc)).toMatchObject({ phase: "shown" });
});

test("定位超时降级显示，并与成功揭页分开上报", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init({ timeouts: { revealMs: 300 } });
  await native.send("load", { doc: 1, url: PREFIX + "silent.htm", theme: theme(101),
    reveal: { requestId: 102, locator: { path: "/silent.htm", fragment: "x" }, highlight: false } });
  expect(await shown(native, 1)).toMatchObject({ phase: "degraded", reveal: "timeout", via: "target" });
  expect(await native.frames()).toMatchObject([{ state: "shown", inert: false }]);

  await native.send("load", { doc: 2, url: PREFIX + "index.htm", theme: theme(103),
    reveal: { requestId: 104, locator: { path: "/index.htm", fragment: "missing" }, highlight: false } });
  expect(await shown(native, 2)).toMatchObject({ phase: "degraded", reveal: "not-found" });
});

test("P1：初始定位进行中切换主题 B，必须等待 B 确认后再统一揭页或超时销毁", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init({ timeouts: { revealMs: 150, themeMs: 450 } });

  // 1) 定位成功 × 主题 B 迟到：定位先回时仍隐藏，B 确认后才揭页一次。
  await native.send("load", {
    doc: 1, url: PREFIX + "p1-ok-ack.htm", theme: theme(201),
    reveal: { requestId: 202, locator: { path: "/p1-ok-ack.htm", fragment: "a" }, highlight: false },
  });
  await native.wait(m => m.doc === 1 && m.message?.type === "themeApplied" && m.message.payload.requestId === 201);
  expect(await native.send("theme", { doc: 1, theme: theme(203), background: "#101820" })).toBe(true);
  await native.wait(m => m.doc === 1 && m.message?.type === "revealResult" && m.message.payload.requestId === 202);
  await native.pull();
  expect(native.log.filter(m => m.doc === 1 && (m.phase === "shown" || m.phase === "degraded"))).toEqual([]);
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  const shown1 = await shown(native, 1);
  expect(shown1).toMatchObject({ phase: "shown", reveal: "found", via: "target" });
  const themeB1 = native.log.findIndex(m => m.doc === 1 && m.message?.type === "themeApplied" && m.message.payload.requestId === 203);
  expect(themeB1).toBeGreaterThan(-1);
  expect(themeB1).toBeLessThan(native.log.indexOf(shown1));
  await page.waitForTimeout(150);
  await native.pull();
  expect(native.log.filter(m => m.doc === 1 && (m.phase === "shown" || m.phase === "degraded"))).toHaveLength(1);

  // 2) 定位成功 × 主题 B 始终不回：定位先回后保持隐藏，主题超时后失败并销毁，永不揭页。
  await native.send("load", {
    doc: 2, url: PREFIX + "p1-ok-noack.htm", theme: theme(211),
    reveal: { requestId: 212, locator: { path: "/p1-ok-noack.htm", fragment: "a" }, highlight: false },
  });
  await native.wait(m => m.doc === 2 && m.message?.type === "themeApplied" && m.message.payload.requestId === 211);
  expect(await native.send("theme", { doc: 2, theme: theme(213) })).toBe(true);
  await native.wait(m => m.doc === 2 && m.message?.type === "revealResult" && m.message.payload.requestId === 212);
  await native.pull();
  expect(native.log.filter(m => m.doc === 2 && (m.phase === "shown" || m.phase === "degraded"))).toEqual([]);
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  expect(await shown(native, 2)).toMatchObject({ phase: "failed", reason: "theme-timeout" });
  expect(await native.frames()).toEqual([]);
  expect(native.log.filter(m => m.doc === 2 && (m.phase === "shown" || m.phase === "degraded"))).toEqual([]);

  // 3) 定位超时 × 主题 B 迟到：定位超时后仍隐藏，B 确认后才降级显示一次（不算 shown）。
  await native.send("load", {
    doc: 3, url: PREFIX + "p1-timeout-ack.htm", theme: theme(221),
    reveal: { requestId: 222, locator: { path: "/p1-timeout-ack.htm", fragment: "a" }, highlight: false },
  });
  await native.wait(m => m.doc === 3 && m.message?.type === "themeApplied" && m.message.payload.requestId === 221);
  expect(await native.send("theme", { doc: 3, theme: theme(223) })).toBe(true);
  await page.waitForTimeout(220);
  await native.pull();
  expect(native.log.filter(m => m.doc === 3 && (m.phase === "shown" || m.phase === "degraded"))).toEqual([]);
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  const shown3 = await shown(native, 3);
  expect(shown3).toMatchObject({ phase: "degraded", reveal: "timeout", via: "target" });
  const themeB3 = native.log.findIndex(m => m.doc === 3 && m.message?.type === "themeApplied" && m.message.payload.requestId === 223);
  expect(themeB3).toBeGreaterThan(-1);
  expect(themeB3).toBeLessThan(native.log.indexOf(shown3));
  expect(native.log.filter(m => m.doc === 3 && m.phase === "shown")).toEqual([]);
  expect(native.log.filter(m => m.doc === 3 && m.phase === "degraded")).toHaveLength(1);

  // 4) 定位超时 × 主题 B 始终不回：定位超时后仍隐藏，最终因主题超时失败并销毁。
  await native.send("load", {
    doc: 4, url: PREFIX + "p1-timeout-noack.htm", theme: theme(231),
    reveal: { requestId: 232, locator: { path: "/p1-timeout-noack.htm", fragment: "a" }, highlight: false },
  });
  await native.wait(m => m.doc === 4 && m.message?.type === "themeApplied" && m.message.payload.requestId === 231);
  expect(await native.send("theme", { doc: 4, theme: theme(233) })).toBe(true);
  await page.waitForTimeout(220);
  await native.pull();
  expect(native.log.filter(m => m.doc === 4 && (m.phase === "shown" || m.phase === "degraded"))).toEqual([]);
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  expect(await shown(native, 4)).toMatchObject({ phase: "failed", reason: "theme-timeout" });
  expect(await native.frames()).toEqual([]);
  expect(native.log.filter(m => m.doc === 4 && (m.phase === "shown" || m.phase === "degraded"))).toEqual([]);
});

test("P2：初始定位超时后终止 pending，迟到回执不上送不重揭页，后续定位重载卸载正常", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init({ timeouts: { revealMs: 120, captureMs: 300 } });

  await native.send("load", {
    doc: 1, url: PREFIX + "p2-late-reveal.htm", theme: theme(300),
    reveal: { requestId: 301, locator: { path: "/p2-late-reveal.htm", fragment: "a" }, highlight: true },
  });
  expect(await shown(native, 1)).toMatchObject({ phase: "degraded", reveal: "timeout", via: "target" });
  // 等迟到的 301 revealResult（260ms）到达并确认被丢弃。
  await page.waitForTimeout(260);
  await native.pull();
  expect(native.content("revealResult", 1)).toEqual([]);
  expect(native.log.filter(m => m.doc === 1 && m.phase === "shown")).toEqual([]);
  expect(native.log.filter(m => m.doc === 1 && m.phase === "degraded")).toHaveLength(1);

  // 后续正常定位不受影响。
  expect(await native.send("content", {
    doc: 1, load: 1,
    message: { type: "reveal", payload: { requestId: 302, locator: { path: "/p2-late-reveal.htm", css: "p" }, highlight: false } },
  })).toBe(true);
  expect((await native.wait(m => m.doc === 1 && m.message?.type === "revealResult")).message!.payload)
    .toEqual({ requestId: 302, found: true, resolvedBy: "css" });

  // 后续文档内重新加载与确认不受影响，且不重放 301/302。
  await native.contentFrame().evaluate(() => location.reload());
  expect(await native.wait(m => m.doc === 1 && m.load === 2 && m.phase === "ready")).toMatchObject({ match: false });
  await native.wait(m => m.doc === 1 && m.load === 2 && m.message?.type === "themeApplied" && m.message.payload.requestId === 300);
  expect(await native.send("confirm", { doc: 1, load: 2 })).toBe(true);
  expect(await native.wait(m => m.doc === 1 && m.load === 2 && m.phase === "shown")).toMatchObject({ via: "confirm", reveal: "none" });
  expect(native.content("revealResult", 1).filter(m => m.load === 2)).toEqual([]);

  // 后续卸载取位不受影响。
  expect(await native.send("unload", { doc: 1, capture: true })).toBe(true);
  expect(await native.state(1, "unloaded")).toMatchObject({ load: 2, position: "captured" });
  expect(native.content("position", 1).map(m => (m.message!.payload.locator as { progress: number }).progress)).toEqual([0.88]);
});

test("真实 bridge 正向导航：点击正文链接收到 navigate，iframe 本身不跳转", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init();
  await native.send("load", { doc: 1, url: PREFIX + "index.htm", theme: theme(350) });
  expect(await shown(native, 1)).toMatchObject({ phase: "shown", load: 1, via: "target" });

  await native.contentFrame().locator('a[href="chapter.htm#after-image"]').click();
  const nav = await native.wait(m => m.doc === 1 && m.message?.type === "navigate");
  expect(nav).toMatchObject({
    doc: 1, load: 1,
    message: { type: "navigate", payload: { href: PREFIX + "chapter.htm#after-image", newTab: false } },
  });
  await page.waitForTimeout(200);
  await native.pull();
  expect(native.log.filter(m => m.doc === 1 && m.load === 2)).toEqual([]);
  expect(await native.frames()).toMatchObject([{ src: PREFIX + "index.htm", state: "shown", inert: false }]);
});

test("正文伪造的 window 消息、原生入口和父页 DOM 都不可达", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init();
  await native.send("load", { doc: 1, url: PREFIX + "forge.htm" });
  await shown(native, 1);
  const frame = native.contentFrame();
  await expect(frame.locator("body")).toHaveAttribute("data-results", /.+/);
  const results = (await frame.locator("body").getAttribute("data-results"))!.split(",");
  expect(results.slice(0, 3)).toEqual(["ok", "ok", "ok"]);
  expect(results.slice(3).every(r => r === "SecurityError" || r === "TypeError")).toBe(true);
  await page.waitForTimeout(300);
  await native.pull();
  expect(native.log.filter(m => m.kind !== "boot").map(m =>
    m.kind === "state" ? `state:${m.phase}` : m.kind === "content" ? `content:${m.message!.type}` : m.kind))
    .toEqual(["attached", "state:loading", "content:ready", "state:ready", "state:shown", "content:scroll"]);
  expect(native.content("navigate")).toEqual([]);
  expect(native.log.filter(m => m.kind === "state" && m.doc !== 1)).toEqual([]);
  expect(await native.frames()).toHaveLength(1);
});

test("限频与合并：主动消息按类型限流，结构不合法、超长、重复和过期回执被丢弃", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init();
  await native.send("load", { doc: 1, url: PREFIX + "spam.htm", theme: theme(111) });
  await shown(native, 1);
  await native.send("content", { doc: 1, load: 1, message: { type: "find", payload: { requestId: 112, query: "burst", direction: "next" } } });
  await native.wait(m => m.message?.type === "findResult" && m.message.payload.requestId === 112);
  await page.waitForTimeout(400);
  await native.pull();

  const positions = native.content("position").map(m => (m.message!.payload.locator as { progress: number }).progress);
  expect(positions).toEqual([0, 0.299]);
  expect(native.content("scroll").length).toBeLessThanOrEqual(2);
  expect(native.content("navigate").length).toBeLessThanOrEqual(8);
  expect(native.content("navigate").length).toBeGreaterThan(0);
  expect(native.content("key").length).toBeLessThanOrEqual(30);
  expect(native.content("selection")).toEqual([]);
  expect(native.content("ready")).toHaveLength(1);
  expect(native.content("themeApplied").map(m => m.message!.payload.requestId)).toEqual([111]);
  expect(native.content("revealResult")).toEqual([]);
  expect(native.content("findResult").map(m => m.message!.payload.requestId)).toEqual([112]);
  expect(native.log.some(m => m.message?.type === "unknown")).toBe(false);
  expect(native.content("navigate").every(m => String(m.message!.payload.href).length < 100)).toBe(true);
});

test("位置应答与卸载收尾不受合并和限流影响，收尾状态总会上报", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("ios");
  await native.init({ timeouts: { captureMs: 300 } });
  await native.send("load", { doc: 1, url: PREFIX + "spam.htm", theme: theme(121) });
  await shown(native, 1);
  // 书页持续发送位置，使合并槽一直有待发值。
  await native.send("content", { doc: 1, load: 1, message: { type: "find", payload: { requestId: 122, query: "stream", direction: "next" } } });
  await native.wait(m => m.message?.type === "findResult");
  for (let i = 0; i < 3; i++) {
    expect(await native.send("content", { doc: 1, load: 1, message: { type: "requestPosition", payload: {} } })).toBe(true);
    await native.wait(m => m.message?.type === "position" && (m.message.payload.locator as { progress: number }).progress === 0.99
      && native.log.filter(x => x.message?.type === "position" && (x.message.payload.locator as { progress: number }).progress === 0.99).length === i + 1);
  }
  // 同步核对 unload 立即隐藏并设为 inert；位置到达后完成销毁与收尾。
  native.seq += 1;
  const unloadSync = await page.evaluate(msg => {
    const ok = window.chimeraReaderReceive(msg);
    const f = document.querySelector("#stage > iframe") as HTMLElement | null;
    return { ok, state: f?.dataset.state ?? null, inert: f?.hasAttribute("inert") ?? false };
  }, JSON.stringify({ r: 1, bind: "test-binding-000000000001", seq: native.seq, kind: "unload", doc: 1, capture: true }));
  expect(unloadSync).toEqual({ ok: true, state: "hidden", inert: true });
  const unloaded = await native.state(1, "unloaded");
  expect(unloaded).toMatchObject({ load: 1, position: "captured" });
  const posBeforeUnload = native.log.slice(0, native.log.indexOf(unloaded)).filter(m => m.doc === 1 && m.message?.type === "position");
  expect(posBeforeUnload.length).toBeGreaterThanOrEqual(4);
  expect(await native.frames()).toEqual([]);
  expect(await native.send("unload", { doc: 1 })).toBe(true);
  expect(await native.wait(m => m.phase === "unloaded" && m.position === "none")).toMatchObject({ doc: 1 });

  // 书页不应答：立即隐藏，限时后照常收尾。
  await native.send("load", { doc: 2, url: PREFIX + "silent.htm", theme: theme(123) });
  await shown(native, 2);
  await native.send("unload", { doc: 2, capture: true });
  expect(await native.frames()).toMatchObject([{ state: "hidden", inert: true }]);
  expect(await native.state(2, "unloaded")).toMatchObject({ position: "timeout" });

  // 卸载期间来了新的加载：先补发收尾，再加载新文档。
  await native.send("load", { doc: 3, url: PREFIX + "silent.htm", theme: theme(124) });
  await shown(native, 3);
  await native.send("unload", { doc: 3, capture: true });
  await native.send("load", { doc: 4, url: PREFIX + "index.htm", theme: theme(125) });
  expect(await native.state(3, "unloaded")).toMatchObject({ position: "aborted" });
  expect(await shown(native, 4)).toMatchObject({ phase: "shown" });
  expect(await native.send("unload", { doc: 3 })).toBe(false);

  // reveal 等待期间发起卸载：迟到的 revealResult 与 navigate 均不得重新揭页或转发。
  await native.send("load", {
    doc: 5, url: PREFIX + "slowreveal.htm", theme: theme(126),
    reveal: { requestId: 127, locator: { path: "/slowreveal.htm", fragment: "x" }, highlight: false },
  });
  await native.wait(m => m.doc === 5 && m.message?.type === "themeApplied" && m.message.payload.requestId === 126);
  expect(await native.send("unload", { doc: 5, capture: true })).toBe(true);
  expect(await native.state(5, "unloaded")).toMatchObject({ load: 1, position: "captured" });
  expect(native.log.filter(m => m.doc === 5 && (m.phase === "shown" || m.phase === "degraded"))).toEqual([]);
  expect(native.content("revealResult", 5)).toEqual([]);
  expect(native.content("navigate", 5)).toEqual([]);
  expect(native.content("position", 5).map(m => (m.message!.payload.locator as { progress: number }).progress)).toEqual([0.77]);
});

test("Android 父页：只认原生一次性端口，合成事件和窗口消息都不能初始化", async ({ page }, info) => {
  const native = setup(info, page);
  await native.route("android");
  await expect(page.locator("#stage")).toHaveAttribute("data-reader", "attached");
  const received = await page.evaluate(async prefix => {
    const init = JSON.stringify({ r: 1, bind: "test-binding-000000000001", seq: 1, kind: "init", prefix });
    const got: unknown[] = [];
    const listen = () => {
      const channel = new MessageChannel();
      channel.port1.onmessage = e => got.push(e.data);
      return channel.port2;
    };
    // 同文档脚本派发的合成事件（isTrusted 为 false），即使 source 为 null。
    dispatchEvent(new MessageEvent("message", { data: init, source: null, ports: [listen()] }));
    // 可信但 source 为窗口本身的消息。
    postMessage(init, "*", [listen()]);
    postMessage(init, "*", [listen(), listen()]);
    await new Promise(r => setTimeout(r, 300));
    return got;
  }, PREFIX);
  expect(received).toEqual([]);
  expect(await native.frames()).toEqual([]);
  expect(native.requests).toEqual([READER + "/index.html", READER + "/reader.css", READER + "/reader.js"].sort().filter(u => native.requests.includes(u)).length === 3
    ? native.requests : [READER + "/index.html", READER + "/reader.css", READER + "/reader.js"]);
});

test("随包父页：iOS 页不含 page-world 脚本，两端 CSP 只允许各自的内容源", () => {
  expect(files.ios).not.toMatch(/<script/i);
  expect(files.ios).toContain("script-src 'none'");
  expect(files.ios).toContain("frame-src chm://localhost;");
  expect(files.ios).not.toContain("chm.localhost");
  expect(files.android.match(/<script[^>]*>/gi)).toEqual(['<script src="reader.js" defer>']);
  expect(files.android).toContain("frame-src http://chm.localhost;");
  expect(files.android).not.toContain("chm://");
  for (const html of [files.ios, files.android]) {
    expect(html).toContain("default-src 'none'");
    expect(html).toContain("worker-src 'none'");
    expect(html).toContain('<main id="stage"></main>');
    expect(html).not.toMatch(/https?:\/\/(?!chm\.localhost)/);
  }
  expect(files.script).not.toMatch(/\bfetch\(|XMLHttpRequest|WebSocket|importScripts|eval\(|new Function/);
});

export type { Up };
