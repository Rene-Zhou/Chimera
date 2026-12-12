import type { ContentToHost } from "../protocol";
import { BRIDGE_DOM_ATTRIBUTES as attr } from "../protocol";
import { shortcut } from "./input";
import { cancel, closest, ElementType, listen, listenOn, later, NativeURL, prevent, stop } from "./native";

type Send = (message: ContentToHost) => void;

/** 所有授权都留给主界面。避免把不可信表单的字段带给外部地址。 */
export function navigation(send: Send) {
  function navigate(raw: string, newTab: boolean) {
    try {
      const href = new NativeURL(raw, document.baseURI).href;
      send({ type: "navigate", payload: { href, newTab } });
    } catch { /* 畸形地址已阻止默认行为。 */ }
  }
  function click(e: MouseEvent) {
    if (!(e.target instanceof ElementType) || e.button > 1) return;
    const link = closest.call(e.target, "a[href],area[href]");
    if (!link) return;
    prevent.call(e);
    stop.call(e);
    navigate(link.getAttribute("href")!, e.metaKey || e.ctrlKey || e.button === 1 ||
      link.getAttribute("target")?.toLowerCase() === "_blank");
  }
  listen("click", click, true);
  listen("auxclick", click, true);
  listen("submit", e => {
    prevent.call(e);
    stop.call(e);
  }, true);
  HTMLFormElement.prototype.submit = () => {};
  window.open = (url, target) => {
    if (url) navigate(String(url), !target || target.toLowerCase() === "_blank");
    return null;
  };
  // location 不可重定义。在浏览器分发可取消的 navigate 时拦截脚本导航。
  const api = (window as Window & { navigation?: EventTarget }).navigation;
  if (api) listenOn.call(api, "navigate", e => {
    const event = e as Event & { destination: { url: string }; formData?: FormData };
    if (!event.cancelable) return;
    prevent.call(event);
    if (!event.formData) navigate(event.destination.url, false);
  }, true);
}

function inTable(e: Event) {
  return e.target instanceof ElementType && closest.call(e.target, "[" + attr.tableWrap + "]");
}

/** 触摸与触控板使用同一方向约定：向左推内容为正。保留宽表格内部的滚动。 */
export function gestures(send: Send) {
  let deltaX = 0, timer = 0;
  function report(end: boolean) {
    send({ type: "swipe", payload: { deltaX, end } });
    if (end) deltaX = 0;
  }
  listen("wheel", e => {
    if (e.ctrlKey || Math.abs(e.deltaY) >= Math.abs(e.deltaX) || inTable(e)) return;
    deltaX += e.deltaX * (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? innerWidth : 1);
    report(false);
    cancel(timer);
    timer = later(() => report(true), 150);
  }, { capture: true, passive: true });

  let start: Touch | undefined;
  listen("touchstart", e => {
    start = e.touches.length === 1 && !inTable(e) ? e.touches[0] : undefined;
  }, { capture: true, passive: true });
  listen("touchmove", e => {
    if (!start || e.touches.length !== 1) return;
    const dx = start.clientX - e.touches[0].clientX;
    if (Math.abs(dx) <= Math.abs(start.clientY - e.touches[0].clientY)) return;
    deltaX = dx;
    report(false);
  }, { capture: true, passive: true });
  listen("touchend", () => {
    if (start && deltaX) report(true);
    start = undefined;
  }, true);
  listen("touchcancel", () => { start = undefined; deltaX = 0; }, true);

  listen("keydown", e => {
    if (e.isComposing || !shortcut(e)) return;
    prevent.call(e);
    stop.call(e);
    send({ type: "key", payload: {
      key: e.key, meta: e.metaKey, ctrl: e.ctrlKey, shift: e.shiftKey, alt: e.altKey,
    } });
  }, true);
}
