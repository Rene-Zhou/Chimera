import { expect, test, type Page } from "@playwright/test";
import type { MobileReaderCommands, ReaderEvent, ReaderId, ReaderPage, WindowReply } from "../../../ipc/mobile-reader";
import { BOOKS, MOD, ORIGIN, setup } from "./harness";

type Update = MobileReaderCommands["reader_update"]["args"]["request"];
type Mount = MobileReaderCommands["reader_mount"]["args"]["request"];
type Unmount = MobileReaderCommands["reader_unmount"]["args"]["request"];
type Content = Extract<ReaderEvent, { kind: "content" }>["message"];

interface Controls {
  events: ReaderEvent[];
  held: ReaderEvent[];
  mounts: Mount[];
  updates: Update[];
  unmounts: Unmount[];
  replies: WindowReply[];
  visible: string | null;
  current: ReaderId | null;
  hold: "show" | "hide" | "position" | null;
  holdRemoval: boolean;
  raceRemoval: boolean;
  failReady: boolean;
  /** 每次轮询额外的回执延迟（毫秒），模拟大书解码目录、首次渲染时主线程拖慢的回执。 */
  pollDelay: number;
  /** 扣住轮询不结算，模拟回执失联。parked 为被扣轮询的发起时刻（performance.now）。 */
  holdPoll: boolean;
  parked: number | null;
  polls: number;
  /** 扣住 reader_mount 回执。 */
  holdMount: boolean;
  /** 换页已生效但扣住 reader_update(load) 回执。 */
  holdLoad: boolean;
  progress: number;
  errors: string[];
  content(message: Content): void;
  reload(): void;
  release(): void;
}

declare global {
  interface Window {
    reader: Controls;
  }
}

/** 模拟单一宿主。只接受四个操作，记录实际布局应答、代次、遮挡和系统回执。 */
function nativeHost(preflight = false) {
  const mark = () => Object.defineProperty(window, "chimeraNativeReader", { value: 1 });
  if (preflight) {
    const host = window as unknown as { __preflight(): Promise<boolean> };
    Object.defineProperty(window, "chimeraReaderStartup", {
      value: host.__preflight().then(ready => {
        if (!ready) return null;
        mark();
        return [{ kind: "back", id: "q".repeat(43) }];
      }),
    });
  } else mark();
  let seq = 0, received = 0, polling = false, loaded = false;
  let page: ReaderPage;
  const r: Controls = window.reader = {
    events: [], held: [], mounts: [], updates: [], unmounts: [], replies: [], visible: null,
    current: null, hold: null, holdRemoval: false, raceRemoval: false, failReady: false,
    pollDelay: 0, holdPoll: false, parked: null, polls: 0, holdMount: false, holdLoad: false, progress: 0.24, errors: [],
    content(message) {
      const event: ReaderEvent = { kind: "content", current: r.current!, seq: ++received, message };
      if (r.hold === "position" && message.type === "position") r.held.push(event);
      else r.events.push(event);
    },
    reload() {
      r.current = { ...r.current!, load: r.current!.load + 1 };
      r.visible = null;
      ready(false);
    },
    release() {
      r.hold = null;
      r.events.push(...r.held.splice(0));
    },
  };
  new MutationObserver(records => {
    for (const record of records) for (const node of record.addedNodes) {
      if (node instanceof Element && (node.matches("iframe") || node.querySelector("iframe"))) r.errors.push("iframe");
    }
  }).observe(document, { childList: true, subtree: true });

  function position() {
    r.content({ type: "position", payload: { locator: { path: page.locator.path, progress: r.progress } } });
  }
  function state(state: Extract<ReaderEvent, { kind: "state" }>["state"]) {
    r.events.push({ kind: "state", current: r.current!, seq: ++received, state });
  }
  function shown(first: boolean) {
    const reveal = first && page.reveal;
    if (reveal) r.content({ type: "revealResult", payload: { requestId: reveal.requestId, found: true, resolvedBy: "quote" } });
    state({ phase: "shown", via: first ? "target" : "confirm", reveal: reveal ? "found" : "none" });
    r.content({ type: "scroll", payload: { atTop: true, atEnd: true, direction: null } });
    position();
  }
  function ready(first: boolean) {
    const path = page.locator.path;
    state({ phase: "loading" });
    r.content({ type: "ready", payload: { title: path, path, query: r.failReady ? "" : page.query, headings: [] } });
    state({ phase: "ready", match: first });
    r.content({ type: "themeApplied", payload: { requestId: page.theme.requestId, large: false } });
    if (first) shown(true);
  }
  function check(condition: boolean, name: string) {
    if (!condition) {
      r.errors.push(name);
      throw { code: "invalid_input" };
    }
  }
  Object.assign(window, {
    async __nativeInvoke(command: string, request: Update & Mount & Unmount & { reply: WindowReply | null }) {
      if (command === "reader_poll") {
        check(!polling, "poll");
        polling = true;
        if (request.reply) r.replies.push(request.reply);
        r.polls++;
        const started = performance.now();
        await new Promise(resolve => setTimeout(resolve, 3 + r.pollDelay));
        if (r.holdPoll) {
          r.parked = started;
          while (r.holdPoll) await new Promise(resolve => setTimeout(resolve, 5));
          r.parked = null;
        }
        polling = false;
        const batch = r.events.splice(0, 32);
        for (const e of batch) if (e.kind === "layout" && e.current === r.current) r.visible = e.visible ? page.locator.path : null;
        return structuredClone(batch);
      }
      if (command === "reader_mount") {
        check(!r.current, "busy");
        r.mounts.push(request);
        while (r.holdMount) await new Promise(resolve => setTimeout(resolve, 5));
        page = request.page;
        seq = received = 0;
        loaded = false;
        r.current = { bind: String(r.mounts.length).padStart(43, "a"), doc: 1, load: 1 };
        return structuredClone(r.current);
      }
      const cur = request.current, now = r.current;
      if (command === "reader_unmount" && now && cur.bind === now.bind &&
          (cur.doc < now.doc || (cur.doc === now.doc && cur.load < now.load))) {
        // 同绑定已被更新的加载取代：宿主拒绝旧身份。
        r.unmounts.push(request);
        throw { code: "session_closed" };
      }
      check(JSON.stringify(request.current) === JSON.stringify(r.current), "identity");
      if (command === "reader_unmount") {
        r.unmounts.push(request);
        while (r.holdRemoval) await new Promise(resolve => setTimeout(resolve, 5));
        if (r.raceRemoval) {
          r.raceRemoval = false;
          r.reload();
          throw { code: "session_closed" };
        }
        r.current = null;
        r.visible = null;
        return request.capture ? { position: "captured", locator: { path: page.locator.path, progress: r.progress } } : { position: "none" };
      }
      check(command === "reader_update" && request.seq > seq, "sequence");
      seq = request.seq;
      r.updates.push(request);
      const c = request.change;
      if (c.kind === "load") {
        check(loaded && c.page.theme.requestId > page.theme.requestId, "load");
        loaded = false;
        page = c.page;
        r.current = { ...r.current!, doc: r.current!.doc + 1, load: 1 };
        r.visible = null;
        if (r.holdLoad) {
          const id = structuredClone(r.current);
          while (r.holdLoad) await new Promise(resolve => setTimeout(resolve, 5));
          return id;
        }
      } else if (c.kind === "layout") {
        const visible = !!c.layout?.visible;
        check(!visible || loaded, "hidden first");
        const held = visible ? r.hold === "show" : r.hold === "hide" && !c.layout;
        (held ? r.held : r.events).push({ kind: "layout", current: r.current!, seq, visible });
        if (!loaded && c.layout) {
          loaded = true;
          ready(true);
        }
      } else if (c.kind === "confirm") shown(false);
      else if (c.kind === "theme") {
        page = { ...page, theme: c.theme };
        r.content({ type: "themeApplied", payload: { requestId: c.theme.requestId, large: false } });
      } else if (c.message.type === "requestPosition") position();
      else if (c.message.type === "find") {
        r.content({ type: "findResult", payload: { requestId: c.message.payload.requestId, index: 1, total: 3 } });
      }
      return structuredClone(r.current);
    },
  });
}

