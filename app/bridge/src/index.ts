import {
  BRIDGE_DOM_ATTRIBUTES as attr, isHello, type ContentToHost, type HostToContent,
} from "../protocol";
import { clipped, pagePath } from "./input";
import { gestures, navigation } from "./events";
import { headings, position, resolve, selected } from "./locator";
import {
  all, cancel, disconnectResize, intoView, later, listen, listenOn, messageData, messagePorts, messageSource,
  nextFrame, now, observeResize, reducedMotion, removeAttr, sendPort, setAttr, startPort, stop,
  clientHeightOf, scrollHeightOf, scrollTopOf,
} from "./native";
import { matches } from "./search";
import { markMatches, textIndex } from "./text";
import { theme } from "./theme";

const script = document.currentScript as HTMLScriptElement;
const path = pagePath(location.pathname, new URL(script.src).pathname);
const parentWindow = window.parent;
let port: MessagePort | undefined;
let ready = false;
let handshake: string | undefined;
let resumed = false;
let appliedTheme: string | undefined;
type ScrollState = Extract<ContentToHost, { type: "scroll" }>["payload"];
let scrollState: ScrollState | undefined;
let lastScrollTop = 0, scrollTravel = 0;

function send(message: ContentToHost) {
  if (port && ready) sendPort.call(port, message);
}

function begin() {
  if (!port || ready || document.readyState === "loading") return;
  ready = true;
  armFirstWheel();
  // location.search 无法区分无查询与空查询。只报告查询部分，不发送含会话凭证的完整地址。
  const doc = location.href.split("#", 1)[0]!;
  const q = doc.indexOf("?");
  const query = q < 0 ? null : doc.slice(q + 1);
  send({ type: "ready", payload: { path, query, title: clipped(document.title, 512), headings: headings(path) } });
  reportScroll();
  const channel = port;
  listenOn.call(channel, "message", event => {
    if (port === channel) receive(messageData.call(event));
  });
  startPort.call(port);
}

// 不透明 sandbox 的接收方仍能校验发送窗口。session 只标记本次握手，不参与授权。
// 内层 frame 没有主界面端口，保留其原生导航和键盘事件。
if (parentWindow === window.top && parentWindow !== window) {
  const resetGestures = gestures(send);
  listen("message", event => {
    if (!event.isTrusted || messageSource.call(event) !== parentWindow) return;
    const hello = messageData.call(event);
    if (!isHello(hello) || hello.resumeOf !== handshake || handshake === hello.session) return;
    const ports: readonly MessagePort[] = messagePorts.call(event);
    if (ports.length !== 1) return;
    stop.call(event);
    resumed = port !== undefined;
    if (resumed) resetGestures();
    port?.close();
    handshake = hello.session;
    ready = false;
    scrollState = undefined;
    port = ports[0];
    begin();
  }, true);
  listen("DOMContentLoaded", begin, { once: true });
  navigation(send);
}

let positionTimer = 0, lastPosition = -Infinity;
function reportPosition() {
  cancel(positionTimer);
  positionTimer = 0;
  if (!ready) return;
  lastPosition = now();
  send({ type: "position", payload: { locator: position(path) } });
}
function onScroll() {
  if (!ready || positionTimer) return;
  const remaining = 400 - (now() - lastPosition);
  if (remaining <= 0) reportPosition();
  else positionTimer = later(() => {
    positionTimer = 0;
    onScroll();
  }, Math.ceil(remaining));
}
// 边沿触发：只有 atTop、atEnd、direction 任一变化时才发送。同向累计 ≥ 14px 才更新方向。
function reportScroll() {
  if (!ready) return;
  const root = document.scrollingElement ?? document.documentElement;
  const top = Math.max(0, scrollTopOf.call(root));
  const delta = top - lastScrollTop;
  lastScrollTop = top;
  scrollTravel = delta && Math.sign(delta) === Math.sign(scrollTravel) ? scrollTravel + delta : delta;
  let direction = scrollState?.direction ?? null;
  if (Math.abs(scrollTravel) >= 14) direction = scrollTravel > 0 ? "down" : "up";
  const next: ScrollState = {
    atTop: top <= 8,
    atEnd: scrollHeightOf.call(root) - clientHeightOf.call(root) - top <= 8,
    direction,
  };
  if (scrollState && next.atTop === scrollState.atTop && next.atEnd === scrollState.atEnd
    && next.direction === scrollState.direction) return;
  scrollState = next;
  send({ type: "scroll", payload: next });
}
listen("scroll", onScroll, { passive: true });
listen("scroll", reportScroll, { passive: true });
listen("resize", reportScroll, { passive: true });
listen("load", reportScroll);
listen("pagehide", reportPosition);
let selectionTimer = 0;
listenOn.call(document, "selectionchange", () => {
  if (!ready) return;
  cancel(selectionTimer);
  selectionTimer = later(() => send({ type: "selection", payload: selected(path) }), 120);
});

