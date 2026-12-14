import { readFileSync } from "node:fs";
import { expect, test, type Page } from "@playwright/test";
import type { ContentToHost, HostToContent, PageLocator } from "../protocol";

const base = "https://chm.localhost/book/";
const fixture = "../../fixtures/chm-src/anchors";
const expected = JSON.parse(readFileSync(fixture + "/expected.json", "utf8")) as {
  anchors: { path: string; fragment: string; exists: boolean }[];
};
const remap = { paper: "#112233", ink: "#dddddd", link: "#99ccff", dark: true };

declare global {
  interface Window {
    original: unknown[];
    port: MessagePort;
    received: ContentToHost[];
    duplicate: ContentToHost[];
    firstHandshake: string;
  }
}

// 路由全部在进程内应答。书页使用真实跨域 URL 和不透明 sandbox，不能从父页访问 DOM。
async function book(page: Page, body: string, file = "page.htm", script = "") {
  await page.route("**/*", route => {
    const url = route.request().url();
    if (url === base + "_chimera/bridge.js") return route.fulfill({ path: "dist/_chimera/bridge.js" });
    if (url === base + "tall.png") return route.fulfill({ path: fixture + "/tall.png" });
    if (url === base + "child.htm") return route.fulfill({ contentType: "text/html", body:
      `<head><script>window.original = [open, HTMLFormElement.prototype.submit]</script>
       <script src="${base}_chimera/bridge.js"></script></head><body><a href="next.htm">go</a><form></form>` });
    if (url === base + "next.htm") return route.fulfill({ contentType: "text/html", body: "<p>next</p>" });
    if (url === base + file) {
      const html = body || readFileSync(fixture + "/" + file, "utf8");
      return route.fulfill({ contentType: "text/html; charset=utf-8", body: html.replace("<head>",
        `<head><script src="${base}_chimera/bridge.js"></script><meta charset="utf-8">${script}`) });
    }
    if (url === "https://host.test/") return route.fulfill({ contentType: "text/html", body: "<body></body>" });
    return route.abort();
  });
  await page.goto("https://host.test/");
  await page.evaluate(src => {
    const iframe = document.createElement("iframe");
    iframe.sandbox.add("allow-scripts");
    iframe.width = "768";
    iframe.height = "320";
    window.received = [];
    window.duplicate = [];
    iframe.onload = () => {
      const peer = iframe.contentWindow!;
      const hello = { chimera: "hello", v: 1, session: crypto.randomUUID() };
      window.firstHandshake = hello.session;
      peer.postMessage({ ...hello, session: "short" }, "*", [new MessageChannel().port2]);
      peer.postMessage(hello, "*");
      for (const messages of [window.received, window.duplicate]) {
        const channel = new MessageChannel();
        channel.port1.onmessage = e => messages.push(e.data);
        if (messages === window.received) window.port = channel.port1;
        peer.postMessage(hello, "*", [channel.port2]);
      }
      peer.postMessage({ type: "find", payload: { query: "x", requestId: 99 } }, "*");
    };
    iframe.src = src;
    document.body.append(iframe);
  }, base + file + "#original");
  const ready = await receive(page, "ready");
  const frame = page.frames()[1];
  return { frame, ready };
}

async function send(page: Page, message: HostToContent) {
  await page.evaluate(m => window.port.postMessage(m), message);
}

async function receive<T extends ContentToHost["type"]>(page: Page, type: T) {
  const handle = await page.waitForFunction(t => {
    const i = window.received.findIndex(m => m.type === t);
    return i >= 0 ? window.received.splice(i, 1)[0].payload : null;
  }, type, { timeout: 5000 });
  return await handle.jsonValue() as Extract<ContentToHost, { type: T }>["payload"];
}

async function reveal(page: Page, locator: PageLocator, highlight = true) {
  await send(page, { type: "reveal", payload: { locator, highlight, requestId: 7 } });
  return receive(page, "revealResult");
}