async function launch(page: Page) {
  await page.addInitScript(nativeHost);
  const h = await setup(page, { open: false });
  const library = page.getByTestId("phone-library");
  await library.getByLabel("全部书籍").getByRole("button", { name: /^Signal Station/ }).click();
  const resume = page.getByTestId("phone-book").getByRole("button", { name: /继续阅读|开始阅读/ });
  await expect(resume).toBeEnabled();
  return { h, resume };
}

async function visible(page: Page, path = "/index.htm", timeout?: number) {
  await expect.poll(() => page.evaluate(() => window.reader.visible), { timeout }).toBe(path);
  await expect(page.locator("iframe")).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.errors)).toEqual([]);
}

// 宽屏挂载后还可能因侧栏、ResizeObserver 重排。要等当前矩形获确认，且 UI 已能接收操作。
// 只有应用接纳可见确认后才会为该布局请求位置，单看宿主收到的 layout 会误认过渡帧。
async function wideReady(page: Page) {
  await expect(page.getByTestId("app")).toBeVisible();
  await page.getByRole("button", { name: "添加书签", exact: true }).first().click({ trial: true });
  await expect.poll(() => page.evaluate(() => {
    const { current, updates, visible } = window.reader;
    const rect = document.querySelector('[data-surface="wide"]')?.getBoundingClientRect();
    if (!current || !rect || rect.width <= 420 || visible !== "/index.htm") return false;
    const same = updates.filter(u => u.current.bind === current.bind &&
      u.current.doc === current.doc && u.current.load === current.load);
    const last = same.filter(u => u.change.kind === "layout").at(-1);
    const layout = last?.change.kind === "layout" && last.change.layout;
    return !!last && !!layout && layout.visible && layout.rect.width === rect.width &&
      layout.rect.height === rect.height && layout.rect.x === rect.x && layout.rect.y === rect.y &&
      same.some(u => u.seq > last.seq && u.change.kind === "content" && u.change.message.type === "requestPosition");
  })).toBe(true);
  await visible(page);
}

const toolbar = (page: Page) => page.getByRole("navigation", { name: "阅读工具" });

test.describe.configure({ mode: "parallel" });
test.use({ viewport: { width: 390, height: 844 } });

test("预检失败保留书库且不挂正文，重试只接收一次预检首批系统事件", async ({ page }) => {
  let starts = 0;
  await page.exposeFunction("__preflight", () => ++starts === 2);
  await page.addInitScript(nativeHost, true);
  const h = await setup(page, { open: false });
  const notice = page.getByTestId("native-unavailable");
  await expect(notice).toHaveText(/阅读器未能启动。/);
  const retry = notice.getByRole("button", { name: "重新加载" });
  await expect(retry).toBeVisible();
  await expect(page.getByTestId("phone-library")).toBeVisible();
  await expect(page.locator("iframe")).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.errors)).toEqual([]);
  await retry.click();
  await expect(retry).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.reader.replies)).toEqual([
    { kind: "back", id: "q".repeat(43), handled: false },
  ]);
  await page.getByLabel("全部书籍").getByRole("button", { name: /^Signal Station/ }).click();
  await page.getByTestId("phone-book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
  await visible(page);
  expect(await page.evaluate(() => window.reader.replies)).toHaveLength(1);
  expect(h.served).toEqual([]);
  expect(starts).toBe(2);
});

