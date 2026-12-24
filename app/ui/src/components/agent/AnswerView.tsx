/** 一条回答（DESIGN §4.13）：查阅过程、正文、引用卡片、提示与数据去向。 */
import { memo, useCallback, useEffect, useId, useRef, useState, type MouseEvent } from "react";
import { useTranslation } from "react-i18next";
import type { LucideIcon } from "lucide-react";
import { ArrowUpRight, Check, FileText, ListTree, LoaderCircle, Quote, Search, ShieldCheck, TriangleAlert, X } from "lucide-react";
import type { Answer, Citation, ToolStep } from "../../agent/types";
import { openSettings } from "../../app/desktop";
import { egressOf, explainError, isTrimmed, stepLabel } from "../../state/agentAnswer";
import { newConversation, openCitation, retryAnswer } from "../../state/agent";
import { activeProvider, isExposed, useAiConfig } from "../../state/aiConfig";
import { Icon } from "../Icon";
import { useLibrary } from "../../state/library";
import { Excerpts, OmittedHistory } from "./Excerpts";
import { Markdown } from "./Markdown";
import { destination } from "./parts";

const TOOL_ICON: Record<ToolStep["tool"], LucideIcon> = { search: Search, read: FileText, toc: ListTree, cite: Quote, open: ArrowUpRight };
/** 回答结束后，步骤多于此数时折叠。 */
const STEPS_SHOWN = 4;

function Step({ step, answer }: { step: ToolStep; answer: Answer }) {
  const { t } = useTranslation();
  const books = useLibrary((s) => s.books);
  const label = stepLabel(step, answer, (id) => books.find((b) => b.book === id)?.title ?? null);
  const running = step.state === "running";
  return (
    <li className="step" data-state={step.state}>
      {running ? <LoaderCircle className="i spin" aria-hidden="true" /> : <Icon icon={step.state === "failed" ? X : TOOL_ICON[step.tool]} />}
      <span className="k">{t(`agent.step.${step.tool}`)}</span>
      <span className="d" title={label}>{label}</span>
      {step.count !== undefined && <span className="m">{t("agent.step.count", { count: step.count })}</span>}
      {step.state === "failed" && <span className="m">{t("agent.step.failed")}</span>}
    </li>
  );
}

function Steps({ answer, running, started }: { answer: Answer; running: boolean; started: boolean }) {
  const { t } = useTranslation();
  const { steps } = answer;
  const list = (
    <ul className="steps" aria-label={t("agent.step.label")}>
      {steps.map((s) => <Step key={s.id} step={s} answer={answer} />)}
      {/* 没有进行中的步骤、正文也没开始时，说明仍在等待回应。 */}
      {running && !started && !steps.some((s) => s.state === "running") && (
        <li className="step" data-state="running">
          <LoaderCircle className="i spin" aria-hidden="true" />
          <span>{t("agent.step.waiting")}</span>
        </li>
      )}
    </ul>
  );
  if (!steps.length && (!running || started)) return null;
  if (running || steps.length <= STEPS_SHOWN) return list;
  return (
    <details className="steps-more">
      <summary><Icon icon={Check} size="sm" />{t("agent.step.summary", { count: steps.length })}</summary>
      {list}
    </details>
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

function EgressLine({ answer, running }: { answer: Answer; running: boolean }) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const id = useId();
  const detail = useRef<HTMLDivElement>(null);
  // 清单在按钮下方展开，可能被输入区挡住。
  useEffect(() => {
    if (open) detail.current?.scrollIntoView({ block: "nearest" });
  }, [open]);
  const egress = egressOf(answer);
  if (!egress) return null;
  const host = egress.hosts.map((h) => destination(h, t)).join("、");
  const count = egress.excerpts.length;
  const line = egress.uncertain === "all" ? "maybe" : "line";
  return (
    <>
      <div className="egress" data-testid="agent-egress">
        <Icon icon={ShieldCheck} size="sm" />
        <span>{count ? t(`agent.egress.${line}`, { host, count, chars: egress.chars }) : t(`agent.egress.${line}None`, { host })}{egress.history && egress.history.messages > 0 && t("agent.egress.history", { count: egress.history.messages, chars: egress.history.chars })}{egress.uncertain === "some" && t("agent.egress.lastUncertain")}</span>
        {!running && (
          <button aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}>
            {t(open ? "agent.egress.hide" : "agent.egress.show")}
          </button>
        )}
      </div>
      <OmittedHistory history={egress.history} />
      {open && (
        <div ref={detail} className="egress-detail" id={id}>
          <p>{t("agent.egress.also", { count: egress.requests })}</p>
          {count > 0 && <p>{t("agent.egress.untrusted")}</p>}
          <Excerpts items={egress.excerpts} />
        </div>
      )}
    </>
  );
}

/** 服务配置在别处改过：写明新的去向，用户点击才按它重新发送。 */
function Resend() {
  const { t } = useTranslation();
  const provider = useAiConfig((s) => activeProvider(s.config));
  if (!provider) return <button className="btn" onClick={() => void openSettings("agent")}>{t("agent.setup.open")}</button>;
  return (
    <>
      <p className="new-dest" data-testid="agent-new-dest">
        {t(isExposed(provider) ? "agent.resend.insecure" : "agent.resend.dest", { origin: provider.origin, model: provider.model })}
      </p>
      <button className="btn" onClick={() => void retryAnswer()}>{t("agent.resend.send")}</button>
      <button className="btn ghost" onClick={() => void openSettings("agent")}>{t("agent.resend.check")}</button>
    </>
  );
}

function Outcome({ answer, last }: { answer: Answer; last: boolean }) {
  const { t } = useTranslation();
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
              {view.action === "resend" ? <Resend /> : <button className="btn" onClick={() => void retryAnswer()}>{t("agent.retry")}</button>}
            </div>
          )}
        </div>
      </div>
    );
  }
  const text = answer.status === "complete" ? null : t(`agent.status.${answer.status}`);
  return (
    <>
      {text && <p className="a-note" data-tone="muted"><span>{text}</span></p>}
      {last && (
        <div className="acts quiet">
          <button className="btn ghost" onClick={() => void retryAnswer()}>{t("agent.retry")}</button>
        </div>
      )}
    </>
  );
}

export const AnswerView = memo(function AnswerView({ answer, running, last }: { answer: Answer; running: boolean; last: boolean }) {
  const { t } = useTranslation();
  const [hot, setHot] = useState<number | null>(null);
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
      <Steps answer={answer} running={running} started={Boolean(text)} />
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
      {text && <div className="answer"><Markdown text={answer.text} cite={cite} /></div>}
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
      <EgressLine answer={answer} running={running} />
      {!running && <Outcome answer={answer} last={last} />}
    </div>
  );
});
