// 仅供带 reader-network-smoke 的调试包使用，运行于已加载的可信主窗口。
async ({session, book, url, query, enabled, mobile}) => {
  if (window !== top || !window.chimeraInvoke) return;
  const call = window.chimeraInvoke;
  const request = (name, value) => call(name, { request: value });
  const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
  const report = text => {
    const p = document.createElement("p");
    p.textContent = text;
    document.body.replaceChildren(p);
  };
  try {
    if (mobile && await window.chimeraReaderStartup == null) throw Error("startup");
    const config = await call("ai_config_set", { patch: { enabled } });
    if (config.enabled !== enabled) throw Error("state");
    report("CHIMERA_NETWORK " + (enabled ? "on" : "off"));
    if (!mobile) {
      const frame = document.createElement("iframe");
      frame.sandbox = "allow-scripts";
      frame.referrerPolicy = "no-referrer";
      frame.src = url + "index.htm?" + query;
      document.body.append(frame);
      return;
    }
    const page = { locator: { book, path: "/index.htm" }, query, background: "#ffffff",
      theme: {requestId: 1, css: "body{}", remap: null}, reveal: null };
    const current = await request("reader_mount", { session, page });
    const rect = { x: 0, y: 0, width: innerWidth, height: innerHeight };
    const layout = { viewport: rect, rect, visible: false, overlays: [] };
    await request("reader_update", { current, seq: 1, change: { kind: "layout", layout } });
    await pause(5500);
    await request("reader_unmount", { current, capture: false });
  } catch (e) {
    report("CHIMERA_NETWORK FAIL " + (e?.code || "startup"));
  }
}
