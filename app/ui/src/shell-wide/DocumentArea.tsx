/** 文档区：提示、标签栏、页面工具栏、书页 iframe（每个书页标签一个）、书籍首页或空状态。 */
import { useTranslation } from "react-i18next";
import { Scan, X } from "lucide-react";
import { BookHome } from "../components/BookHome";
import { ContentFrame, langForLcid } from "../components/ContentFrame";
import { EmptyState } from "../components/EmptyState";
import { Icon } from "../components/Icon";
import { useBooks } from "../state/books";
import { setFocus, useLayout } from "../state/layout";
import { useTabs } from "../state/tabs";
import { useUi } from "../state/ui";
import { FindBar } from "../reader/FindBar";
import { SwipeIndicator } from "../reader/SwipeIndicator";
import { usePageVars } from "../reader/theme";
import { PageBar } from "./PageBar";
import { TabBar } from "./TabBar";

export function DocumentArea() {
  const { t } = useTranslation();
  const tabs = useTabs((s) => s.tabs);
  const activeId = useTabs((s) => s.activeId);
  const sessions = useBooks((s) => s.sessions);
  const focus = useLayout((s) => s.focus);
  const notice = useUi((s) => s.notice);
  const active = tabs.find((x) => x.id === activeId) ?? null;
  const pageVars = usePageVars();

  return (
    <section className="center" aria-label={t("doc.label")}>
      {notice && (
        <div className="notice" data-tone={notice.tone} role={notice.tone === "danger" ? "alert" : "status"}>
          <span className="t">{notice.text}</span>
          <button className="ibtn" aria-label={t("common.dismiss")} onClick={() => useUi.getState().set({ notice: null })}>
            <Icon icon={X} size="sm" />
          </button>
        </div>
      )}
      <TabBar />
      {active && <PageBar tab={active} />}
      {active?.kind === "page" && <FindBar tab={active} />}
      <div className="doc" style={pageVars}>
        {tabs
          .filter((x) => x.kind === "page")
          .map((x) => (
            <ContentFrame key={`${x.id}:${x.session}`} tab={x} active={x.id === activeId} lang={langForLcid(sessions[x.session]?.info.lcid)} />
          ))}
        {active?.kind === "page" && <SwipeIndicator tabId={active.id} />}
        {active?.kind === "home" && (
          <div className="sys-scroll">
            <BookHome key={active.session} tab={active} />
          </div>
        )}
        {!active && (
          <div className="sys-scroll">
            <EmptyState />
          </div>
        )}
      </div>
      {focus && (
        <button className="btn focus-exit" onClick={() => setFocus(false)} title={t("focus.exitHint")}>
          <Icon icon={Scan} size="sm" />
          {t("focus.exit")}
        </button>
      )}
    </section>
  );
}