test("预载不写入，真实显示后首次提交，翻页、搜索定位、取位退出并重启恢复", async ({ page }) => {
  const { h, resume } = await launch(page);
  const writes = async () => (await h.ipc()).filter(c => c.command === "position_set");
  expect((await h.ipc()).find(c => c.command === "open_book")?.args).toMatchObject({ recordOpen: false, expectedBook: BOOKS[0]!.id });
  expect(await page.evaluate(() => window.reader.mounts)).toEqual([]);
  await page.evaluate(() => { window.reader.hold = "show"; });
  await resume.click();
  await expect.poll(() => page.evaluate(() => window.reader.held.length)).toBeGreaterThan(0);
  expect(await writes()).toEqual([]);
  expect(await page.evaluate(() => window.reader.updates[0]?.change)).toMatchObject({ kind: "layout", layout: { visible: false } });
  await page.evaluate(() => window.reader.release());
  await visible(page);
  await expect.poll(writes).toContainEqual({ command: "position_set", args: { firstReadSession: "S1", locator: { book: BOOKS[0]!.id, path: "/index.htm", progress: 0.24 } } });
  await page.getByTestId("phone-endnav").getByRole("button", { name: /下一篇.*Beacon/ }).click();
  await visible(page, "/beacon.htm");
  expect(await page.evaluate(() => window.reader.current?.doc)).toBe(2);
  await toolbar(page).getByRole("button", { name: "搜索" }).click();
  const search = page.getByTestId("phone-search");
  await search.getByRole("searchbox").fill("shutter");
  await search.getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
  await visible(page, "/many.htm");
  expect(await page.evaluate(() => window.reader.mounts.at(-1)?.page)).toMatchObject({
    locator: { path: "/many.htm", css: "body>p:nth-of-type(2)" }, reveal: { highlight: true },
  });
  expect(await page.evaluate(() => window.reader.updates.some(u => u.change.kind === "content" && u.change.message.type === "reveal"))).toBe(false);
  await page.evaluate(() => { window.reader.progress = 0.82; });
  await page.getByRole("button", { name: /^返回/ }).first().click();
  await expect.poll(() => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings")!)["session.tabs"]?.tabs[0]?.locator?.progress)).toBe(0.82);
  expect(await page.evaluate(() => window.reader.unmounts.at(-1)?.capture)).toBe(true);
  expect((await writes()).filter(c => "firstReadSession" in (c.args as object))).toHaveLength(1);
  expect(h.served).toEqual([]);
  await page.reload();
  await page.getByTestId("phone-resume").click();
  await visible(page, "/many.htm");
  expect(await page.evaluate(() => window.reader.mounts[0]?.page)).toMatchObject({
    locator: { path: "/many.htm", progress: 0.82 }, reveal: { highlight: false },
  });
});

test("遮罩等待当前隐藏确认，系统返回去重，书库也能轮询和保存", async ({ page }) => {
  const { resume } = await launch(page);
  await page.evaluate(() => { window.reader.hold = "position"; });
  await resume.click();
  await visible(page);
  await expect.poll(() => page.evaluate(() => window.reader.held.length)).toBeGreaterThan(1);
  expect(await page.evaluate(() => sessionStorage.getItem("mock-positions"))).toBeNull();
  await page.evaluate(() => window.reader.release());
  await expect.poll(() => page.evaluate(() => sessionStorage.getItem("mock-positions"))).not.toBeNull();
  await page.evaluate(() => { window.reader.hold = "hide"; });
  await toolbar(page).getByRole("button", { name: "更多" }).click();
  await expect.poll(() => page.evaluate(() => window.reader.held.length)).toBeGreaterThan(0);
  const sheet = page.getByTestId("phone-sheet");
  await expect(sheet).toHaveCount(0);
  await page.evaluate(() => window.reader.release());
  await expect(sheet).toBeVisible();
  await sheet.getByRole("slider").first().fill("22");
  await expect.poll(() => page.evaluate(() => window.reader.updates.some(u => u.change.kind === "theme"))).toBe(true);
  await page.evaluate(() => {
    const event = { kind: "back" as const, id: "b".repeat(43) };
    window.reader.events.push(event, event);
  });
  await expect(sheet).toHaveCount(0);
  await visible(page);
  await page.evaluate(() => {
    window.reader.progress = 0.68;
    window.reader.events.push({ kind: "save", id: "s".repeat(43) });
  });
  await expect.poll(() => page.evaluate(() => window.reader.replies)).toEqual([
    { kind: "back", id: "b".repeat(43), handled: true }, { kind: "save", id: "s".repeat(43), saved: true },
  ]);
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings")!)["session.tabs"].tabs[0].locator.progress)).toBe(0.68);
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  await page.getByTestId("phone-book").getByRole("button", { name: /^返回/ }).click();
  await expect(page.getByTestId("phone-library")).toBeVisible();
  await page.evaluate(() => window.reader.events.push({ kind: "save", id: "u".repeat(43) }, { kind: "back", id: "c".repeat(43) }));
  await expect.poll(() => page.evaluate(() => window.reader.replies.slice(-2))).toEqual([
    { kind: "back", id: "c".repeat(43), handled: false }, { kind: "save", id: "u".repeat(43), saved: true },
  ]);
});

test("错误查询与可见确认超时关闭，重新挂载成功前不写首次位置", async ({ page }) => {
  const { h, resume } = await launch(page);
  await page.evaluate(() => { window.reader.failReady = true; });
  await resume.click();
  const retry = page.getByRole("button", { name: "重试" });
  await expect(retry).toBeVisible();
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length)).toBe(1);
  await page.evaluate(() => { window.reader.failReady = false; window.reader.hold = "show"; });
  await retry.click();
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length)).toBe(2);
  expect((await h.ipc()).some(c => c.command === "position_set")).toBe(false);
  await page.evaluate(() => window.reader.release());
  await retry.click();
  await visible(page);
  expect(await page.evaluate(() => new Set(window.reader.updates.map(u => u.current.bind)).size)).toBe(3);
});

