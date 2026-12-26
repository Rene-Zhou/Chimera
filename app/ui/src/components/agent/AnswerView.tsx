/** 一条回答（DESIGN §4.13）：查阅进度、正文、引用卡片与提示。 */
import { memo, useCallback, useRef, useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import { ArrowUpRight, Copy, LoaderCircle, Search, TriangleAlert } from "lucide-react";
import type { Answer, Citation } from "../../agent/types";
import { openSettings } from "../../app/desktop";
import { explainError, isTrimmed, stepLabel } from "../../state/agentAnswer";
import { hasModel, newConversation, openCitation, retryAnswer, useModelReady } from "../../state/agent";
import { notify, toast } from "../../state/ui";
import { activeProvider, isExposed, useAiConfig } from "../../state/aiConfig";
import { Icon } from "../Icon";
import { useLibrary } from "../../state/library";
import { Markdown } from "./Markdown";

/** 只显示当前查阅项。正文开始流入后就不再显示等待提示。 */
function Progress({ answer }: { answer: Answer }) {
  const { t } = useTranslation();
  const books = useLibrary((s) => s.books);
  const step = answer.steps.find((s) => s.state === "running");
  if (!step && answer.text.trim()) return null;
  const label = step && stepLabel(step, answer, (id) => books.find((b) => b.book === id)?.title ?? null);
  return (
    <div className="step" role="status">
      <LoaderCircle className="i spin" aria-hidden="true" />
      <span className="k">{t(step ? `agent.step.${step.tool}` : "agent.step.waiting")}</span>
      {label && <span className="d" title={label}>{label}</span>}
    </div>
  );
}

const newTab = (e: MouseEvent) => e.metaKey || e.ctrlKey;

function CitationCard({ citation, hot, onHot }: { citation: Citation; hot: boolean; onHot: (n: number | null) => void }) {
  const { t } = useTranslation();
  const path = citation.section_path.length ? citation.section_path : [citation.title];
  const quote = citation.locator.quote;
  return (
    <button
      className="card"
      data-hl={hot || undefined}
      title={path.join(" › ")}
      onClick={(e) => void openCitation(citation.locator, newTab(e))}
      onMouseEnter={() => onHot(citation.number)}
      onMouseLeave={() => onHot(null)}
      onFocus={() => onHot(citation.number)}
      onBlur={() => onHot(null)}
    >
      <span className="h">
        <span className="cite-n" data-hl={hot || undefined} aria-label={t("agent.cite.label", { number: citation.number })}>{citation.number}</span>
        <span className="p">{path.slice(-2).join(" › ")}</span>
        <Icon icon={ArrowUpRight} size="sm" />
      </span>
      {quote && (
        <span className="q">
          {quote.prefix && <span className="ctx">{quote.prefix}</span>}
          <span>{quote.exact}</span>
          {quote.suffix && <span className="ctx">{quote.suffix}</span>}
        </span>
      )}
    </button>
  );
}

/** 服务配置在别处改过：写明新的去向，用户点击才按它重新发送。 */
function Resend() {
  const { t } = useTranslation();
  const provider = useAiConfig((s) => activeProvider(s.config));
  const ready = useModelReady();
  if (!hasModel(provider)) return <button className="btn" onClick={() => void openSettings("agent")}>{t("agent.setup.open")}</button>;
  return (
    <>
      <p className="new-dest" data-testid="agent-new-dest">
        {t(isExposed(provider) ? "agent.resend.insecure" : "agent.resend.dest", { origin: provider.origin, model: provider.model })}
      </p>
      <button className="btn" disabled={!ready} onClick={() => void retryAnswer()}>{t("agent.resend.send")}</button>
      <button className="btn ghost" onClick={() => void openSettings("agent")}>{t("agent.resend.check")}</button>
    </>
  );
}

/** 最后一条提问可以沿用原上下文重试。 */
export function Retry({ quiet = false }: { quiet?: boolean }) {
  const { t } = useTranslation();
  const ready = useModelReady();
  return <button className={quiet ? "btn ghost" : "btn"} disabled={!ready} onClick={() => void retryAnswer()}>{t("agent.retry")}</button>;
}

function Outcome({ answer, last, copy }: { answer: Answer; last: boolean; copy: (() => void) | null }) {
  const { t } = useTranslation();
  const copyButton = copy && (
    <button className="ibtn" aria-label={t("agent.copyAnswer")} title={t("agent.copyAnswer")} onClick={copy}>
      <Icon icon={Copy} size="sm" />
    </button>
  );
  if (answer.status === "error") {
    const view = explainError(answer);
    return (
      <div className="a-note" data-tone="danger" role="alert">
        <Icon icon={TriangleAlert} size="sm" />
        <div>
          <p>{t(`agent.error.${view.key}`, { status: view.status })}</p>
          {last && (
            <div className="acts">
              {(view.action === "key" || view.action === "settings") && (
                <button className="btn" onClick={() => void openSettings("agent")}>{t(view.action === "key" ? "agent.key.goto" : "agent.setup.open")}</button>
              )}
              {view.action === "new" && <button className="btn" onClick={() => newConversation()}>{t("agent.new")}</button>}
              {view.action === "resend" ? <Resend /> : <Retry />}
            </div>
          )}
          {copyButton}
        </div>
      </div>
    );
  }
  const text = answer.status === "complete" ? null : t(`agent.status.${answer.status}`);
  return (
    <>
      {text && <p className="a-note" data-tone="muted"><span>{text}</span></p>}
      {(last || copy) && (
        <div className="acts quiet">
          {last && <Retry quiet />}
          {copyButton}
        </div>
      )}
    </>
  );
}

export const AnswerView = memo(function AnswerView({ answer, running, last }: { answer: Answer; running: boolean; last: boolean }) {
  const { t } = useTranslation();
  const [hot, setHot] = useState<number | null>(null);
  const body = useRef<HTMLDivElement>(null);
  const copy = async () => {
    if (!body.current) return;
    try {
      await navigator.clipboard.writeText(body.current.innerText);
      toast(t("agent.copied"));
    } catch {
      notify(t("agent.copyFailed"));
    }
  };
  const { citations } = answer;
  const cite = useCallback(
    (number: number, key: string) => {
      const citation = citations.find((c) => c.number === number);
      // 没有核验记录的标记不显示。
      if (!citation) return null;
      return (
        <button
          key={key}
          className="cite-n"
          data-hl={hot === number || undefined}
          aria-label={t("agent.cite.marker", { number, title: citation.section_path.at(-1) ?? citation.title })}
          onClick={(e) => void openCitation(citation.locator, newTab(e))}
          onMouseEnter={() => setHot(number)}
          onMouseLeave={() => setHot(null)}
          onFocus={() => setHot(number)}
          onBlur={() => setHot(null)}
        >
          {number}
        </button>
      );
    },
    [citations, hot, t],
  );
  const text = answer.text.trim();
  const suggested = running ? undefined : citations.find((c) => c.number === answer.suggested);
  return (
    <div className="msg-a" data-testid="agent-answer" data-status={running ? "running" : answer.status} aria-busy={running}>
      {running && <Progress answer={answer} />}
      {!running && text && answer.grounding === "uncited" && (
        <p className="a-note" data-tone="warning" data-testid="agent-uncited">
          <Icon icon={TriangleAlert} size="sm" />
          <span>{t("agent.uncited")}</span>
        </p>
      )}
      {!running && answer.grounding === "not_found" && (
        <p className="a-note" data-tone="muted" data-testid="agent-not-found">
          <Icon icon={Search} size="sm" />
          <span>{t("agent.notFound")}</span>
        </p>
      )}
      {text && <div className="answer" ref={body}><Markdown text={answer.text} cite={cite} /></div>}
      {!running && isTrimmed(answer) && <p className="a-note" data-tone="muted" data-testid="agent-trimmed"><span>{t("agent.trimmed")}</span></p>}
      {citations.length > 0 && (
        <div className="cards" role="group" aria-label={t("agent.cite.list")}>
          {[...citations].sort((a, b) => a.number - b.number).map((c) => <CitationCard key={c.number} citation={c} hot={hot === c.number} onHot={setHot} />)}
        </div>
      )}
      {suggested && (
        <div className="acts suggested">
          <button className="btn" title={suggested.section_path.join(" › ") || suggested.title} onClick={(e) => void openCitation(suggested.locator, newTab(e))}>
            <Icon icon={ArrowUpRight} size="sm" />{t("agent.openSource")}
          </button>
          <span className="hint">{suggested.title}</span>
        </div>
      )}
      {!running && <Outcome answer={answer} last={last} copy={text ? copy : null} />}
    </div>
  );
});