test("只接受父页的首次有效握手；书页在握手前替换原生 API", async ({ page }) => {
  const { frame, ready } = await book(page, "<!doctype html><head><title>T</title></head><body><h1>x</h1>", "book.htm", `<script>
    const data = {chimera:"hello", v:1, session:"1111111111111111"};
    window.postMessage(data, "*", [new MessageChannel().port2]);
    dispatchEvent(new MessageEvent("message", { data, source: parent, ports: [new MessageChannel().port2] }));
    EventTarget.prototype.addEventListener = MessagePort.prototype.start =
      MessagePort.prototype.postMessage = Event.prototype.stopImmediatePropagation =
      window.matchMedia = document.createElement = document.createTreeWalker = document.querySelectorAll = window.getComputedStyle = window.setTimeout = () => { throw Error("replaced") };
    for (const key of ["source", "data", "ports"]) {
      Object.defineProperty(MessageEvent.prototype, key, { get() { throw Error("replaced getter") } });
    }
    ResizeObserver.prototype.observe = Element.prototype.setAttribute =
      CharacterData.prototype.replaceWith = Element.prototype.replaceWith = () => { throw Error("replaced") };
    window.MessagePort = window.MessageChannel = null;
  </script>`);
  expect(ready).toMatchObject({ path: "/book.htm", query: null, title: "T", headings: [{ text: "x", level: 1 }] });
  expect(await frame.evaluate(() => location.hash)).toBe("#original");
  await send(page, { type: "requestPosition", payload: {} });
  expect((await receive(page, "position")).locator).not.toHaveProperty("book");
  await receive(page, "scroll");
  expect(await page.evaluate(() => [window.duplicate.length, window.received.length])).toEqual([0, 0]);
  expect((await reveal(page, { path: "/book.htm", quote: { exact: "x" } })).resolvedBy).toBe("quote");
});

test("ready 仅报告原始查询串，保留转义、重复参数和内嵌问号", async ({ page }) => {
  const query = "view=2&x=a%23b&x=+?next";
  const { ready } = await book(page, "<html><head></head><body>Query</body></html>", "page.htm?" + query);
  expect(ready).toMatchObject({ path: "/page.htm", query });
});

for (const file of ["index.htm", "chapter.htm"]) {
  test("anchors 样本 " + file, async ({ page }) => {
    const { frame, ready } = await book(page, "", file);
    expect(ready.headings[1].locator.css).toBeTruthy();
    for (const { path, fragment, exists } of expected.anchors.filter(a => a.path === "/" + file)) {
      expect(await reveal(page, { path, fragment })).toEqual({
        requestId: 7, found: exists, resolvedBy: exists ? "fragment" : "none",
      });
      if (exists) await expect(frame.locator(`[id="${fragment}"],[name="${fragment}"]`)).toBeInViewport();
    }
  });
}

test("延迟加载图片和重排后锚点仍可见，闪烁淡出并复原", async ({ page }) => {
  const { frame } = await book(page, "<!doctype html><head></head><body><img><p id='dest'>目标</p><div style='height:2000px'></div>");
  await reveal(page, { path: "/page.htm", fragment: "dest" });
  const dest = frame.locator("#dest");
  await expect(dest).toHaveAttribute("data-chimera-flash", "");
  await frame.evaluate(() => { document.images[0].src = "tall.png"; });
  await expect.poll(() => frame.evaluate(() => document.images[0].naturalHeight)).toBeGreaterThan(0);
  await expect(dest).toBeInViewport();
  await send(page, { type: "theme", payload: { css: "img{height:1600px}", remap: null } });
  await expect(dest).toHaveAttribute("data-chimera-flash", "done");
  await expect(dest).toBeInViewport();
  await expect(dest).not.toHaveAttribute("data-chimera-flash");
});

test("位置上报与重排后回跳到同一段，14/17/24px × 360/768/1280px", async ({ page }) => {
  const { frame } = await book(page, "<!doctype html><head></head><body>" +
    Array.from({ length: 80 }, (_, i) => `<p>段落${i} ${"这里是用于重排的长句。".repeat(8)}</p>`).join(""));
  const target = frame.locator("p").nth(36);
  await target.evaluate(el => el.scrollIntoView());
  await send(page, { type: "requestPosition", payload: {} });
  const { locator } = await receive(page, "position");
  expect(locator.quote?.exact).toContain("段落36");
  expect(locator.css).toContain("p:nth-of-type(37)");
  for (const size of [14, 17, 24]) for (const width of [360, 768, 1280]) {
    await page.locator("iframe").evaluate((el, w) => el.setAttribute("width", String(w)), width);
    await frame.evaluate(px => { document.body.style.fontSize = px + "px"; window.scrollTo(0, 0); }, size);
    expect((await reveal(page, locator, false)).resolvedBy).toBe("quote");
    expect(Math.abs(await target.evaluate(el => el.getBoundingClientRect().top))).toBeLessThan(5);
  }
});

test("按上下文选择跨元素命中，并依次回退至 css、progress", async ({ page }) => {
  const { frame } = await book(page, "<!doctype html><head></head><body><p>甲法术</p><p>乙法<b>术</b>。</p><div style='height:2000px'></div>");
  const loc = { path: "/page.htm", fragment: "bad", quote: { exact: "法术", prefix: "乙" }, css: "body>p:nth-of-type(1)", progress: 0.5 };
  expect((await reveal(page, loc)).resolvedBy).toBe("quote");
  expect(await frame.locator('p:nth-child(2) mark[data-chimera-hit="current"]').allTextContents()).toEqual(["法", "术"]);
  expect((await reveal(page, { ...loc, quote: undefined })).resolvedBy).toBe("css");
  expect((await reveal(page, { ...loc, quote: undefined, css: "!" })).resolvedBy).toBe("progress");
  expect(await frame.evaluate(() => scrollY)).toBeGreaterThan(800);
  expect(await frame.locator("mark").count()).toBe(0);
});