test("折叠展开后重载确认、查找、书签和系统保存失败回执", async ({ page }) => {
  const { h, resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.setViewportSize({ width: 1120, height: 820 });
  await wideReady(page);
  await page.evaluate(() => {
    const r = window.reader;
    const old = r.current!;
    r.reload();
    // 其他绑定（已移除的旧实例）迟到的 closed 不影响当前视图。
    r.events.push({ kind: "closed", current: { ...old, bind: "z".repeat(43) } });
  });
  await visible(page);
  expect(await page.evaluate(() => window.reader.updates.filter(u => u.change.kind === "confirm"))).toHaveLength(1);
  await page.getByRole("button", { name: "添加书签", exact: true }).first().click();
  await expect.poll(async () => (await h.ipc()).some(c => c.command === "bookmark_add")).toBe(true);
  await page.keyboard.press(MOD + "+f");
  await page.locator(".findbar input").fill("shutter");
  await expect.poll(() => page.evaluate(() => window.reader.updates.some(u => u.change.kind === "content" && u.change.message.type === "find"))).toBe(true);
  await page.evaluate(() => {
    Object.assign(window, { __failPositionQueue: ["storage"] });
    window.reader.progress = 0.51;
    window.reader.events.push({ kind: "save", id: "z".repeat(43) });
  });
  await expect.poll(() => page.evaluate(() => window.reader.replies.at(-1))).toMatchObject({ kind: "save", saved: false });
  expect(await page.evaluate(() => window.reader.errors)).toEqual([]);
});

test("同书双开，快速切换时等待移除，丢弃旧绑定并保留空查询和原始转义", async ({ page }) => {
  const { h, resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.setViewportSize({ width: 1220, height: 850 });
  await wideReady(page);
  const base = ORIGIN + BOOKS[0]!.id + "/" + [...h.active.keys()][0] + "/";
  await page.evaluate(href => {
    window.reader.holdRemoval = true;
    window.reader.content({ type: "navigate", payload: { href, newTab: true } });
  }, base + "beacon.htm?a=+%2B&b=%2523");
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length)).toBe(1);
  const tabs = page.getByRole("tab");
  await expect(tabs).toHaveCount(2);
  await tabs.nth(0).click();
  await tabs.nth(1).click();
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(1);
  await page.evaluate(() => { window.reader.holdRemoval = false; });
  await visible(page, "/beacon.htm");
  const sessions = await page.evaluate(() => window.reader.mounts.map(m => m.session));
  expect(new Set(sessions).size).toBe(2);
  expect(await page.evaluate(() => window.reader.mounts.at(-1)?.page.query)).toBe("a=+%2B&b=%2523");
  await tabs.nth(0).click();
  await visible(page);
  await page.evaluate(href => {
    const r = window.reader;
    r.events.push({ kind: "closed", current: r.unmounts[0]!.current });
    r.content({ type: "navigate", payload: { href, newTab: false } });
  }, base + "links.htm?");
  await visible(page, "/links.htm");
  expect(await page.evaluate(() => window.reader.updates.find(u => u.change.kind === "load")?.change)).toMatchObject({
    kind: "load", page: { query: "" },
  });
  await page.evaluate(() => {
    window.reader.events.push({ kind: "back", id: "h".repeat(43) });
  });
  await visible(page);
  await tabs.nth(0).getByRole("button", { name: /关闭标签/ }).click({ force: true });
  await visible(page, "/beacon.htm");
  expect(await page.evaluate(() => window.reader.errors)).toEqual([]);
  await expect.poll(async () => (await h.ipc()).filter(c => c.command === "close_session")).toHaveLength(1);
});

test("失焦撤销可见资格，晚到的显示确认和错误页位置均不能触发首次提交", async ({ page }) => {
  const { h, resume } = await launch(page);
  await page.evaluate(() => { window.reader.hold = "show"; });
  await resume.click();
  await expect.poll(() => page.evaluate(() => window.reader.held.length)).toBeGreaterThan(0);
  await page.evaluate(() => {
    window.dispatchEvent(new Event("blur"));
    window.reader.release();
    window.reader.content({ type: "position", payload: { locator: { path: "/other.htm", progress: 0.97 } } });
    window.reader.events.push({ kind: "save", id: "x".repeat(43) });
  });
  await expect.poll(() => page.evaluate(() => window.reader.replies.at(-1))).toMatchObject({ saved: true });
  expect((await h.ipc()).filter(c => c.command === "position_set")).toEqual([]);
  expect(await page.evaluate(() => window.reader.updates.at(-1)?.change)).toEqual({ kind: "layout", layout: null });
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await visible(page);
  await expect.poll(async () => (await h.ipc()).find(c => c.command === "position_set")?.args).toMatchObject({
    firstReadSession: "S1", locator: { path: "/index.htm", progress: 0.24 },
  });
});

test("注销与同页重载交错，只用紧邻的新身份收尾，不采纳旧回执也不重新揭页", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.evaluate(() => {
    window.reader.raceRemoval = true;
    window.reader.progress = 0.95;
  });
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  await expect(page.getByTestId("phone-book")).toBeVisible();
  expect(await page.evaluate(() => window.reader.unmounts.map(u => [u.current.load, u.capture]))).toEqual([[1, true], [2, false]]);
  expect(await page.evaluate(() => window.reader.updates.some(u => u.change.kind === "confirm"))).toBe(false);
  await resume.click();
  await visible(page);
  expect(await page.evaluate(() => window.reader.mounts.at(-1)?.page.locator.progress)).toBe(0.24);
});

test("目录晚到仍让出页末导航，首读写入未结束时退出保留最后取位", async ({ page }) => {
  await page.addInitScript(() => Object.assign(window, { __delays: { book_toc: 1200 } }));
  const { h, resume } = await launch(page);
  await page.evaluate(() => {
    const w = window as unknown as Record<string, unknown>;
    w.__holdPosition = new Promise<void>(resolve => { w.__releasePosition = resolve; });
  });
  await resume.click();
  await visible(page);
  const end = page.getByTestId("phone-endnav");
  await expect(end).toBeVisible();
  const nav = await end.boundingBox();
  await expect.poll(() => page.evaluate(y => window.reader.updates.some(u =>
    u.change.kind === "layout" && u.change.layout?.visible && u.change.layout.overlays.some(o => Math.abs(o.y - y) <= 1)), nav!.y)).toBe(true);
  await page.evaluate(() => { window.reader.progress = 0.79; });
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  await expect(page.getByTestId("phone-book")).toBeVisible();
  expect((await h.ipc()).filter(c => c.command === "position_set")).toHaveLength(1);
  await page.evaluate(() => {
    const w = window as unknown as Record<string, unknown>;
    w.__holdPosition = null;
    (w.__releasePosition as () => void)();
  });
  await expect.poll(async () => (await h.ipc()).filter(c => c.command === "position_set").map(c => c.args)).toEqual([
    { firstReadSession: "S1", locator: { book: BOOKS[0]!.id, path: "/index.htm", progress: 0.24 } },
    { locator: { book: BOOKS[0]!.id, path: "/index.htm", progress: 0.79 } },
  ]);
});

