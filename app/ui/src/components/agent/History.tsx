/** 历史对话：打开、重命名、删除。只存在本机。 */
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Pencil } from "lucide-react";
import type { ConversationSummary } from "../../../../ipc/agent";
import { relativeTime } from "../../lib/time";
import { loadConversations, openConversation, removeConversation, renameConversation, TITLE_MAX, useAgent } from "../../state/agent";
import { toast } from "../../state/ui";
import { Icon } from "../Icon";
import { ConfirmButton } from "./ConfirmButton";
import { useAgentBookTitle } from "./parts";

export function History() {
  const { t } = useTranslation();
  const list = useAgent((s) => s.list);
  return (
    <div className="agent-scroll" data-testid="agent-history">
      {list.status === "loading" && !list.items.length && <p className="a-empty" role="status">{t("common.loading")}</p>}
      {list.status === "error" && (
        <div className="a-note" data-tone="danger" role="alert">
          <div>
            <p>{t("agent.history.error")}</p>
            <div className="acts"><button className="btn" onClick={() => void loadConversations()}>{t("agent.reload")}</button></div>
          </div>
        </div>
      )}
      {list.status === "ready" && !list.items.length && <p className="a-empty">{t("agent.history.empty")}</p>}
      <ul className="convs" aria-label={t("agent.history.title")}>
        {list.items.map((c) => <Row key={c.id} item={c} />)}
      </ul>
      {list.items.length > 0 && <p className="hint">{t("agent.history.local")}</p>}
    </div>
  );
}

function Row({ item }: { item: ConversationSummary }) {
  const { t, i18n } = useTranslation();
  const [draft, setDraft] = useState<string | null>(null);
  const opening = useAgent((s) => s.opening === item.id);
  const current = useAgent((s) => s.conversation?.id === item.id);
  const book = useAgentBookTitle(item.scope.type === "book" ? item.scope.book : null);
  const scope = item.scope.type === "library" ? t("agent.scope.library") : book || t("agent.history.bookGone");
  const commit = () => {
    const title = draft;
    setDraft(null);
    if (title !== null && title.trim() && title.trim() !== item.title) void renameConversation(item.id, title);
  };
  return (
    <li className="conv" aria-current={current || undefined}>
      {draft === null ? (
        <button className="o" aria-busy={opening} onClick={() => void openConversation(item.id)}>
          <span className="t">{item.title}</span>
          <span className="p"><span className="b">{scope}</span><span>{relativeTime(item.updated_at, i18n.language)}</span></span>
        </button>
      ) : (
        <input
          autoFocus
          className="txt"
          value={draft}
          maxLength={TITLE_MAX}
          aria-label={t("agent.history.renameLabel")}
          onChange={(e) => setDraft(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.nativeEvent.isComposing && e.keyCode !== 229) commit();
            else if (e.key === "Escape") {
              setDraft(null);
              e.stopPropagation();
            }
          }}
          onBlur={commit}
        />
      )}
      <div className="acts">
        {draft === null && (
          <button className="ibtn" aria-label={t("agent.history.rename", { title: item.title })} onClick={() => setDraft(item.title)}>
            <Icon icon={Pencil} size="sm" />
          </button>
        )}
        <ConfirmButton
          icon
          label={t("agent.history.remove", { title: item.title })}
          confirm={t("agent.history.removeConfirm")}
          onConfirm={() => void removeConversation(item.id).then((ok) => ok && toast(t("agent.history.removed")))}
        />
      </div>
    </li>
  );
}
