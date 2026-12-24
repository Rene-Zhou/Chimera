/** 原文片段清单：回答的数据去向与发送前确认共用。文字来自书页，只作为文本节点显示。 */
import { useTranslation } from "react-i18next";
import type { SentExcerpt } from "../../agent/types";
import { charCount } from "../../state/agentAnswer";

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
