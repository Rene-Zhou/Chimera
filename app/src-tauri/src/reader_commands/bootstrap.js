// 只在移动端已授权的主文档内等待本代预检，不改变现有调用入口。
(() => {
  if (window !== window.top || !Object.hasOwn(window, "chimeraInvoke") ||
      !["tauri://localhost", "http://tauri.localhost"].includes(location.protocol + "//" + location.host) ||
      !["/", "/index.html"].includes(location.pathname)) return;
  let active = true;
  window.addEventListener("pagehide", () => { active = false; }, { once: true });
  const start = async () => {
    const deadline = performance.now() + 12000;
    let attempts = 0;
    while (active && performance.now() < deadline) {
      try {
        const batch = await window.chimeraInvoke("reader_poll", { request: { reply: null } });
        if (!active || !Array.isArray(batch) || batch.length > 32 || performance.now() >= deadline) return null;
        Object.defineProperty(window, "chimeraNativeReader", { value: 1 });
        return batch;
      } catch {
        const delay = attempts++ < 5 ? 15 : 50;
        await new Promise(resolve => setTimeout(resolve, delay));
      }
    }
    return null;
  };
  Object.defineProperty(window, "chimeraReaderStartup", {
    value: Promise.race([start(), new Promise(resolve => setTimeout(() => { active = false; resolve(null); }, 12000))])
  });
})();