test("相同的长引用按正文进度定位到各自段落", async ({ page }) => {
  const context = "甲".repeat(128);
  const paragraph = context + "乙" + context;
  const lead = "🎲".repeat(80);
  const tail = "尾".repeat(240);
  const { frame } = await book(page, `<!doctype html><head></head><body>
    <p>${lead}</p><p id="one">${paragraph}</p>
    <p id="two">${paragraph}</p><p>${tail}</p>`);
  // 与索引一致，按 Unicode 字符计数，段落间空白折叠成一个空格。
  const length = Array.from([lead, paragraph, paragraph, tail].join(" ")).length;
  for (const [id, start] of [["two", 80 + 1 + paragraph.length + 1], ["one", 80 + 1]] as const) {
    expect((await reveal(page, {
      path: "/page.htm", quote: { exact: "乙", prefix: context, suffix: context },
      progress: Math.fround((start + context.length) / length),
    })).resolvedBy).toBe("quote");
    await expect(frame.locator(`#${id} mark[data-chimera-hit="current"]`)).toHaveText("乙");
  }
});

test("相同上下文中的重叠命中各自高亮，切换时恢复原文", async ({ page }) => {
  const text = "甲".repeat(300);
  const { frame } = await book(page, `<!doctype html><head></head><body><p>${text}</p>`);
  const quote = { exact: "甲甲", prefix: "甲".repeat(128), suffix: "甲".repeat(128) };
  const marked = frame.locator('mark[data-chimera-hit="current"]');
  for (const start of [151, 150]) {
    expect((await reveal(page, {
      path: "/page.htm", quote, progress: Math.fround(start / text.length),
    })).resolvedBy).toBe("quote");
    await expect(marked).toHaveText("甲甲");
    expect(await marked.evaluate(el => el.previousSibling?.textContent?.length)).toBe(start);
    await expect(frame.locator("p")).toHaveText(text);
  }
});

test("页内查找计数、前后循环、清除并恢复 DOM", async ({ page }) => {
  const { frame } = await book(page, "<!doctype html><head></head><body><p>法<b>术</b> AbC 法术 ABC</p><script>/*法术*/</script><p hidden>法术</p>");
  const original = await frame.locator("body").innerHTML();
  async function find(query: string, index: number, total: number, direction: "next" | "prev" = "next") {
    await send(page, { type: "find", payload: { query, direction, requestId: 4 } });
    expect(await receive(page, "findResult")).toEqual({ requestId: 4, index, total });
  }
  await find("法术", 1, 2);
  expect(await frame.locator('mark[data-chimera-hit="current"]').allTextContents()).toEqual(["法", "术"]);
  await find("法术", 2, 2);
  await find("法术", 1, 2);
  await find("法术", 2, 2, "prev");
  await find("abc", 1, 2);
  await find("不存在", 0, 0);
  await find("术", 1, 2);
  await find("", 0, 0);
  expect(await frame.locator("body").innerHTML()).toBe(original);
});

test("主题切换、传统颜色属性、宽表格与完整撤销", async ({ page }) => {
  const { frame } = await book(page, `<!doctype html><head></head><body bgcolor="#ffffff">
    <p style="color:black!important">正文 <font color="#111111">旧式</font><a href="#">链接</a></p>
    <table width="1300"><tr><td bgcolor="#ffcc99">彩色</td></tr></table><img><video></video></body>`);
  const original = await frame.content();
  const css = "p{font-size:18px}";
  await send(page, { type: "theme", payload: { css, remap } });
  await expect(frame.locator("body")).toHaveCSS("background-color", "rgb(17, 34, 51)");
  await expect(frame.locator("font")).toHaveCSS("color", "rgb(221, 221, 221)");
  await expect(frame.locator("a")).toHaveCSS("color", "rgb(153, 204, 255)");
  await expect(frame.locator("td")).not.toHaveCSS("background-color", "rgb(255, 204, 153)");
  await expect(frame.locator("img")).toHaveCSS("filter", "brightness(0.88)");
  await expect(frame.locator("video")).toHaveCSS("filter", "brightness(0.88)");
  await expect(frame.locator("div[data-chimera-table-wrap]>table")).toHaveCount(1);
  await send(page, { type: "theme", payload: { css: "p{font-size:22px}", remap: { ...remap, dark: false } } });
  await expect(frame.locator("p")).toHaveCSS("font-size", "22px");
  await expect(frame.locator("td")).toHaveCSS("background-color", "rgb(255, 204, 153)");
  await expect(frame.locator("style")).toHaveCount(1);
  await send(page, { type: "theme", payload: { css, remap: null } });
  await expect(frame.locator("p")).toHaveCSS("font-size", "18px");
  await expect(frame.locator("p")).toHaveAttribute("style", "color:black!important");
  await expect(frame.locator("font")).not.toHaveAttribute("style");
  await expect(frame.locator("img")).toHaveCSS("filter", "none");
  await send(page, { type: "theme", payload: { css: "", remap: null } });
  await expect.poll(() => frame.content()).toBe(original);
});

