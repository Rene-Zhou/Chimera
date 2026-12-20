/**
 * 阅读页正文横滑（DESIGN §5.3 手势汇总）：右滑与系统返回相同（先退阅读历史，退到头回上一层），左滑是阅读历史前进。
 * 滑动时显示提示胶囊，超过 {@link PHONE_SWIPE_THRESHOLD}px 松手生效。手势来自现有 bridge `swipe` 消息（书页内可横向滚动的
 * 表格已由 bridge 让出）；触控板的滚轮横滑仍按宽屏规则处理。
 */
import { create } from "zustand";
import { currentShell } from "../state/shell";
import { phoneBack, phoneForward, topScreen, usePhoneNav } from "./nav";

export const PHONE_SWIPE_THRESHOLD = 70;
/** 没有收到手势结束（touchcancel 不上报）时自动收起提示。 */
const STALE_MS = 1200;

export interface PhoneSwipe {
  /** 累计位移：负值是右滑（后退），正值是左滑（前进）。 */
  dx: number;
  active: boolean;
}

export const usePhoneSwipe = create<PhoneSwipe>(() => ({ dx: 0, active: false }));

let stale: ReturnType<typeof setTimeout> | null = null;

function clear() {
  if (stale) clearTimeout(stale);
  stale = null;
  usePhoneSwipe.setState({ dx: 0, active: false });
}

/** 处理一次横滑更新。返回 true 表示由手机外壳处理。 */
export function phoneSwipe(_tabId: string, dx: number, end: boolean, wheel: boolean): boolean {
  if (currentShell() !== "phone" || wheel) return false;
  if (topScreen(usePhoneNav.getState().stack).kind !== "reader" || usePhoneNav.getState().sheet) {
    clear();
    return true;
  }
  if (!end) {
    if (stale) clearTimeout(stale);
    stale = setTimeout(clear, STALE_MS);
    usePhoneSwipe.setState({ dx, active: true });
    return true;
  }
  clear();
  if (dx <= -PHONE_SWIPE_THRESHOLD) phoneBack();
  else if (dx >= PHONE_SWIPE_THRESHOLD) phoneForward();
  return true;
}

/** 测试用。 */
export function resetPhoneSwipe() {
  clear();
}
