import {
  BRIDGE_DOM_ATTRIBUTES as attr, isHello, type ContentToHost, type HostToContent,
} from "../protocol";
import { pagePath } from "./input";
import { gestures, navigation } from "./events";
import { headings, position, resolve, selected } from "./locator";
import {
  cancel, intoView, later, listen, listenOn, nextFrame, now, reducedMotion, sendPort, startPort, stop,
} from "./native";
import { matches } from "./search";
import { markMatches, textIndex } from "./text";
import { theme } from "./theme";

const script = document.currentScript as HTMLScriptElement;
const path = pagePath(location.pathname, new URL(script.src).pathname);
const parentWindow = window.parent;
let port: MessagePort | undefined;
let ready = false;

function send(message: ContentToHost) {
  if (port && ready) sendPort.call(port, message);
}

function begin() {
  if (!port || ready || document.readyState === "loading") return;
  ready = true;
  send({ type: "ready", payload: { path, title: document.title, headings: headings(path) } });
  listenOn.call(port, "message", event => receive((event as MessageEvent<HostToContent>).data));
  startPort.call(port);
}

// 不透明 sandbox 的接收方仍能校验发送窗口。session 只标记本次握手，不参与授权。
function fromParent(event: MessageEvent) {
  return event.isTrusted && parentWindow !== window && event.source === parentWindow;
}
listen("message", event => {
  if (port || !fromParent(event) || !isHello(event.data) || event.ports.length !== 1) return;
  stop.call(event);
  port = event.ports[0];
  begin();
}, true);
listen("DOMContentLoaded", begin, { once: true });

navigation(send);
gestures(send);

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
listen("scroll", onScroll, { passive: true });
listen("pagehide", reportPosition);
let selectionTimer = 0;
listenOn.call(document, "selectionchange", () => {
  cancel(selectionTimer);
  selectionTimer = later(() => send({ type: "selection", payload: selected(path) }), 120);
});

// 懒加载图片、字体或主题变化可能使锚点移位。用户开始操作后停止跟随。
let anchor: (() => void) | undefined;
function realign() { if (anchor) nextFrame(() => anchor?.()); }
const observer = new ResizeObserver(realign);
function release() {
  anchor = undefined;
  observer.disconnect();
}
for (const name of ["wheel", "touchstart", "pointerdown", "keydown"]) {
  listen(name, release, { capture: true, passive: true });
}
listen("load", realign, true);
listenOn.call(document.fonts, "loadingdone", realign);

let clearFlash: (() => void) | undefined;
function flash(el: Element) {
  const original = el.getAttribute(attr.flash);
  el.setAttribute(attr.flash, "");
  const hold = reducedMotion.matches ? 1200 : 700;
  const fade = later(() => el.setAttribute(attr.flash, "done"), hold);
  const finish = later(() => clearFlash?.(), hold + 1600);
  clearFlash = () => {
    cancel(fade);
    cancel(finish);
    if (original === null) el.removeAttribute(attr.flash);
    else el.setAttribute(attr.flash, original);
    clearFlash = undefined;
  };
}

let marks: ReturnType<typeof markMatches> | undefined;
let clearQuote: (() => void) | undefined;
let query = "", current = -1;
function reset() {
  release();
  clearFlash?.();
  clearQuote?.();
  clearQuote = undefined;
  marks?.clear();
  marks = undefined;
  query = "";
  current = -1;
}

function receive(message: HostToContent) {
  switch (message.type) {
    case "theme":
      theme(message.payload.css, message.payload.remap);
      realign();
      break;
    case "requestPosition":
      reportPosition();
      break;
    case "reveal": {
      reset();
      const { requestId, locator, highlight } = message.payload;
      const result = resolve(locator, highlight);
      if (result) {
        clearQuote = result.clear;
        anchor = result.align;
        anchor();
        observer.observe(document.body);
        if (highlight && result.target) flash(result.target);
      }
      send({ type: "revealResult", payload: { requestId, found: !!result, resolvedBy: result?.by ?? "none" } });
      break;
    }
    case "find": {
      const { requestId, query: next, direction } = message.payload;
      if (!next || next !== query) {
        reset();
        query = next;
        if (query) {
          const index = textIndex();
          marks = markMatches(index, matches(index.text, query));
        }
      }
      const hits = marks?.hits ?? [];
      const total = hits.length;
      if (total) {
        for (const mark of hits[current] ?? []) mark.setAttribute(attr.hit, "");
        if (direction === "next") current = (current + 1) % total;
        else current = current <= 0 ? total - 1 : current - 1;
        for (const mark of hits[current]) mark.setAttribute(attr.hit, "current");
        intoView.call(hits[current][0], { block: "center", inline: "nearest" });
      }
      send({ type: "findResult", payload: { requestId, total, index: current + 1 } });
      break;
    }
  }
}