test("预检失败后进入阅读页：正文位置给出提示与重新加载入口，悬浮入口让位且不遮挡安全区", async ({ page }) => {
  await page.exposeFunction("__preflight", () => false);
  await page.addInitScript(nativeHost, true);
  await setup(page, { open: false });
  const floating = page.locator(".native-retry");
  await expect(floating).toBeVisible();
  // 宿主未把 WebView 约束在安全区内时，悬浮入口须避开 Home 指示条。
  await page.evaluate(() => document.documentElement.style.setProperty("--ch-safe-bottom", "34px"));
  const box = await floating.boundingBox();
  expect(box!.y + box!.height).toBeLessThanOrEqual(844 - 34 - 16 + 0.5);
  await page.getByLabel("全部书籍").getByRole("button", { name: /^Signal Station/ }).click();
  await page.getByTestId("phone-book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
  const inline = page.locator('[data-surface="phone"]').getByTestId("native-unavailable");
  await expect(inline).toBeVisible();
  await expect(inline).toContainText("阅读器未能启动。");
  await expect(inline.getByRole("button", { name: "重新加载" })).toBeVisible();
  await expect(page.getByTestId("native-unavailable")).toHaveCount(1);
  await expect(page.locator("iframe")).toHaveCount(0);
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  await expect(page.getByTestId("phone-book")).toBeVisible();
  await expect(floating).toBeVisible();
  expect(await page.evaluate(() => window.reader.mounts)).toEqual([]);
});

test("原生视图意外关闭（渲染进程退出或系统回收）：沉浸模式恢复工具栏，提示可重试并回到最后位置", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  const reader = page.locator(".ph-reader");
  // 用户继续下滑进入沉浸模式（恢复位置后的定位回报不算）。
  await expect.poll(async () => {
    await page.evaluate(() => {
      const r = window.reader;
      r.progress = Math.min(0.61, r.progress + 0.05);
      r.content({ type: "scroll", payload: { atTop: false, atEnd: false, direction: "down" } });
      r.content({ type: "position", payload: { locator: { path: "/index.htm", progress: r.progress } } });
    });
    return reader.getAttribute("data-chrome");
  }, { intervals: [150] }).toBe("false");
  await expect.poll(async () => {
    await page.evaluate(() => {
      // 布局变化后外壳会再次询问位置，模拟书页须以同一进度回答。
      window.reader.progress = 0.61;
      window.reader.content({ type: "position", payload: { locator: { path: "/index.htm", progress: 0.61 } } });
    });
    return page.locator(".ph-rfoot .p").textContent();
  }, { intervals: [150] }).toBe("61%");
  await page.evaluate(() => {
    const r = window.reader;
    const old = r.current!;
    r.current = null;
    r.visible = null;
    r.events.push({ kind: "closed", current: old });
  });
  const error = page.locator('[data-surface="phone"]').getByTestId("native-error");
  await expect(error).toBeVisible();
  await expect(error).toContainText("无法显示书页。");
  await expect(reader).toHaveAttribute("data-chrome", "true");
  await expect(toolbar(page).getByRole("button", { name: "目录" })).toBeVisible();
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(1);
  await error.getByRole("button", { name: "重试" }).click();
  await visible(page);
  await expect(error).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
  expect(await page.evaluate(() => window.reader.mounts[1]?.page.locator)).toMatchObject({ path: "/index.htm", progress: 0.61 });
});

test("宽窄来回切壳只重测布局：不重挂、不重载，矩形与遮挡区随外壳更新", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.setViewportSize({ width: 1120, height: 820 });
  await wideReady(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(page.getByTestId("phone-shell")).toBeVisible();
  await expect.poll(() => page.evaluate(() => {
    const { updates } = window.reader;
    const last = updates.filter(u => u.change.kind === "layout").at(-1);
    const surface = document.querySelector('[data-surface="phone"]')?.getBoundingClientRect();
    const bar = document.querySelector(".ph-rbar")?.getBoundingClientRect();
    const top = document.querySelector(".ph-rtop")?.getBoundingClientRect();
    if (!last || last.change.kind !== "layout" || !last.change.layout || !surface || !bar || !top) return false;
    const { rect, overlays, visible } = last.change.layout;
    const near = (a: number, b: number) => Math.abs(a - b) <= 1;
    return visible && near(rect.x, surface.x) && near(rect.y, surface.y) && near(rect.width, surface.width) &&
      near(rect.height, surface.height) && overlays.some(o => near(o.y, bar.y) && near(o.height, bar.height)) &&
      overlays.some(o => near(o.y, top.y) && near(o.height, top.height)) && !overlays.some(o => o.width > 600);
  })).toBe(true);
  await visible(page);
  expect(await page.evaluate(() => ({
    mounts: window.reader.mounts.length,
    unmounts: window.reader.unmounts.length,
    loads: window.reader.updates.filter(u => u.change.kind === "load").length,
    doc: window.reader.current?.doc,
  }))).toEqual({ mounts: 1, unmounts: 0, loads: 0, doc: 1 });
  await expect(page.getByTestId("native-error")).toHaveCount(0);
});

