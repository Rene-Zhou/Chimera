import { useOverlayRect } from "./ReadingSurface";
import { useEffect, useRef } from "react";
import { useUi } from "../state/ui";

/** 提示条（DESIGN §4.18）：只确认已完成的操作，2.6s 自动消失。 */
export function Toast() {
  const toast = useUi((s) => s.toast);
  const ref = useRef<HTMLDivElement>(null);
  useOverlayRect(ref, "app.toast", Boolean(toast));
  useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(() => {
      if (useUi.getState().toast?.id === toast.id) useUi.getState().set({ toast: null });
    }, 2600);
    return () => clearTimeout(timer);
  }, [toast]);
  if (!toast) return null;
  return (
    <div ref={ref} className="toast" role="status">
      {toast.text}
    </div>
  );
}
