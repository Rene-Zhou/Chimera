/** 原文片段清单：回答的数据去向与发送前确认共用。文字来自书页，只作为文本节点显示。 */
import { useTranslation } from "react-i18next";
import type { SentExcerpt } from "../../agent/types";
import { charCount, type SentHistory } from "../../state/agentAnswer";
import { useAgentBookTitle } from "./parts";

/** 一段原文。展开后列出随它发送的全部字段。`open` 时先显示正文，其余字段再点一次展开。 */
function Excerpt({ item, open }: { item: SentExcerpt; open: boolean }) {
  const { t } = useTranslation();
  const book = useAgentBookTitle(item.book);
  return (
    <details open={open}>
      <summary>
        {book && <span className="b">{book}</span>}
        <span className="t">{item.title || item.path}</span>
        <span className="m">{t(`agent.source.${item.source}`)} · {t("agent.egress.chars", { count: charCount(item.text) })}</span>
      </summary>
      <div className="x">{item.text}</div>
      <details className="fields" open={!open}>
        <summary>{t("agent.excerpt.fields")}</summary>
        <dl>
          <dt>{t("agent.excerpt.book")}</dt>
          <dd className="id">{item.book}</dd>
          <dt>{t("agent.excerpt.path")}</dt>
          <dd>{item.path}</dd>
          <dt>{t("agent.excerpt.title")}</dt>
          <dd>{item.title || t("agent.excerpt.empty")}</dd>
        </dl>
      </details>
    </details>
  );
}

export function Excerpts({ items, open = false }: { items: SentExcerpt[]; open?: boolean }) {
  return <ol className="excerpts">{items.map((e, i) => <li key={i}><Excerpt item={e} open={open} /></li>)}</ol>;
}

/** 说明有几轮旧对话没有发送。 */
export function OmittedHistory({ history }: { history: SentHistory | null }) {
  const { t } = useTranslation();
  if (!history?.omitted) return null;
  return <p className="omitted" data-testid="agent-omitted">{t("agent.egress.omitted", { count: history.omitted })}</p>;
}
