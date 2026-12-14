
// 仅冒烟构建在真实 bridge 后附加。只报告固定的 DOM 与隔离判定。
window.addEventListener("DOMContentLoaded", () => {
  if (document.body?.childElementCount) {
    window.parent.postMessage({
      smoke: "page-rendered",
      noInvoke: typeof window.chimeraInvoke === "undefined",
      freshName: window.name === "",
    }, "*");
  }
}, { once: true });
