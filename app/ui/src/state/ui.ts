/** 对话框、命令面板、提示条与非阻断提示。 */
import { create } from "zustand";
import type { FrameBinding } from "../bridge/connection";
import type { LeftView } from "./layout";

export type SettingsSection = "general" | "appearance" | "agent" | "keys";

export interface KlinkChoice {
  /** 来源绑定（标签、会话、BookId、加载代次、连接实例）；点击候选项时重新核对。 */
  binding: FrameBinding;
  type: "alink" | "klink";
  keywords: string[];
  /** 匹配到的目标：标题与书内路径。 */
  targets: { title: string; path: string; query?: string | null; fragment: string | null }[];
}

/** 非阻断提示（错误、外链未打开等）。提示条只用于已完成的操作（DESIGN §4.18）。 */
export interface Notice {
  id: number;
  tone: "info" | "warning" | "danger";
  text: string;
}

interface UiState {
  palette: boolean;
  settings: SettingsSection | null;
  klink: KlinkChoice | null;
  toast: { id: number; text: string } | null;
  notice: Notice | null;
  /** 请求聚焦某个左栏输入框（例如“搜本书”）。 */
  focusRequest: { view: LeftView; seq: number; query?: string } | null;
  set(p: Partial<Omit<UiState, "set">>): void;
}

export const useUi = create<UiState>((set) => ({
  palette: false,
  settings: null,
  klink: null,
  toast: null,
  notice: null,
  focusRequest: null,
  set(p) {
    set(p);
  },
}));

let ids = 0;
export function toast(text: string) {
  ids += 1;
  useUi.getState().set({ toast: { id: ids, text } });
}

export function notify(text: string, tone: Notice["tone"] = "warning") {
  ids += 1;
  useUi.getState().set({ notice: { id: ids, tone, text } });
}

export function requestFocus(view: LeftView, query?: string) {
  ids += 1;
  useUi.getState().set({ focusRequest: { view, seq: ids, ...(query !== undefined && { query }) } });
}
