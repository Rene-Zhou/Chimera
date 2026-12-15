/**
 * 外壳选择（DESIGN §5.1、ARCHITECTURE §6）：按窗口宽和高用 {@link shellFor} 选择手机外壳或宽屏外壳。
 *
 * - 输入框获得焦点时冻结当前外壳：移动端软键盘会压低可视高度，平板横屏输入时不能因此切到手机外壳；
 * - 分屏拖动、折叠屏展开或折叠时尺寸连续变化，按短暂防抖后的最终尺寸切换一次；
 * - 两套外壳共用 `state/` 中的书、标签、搜索和设置，切换只换页面结构（状态映射见 shell-phone/nav.ts）。
 */
import { create } from "zustand";
import { shellFor, type Shell } from "../design";

/** 尺寸停止变化后再切换外壳的等待时间。 */
export const SHELL_SETTLE_MS = 120;

interface ShellState {
  shell: Shell;
  /** 视口尺寸（CSS px），只用于诊断与测试。 */
  width: number;
  height: number;
}

function viewport(): { width: number; height: number } {
  if (typeof window === "undefined") return { width: 1280, height: 800 };
  return { width: window.innerWidth, height: window.innerHeight };
}

function initial(): ShellState {
  const { width, height } = viewport();
  return { shell: shellFor(width, height), width, height };
}

export const useShell = create<ShellState>(initial);

/** 当前外壳（非 React 代码使用）。 */
export function currentShell(): Shell {
  return useShell.getState().shell;
}

/** 焦点在可编辑元素上：软键盘可能已经弹出，此时的视口高度不代表窗口形态。 */
export function editingText(active: Element | null = typeof document === "undefined" ? null : document.activeElement): boolean {
  if (!active) return false;
  if (active instanceof HTMLTextAreaElement) return true;
  if (active instanceof HTMLInputElement) return !["button", "checkbox", "radio", "range", "color", "submit", "reset"].includes(active.type);
  return active instanceof HTMLElement && active.isContentEditable;
}

/**
 * 计算下一次的外壳。编辑文字时只允许因宽度变化而切换（分屏、折叠），不因高度变化切换（软键盘）。
 */
export function nextShell(current: Shell, width: number, height: number, editing: boolean, lastHeight: number): Shell {
  const target = shellFor(width, height);
  if (!editing || target === current) return target;
  // 仅高度变化（宽度类没变）时保持原外壳。
  return shellFor(width, Math.max(height, lastHeight)) === current ? current : target;
}

/** 监听窗口尺寸，返回注销函数（App 挂载时调用一次）。`beforeSwitch` 在外壳改变之前同步调用。 */
export function watchShell(beforeSwitch?: (next: Shell) => void): () => void {
  let timer: ReturnType<typeof setTimeout> | null = null;
  const apply = () => {
    timer = null;
    const { width, height } = viewport();
    const s = useShell.getState();
    const shell = nextShell(s.shell, width, height, editingText(), s.height);
    if (shell === s.shell && width === s.width && height === s.height) return;
    if (shell !== s.shell) beforeSwitch?.(shell);
    useShell.setState({ shell, width, height: editingText() && shell === s.shell ? Math.max(height, s.height) : height });
  };
  const schedule = () => {
    if (timer) clearTimeout(timer);
    timer = setTimeout(apply, SHELL_SETTLE_MS);
  };
  // 失去焦点后按当前尺寸复核一次（软键盘收起后窗口可能已变化）。
  const onFocusOut = () => schedule();
  window.addEventListener("resize", schedule);
  window.addEventListener("orientationchange", schedule);
  document.addEventListener("focusout", onFocusOut);
  apply();
  return () => {
    if (timer) clearTimeout(timer);
    window.removeEventListener("resize", schedule);
    window.removeEventListener("orientationchange", schedule);
    document.removeEventListener("focusout", onFocusOut);
  };
}
