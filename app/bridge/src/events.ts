import type { ContentToHost } from "../protocol";
import { shortcut } from "./input";
import { cancel, closest, computed, ElementType, listen, listenOn, later, NativeURL, nextFrame, prevent, stop } from "./native";

type Send = (message: ContentToHost) => void;

/** 所有授权都留给主界面。避免把不可信表单的字段带给外部地址。 */
export function navigation(send: Send) {
  function navigate(raw: string, newTab: boolean) {
    try {
      // 同内容 origin 的绝对地址保留原始转义和点段，交给 Rust 与协议读取统一解析。
      const origin = location.protocol + "//" + location.host + "/";
      const href = raw.startsWith(origin) ? raw : new NativeURL(raw, document.baseURI).href;
      send({ type: "navigate", payload: { href, newTab } });
    } catch { /* 畸形地址已阻止默认行为。 */ }
  }
  function click(e: MouseEvent) {
    if (e.defaultPrevented || !(e.target instanceof ElementType) || e.button > 1) return;
    const link = closest.call(e.target, "a[href],area[href]");
    if (!link) return;
    const href = link.getAttribute("href")!;
    // 旧式 CHM 用脚本链接展开章节，留给 sandbox 内的页面执行。
    if (/^javascript:/i.test(href.replace(/[\t\n\r]/g, "").trimStart())) return;
    prevent.call(e);
    navigate(href, e.metaKey || e.ctrlKey || e.button === 1 ||
      link.getAttribute("target")?.toLowerCase() === "_blank");
  }
  listen("click", click);
  listen("auxclick", click);
  listen("submit", e => {
    if (!e.defaultPrevented) prevent.call(e);
  });
  HTMLFormElement.prototype.submit = () => {};
  window.open = (url, target) => {
    if (url) navigate(String(url), !target || target.toLowerCase() === "_blank");
    return null;
  };
  // location 不可重定义。在浏览器分发可取消的 navigate 时拦截脚本导航。
  const api = (window as Window & { navigation?: EventTarget }).navigation;
  if (api) listenOn.call(api, "navigate", e => {
    const event = e as Event & { destination: { url: string }; formData?: FormData };
    if (!event.cancelable || event.defaultPrevented || /^javascript:/i.test(event.destination.url)) return;
    prevent.call(event);
    if (!event.formData) navigate(event.destination.url, false);
  }, true);
}

function canScroll(origin: EventTarget | null, dx: number) {
  const root = document.scrollingElement ?? document.documentElement;
  for (let el: Element | null = origin instanceof ElementType ? origin : root; el; el = el.parentElement) {
    const extra = el.scrollWidth - el.clientWidth;
    if (extra > 0) {
      const style = computed(el);
      if (/^(auto|scroll|overlay)$/.test(style.overflowX) || (el === root && style.overflowX === "visible")) {
        const left = el.scrollLeft + (style.direction === "rtl" ? extra : 0);
        if (dx < 0 ? left > 0 : left < extra) return true;
      }
    }
    if (el === root) break;
  }
  return false;
}

/** 触摸与触控板使用同一方向约定：向左推内容为正。滚动容器优先。 */
export function gestures(send: Send) {
  function report(deltaX: number, end: boolean) {
    send({ type: "swipe", payload: { deltaX, end } });
  }
  let wheelX = 0, timer = 0, pending = false, generation = 0;
  listen("wheel", e => {
    if (e.ctrlKey || Math.abs(e.deltaY) >= Math.abs(e.deltaX) || canScroll(e.target, e.deltaX)) return;
    wheelX += e.deltaX * (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? innerWidth : 1);
    if (!pending) {
      pending = true;
      const epoch = generation;
      nextFrame(() => {
        if (epoch !== generation) return;
        if (pending) send({ type: "swipe", payload: { deltaX: wheelX, end: false, wheel: true } });
        pending = false;
      });
    }
    cancel(timer);
    timer = later(() => {
      if (pending) send({ type: "swipe", payload: { deltaX: wheelX, end: false, wheel: true } });
      pending = false;
      send({ type: "swipe", payload: { deltaX: wheelX, end: true, wheel: true } });
      wheelX = 0;
    }, 150);
  }, { capture: true, passive: true });

  let start: Touch | undefined;
  let touchX = 0;
  listen("touchstart", e => {
    start = e.touches.length === 1 ? e.touches[0] : undefined;
    touchX = 0;
  }, { capture: true, passive: true });
  listen("touchmove", e => {
    if (!start || e.touches.length !== 1) return;
    const dx = start.clientX - e.touches[0].clientX;
    if (Math.abs(dx) <= Math.abs(start.clientY - e.touches[0].clientY)) return;
    // 起点处由书页消费的手势，即使本次滚到边缘也不触发历史导航。
    if (canScroll(start.target, dx)) { start = undefined; return; }
    touchX = dx;
    report(dx, false);
  }, { capture: true, passive: true });
  listen("touchend", () => {
    if (start && touchX) report(touchX, true);
    start = undefined;
  }, true);
  listen("touchcancel", () => { start = undefined; }, true);

  listen("keydown", e => {
    if (e.isComposing || !shortcut(e)) return;
    prevent.call(e);
    stop.call(e);
    send({ type: "key", payload: {
      key: e.key, meta: e.metaKey, ctrl: e.ctrlKey, shift: e.shiftKey, alt: e.altKey,
    } });
  }, true);

  return () => {
    generation++;
    cancel(timer);
    wheelX = touchX = 0;
    pending = false;
    start = undefined;
  };
}
