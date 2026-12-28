/** 读屏播报：流式回答按整句、限频播报，结束时补上余下内容与结果。消息区本身不是 live region，避免逐字朗读。 */
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { Answer } from "../../agent/types";
import { sentenceEnd, speakable } from "../../state/agentAnswer";

const EVERY_MS = 2000;

export function Announcer({ answer, running }: { answer: Answer; running: boolean }) {
  const { t } = useTranslation();
  const [said, setSaid] = useState("");
  /** 已播报的前缀。运行时每一轮会清空正文重新开始，前缀不再吻合时从头播报。 */
  const spoken = useRef("");
  const at = useRef(0);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const latest = useRef(answer);
  latest.current = answer;

  useEffect(() => {
    const speak = () => {
      timer.current = null;
      const text = latest.current.text;
      const from = text.startsWith(spoken.current) ? spoken.current.length : 0;
      const end = sentenceEnd(text, from);
      if (end <= from) return;
      const chunk = speakable(text.slice(from, end));
      spoken.current = text.slice(0, end);
      at.current = Date.now();
      if (chunk) setSaid(chunk);
    };
    if (!running) {
      if (timer.current) clearTimeout(timer.current);
      timer.current = null;
      const { text } = latest.current;
      const rest = speakable(text.slice(text.startsWith(spoken.current) ? spoken.current.length : 0));
      spoken.current = text;
      const { status, citations } = latest.current;
      // 错误由提示本身的 alert 播报。
      const outcome = status === "error" ? "" : status === "complete" ? t("agent.live.done", { count: citations.length }) : t(`agent.status.${status}`);
      setSaid([rest, outcome].filter(Boolean).join(" "));
      return;
    }
    if (timer.current) return;
    timer.current = setTimeout(speak, Math.max(0, EVERY_MS - (Date.now() - at.current)));
  }, [answer.text, running, t]);
  useEffect(() => () => {
    if (timer.current) clearTimeout(timer.current);
  }, []);
  return <div className="sr" role="status" aria-live="polite" data-testid="agent-live">{said}</div>;
}
