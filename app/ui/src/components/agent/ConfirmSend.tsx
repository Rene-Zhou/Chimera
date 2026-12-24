/** 发送前确认（PRD §7.3）：列出本次请求首次发送的原文片段，由用户决定是否发出。 */
import * as Dialog from "@radix-ui/react-dialog";
import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { charCount, historyOf } from "../../state/agentAnswer";
import { useAgent } from "../../state/agent";
import { Boundary } from "./Boundary";
import { Excerpts, OmittedHistory } from "./Excerpts";
import { destination } from "./parts";

/** 清单无法显示时按不发送处理，不能让用户在看不到内容的情况下放行。 */
export function ConfirmSend() {
  const pending = useAgent((s) => s.confirm);
  return <Boundary resetKey={pending} fallback={null} onError={() => pending?.answer(false)}><ConfirmDialog /></Boundary>;
}

function ConfirmDialog() {
  const { t } = useTranslation();
  const pending = useAgent((s) => s.confirm);
  const content = useRef<HTMLDivElement>(null);
  if (!pending) return null;
  const { request, insecure, answer } = pending;
  const fresh = request.fresh.flatMap((i) => request.excerpts[i] ?? []);
  const chars = fresh.reduce((n, e) => n + charCount(e.text), 0);
  const history = historyOf(request);
  const earlier = request.excerpts.length - fresh.length;
  return (
    <Dialog.Root open onOpenChange={(open) => !open && answer(false)}>
      <Dialog.Portal>
        <Dialog.Overlay className="overlay-wrap" style={{ zIndex: 56 }} />
        <Dialog.Content
          ref={content}
          className="dialog small send-confirm"
          style={{ zIndex: 57 }}
          data-testid="agent-confirm"
          aria-describedby="agent-confirm-d"
          // 对话框可能在用户打字时出现。焦点放在容器上，避免一次 Enter 误确认。
          onOpenAutoFocus={(e) => {
            e.preventDefault();
            content.current?.focus();
          }}
          onInteractOutside={(e) => e.preventDefault()}
        >
          <Dialog.Title asChild>
            <h2>{t("agent.confirm.title")}</h2>
          </Dialog.Title>
          <div id="agent-confirm-d">
            <p>{t("agent.confirm.body", { host: destination(request.host, t), model: request.model, count: fresh.length, chars })}{history && history.messages > 0 && t("agent.confirm.history", { count: history.messages, chars: history.chars })}</p>
            <OmittedHistory history={history} />
            {insecure && <p className="warn">{t("agent.confirm.insecure")}</p>}
            {earlier > 0 && <p>{t("agent.confirm.earlier", { count: earlier })}</p>}
          </div>
          <div className="list" tabIndex={0} role="group" aria-label={t("agent.confirm.list")}><Excerpts items={fresh} open /></div>
          <div className="foot">
            <button className="btn" onClick={() => answer(false)}>{t("agent.confirm.decline")}</button>
            <button className="btn primary" onClick={() => answer(true)}>{t("agent.confirm.send")}</button>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
