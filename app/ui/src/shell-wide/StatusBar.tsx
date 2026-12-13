/** 状态栏（DESIGN §4.16）：检索状态、目录与索引规模；右侧编码与“离线，无网络请求”。 */
import { useTranslation } from "react-i18next";
import { LoaderCircle } from "lucide-react";
import { useBooks } from "../state/books";
import { useSearch } from "../state/search";
import { useTabs } from "../state/tabs";

export function StatusBar() {
  const { t } = useTranslation();
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId));
  const session = useBooks((s) => (tab ? s.sessions[tab.session] : undefined));
  const toc = useBooks((s) => (tab ? s.data[tab.bookId]?.toc : undefined));
  const status = useSearch((s) => s.status);
  const progress = useSearch((s) => s.progress);
  const indexing = status === "running" && progress && progress.pages_total > 0;
  return (
    <footer className="status">
      {status === "running" && (
        <span className="ok">
          <LoaderCircle className="spin" aria-hidden="true" />
          {indexing ? t("status.indexing", { percent: Math.round((progress.pages_done / Math.max(1, progress.pages_total)) * 100) }) : t("status.searching")}
        </span>
      )}
      {session && toc?.status === "ready" && <span className="wide-only">{t("status.toc", { count: toc.value.nodes.length })}</span>}
      {session && <span className="wide-only">{t("status.keywords", { count: session.info.keyword_count })}</span>}
      <span className="sp" />
      {session && <span className="wide-only">{t("status.encoding", { encoding: session.info.encoding })}</span>}
      <span>{t("status.offline")}</span>
    </footer>
  );
}
