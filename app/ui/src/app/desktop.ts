import type { MouseEvent } from "react";
import { invokeCommand } from "../ipc/client";
import { flushSettings } from "../state/settings";
import { useUi, type SettingsSection } from "../state/ui";

/** 只允许外壳的空白标题区拖动原生窗口。 */
export function dragTitle(event: MouseEvent) {
  if (!window.chimeraMacWindow || event.button !== 0 || !(event.target instanceof Element)) return;
  if (event.target.closest("button, input, select, a, [role=menu]")) return;
  void invokeCommand("desktop_window", { action: event.detail === 2 ? "zoom" : "drag" }).catch(() => {});
}

/** macOS 由原生窗口管理焦点、关闭和最小化。 */
export async function openSettings(section: SettingsSection) {
  useUi.getState().set({ palette: false });
  if (typeof window !== "undefined" && window.chimeraMacWindow === "main") {
    await flushSettings();
    try {
      await invokeCommand("desktop_window", { action: section });
      return;
    } catch {
      // 系统无法创建窗口时仍可在主窗口内修改设置。
    }
  }
  useUi.getState().set({ settings: section });
}

/** 关闭设置窗口前先提交偏好。 */
export async function finishPreferences() {
  await flushSettings();
  await invokeCommand("desktop_window", { action: "close" });
}
