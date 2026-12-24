/** 原文片段清单：回答的数据去向与发送前确认共用。文字来自书页，只作为文本节点显示。 */
import { useTranslation } from "react-i18next";
import type { SentExcerpt } from "../../agent/types";
import { charCount, type SentHistory } from "../../state/agentAnswer";

/** 接在片段统计之后：随请求重发的历史对话。 */
export function SentHistoryLine({ history }: { history: SentHistory }) {
  const { t } = useTranslation();
  return <>{t("agent.egress.history", { count: history.messages, chars: history.chars })}</>;
}

export function Excerpts({ items, open = false }: { items: SentExcerpt[]; open?: boolean }) {
  const { t } = useTranslation();
  return (
    <ol className="excerpts">
      {items.map((e, i) => (
        <li key={i}>
          <details open={open}>
            <summary>
              <span className="t">{e.title || e.path}</span>
              <span className="m">{t(`agent.source.${e.source}`)} · {t("agent.egress.chars", { count: charCount(e.text) })}</span>
            </summary>
            <div className="x">{e.text}</div>
          </details>
        </li>
      ))}
    </ol>
  );
}
