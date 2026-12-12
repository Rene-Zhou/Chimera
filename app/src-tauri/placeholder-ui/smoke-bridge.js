// 仅 CHIMERA_SMOKE 运行时由 chm 协议提供。只上报 DOM 已渲染，无书页数据。
window.addEventListener("DOMContentLoaded", () => {
  if (document.body?.childElementCount) {
    window.parent.postMessage({ smoke: "page-rendered" }, "*");
  }
}, { once: true });