test("大页批量重映射与中途撤销", async ({ page, browserName }) => {
  const { frame } = await book(page, "<!doctype html><head></head><body>" +
    '<p style="background:#fff;color:#000">段落</p>'.repeat(10000));
  const theme = { type: "theme", payload: { css: "", remap } } as const;
  const undo = { type: "theme", payload: { css: "", remap: null } } as const;
  await send(page, theme);
  await send(page, undo);
  await send(page, { type: "requestPosition", payload: {} });
  await receive(page, "position");
  await expect(frame.locator("p").first()).toHaveCSS("color", "rgb(0, 0, 0)");
  const ms = await page.evaluate(async msg => {
    const start = performance.now();
    window.port.postMessage(msg);
    // 父页跨源，完成时间由测试驱动读取末段的计算样式。
    return start;
  }, theme);
  await frame.waitForFunction(() => getComputedStyle(document.body.lastElementChild!).color === "rgb(221, 221, 221)" &&
    getComputedStyle(document.body.lastElementChild!).backgroundColor === "rgb(17, 34, 51)");
  const elapsed = await page.evaluate(() => performance.now()) - ms;
  console.log(browserName, "10000 段耗时 ms", Math.round(elapsed));
  expect(elapsed).toBeLessThan(1500);
  await send(page, undo);
  await expect(frame.locator("p[style='background:#fff;color:#000']")).toHaveCount(10000);
});

test("点击、组合键、中键、脚本开窗和表单", async ({ page }) => {
  const { frame } = await book(page, '<!doctype html><head></head><body><a href="next.htm#x"><b>go</b></a><form action="save"></form>');
  for (const [button, metaKey, ctrlKey] of [[0,false,false],[0,true,false],[0,false,true],[1,false,false]] as const) {
    const prevented = await frame.evaluate(opts => !document.querySelector("b")!.dispatchEvent(
      new MouseEvent(opts.button ? "auxclick" : "click", { ...opts, bubbles: true, cancelable: true })), { button, metaKey, ctrlKey });
    expect(prevented).toBe(true);
    expect(await receive(page, "navigate")).toEqual({ href: base + "next.htm#x", newTab: !!button || metaKey || ctrlKey });
  }
  await frame.evaluate(() => { window.open("other.htm"); });
  expect(await receive(page, "navigate")).toEqual({ href: base + "other.htm", newTab: true });
  const raw = base + "dir/%2e%2e/%81%5C.htm?keep+it#%81%5C";
  await frame.evaluate(href => window.open(href), raw);
  expect(await receive(page, "navigate")).toEqual({ href: raw, newTab: true });
  expect(await frame.evaluate(() => {
    document.forms[0].submit();
    return document.forms[0].dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  })).toBe(false);
});

test("选区及清除、按键白名单、水平滚动结束与 pagehide", async ({ page }) => {
  const { frame } = await book(page, "<!doctype html><head></head><body><p>中文</p>");
  await frame.evaluate(() => getSelection()!.selectAllChildren(document.querySelector("p")!));
  expect(await receive(page, "selection")).toMatchObject({ text: "中文", locator: { quote: { exact: "中文" } } });
  await frame.evaluate(() => getSelection()!.removeAllRanges());
  expect(await receive(page, "selection")).toEqual({ text: "", locator: null });
  await frame.evaluate(() => {
    for (const key of ["q", "f"]) window.dispatchEvent(new KeyboardEvent("keydown", { key, ctrlKey: true }));
    for (const deltaX of [30, 40]) window.dispatchEvent(new WheelEvent("wheel", { deltaX }));
    window.dispatchEvent(new Event("pagehide"));
  });
  expect(await receive(page, "key")).toMatchObject({ key: "f", ctrl: true });
  expect(await receive(page, "swipe")).toEqual({ deltaX: 70, end: false, wheel: true });
  expect(await receive(page, "swipe")).toEqual({ deltaX: 70, end: true, wheel: true });
  expect((await receive(page, "position")).locator.path).toBe("/page.htm");
});

