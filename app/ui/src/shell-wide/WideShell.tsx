/**
 * 宽屏外壳（DESIGN §5.2）：标题栏 / 活动栏 | 左栏 | 标签 + 文档区 | 问答栏 / 状态栏。
 * 宽度 < 840 时两侧改为浮层，同一时间最多一个；问答栏在文档区 ≥ 560 时停靠（`computeDocking`）。
 * 手机外壳（shell-phone）在第 4 阶段实现；窄于 600 的窗口暂时也用本外壳的浮层模式。
 */
import { useEffect, useRef } from "react";
import { useCanCover } from "../reader/surface";
import { breakpoints, shellFor } from "../design";
import { closeOverlayPanel, docking, leftVisible, rightVisible, useLayout } from "../state/layout";
import { editingText } from "../state/shell";
import { ActivityBar } from "./ActivityBar";
import { AgentPanel } from "./AgentPanel";
import { DocumentArea } from "./DocumentArea";
import { LeftPanel } from "./LeftPanel";
import { StatusBar } from "./StatusBar";
import { TitleBar } from "./TitleBar";

export function WideShell() {
  const canCover = useCanCover();
  const layout = useLayout();
  const main = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = main.current;
    if (!el) return;
    const ro = new ResizeObserver(([entry]) => {
      if (!entry) return;
      const width = Math.round(entry.contentRect.width);
      // 视口即将切到手机外壳时，防抖期间保持上次宽屏宽度，避免切壳前改变停靠/浮层状态。
      if (shellFor(width, window.innerHeight) === "wide" || (editingText() && width >= breakpoints.medium)) {
        useLayout.getState().setWidth(width);
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const d = docking(layout);
  const showLeft = leftVisible(layout);
  const showRight = rightVisible(layout);
  const overlayOpen = (showLeft && !d.leftDock) || (showRight && !d.rightDock);

  return (
    <div className="app" data-focus={layout.focus} data-testid="app">
      <TitleBar />
      <div className="main" ref={main}>
        {!layout.focus && <ActivityBar />}
        {showLeft && (d.leftDock || canCover) && <LeftPanel overlay={!d.leftDock} />}
        <DocumentArea />
        {showRight && (d.rightDock || canCover) && <AgentPanel overlay={!d.rightDock} />}
        {overlayOpen && canCover && <div className="scrim" onClick={closeOverlayPanel} />}
      </div>
      {!layout.focus && <StatusBar />}
    </div>
  );
}
