/**
 * v1 数据导入引导：首次启动（尚未询问过、书库为空、桌面 macOS——v1 只有 macOS 桌面版；iOS、iPadOS 与
 * Android 按运行平台排除，不按屏幕宽度判断）时询问是否从 Chimera v1
 * 导入书库、书签与阅读位置；用户确认后调用 `import_v1`（只由这里的用户操作触发），显示结果。
 * 设置“通用”中可以再次打开。
 *
 * 契约没有“探测 v1 数据是否存在”的命令：`import_v1` 在找不到 v1 状态目录时返回 not_found，
 * 引导据此显示“没有找到 v1 数据”。见交付报告中的契约变更建议。
 */
import { create } from "zustand";
import { errorCode, invokeCommand, type ImportReport } from "../ipc/client";
import { isDesktopMac } from "../lib/platform";
import { useBookmarks } from "../state/bookmarks";
import { useLibrary } from "../state/library";
import { flushSettings, useSettings } from "../state/settings";

export type V1Phase = "ask" | "running" | "done" | "missing" | "error";

interface V1ImportState {
  open: boolean;
  phase: V1Phase;
  report: ImportReport | null;
  error: string | null;
  /** 首次启动自动弹出（关闭时记为 dismissed）。 */
  firstRun: boolean;
}

export const useV1Import = create<V1ImportState>(() => ({ open: false, phase: "ask", report: null, error: null, firstRun: false }));

/** 设置中“从 v1 导入…”（只在桌面 macOS 提供入口）。 */
export function openV1Import() {
  if (!isDesktopMac()) return;
  useV1Import.setState({ open: true, phase: "ask", report: null, error: null, firstRun: false });
}

/** 首次启动：满足条件时弹出引导。 */
export function maybePromptV1Import(mac = isDesktopMac()): boolean {
  const s = useSettings.getState();
  if (!mac || s.v1Import !== null) return false;
  const lib = useLibrary.getState();
  if (lib.status === "ready" && lib.books.length > 0) return false;
  useV1Import.setState({ open: true, phase: "ask", report: null, error: null, firstRun: true });
  return true;
}

/** 关闭引导；首次启动且未导入时记为“暂不导入”，不再自动弹出。 */
export function closeV1Import() {
  const s = useV1Import.getState();
  if (s.phase === "running") return;
  if (s.firstRun && s.phase !== "done") useSettings.getState().set("v1Import", "dismissed");
  useV1Import.setState({ open: false });
}

/** 用户确认导入。 */
export async function runV1Import(): Promise<void> {
  if (useV1Import.getState().phase === "running") return;
  useV1Import.setState({ phase: "running", error: null, report: null });
  try {
    // 先保存尚在防抖期的用户设置，避免刷新时被旧值覆盖。
    await flushSettings();
    const report = await invokeCommand("import_v1", {});
    // 导入可能带来书、书签、位置与设置：刷新缓存。
    useBookmarks.getState().reset();
    void useLibrary.getState().refresh();
    if (report.settings) {
      try {
        const raw = await invokeCommand("settings_get");
        useSettings.getState().hydrate(raw);
      } catch {
        // 下次启动时生效。
      }
    }
    useSettings.getState().set("v1Import", "done");
    useV1Import.setState({ phase: "done", report });
  } catch (e) {
    const code = errorCode(e);
    if (code === "not_found" || code === "invalid_input") {
      useV1Import.setState({ phase: "missing" });
      if (useV1Import.getState().firstRun) useSettings.getState().set("v1Import", "dismissed");
    } else useV1Import.setState({ phase: "error", error: code });
  }
}