test("相同段落由结构路径消歧，保留块内进度", async ({ page }) => {
  const { frame } = await book(page, "<!doctype html><head></head><body>" +
    '<p style="height:600px">重复内容</p>'.repeat(3));
  const target = frame.locator("p").nth(1);
  await target.evaluate(el => window.scrollBy(0, el.getBoundingClientRect().top + 300));
  await send(page, { type: "requestPosition", payload: {} });
  const { locator } = await receive(page, "position");
  expect(locator.progress).toBeCloseTo(0.5);
  await frame.evaluate(() => window.scrollTo(0, 0));
  expect((await reveal(page, locator, false)).resolvedBy).toBe("quote");
  expect(await target.evaluate(el => el.getBoundingClientRect().top)).toBeCloseTo(-300);
});

test("滚动节流保留末次位置，主动请求和 pagehide 立即发送", async ({ page }) => {
  const { frame } = await book(page, '<!doctype html><head></head><body><div style="height:3000px">正文</div>');
  await send(page, { type: "requestPosition", payload: {} });
  await receive(page, "position");
  await frame.evaluate(async () => {
    for (let i = 1; i <= 5; i++) {
      scrollTo(0, i * 100);
      await new Promise(resolve => setTimeout(resolve, 20));
    }
  });
  expect(await page.evaluate(() => window.received.filter(m => m.type === "position"))).toHaveLength(0);
  const { locator } = await receive(page, "position");
  expect(locator.progress).toBeCloseTo((500 - 8) / 3000);
  await frame.evaluate(() => {
    scrollTo(0, 800);
    dispatchEvent(new Event("pagehide"));
  });
  expect((await receive(page, "position")).locator.progress).toBeCloseTo((800 - 8) / 3000);
});

test("滚动状态边沿触发：顶部、页末、方向，书页改写 scrollY 不影响", async ({ page }) => {
  const { frame } = await book(page, '<!doctype html><head></head><body style="margin:0"><div style="height:2000px">正文</div>',
    "page.htm", "<script>Object.defineProperty(window, 'scrollY', { get: () => 0 })</script>");
  expect(await receive(page, "scroll")).toEqual({ atTop: true, atEnd: false, direction: null });
  await frame.evaluate(() => scrollTo(0, 5));
  await frame.evaluate(() => new Promise(r => requestAnimationFrame(() => setTimeout(r, 50))));
  expect(await page.evaluate(() => window.received.filter(m => m.type === "scroll"))).toHaveLength(0);
  await frame.evaluate(() => scrollTo(0, 200));
  expect(await receive(page, "scroll")).toEqual({ atTop: false, atEnd: false, direction: "down" });
  await frame.evaluate(() => scrollTo(0, document.documentElement.scrollHeight));
  expect(await receive(page, "scroll")).toEqual({ atTop: false, atEnd: true, direction: "down" });
  await frame.evaluate(() => scrollBy(0, -5));
  await frame.evaluate(() => new Promise(r => setTimeout(r, 50)));
  expect(await page.evaluate(() => window.received.filter(m => m.type === "scroll"))).toHaveLength(0);
  await frame.evaluate(() => scrollBy(0, -30));
  expect(await receive(page, "scroll")).toEqual({ atTop: false, atEnd: false, direction: "up" });
});

test("不足一屏的页面在就绪时即报告页末；主题加页末空白后重新计算", async ({ page }) => {
  await book(page, "<!doctype html><head></head><body><p>短页</p>");
  expect(await receive(page, "scroll")).toEqual({ atTop: true, atEnd: true, direction: null });
  await send(page, { type: "theme", payload: { css: "html{padding-bottom:2000px}", remap: null } });
  expect(await receive(page, "scroll")).toEqual({ atTop: true, atEnd: false, direction: null });
});

