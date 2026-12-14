import { setNonce } from "get-nonce";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./styles/app.css";
import "./i18n";
import { App } from "./app/App";

// Radix 对话框的滚动锁（react-style-singleton）会插入 <style>。主界面 CSP 不允许内联样式，
// 这里把 Tauri 注入的 nonce 交给它；没有 nonce（浏览器开发、测试）时不设置。
const nonce = document.getElementById("ch-nonce")?.nonce;
if (nonce) setNonce(nonce);

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

// 仅在构建时设置 VITE_CHIMERA_WALKTHROUGH=1 才打包（否则整段被常量折叠删除）：在真实应用里自动走查。
if (import.meta.env.VITE_CHIMERA_WALKTHROUGH === "1") {
  void import("./dev/walkthrough").then((m) => window.chimeraMacWindow === "preferences" ? m.checkPreferences() : m.runWalkthrough());
}
