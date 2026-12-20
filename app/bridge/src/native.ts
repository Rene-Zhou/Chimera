// 在首个同步脚本执行时抓取引用。只减少与旧书脚本的冲突，不能作为授权依据。
export const all = document.querySelectorAll.bind(document);
export const NativeMutationObserver = MutationObserver;
export const descendants = Element.prototype.querySelectorAll;
export const byId = document.getElementById.bind(document);
export const byName = document.getElementsByName.bind(document);
export const atPoint = document.elementFromPoint.bind(document);
export const create = document.createElement.bind(document);
export const textNode = document.createTextNode.bind(document);
export const fragment = document.createDocumentFragment.bind(document);
export const walker = document.createTreeWalker.bind(document);
export const selection = window.getSelection.bind(window);
export const computed = window.getComputedStyle.bind(window);
export const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
export const ElementType = Element;
export const HtmlType = HTMLElement;
export const showText = NodeFilter.SHOW_TEXT;
export const later = window.setTimeout.bind(window);
export const cancel = window.clearTimeout.bind(window);
export const nextFrame = window.requestAnimationFrame.bind(window);
export const cancelFrame = window.cancelAnimationFrame.bind(window);
// Web Animations：用于按实际渲染的帧推进闪烁淡出的 CSS 过渡。旧引擎缺失时为 undefined，调用方退回普通过渡。
const animationProto = typeof Animation === "function" ? Animation.prototype : undefined;
const getAnimations = typeof Element.prototype.getAnimations === "function" ? Element.prototype.getAnimations : undefined;
const pauseAnimation = animationProto?.pause;
const animationTime = animationProto && Object.getOwnPropertyDescriptor(animationProto, "currentTime")?.set;
const animationState = animationProto && Object.getOwnPropertyDescriptor(animationProto, "playState")?.get;
const animationEffect = animationProto && Object.getOwnPropertyDescriptor(animationProto, "effect")?.get;
const effectTiming = typeof AnimationEffect === "function" ? AnimationEffect.prototype.getComputedTiming : undefined;
const TransitionType = typeof CSSTransition === "function" ? CSSTransition : undefined;
const transitionProperty = TransitionType && Object.getOwnPropertyDescriptor(TransitionType.prototype, "transitionProperty")?.get;
/** 元素上 `properties` 中仍有效的 CSS 过渡及其时长（ms）。不支持 Web Animations 时为 undefined。 */
export const transitionsOf = getAnimations && pauseAnimation && animationTime && animationState && animationEffect && effectTiming &&
  TransitionType && transitionProperty
  ? (el: Element, properties: readonly string[]) => getAnimations.call(el).flatMap((a) => {
    if (!(a instanceof TransitionType) || !properties.includes(transitionProperty.call(a)) || animationState.call(a) === "idle") return [];
    const effect = animationEffect.call(a);
    const duration = effect ? Number(effectTiming.call(effect).duration) : NaN;
    return Number.isFinite(duration) ? [{ animation: a, duration }] : [];
  })
  : undefined;
/** 暂停过渡并把它定在 `ms` 处：由调用方按已渲染的时长推进。 */
export function holdAnimation(animation: Animation, ms: number) {
  pauseAnimation!.call(animation);
  animationTime!.call(animation, ms);
}
export const now = performance.now.bind(performance);
export const scroll = window.scrollTo.bind(window);
export const listen = window.addEventListener.bind(window);
export const listenOn = EventTarget.prototype.addEventListener;
export const stop = Event.prototype.stopImmediatePropagation;
export const prevent = Event.prototype.preventDefault;
export const sendPort = MessagePort.prototype.postMessage;
export const startPort = MessagePort.prototype.start;
export const NativeURL = URL;
export const escapeCss = CSS.escape;
export const closest = Element.prototype.closest;
export const rect = Element.prototype.getBoundingClientRect;
export const intoView = Element.prototype.scrollIntoView;
export const setAttr = Element.prototype.setAttribute;
export const removeAttr = Element.prototype.removeAttribute;
export const replaceChild = Node.prototype.replaceChild;
export const replaceElement = Element.prototype.replaceWith;
export const observeResize = ResizeObserver.prototype.observe;
export const disconnectResize = ResizeObserver.prototype.disconnect;
export const messageSource = Object.getOwnPropertyDescriptor(MessageEvent.prototype, "source")!.get!;
export const messageData = Object.getOwnPropertyDescriptor(MessageEvent.prototype, "data")!.get!;
export const messagePorts = Object.getOwnPropertyDescriptor(MessageEvent.prototype, "ports")!.get!;
export const scrollTopOf = Object.getOwnPropertyDescriptor(Element.prototype, "scrollTop")!.get!;
export const scrollHeightOf = Object.getOwnPropertyDescriptor(Element.prototype, "scrollHeight")!.get!;
export const clientHeightOf = Object.getOwnPropertyDescriptor(Element.prototype, "clientHeight")!.get!;