test("书页可处理点击、javascript 链接和提交，后续监听器仍运行", async ({ page }) => {
  const { frame } = await book(page, `<!doctype html><head></head><body>
    <a href="#" onclick="this.textContent='toggled';return false">toggle</a>
    <a href="javascript:void(document.title='ran')">run</a>
    <form onsubmit="this.textContent='submitted';return false"><button>submit</button></form>
    <script>window.addEventListener('click', () => document.body.dataset.clicked='yes')</script>`);
  await frame.locator("a").first().click();
  await expect(frame.locator("a").first()).toHaveText("toggled");
  await expect(frame.locator("body")).toHaveAttribute("data-clicked", "yes");
  // 在同一 sandbox 中用无 bridge 的页面作对照。各内核可能自行限制 javascript:。
  await page.route(base + "native.htm", route => route.fulfill({
    contentType: "text/html", body: `<a href="javascript:void(document.title='ran')">run</a>`,
  }));
  await page.evaluate(src => {
    const control = document.createElement("iframe");
    control.sandbox.add("allow-scripts");
    control.src = src;
    document.body.append(control);
  }, base + "native.htm");
  await page.frameLocator("iframe").last().locator("a").click();
  await frame.evaluate(() => window.addEventListener("click", e => {
    document.body.dataset.prevented = String(e.defaultPrevented);
  }));
  await frame.locator("a").last().click();
  await expect(frame.locator("body")).toHaveAttribute("data-prevented", "false");
  const nativeTitle = await page.frame({ url: base + "native.htm" })!.title();
  await expect.poll(() => frame.title()).toBe(nativeTitle);
  // Chromium 在无 allow-forms 的 sandbox 里可在产生 submit 事件前就阻止提交。
  await frame.locator("form").dispatchEvent("submit", { bubbles: true, cancelable: true });
  await expect(frame.locator("form")).toHaveText("submitted");
  expect(await page.evaluate(() => window.received.filter(m => m.type === "navigate"))).toEqual([]);
});

for (const kind of ["frameset", "iframe"]) {
  test(kind + " 子页面保持原生开窗、表单和链接导航", async ({ page }) => {
    const { frame } = await book(page, "<!doctype html><head></head>" + (kind === "frameset"
      ? '<frameset rows="*"><frame src="child.htm"></frameset>'
      : '<body><iframe src="child.htm"></iframe>'));
    const child = frame.childFrames()[0];
    expect(await child.evaluate(() => {
      const [originalOpen, submit] = window.original;
      return originalOpen === open && submit === HTMLFormElement.prototype.submit &&
        document.forms[0].dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    })).toBe(true);
    await child.locator("a").click();
    await expect(child.locator("p")).toHaveText("next");
  });
}

test("带 id 的整页容器恢复块内进度", async ({ page }) => {
  const { frame } = await book(page, '<!doctype html><head></head><body><div id="main">' + "文字<br>".repeat(400) + "</div>");
  const offset = await frame.evaluate(() => { scrollTo(0, document.body.scrollHeight / 2); return scrollY; });
  await send(page, { type: "requestPosition", payload: {} });
  const { locator } = await receive(page, "position");
  expect(locator).not.toHaveProperty("fragment");
  for (const highlight of [false, true]) {
    await frame.evaluate(() => scrollTo(0, 0));
    expect((await reveal(page, locator, highlight)).found).toBe(true);
    expect(Math.abs(await frame.evaluate(() => scrollY) - offset)).toBeLessThan(320);
  }
});

test("宽表格包裹不改变表内标题、后续 div 的结构路径", async ({ page }) => {
  const { frame, ready } = await book(page, `<!doctype html><head></head><body>
    <div></div><table width="1000"><tr><td><h2>表内</h2></td></tr></table>
    <div><h2>表外</h2></div>`);
  expect(ready.headings[0].locator.css).toContain(">tbody:nth-of-type(1)>");
  expect(ready.headings[1].locator.css).toBe("body>div:nth-of-type(2)>h2:nth-of-type(1)");
  for (const width of [1280, 360, 1280]) {
    await page.locator("iframe").evaluate((el, w) => el.setAttribute("width", String(w)), width);
    await send(page, { type: "theme", payload: { css: "p{}", remap: null } });
    await expect(frame.locator("[data-chimera-table-wrap]")).toHaveCount(width < 1000 ? 1 : 0);
    for (const { locator, text } of ready.headings) {
      expect((await reveal(page, locator)).resolvedBy).toBe("css");
      await expect(frame.locator("[data-chimera-flash]")).toHaveText(text);
      await frame.evaluate(() => getSelection()!.selectAllChildren(document.querySelector("[data-chimera-flash]")!));
      expect((await receive(page, "selection")).locator?.css).toBe(locator.css);
    }
  }
});

