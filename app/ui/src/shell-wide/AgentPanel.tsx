/** 右栏问答面板（DESIGN §4.13）。v2.0 只显示占位与引导：用本机 agent 通过命令行、Skill 或 MCP 查书。 */
import { useTranslation } from "react-i18next";
import { Copy, MessageCircleQuestionMark, X } from "lucide-react";
import { ResizeHandle } from "../components/ResizeHandle";
import { Icon } from "../components/Icon";
import { layoutLimits, toggleRight, useLayout } from "../state/layout";
import { toast } from "../state/ui";

export function AgentPanel({ overlay }: { overlay: boolean }) {
  const { t } = useTranslation();
  const width = useLayout((s) => s.rightWidth);
  const total = useLayout((s) => s.width);
  const w = overlay ? Math.min(width, total - 40) : width;
  const command = t("agent.command");
  return (
    <aside className={`panel right${overlay ? " overlay" : ""}`} style={{ width: w }} aria-label={t("agent.title")} data-testid="agent-panel">
      <div className="ph">
        <h2>{t("agent.title")}</h2>
        <button className="ibtn" aria-label={t("common.close")} onClick={() => toggleRight()}>
          <Icon icon={X} />
        </button>
      </div>
      <div className="pbody">
        <div className="agent-empty">
          <div className="badge">
            <Icon icon={MessageCircleQuestionMark} size="lg" />
          </div>
          <h3>{t("agent.placeholderTitle")}</h3>
          <p>{t("agent.placeholderBody")}</p>
          <div className="code">
            {command}
            <button
              className="ibtn"
              aria-label={t("agent.copy")}
              onClick={() => void navigator.clipboard?.writeText(command).then(() => toast(t("agent.copied")), () => {})}
            >
              <Icon icon={Copy} size="sm" />
            </button>
          </div>
          <ul>
            <li>{t("agent.skill")}</li>
            <li>{t("agent.mcp")}</li>
            <li>{t("agent.cite")}</li>
          </ul>
        </div>
      </div>
      {!overlay && (
        <ResizeHandle side="right" width={width} min={layoutLimits.right.min} max={layoutLimits.right.max} label={t("panel.resize")} onChange={(v) => useLayout.getState().patch({ rightWidth: v })} />
      )}
    </aside>
  );
}