test("预检失败期间不恢复也不覆写标签快照，重新加载且预检成功后还原原标签", async ({ page }) => {
  let starts = 0;
  await page.exposeFunction("__preflight", () => ++starts >= 2);
  await page.addInitScript(() => {
    if (window !== window.top) return;
    const boot = Number(sessionStorage.getItem("test-boot") ?? 0) + 1;
    sessionStorage.setItem("test-boot", String(boot));
    // 预检失败的一代主窗口：宿主以 content_unavailable 拒绝全部打开请求。
    if (boot === 1) Object.assign(window, { __failures: { open_book: "content_unavailable" } });
  });
  await page.addInitScript(nativeHost, true);
  const book = BOOKS[0]!.id;
  const saved = { tabs: [{ file: BOOKS[0]!.file, book, kind: "page", locator: { book, path: "/beacon.htm", progress: 0.37 } }], active: 0 };
  const h = await setup(page, { open: false, settings: { "session.tabs": saved } });
  const stored = () => page.evaluate(() => JSON.parse(sessionStorage.getItem("mock-settings")!)["session.tabs"]);
  const tabWrites = async () => (await h.ipc()).filter(c => c.command === "settings_merge" &&
    "session.tabs" in ((c.args as { patch: object }).patch));
  const notice = page.locator(".native-retry");
  await expect(notice).toBeVisible();
  // 启动流程结束（恢复跳过后再刷新一次书库）前后都不能尝试恢复。
  await expect.poll(async () => (await h.ipc()).filter(c => c.command === "library_list").length).toBeGreaterThanOrEqual(2);
  expect((await h.ipc()).filter(c => c.command === "open_book")).toEqual([]);
  // 用户尝试打开书也被宿主拒绝，不能借机覆写快照。
  await page.getByLabel("全部书籍").getByRole("button", { name: /^Signal Station/ }).click();
  await expect.poll(async () => (await h.ipc()).some(c => c.command === "open_book")).toBe(true);
  expect(await tabWrites()).toEqual([]);
  expect(await stored()).toEqual(saved);
  await notice.getByRole("button", { name: "重新加载" }).click();
  await expect.poll(() => page.evaluate(() => sessionStorage.getItem("test-boot"))).toBe("2");
  await expect(notice).toHaveCount(0);
  // beforeunload / pagehide 不能把原快照写成空列表。
  expect(await stored()).toMatchObject({ tabs: [{ book, locator: { path: "/beacon.htm", progress: 0.37 } }], active: 0 });
  await page.getByTestId("phone-resume").click();
  await visible(page, "/beacon.htm");
  expect(await page.evaluate(() => window.reader.mounts[0]?.page.locator)).toMatchObject({ path: "/beacon.htm", progress: 0.37 });
  expect((await tabWrites()).some(c => !(c.args as { patch: { "session.tabs": { tabs: unknown[] } } }).patch["session.tabs"].tabs.length)).toBe(false);
  expect(starts).toBe(2);
});

test("注销回执失联：确认移除前不重挂，只提供重新加载入口，重新加载后恢复阅读", async ({ page }) => {
  const { resume } = await launch(page);
  await page.evaluate(() => { window.reader.failReady = true; window.reader.holdRemoval = true; });
  await resume.click();
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length)).toBe(1);
  const inline = page.locator('[data-surface="phone"]').getByTestId("native-stalled");
  await expect(inline).toBeVisible();
  await expect(inline).toContainText("阅读器未能关闭上一页");
  // 普通重试无法解除占用，不再提供。
  await expect(page.getByTestId("native-error")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "重试" })).toHaveCount(0);
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => ({ mounts: window.reader.mounts.length, errors: window.reader.errors }))).toEqual({ mounts: 1, errors: [] });
  // 离开阅读页后任何书页都不能挂载，由全局入口重新加载。
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  const floating = page.locator(".native-retry");
  await expect(floating).toBeVisible();
  await expect(floating).toHaveAttribute("data-testid", "native-stalled");
  await page.getByTestId("phone-book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
  await expect(inline).toBeVisible();
  await page.waitForTimeout(200);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(1);
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  await floating.getByRole("button", { name: "重新加载" }).click();
  await expect(page.getByTestId("native-stalled")).toHaveCount(0);
  await page.getByLabel("全部书籍").getByRole("button", { name: /^Signal Station/ }).click();
  await page.getByTestId("phone-book").getByRole("button", { name: /继续阅读|开始阅读/ }).click();
  await visible(page);
  await expect(page.getByTestId("native-stalled")).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(1);
});

