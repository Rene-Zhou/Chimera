/** 问答整页（模态，DESIGN §4.13、§5.3）。内容与宽屏问答栏共用，这里只放标题栏。 */
import { useTranslation } from "react-i18next";
import { AgentActions, AgentView } from "../components/agent/AgentView";
import { useAgent } from "../state/agent";
import { navUp } from "./nav";

export function AgentScreen() {
  const { t } = useTranslation();
  const history = useAgent((s) => s.view === "history");
  return (
    <>
      <div className="ph-modal-top">
        <h2 id="ph-agent-title">{t(history ? "agent.history.title" : "agent.title")}</h2>
        <div className="r">
          <AgentActions className="ph-tbtn" />
          <button className="ph-txtbtn b" onClick={() => navUp()}>{t("common.done")}</button>
        </div>
      </div>
      <AgentView />
    </>
  );
}
