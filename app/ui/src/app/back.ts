/**
 * 系统返回（PRD U6，DESIGN §5.3 返回规则表）：Android 返回键与手势、iOS 由宿主转发的返回，经可取消的 `chimera-back`
 * 窗口事件进入（宿主沿用 `chimera-close` 的派发方式；事件未被取消时宿主执行平台默认行为，例如退到后台）。
 *
 * 先关闭对话框、命令面板与页内查找；手机外壳再按导航栈规则处理；宽屏外壳（平板）关闭浮层面板、退出专注，
 * 最后后退阅读历史。都不适用时返回 false，交给系统。
 */
import { dismissPopup } from "../reader/surface";
import { goHistory } from "../reader";
import { closeFind, useFind } from "../reader/find";
import { closeV1Import, useV1Import } from "../reader/v1Import";
import { useAgent } from "../state/agent";
import { closeOverlayPanel, setFocus, useLayout } from "../state/layout";
import { hooksCanGo } from "../state/readerHooks";
import { cancelDraft } from "../state/schemeDraft";
import { useSettings } from "../state/settings";
import { currentShell } from "../state/shell";
import { activeTab } from "../state/tabs";
import { useUi } from "../state/ui";
import { phoneBack } from "../shell-phone/nav";

export function systemBack(): boolean {
  // 返回等于拒绝发送。
  const confirm = useAgent.getState().confirm;
  if (confirm) {
    confirm.answer(false);
    return true;
  }
  const ui = useUi.getState();
  if (ui.palette) {
    ui.set({ palette: false });
    return true;
  }
  if (ui.klink) {
    ui.set({ klink: null });
    return true;
  }
  if (ui.settings) {
    if (useSettings.getState().draft) cancelDraft();
    ui.set({ settings: null });
    return true;
  }
  if (useV1Import.getState().open) {
    closeV1Import();
    return true;
  }
  if (currentShell() === "phone") return phoneBack();
  if (dismissPopup()) return true;
  const layout = useLayout.getState();
  if (layout.overlay) {
    closeOverlayPanel();
    return true;
  }
  if (useFind.getState().open) {
    closeFind();
    return true;
  }
  if (layout.focus) {
    setFocus(false);
    return true;
  }
  const tab = activeTab();
  if (tab?.kind === "page" && hooksCanGo(tab, -1)) return goHistory(tab.id, -1);
  return false;
}

/** 监听宿主的 `chimera-back`，处理后取消事件。返回注销函数。 */
export function watchSystemBack(): () => void {
  const onBack = (event: Event) => {
    if (systemBack()) event.preventDefault();
  };
  window.addEventListener("chimera-back", onBack);
  return () => window.removeEventListener("chimera-back", onBack);
}
