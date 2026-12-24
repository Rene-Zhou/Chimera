/** 右栏问答面板的外框（DESIGN §4.13）。内容与手机共用，见 components/agent/AgentView.tsx。 */
import { useTranslation } from "react-i18next";
import { X } from "lucide-react";
import { AgentActions, AgentView } from "../components/agent/AgentView";
import { ResizeHandle } from "../components/ResizeHandle";
import { Icon } from "../components/Icon";
import { useAgent } from "../state/agent";
import { layoutLimits, toggleRight, useLayout } from "../state/layout";

export function AgentPanel({ overlay }: { overlay: boolean }) {
  const { t } = useTranslation();
  const width = useLayout((s) => s.rightWidth);
  const total = useLayout((s) => s.width);
  const history = useAgent((s) => s.view === "history");
  const w = overlay ? Math.min(width, total - 40) : width;
  return (
    <aside className={`panel right${overlay ? " overlay" : ""}`} style={{ width: w }} aria-label={t("agent.title")} data-testid="agent-panel">
      <div className="ph">
        <h2>{t(history ? "agent.history.title" : "agent.title")}</h2>
        <AgentActions className="ibtn" />
        <button className="ibtn" aria-label={t("common.close")} onClick={() => toggleRight()}>
          <Icon icon={X} />
        </button>
      </div>
      <AgentView cli />
      {!overlay && (
        <ResizeHandle side="right" width={width} min={layoutLimits.right.min} max={layoutLimits.right.max} label={t("panel.resize")} onChange={(v) => useLayout.getState().patch({ rightWidth: v })} />
      )}
    </aside>
  );
}
