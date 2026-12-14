import type { LucideIcon } from "lucide-react";
import { iconStroke } from "../design";

/** Lucide 图标（DESIGN §3.11：描边 1.75，桌面 16px，活动栏 18px）。纯装饰，读屏名称由按钮提供。 */
export function Icon({ icon: Cmp, size }: { icon: LucideIcon; size?: "sm" | "lg" }) {
  return <Cmp className={size ? `i ${size}` : "i"} strokeWidth={iconStroke} aria-hidden="true" focusable="false" />;
}
