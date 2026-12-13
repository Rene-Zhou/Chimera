import { useLayout } from "../state/layout";

/** 从浮层面板打开页面后自动关闭浮层（DESIGN §5.2）。焦点留给新打开的页面，不归还。 */
export function closeOverlay() {
  const s = useLayout.getState();
  if (s.overlay) s.patch({ overlay: null });
}
