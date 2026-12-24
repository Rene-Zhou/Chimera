// 仅由 run.mjs 在临时 Vite 构建中加载。启动前先核对临时书库标记。
import { finishPreferences } from "../../app/ui/src/app/desktop";
import { invokeCommand } from "../../app/ui/src/ipc/client";
import { closeV1Import } from "../../app/ui/src/reader/v1Import";
import { activeTab } from "../../app/ui/src/state/tabs";
import { newConversation, useAgent } from "../../app/ui/src/state/agent";
import { patchAiConfig, saveProvider, useAiConfig } from "../../app/ui/src/state/aiConfig";
import { providerPresets } from "../../app/ui/src/state/agentRuntime";
import { showRight, toggleLeft, useLayout } from "../../app/ui/src/state/layout";

// 锁屏时 WebKit 会停掉动画帧和定时器。沿用桌面走查的 IPC 让出事件循环。
const tick = () => invokeCommand("settings_get");
const passed = [];
const report = status => invokeCommand("settings_merge", {
  patch: { "dev.agent.status": status, "dev.agent.passed": passed },
});
const config = () => useAiConfig.getState().config;
const button = selector => document.querySelector(selector);
const answer = () => useAgent.getState().messages.at(-1)?.message?.answer;
let stage = "启动";
async function wait(label, condition) {
  stage = label;
  const end = performance.now() + 20000;
  while (performance.now() < end) {
    const value = await condition();
    if (value) return value;
    await tick();
  }
  throw Error();
}

async function preferences() {
  await wait("独立设置窗口", () => button(".native #ai-providers") && config());
  if (config().enabled || config().providers.length !== 1 || config().providers[0].origin !== __ORIGIN__) throw Error();
  button('.native [role="switch"]').click();
  await wait("启用问答", () => config()?.enabled);
  await finishPreferences();
}

async function ask(cancel) {
  const chunks = new Map();
  const count = ({ detail }) => chunks.set(detail, (chunks.get(detail) ?? 0) + 1);
  window.addEventListener("agent-data", count);
  useAgent.setState({ draft: cancel ? "Stop this answer" : "What controls the beacon?" });
  (await wait("发送", () => button(".composer .send:not(.stop):enabled"))).click();
  if (cancel) {
    await wait("取消前收到首块", () => chunks.size && useAgent.getState().running);
    await report("partial");
    button(".composer .stop").click();
  }
  await wait("结束", () => !useAgent.getState().running);
  window.removeEventListener("agent-data", count);
  const a = answer();
  if (cancel) {
    if (a.status !== "cancelled" || chunks.size !== 1) throw Error();
    return;
  }
  stage = "分块 " + [...chunks.values()].join("/");
  if (chunks.size !== 3 || [...chunks.values()].at(-1) < 2) throw Error();
  stage = "引用";
  if (a.status !== "complete" || a.grounding !== "cited" || a.requests.length !== 3 ||
      a.steps.map(s => s.tool + "/" + s.state).join() !== "read/done,cite/done" ||
      a.text !== "The beacon is controlled by a brass shutter.[^1]" ||
      a.citations.length !== 1 || a.citations[0].number !== 1 ||
      a.citations[0].locator.book !== activeTab().bookId || a.citations[0].locator.path !== "/beacon.htm") throw Error();
  return [...chunks.values()].join("/");
}

async function main() {
  await wait("合成书", () => activeTab()?.ready && activeTab().bookId === __BOOK__ && config());
  closeV1Import();
  if (config().enabled || config().providers.length || window.chimeraMacWindow !== "main") throw Error();
  const save = ({ id, model, name, baseUrl, endpoint }) => saveProvider({
    preset: id, model, name, endpoint, baseUrl: __ORIGIN__ + new URL(baseUrl).pathname,
  });
  const first = await save(providerPresets[0]);
  if (useLayout.getState().leftOpen) toggleLeft();
  showRight();
  (await wait("问答引导", () => button('[data-kind="disabled"] .primary'))).click();
  await wait("跨窗口同步", () => config()?.enabled && button(".composer textarea"));
  await report("preferences");
  for (const [index, preset] of providerPresets.entries()) {
    const { id } = preset;
    stage = "预设 " + id;
    const provider = index === 0 ? first : await save(preset);
    await patchAiConfig({ activeProvider: provider.id });
    newConversation("book");
    const counts = await ask(false);
    passed.push({ id, counts });
    await report(id);
  }
  await ask(true);
  await report("cancelled");
}

if (window.chimeraMacWindow === "preferences") {
  // 设置窗口看不到自定义设置键，仅在提供方与本次随机端口匹配时操作。
  await preferences();
} else {
  await wait("临时库", async () => (await tick())["dev.agent.guard"] === __GUARD__);
  try {
    await main();
  } catch (error) {
    await report("FAIL " + stage + " " + (answer()?.error || error?.code || "assertion"));
  }
}