test("限制标题、大纲、路径与选区，截断后引用上下文仍相邻", async ({ page }) => {
  const { frame, ready } = await book(page, `<!doctype html><head><title>${"t".repeat(600)}</title></head><body>
    <p id="main">前${"文".repeat(16384)}尾</p>
    ${"<div>".repeat(80)}<h1>过深</h1>${"</div>".repeat(80)}
    <h1 id="${"x".repeat(1025)}">${"字".repeat(300)}</h1>${"<h1>标题</h1>".repeat(2200)}`);
  expect(ready.title).toHaveLength(512);
  expect(ready.headings).toHaveLength(2000);
  expect(ready.headings[0].text).toHaveLength(256);
  expect(ready.headings[0].locator).not.toHaveProperty("fragment");
  expect(ready.headings.at(-1)?.locator.css).toBe("body>h1:nth-of-type(2000)");
  await frame.evaluate(() => {
    const node = document.querySelector("p")!.firstChild!;
    getSelection()!.setBaseAndExtent(node, 1, node, node.textContent!.length);
  });
  const { text, locator } = await receive(page, "selection");
  expect(text).toHaveLength(16384);
  expect(locator).not.toHaveProperty("fragment");
  expect(locator?.quote).toEqual({ prefix: "前", exact: text, suffix: "尾" });
  await frame.evaluate(() => getSelection()!.selectAllChildren(document.querySelector("h1")!));
  const deep = await receive(page, "selection");
  expect(deep.locator?.quote?.exact).toBe("过深");
  expect(deep.locator).not.toHaveProperty("css");
});

test("页面移除 head 和 body 后仍能应用主题、回应查找与定位", async ({ page }) => {
  const errors: Error[] = [];
  page.on("pageerror", e => errors.push(e));
  const { frame } = await book(page, "<!doctype html><head></head><body>正文");
  await frame.evaluate(() => { document.head.remove(); document.body.remove(); });
  await send(page, { type: "theme", payload: { css: "html{font-size:29px}", remap } });
  await expect(frame.locator("html")).toHaveCSS("font-size", "29px");
  await send(page, { type: "find", payload: { requestId: 9, query: "正文", direction: "next" } });
  expect(await receive(page, "findResult")).toEqual({ requestId: 9, index: 0, total: 0 });
  expect((await reveal(page, { path: "/page.htm", progress: 0 })).found).toBe(true);
  expect(errors).toEqual([]);
});

test("查找和定位异常仍回应，恢复后可重试同一查询", async ({ page }) => {
  const { frame } = await book(page, "<!doctype html><head></head><body><p>{}</p>");
  const previous = { type: "find", payload: { requestId: 6, query: "}", direction: "next" } } as const;
  await send(page, previous);
  expect(await receive(page, "findResult")).toEqual({ requestId: 6, index: 1, total: 1 });
  await frame.evaluate(() => {
    document.querySelector("p")!.getClientRects = () => { throw Error("temporary"); };
  });
  const request = { type: "find", payload: { requestId: 8, query: "{", direction: "next" } } as const;
  await send(page, request);
  expect(await receive(page, "findResult")).toEqual({ requestId: 8, index: 0, total: 0 });
  expect(await reveal(page, { path: "/page.htm", quote: { exact: "}" } })).toEqual({
    requestId: 7, found: false, resolvedBy: "none",
  });
  await expect(frame.locator('mark[data-chimera-hit="current"]')).toHaveText("}");
  await send(page, previous);
  expect(await receive(page, "findResult")).toEqual({ requestId: 6, index: 1, total: 1 });
  await frame.evaluate(() => { Reflect.deleteProperty(document.querySelector("p")!, "getClientRects"); });
  await send(page, request);
  expect(await receive(page, "findResult")).toEqual({ requestId: 8, index: 1, total: 1 });
});

test("深色映射保持对比度，移除背景纹理并覆盖动态内容，撤销还原", async ({ page }) => {
  const { frame } = await book(page, `<!doctype html><html style="background:white"><head></head>
    <body background="tall.png"><style>p{font-size:13px}</style><p style="color:#444">正文</p>
    <table><tr><td style="background:#804000 linear-gradient(white,snow)"><font color="navy">蓝字</font></td></tr></table>`);
  const original = await frame.content();
  await send(page, { type: "theme", payload: { css: "p{font-size:26px}", remap } });
  await expect(frame.locator("html")).toHaveCSS("background-color", "rgb(17, 34, 51)");
  await expect(frame.locator("p")).toHaveCSS("font-size", "26px");
  for (const selector of ["body", "td"]) await expect(frame.locator(selector)).toHaveCSS("background-image", "none");
  await frame.evaluate(() => document.body.insertAdjacentHTML("beforeend",
    '<div style="background:white"><span style="color:#000080">动态</span></div>'));
  await expect(frame.locator("div")).toHaveCSS("background-color", "rgb(17, 34, 51)");
  for (const [selector, parent] of [["p", "html"], ["font", "td"], ["span", "div"]]) {
    const { contrast, blue } = await frame.evaluate(([sel, bg]) => {
      function rgb(s: string) { return s.match(/\d+/g)!.map(Number); }
      function luminance(c: number[]) {
        const [r, g, b] = c.map(n => n / 255).map(v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4);
        return .2126 * r + .7152 * g + .0722 * b;
      }
      const fg = rgb(getComputedStyle(document.querySelector(sel)!).color);
      const paper = rgb(getComputedStyle(document.querySelector(bg)!).backgroundColor);
      return { contrast: (luminance(fg) + .05) / (luminance(paper) + .05), blue: fg[2] > fg[0] };
    }, [selector, parent]);
    expect(contrast).toBeGreaterThanOrEqual(4.5);
    if (selector !== "p") expect(blue).toBe(true);
  }
  await send(page, { type: "theme", payload: { css: "", remap: null } });
  await expect(frame.locator("span")).toHaveAttribute("style", "color:#000080");
  await frame.locator("div").evaluate(el => el.remove());
  expect(await frame.content()).toBe(original);
});