test("注销回执迟到：解除占用后恢复界面，由超时标记的错误随之撤销并正常挂载", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.evaluate(() => { window.reader.holdRemoval = true; });
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  const floating = page.getByTestId("native-stalled");
  await expect(floating).toBeVisible();
  await expect(page.getByTestId("phone-book")).toHaveAttribute("inert", "");
  await page.evaluate(() => { window.reader.holdRemoval = false; });
  await expect(floating).toHaveCount(0);
  await expect(page.getByTestId("phone-book")).toBeVisible();
  await resume.click();
  await visible(page);
  await expect(page.getByTestId("native-error")).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

test("同页失败后注销回执迟到：解除占用后恢复普通重试", async ({ page }) => {
  const { resume } = await launch(page);
  await page.evaluate(() => { window.reader.failReady = true; window.reader.holdRemoval = true; });
  await resume.click();
  const inline = page.locator('[data-surface="phone"]').getByTestId("native-stalled");
  await expect(inline).toBeVisible();
  await page.evaluate(() => { window.reader.failReady = false; window.reader.holdRemoval = false; });
  await expect(inline).toHaveCount(0);
  const error = page.locator('[data-surface="phone"]').getByTestId("native-error");
  await error.getByRole("button", { name: "重试" }).click();
  await visible(page);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

test("宿主清空队列后以同绑定的新加载直接发送 closed：按终态清理并可重试恢复", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.evaluate(() => {
    const r = window.reader;
    const next = { ...r.current!, load: r.current!.load + 1 };
    r.current = null;
    r.visible = null;
    r.events.push({ kind: "closed", current: next });
  });
  const error = page.locator('[data-surface="phone"]').getByTestId("native-error");
  await expect(error).toBeVisible();
  await error.getByRole("button", { name: "重试" }).click();
  await visible(page);
  await expect(error).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

test("页末卡片的键盘焦点显隐与原生遮挡登记同源", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  const end = page.getByTestId("phone-endnav");
  await page.evaluate(() => window.reader.content({ type: "scroll", payload: { atTop: false, atEnd: false, direction: null } }));
  await expect(end).toHaveAttribute("data-show", "false");
  await expect.poll(() => end.evaluate(el => getComputedStyle(el).opacity)).toBe("0");
  const covered = () => page.evaluate(() => {
    const box = document.querySelector('[data-testid="phone-endnav"]')!.getBoundingClientRect();
    const last = window.reader.updates.filter(u => u.change.kind === "layout").at(-1);
    const layout = last?.change.kind === "layout" ? last.change.layout : null;
    return !!layout?.visible && layout.overlays.some(o => Math.abs(o.y - box.y) <= 1 && Math.abs(o.height - box.height) <= 1);
  });
  await expect.poll(covered).toBe(false);
  await end.getByRole("button", { name: "目录" }).focus();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Tab");
  await expect(end).toHaveAttribute("data-focus-visible", "true");
  await expect.poll(() => end.evaluate(el => getComputedStyle(el).opacity)).toBe("1");
  await expect.poll(covered).toBe(true);
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await expect(end).toHaveAttribute("data-focus-visible", "false");
  await expect.poll(() => end.evaluate(el => getComputedStyle(el).opacity)).toBe("0");
  await expect.poll(covered).toBe(false);
  await visible(page);
});

// 宿主命令交接期限为 2 秒。前端轮询、布局期限须覆盖它，旧轮询的失联不能牵连之后才提交的挂载。
const sinceParked = (page: Page, ms: number) => page.waitForFunction(ms => {
  const { parked } = window.reader;
  return parked !== null && performance.now() - parked > ms;
}, ms);

async function closeNative(page: Page) {
  await page.evaluate(() => {
    const r = window.reader;
    const old = r.current!;
    r.current = null;
    r.visible = null;
    r.events.push({ kind: "closed", current: old });
  });
  const error = page.locator('[data-surface="phone"]').getByTestId("native-error");
  await expect(error).toBeVisible();
  return error;
}

test("轮询回执慢于 1 秒（大书解码目录）仍正常显示，不误报无法显示书页", async ({ page }) => {
  const { resume } = await launch(page);
  await page.evaluate(() => { window.reader.pollDelay = 1150; });
  await resume.click();
  await visible(page, "/index.htm", 10_000);
  // 继续经历数轮慢回执。
  const polls = await page.evaluate(() => window.reader.polls);
  await expect.poll(() => page.evaluate(() => window.reader.polls), { timeout: 10_000 }).toBeGreaterThan(polls + 2);
  await expect(page.getByTestId("native-error")).toHaveCount(0);
  await page.evaluate(() => { window.reader.pollDelay = 0; });
  await visible(page);
  await expect(page.getByTestId("native-error")).toHaveCount(0);
  expect(await page.evaluate(() => [window.reader.mounts.length, window.reader.unmounts.length])).toEqual([1, 0]);
});

test("旧轮询在重试挂载在途时超时，不误伤新挂载，新页面正常显示", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  const error = await closeNative(page);
  await page.evaluate(() => { window.reader.holdPoll = true; });
  await sinceParked(page, 0);
  await page.evaluate(() => { window.reader.holdMount = true; });
  await error.getByRole("button", { name: "重试" }).click();
  await expect.poll(() => page.evaluate(() => window.reader.mounts.length)).toBe(2);
  // 越过旧轮询的期限，新挂载仍在途。
  await sinceParked(page, 2800);
  await expect(error).toHaveCount(0);
  await page.evaluate(() => { window.reader.holdMount = false; window.reader.holdPoll = false; });
  await visible(page);
  await expect(error).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

test("旧轮询在重试的新视图等待布局确认时超时，不误伤新视图", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  const error = await closeNative(page);
  await page.evaluate(() => { window.reader.holdPoll = true; });
  // 新视图在旧轮询发起之后挂上；在新视图自身的布局期限之前放行旧轮询。
  await sinceParked(page, 1200);
  await error.getByRole("button", { name: "重试" }).click();
  await expect.poll(() => page.evaluate(() => {
    const { current, updates } = window.reader;
    return !!current && updates.some(u => u.current.bind === current.bind && u.change.kind === "layout");
  })).toBe(true);
  await sinceParked(page, 2800);
  await expect(error).toHaveCount(0);
  await page.evaluate(() => { window.reader.holdPoll = false; });
  await visible(page);
  await expect(error).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

test("轮询真正失联超过期限：当前视图报错，恢复后可重试重新挂载", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.evaluate(() => { window.reader.holdPoll = true; });
  await sinceParked(page, 1500);
  const error = page.locator('[data-surface="phone"]').getByTestId("native-error");
  await expect(error).toHaveCount(0);
  await expect(error).toBeVisible();
  await expect(error).toContainText("无法显示书页。");
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length)).toBe(1);
  await page.evaluate(() => { window.reader.holdPoll = false; });
  await error.getByRole("button", { name: "重试" }).click();
  await visible(page);
  await expect(error).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

test("挂载在途时切页、清理注销失联：保持占用不重挂，提供重新加载入口，迟到 closed 后恢复挂载", async ({ page }) => {
  const { resume } = await launch(page);
  await page.evaluate(() => { window.reader.holdMount = true; });
  await resume.click();
  await expect.poll(() => page.evaluate(() => window.reader.mounts.length)).toBe(1);
  // 首次挂载在途时经搜索跳到另一页。该挂载返回后只用于注销，注销回执失联。
  await toolbar(page).getByRole("button", { name: "搜索" }).click();
  const search = page.getByTestId("phone-search");
  await search.getByRole("searchbox").fill("shutter");
  await search.getByRole("button", { name: "Many shutters 第 2 处命中" }).click();
  await expect(search).toHaveCount(0);
  await page.evaluate(() => { window.reader.holdRemoval = true; window.reader.holdMount = false; });
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length)).toBe(1);
  expect(await page.evaluate(() => window.reader.unmounts[0])).toMatchObject({ current: { doc: 1, load: 1 }, capture: false });
  const inline = page.locator('[data-surface="phone"]').getByTestId("native-stalled");
  await expect(inline).toBeVisible();
  await expect(inline.getByRole("button", { name: "重新加载" })).toBeVisible();
  await expect(page.getByTestId("native-error")).toHaveCount(0);
  // 目标页仍是当前意图，但确认移除前不能再发起挂载。
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => ({ mounts: window.reader.mounts.length, errors: window.reader.errors }))).toEqual({ mounts: 1, errors: [] });
  // 宿主迟到发送该绑定的 closed：解除占用，自动挂载目标页。
  await page.evaluate(() => {
    const r = window.reader;
    const old = r.current!;
    r.current = null;
    r.visible = null;
    r.events.push({ kind: "closed", current: old });
  });
  await expect(inline).toHaveCount(0);
  await visible(page, "/many.htm");
  await expect(page.getByTestId("native-error")).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

test("注销遭同页重载抢先且轮询失联：限期进入 stalled 不重挂，迟到 loading 后以新身份完成注销并恢复", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.evaluate(() => { window.reader.holdPoll = true; });
  await sinceParked(page, 0);
  await page.evaluate(() => { window.reader.raceRemoval = true; });
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length)).toBe(1);
  const floating = page.getByTestId("native-stalled");
  await expect(floating).toBeVisible({ timeout: 5000 });
  await expect(floating.getByRole("button", { name: "重新加载" })).toBeVisible();
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => ({ mounts: window.reader.mounts.length, unmounts: window.reader.unmounts.length, errors: window.reader.errors })))
    .toEqual({ mounts: 1, unmounts: 1, errors: [] });
  // 轮询恢复，迟到的 loading 送达：以新身份注销并解除占用。
  await page.evaluate(() => { window.reader.holdPoll = false; });
  await expect(floating).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.unmounts.map(u => [u.current.load, u.capture]))).toEqual([[1, true], [2, false]]);
  await expect(page.getByTestId("phone-book")).toBeVisible();
  await resume.click();
  await visible(page);
  await expect(page.getByTestId("native-error")).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

