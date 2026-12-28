// 仅由原生 WebView 在每个文档开始时安装。无 IPC、宿主状态或回调。
(() => {
  for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "mozRTCPeerConnection"]) {
    Object.defineProperty(globalThis, name, {
      value: undefined, configurable: false, writable: false, enumerable: false,
    });
  }
  // Chromium 的初始空文档可能不触发文档开始回调。只有已移除 WebRTC 的
  // 上下文才提供默认策略，供旧页的 eval、事件属性和 document.write 使用。
  // 这里不做 HTML 净化。无此策略的子文档沿用父页 CSP 拒绝脚本接收点。
  if (window !== top && globalThis.trustedTypes) {
    trustedTypes.createPolicy("default", {
      createHTML: value => value,
      createScript: value => value,
      createScriptURL: value => value,
    });
  }
})();