test("横滑先交给起点祖先与整页，边缘才上报历史手势", async ({ page }) => {
  const { frame } = await book(page, `<!doctype html><head></head><body>
    <pre style="width:100px;overflow:auto"><span>${"W".repeat(100)}</span></pre>
    <div style="width:1500px">宽页</div>`);
  await frame.evaluate(() => {
    const span = document.querySelector("span")!;
    const wheel = (el: Element, deltaX: number) => el.dispatchEvent(new WheelEvent("wheel", { bubbles: true, deltaX }));
    wheel(document.body, 100);
    document.querySelector("div")!.remove();
    wheel(span, 200);
    wheel(span, -30);
    wheel(span, -40);
  });
  expect(await receive(page, "swipe")).toEqual({ deltaX: -70, end: false, wheel: true });
  expect(await receive(page, "swipe")).toEqual({ deltaX: -70, end: true, wheel: true });
});

test("触摸起点在可横滚的容器中时，手势滚到边缘也不翻页", async ({ page }) => {
  const { frame } = await book(page, '<!doctype html><head></head><body><div style="overflow:auto;width:100px"><p style="width:400px">内容</p></div>');
  await frame.evaluate(() => {
    const target = document.querySelector("p")!;
    const container = target.parentElement!;
    function touch(type: string, clientX: number) {
      const event = new Event(type, { bubbles: true });
      Object.defineProperty(event, "touches", { value: type === "touchend" ? [] : [{ clientX, clientY: 0, target }] });
      target.dispatchEvent(event);
    }
    touch("touchstart", 200);
    touch("touchmove", 150);
    container.scrollLeft = 300;
    touch("touchmove", 100);
    touch("touchend", 100);
    touch("touchstart", 180);
    touch("touchmove", 60);
    touch("touchend", 60);
  });
  expect(await receive(page, "swipe")).toEqual({ deltaX: 120, end: false });
  expect(await receive(page, "swipe")).toEqual({ deltaX: 120, end: true });
});

test("首轮白底映射全部写完才报告 themeApplied", async ({ page }) => {
  const { frame } = await book(page, '<!doctype html><head></head><body>' + '<p style="background:white">example</p>'.repeat(3000));
  await send(page, { type: "theme", payload: { css: "", remap } });
  expect(await receive(page, "themeApplied")).toEqual({ requestId: 0, large: true });
  expect(await frame.locator("p").last().evaluate((p) => getComputedStyle(p).backgroundColor)).toBe("rgb(17, 34, 51)");
});

test("恢复只接受前一次握手编号并且立即废弃旧端口", async ({ page }) => {
  await book(page, "<!doctype html><head></head><body>example");
  const messages = await page.evaluate(async () => {
    const peer = document.querySelector("iframe")!.contentWindow!;
    const next = crypto.randomUUID();
    const events: string[] = [];
    const reconnect = (resumeOf: string, session: string, name: string) => {
      const channel = new MessageChannel();
      channel.port1.onmessage = e => {
        if (e.data.type === "ready" || e.data.type === "themeApplied") events.push(name + "/" + e.data.type);
      };
      peer.postMessage({ chimera: "hello", v: 1, session, resumeOf }, "*", [channel.port2]);
      return channel.port1;
    };
    reconnect(crypto.randomUUID(), crypto.randomUUID(), "wrong");
    const fresh = reconnect(window.firstHandshake, next, "fresh");
    reconnect(window.firstHandshake, crypto.randomUUID(), "replay");
    const change = { type: "theme", payload: { css: "", remap: null, requestId: 7 } };
    fresh.postMessage(change);
    await new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error("no fresh port")), 3000);
      fresh.addEventListener("message", e => {
        if (e.data.type !== "themeApplied") return;
        clearTimeout(timeout);
        resolve();
      });
    });
    window.port.postMessage(change);
    await new Promise(resolve => setTimeout(resolve, 80));
    return { events, stale: window.received.some((m) => m.type === "themeApplied") };
  });
  expect(messages).toEqual({ events: ["fresh/ready", "fresh/themeApplied"], stale: false });
});