// 懒加载图片、字体或主题变化可能使锚点移位。用户开始操作后停止跟随。
let anchor: (() => void) | undefined;
function realign() { if (anchor) nextFrame(() => anchor?.()); }
const observer = new ResizeObserver(realign);
function release() {
  anchor = undefined;
  disconnectResize.call(observer);
}
// WebKit 的异步滚动区域可能比 iframe 切换晚一帧更新。仅第一下滚轮与主线程同步，
// 让定位跟随先释放；不取消默认滚动，之后的惯性滚动继续使用被动监听。
function armFirstWheel() {
  listen("wheel", release, { capture: true, once: true, passive: false });
}
for (const name of ["touchstart", "pointerdown", "keydown"]) {
  listen(name, release, { capture: true, passive: true });
}
listen("load", realign, true);
listenOn.call(document.fonts, "loadingdone", realign);

let clearFlash: (() => void) | undefined;
function flash(el: Element) {
  const original = el.getAttribute(attr.flash);
  setAttr.call(el, attr.flash, "");
  const hold = reducedMotion.matches ? 1200 : 700;
  const fade = later(() => setAttr.call(el, attr.flash, "done"), hold);
  const finish = later(() => clearFlash?.(), hold + 1600);
  clearFlash = () => {
    cancel(fade);
    cancel(finish);
    if (original === null) removeAttr.call(el, attr.flash);
    else setAttr.call(el, attr.flash, original);
    clearFlash = undefined;
  };
}

let marks: ReturnType<typeof markMatches> | undefined;
let query = "", current = -1;

// 新请求成功后才更新缓存，失败仍可继续上一次查找。
function replacingMarks<T>(prepare: () => T) {
  marks?.clear();
  try {
    return prepare();
  } catch (error) {
    marks?.apply();
    throw error;
  }
}

function receive(message: HostToContent) {
  try {
    handle(message);
  } catch {
    if (message.type === "reveal") {
      send({ type: "revealResult", payload: { requestId: message.payload.requestId, found: false, resolvedBy: "none" } });
    } else if (message.type === "find") {
      send({ type: "findResult", payload: { requestId: message.payload.requestId, index: 0, total: 0 } });
    }
  }
}

function handle(message: HostToContent) {
  switch (message.type) {
    case "theme": {
      const channel = port;
      const { css, remap, requestId = 0 } = message.payload;
      const key = JSON.stringify([css, remap]);
      const complete = () => {
        if (channel !== port) return;
        appliedTheme = key;
        send({ type: "themeApplied", payload: { requestId, large: all("body *").length >= 500 } });
      };
      const reuse = resumed && appliedTheme === key;
      resumed = false;
      if (reuse) complete();
      else {
        appliedTheme = undefined;
        theme(css, remap, complete);
      }
      realign();
      nextFrame(reportScroll);
      break;
    }
    case "requestPosition":
      reportPosition();
      break;
    case "reveal": {
      const { requestId, locator, highlight } = message.payload;
      const result = replacingMarks(() => resolve(locator, highlight));
      release();
      clearFlash?.();
      marks = result?.marks;
      query = "";
      current = -1;
      if (result) {
        anchor = result.align;
        armFirstWheel();
        anchor();
        observeResize.call(observer, document.body ?? document.documentElement);
        if (highlight && result.target) flash(result.target);
      }
      send({ type: "revealResult", payload: { requestId, found: !!result, resolvedBy: result?.by ?? "none" } });
      break;
    }
    case "find": {
      const { requestId, query: next, direction } = message.payload;
      if (!next || next !== query) {
        const prepared = replacingMarks(() => {
          if (!next) return;
          const index = textIndex();
          return markMatches(index, matches(index.text, next));
        });
        release();
        clearFlash?.();
        marks = prepared;
        query = next;
        current = -1;
      }
      const hits = marks?.hits ?? [];
      const total = hits.length;
      if (total) {
        const target = direction === "next" ? (current + 1) % total : current <= 0 ? total - 1 : current - 1;
        intoView.call(hits[target][0], { block: "center", inline: "nearest" });
        for (const mark of hits[current] ?? []) setAttr.call(mark, attr.hit, "");
        for (const mark of hits[target]) setAttr.call(mark, attr.hit, "current");
        current = target;
      }
      send({ type: "findResult", payload: { requestId, total, index: current + 1 } });
      break;
    }
  }
}