test("注销超过 1.2 秒后才被同页重载拒绝：stalled 期间收到新 loading，以新身份重试注销并恢复挂载", async ({ page }) => {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.evaluate(() => { window.reader.holdRemoval = true; window.reader.raceRemoval = true; });
  await page.getByRole("button", { name: "返回Signal Station" }).click();
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length)).toBe(1);
  const floating = page.getByTestId("native-stalled");
  await expect(floating).toBeVisible();
  // 期满之后宿主才以 session_closed 拒绝旧身份；新加载的 loading 暂不送达。
  await page.evaluate(() => { window.reader.holdPoll = true; });
  await sinceParked(page, 0);
  await page.evaluate(() => { window.reader.holdRemoval = false; });
  await expect.poll(() => page.evaluate(() => window.reader.current?.load)).toBe(2);
  await page.waitForTimeout(200);
  await expect(floating).toBeVisible();
  expect(await page.evaluate(() => window.reader.unmounts.length)).toBe(1);
  // loading 送达：以新身份完成注销，解除 stalled。
  await page.evaluate(() => { window.reader.holdPoll = false; });
  await expect(floating).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.unmounts.map(u => [u.current.load, u.capture]))).toEqual([[1, true], [2, false]]);
  await expect(page.getByTestId("phone-book")).toBeVisible();
  await resume.click();
  await visible(page);
  await expect(page.getByTestId("native-error")).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
});

/** 换页回执超时：视图转入注销，旧身份被宿主以 session_closed 拒绝。 */
async function loadExpired(page: Page) {
  const { resume } = await launch(page);
  await resume.click();
  await visible(page);
  await page.evaluate(() => { window.reader.holdLoad = true; });
  await page.getByTestId("phone-endnav").getByRole("button", { name: /下一篇.*Beacon/ }).click();
  await expect.poll(() => page.evaluate(() => window.reader.current?.doc)).toBe(2);
  await expect.poll(() => page.evaluate(() => window.reader.unmounts.length), { timeout: 5000 }).toBe(1);
  expect(await page.evaluate(() => window.reader.unmounts[0]?.current)).toMatchObject({ doc: 1, load: 1 });
  const floating = page.getByTestId("native-stalled");
  await expect(floating).toBeVisible({ timeout: 5000 });
  await page.waitForTimeout(200);
  expect(await page.evaluate(() => ({ mounts: window.reader.mounts.length, unmounts: window.reader.unmounts.length, errors: window.reader.errors })))
    .toEqual({ mounts: 1, unmounts: 1, errors: [] });
  return floating;
}

async function remountAfterLoad(page: Page, floating: ReturnType<Page["getByTestId"]>) {
  await expect(floating).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.unmounts.map(u => [u.current.doc, u.current.load]))).toEqual([[1, 1], [2, 1]]);
  expect(await page.evaluate(() => window.reader.current)).toBeNull();
  const error = page.locator('[data-surface="phone"]').getByTestId("native-error");
  await error.getByRole("button", { name: "重试" }).click();
  await visible(page, "/beacon.htm");
  await expect(page.getByTestId("native-stalled")).toHaveCount(0);
  expect(await page.evaluate(() => window.reader.mounts.length)).toBe(2);
}

test("换页回执超时转入注销被拒：迟到的新 doc 回执以新身份完成注销并恢复挂载", async ({ page }) => {
  const floating = await loadExpired(page);
  await page.evaluate(() => { window.reader.holdLoad = false; });
  await remountAfterLoad(page, floating);
});

test("换页回执超时转入注销被拒：同绑定新 doc 的 loading 以新身份完成注销并恢复挂载", async ({ page }) => {
  const floating = await loadExpired(page);
  await page.evaluate(() => {
    const r = window.reader;
    r.events.push({ kind: "state", current: r.current!, seq: 1, state: { phase: "loading" } });
  });
  await remountAfterLoad(page, floating);
  await page.evaluate(() => { window.reader.holdLoad = false; });
  await visible(page, "/beacon.htm");
});
