/** 输入区（DESIGN §4.13）：上下文胶囊、输入框、范围与发送或停止。 */
import { useEffect, useLayoutEffect, useMemo, useRef, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { ArrowUp, FileText, Plus, Square, TextSelect, TriangleAlert, X } from "lucide-react";
import type { ContextItem } from "../../agent/types";
import type { Provider } from "../../../../ipc/agent";
import { attachedContext, availableContext, hasModel, openConversationBook, pageKey, prepareEpoch, QUESTION_MAX, requestAgentFocus, resolveTarget, sendQuestion, setAgentScope, stopAnswer, useAgent, useModelReady } from "../../state/agent";
import { isExposed } from "../../state/aiConfig";
import { useBooks } from "../../state/books";
import { useLibrary } from "../../state/library";
import { useTabs } from "../../state/tabs";
import { toast } from "../../state/ui";
import { Icon } from "../Icon";
import { KeyBanner } from "./KeyStatus";
import { ModelPicker } from "./ModelPicker";
import { useAgentBookTitle } from "./parts";

/** 当前提问范围，随标签、书库和会话变化。 */
export function useTarget() {
  const bound = useAgent((s) => s.bound);
  const scope = useAgent((s) => s.scope);
  const tabs = useTabs((s) => s.tabs);
  const activeId = useTabs((s) => s.activeId);
  const sessions = useBooks((s) => s.sessions);
  const library = useLibrary((s) => s.books);
  return useMemo(() => resolveTarget({ bound, scope, tabs, activeId, sessions, library }), [bound, scope, tabs, activeId, sessions, library]);
}

function Chip({ item, onRemove }: { item: ContextItem; onRemove: () => void }) {
  const { t } = useTranslation();
  const selection = item.kind === "selection";
  const text = selection ? item.text!.replace(/\s+/g, " ") : item.title || item.locator.path;
  return (
    <span className="ctx-chip" title={text}>
      <Icon icon={selection ? TextSelect : FileText} size="sm" />
      <span className="k">{t(selection ? "agent.context.selection" : "agent.context.page")}</span>
      <span className="t">{text}</span>
      <button className="ibtn" aria-label={t(selection ? "agent.context.removeSelection" : "agent.context.removePage")} onClick={onRemove}>
        <Icon icon={X} size="sm" />
      </button>
    </span>
  );
}

const FOCUS_MS = 1000;

/** 软键盘没有 Shift+Enter，触屏上 Enter 换行，由按钮发送。 */
const touchInput = () => typeof matchMedia === "function" && matchMedia("(hover: none) and (pointer: coarse)").matches;

export function Composer({ provider }: { provider: Provider | null }) {
  const { t } = useTranslation();
  const draft = useAgent((s) => s.draft);
  const running = useAgent((s) => s.running);
  const scope = useAgent((s) => s.scope);
  const bound = useAgent((s) => s.bound);
  const ready = useModelReady();
  const epochFailed = useAgent((s) => s.epochFailed);
  const focusAt = useAgent((s) => s.focusAt);
  const dismissedPage = useAgent((s) => s.dismissedPage);
  const dismissedSelection = useAgent((s) => s.dismissedSelection);
  const target = useTarget();
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId) ?? null);
  const library = useLibrary((s) => s.books);
  const sessions = useBooks((s) => s.sessions);
  const data = useBooks((s) => s.data);
  const area = useRef<HTMLTextAreaElement>(null);
  const available = availableContext(target, tab, library, { sessions, data });
  const attached = attachedContext(available, { dismissedPage, dismissedSelection });
  const boundBook = bound?.type === "book" ? bound.book : null;
  const boundTitle = useAgentBookTitle(boundBook);

  useEffect(() => {
    if (Date.now() - focusAt > FOCUS_MS) return;
    useAgent.setState({ focusAt: 0 });
    // 触屏上不主动弹出软键盘。
    if (!touchInput()) area.current?.focus({ preventScroll: true });
  }, [focusAt]);
  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [draft]);

  const send = () => {
    if (!running) void sendQuestion();
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    // 输入法组字时的 Enter 是选词。WebKit 在 compositionend 之后才发出这次按键，以 keyCode 229 识别。
    if (e.key !== "Enter" || e.nativeEvent.isComposing || e.keyCode === 229 || e.shiftKey || e.altKey) return;
    if (touchInput() && !e.metaKey && !e.ctrlKey) return;
    e.preventDefault();
    if (!e.repeat) send();
  };

  if (target.state === "missing" || target.state === "closed") {
    const title = boundTitle || t("agent.book.unknown");
    return (
      <div className="composer" data-testid="agent-composer">
        <div className="a-note" data-tone="warning" data-testid="agent-book-state">
          <Icon icon={TriangleAlert} size="sm" />
          <div>
            <p>{t(target.state === "missing" ? "agent.book.missing" : "agent.book.closed", { title })}</p>
            {target.state === "closed" && (
              <div className="acts">
                <button className="btn" onClick={() => void openConversationBook(target.book)}>{t("agent.book.open")}</button>
              </div>
            )}
          </div>
        </div>
      </div>
    );
  }

  const choose = (next: "book" | "library") => {
    if (next === effective) return;
    if (bound) toast(t("agent.scope.switched"));
    setAgentScope(next);
  };
  const effective = target.state === "ready" ? target.stored.type : scope;
  const empty = !draft.trim();
  const active = hasModel(provider) ? provider : null;
  return (
    <div className="composer" data-testid="agent-composer">
      {active && <KeyBanner provider={active} />}
      {epochFailed && (
        <div className="a-note" data-tone="danger" role="alert" data-testid="agent-epoch-failed">
          <Icon icon={TriangleAlert} size="sm" />
          <div>
            <p>{t("agent.epochFailed")}</p>
            <div className="acts">
              <button className="btn" onClick={() => void prepareEpoch().then(() => { if (useAgent.getState().epoch !== null) requestAgentFocus(); })}>{t("agent.reload")}</button>
            </div>
          </div>
        </div>
      )}
      {boundBook && tab && tab.bookId !== boundBook && <p className="hint">{t("agent.book.other", { title: boundTitle })}</p>}
      {(attached.length > 0 || available.page) && (
        <div className="ctx-chips" role="group" aria-label={t("agent.context.label")}>
          {attached.map((item) => (
            <Chip
              key={item.kind}
              item={item}
              onRemove={() => {
                useAgent.setState(item.kind === "page" ? { dismissedPage: pageKey(item) } : { dismissedSelection: item.text! });
                area.current?.focus({ preventScroll: true });
              }}
            />
          ))}
          {available.page && !attached.some((c) => c.kind === "page") && (
            <button className="ctx-chip add" onClick={() => useAgent.setState({ dismissedPage: null })}>
              <Icon icon={Plus} size="sm" />
              {t("agent.context.addPage")}
            </button>
          )}
        </div>
      )}
      <div className="cbox">
        <textarea
          id="agent-question"
          ref={area}
          rows={2}
          value={draft}
          maxLength={QUESTION_MAX}
          disabled={target.state === "none"}
          placeholder={t(target.state === "none" ? "agent.input.noBook" : effective === "library" ? "agent.input.library" : "agent.input.book")}
          aria-label={t("agent.input.label")}
          onChange={(e) => useAgent.setState({ draft: e.target.value })}
          onKeyDown={onKeyDown}
        />
        {running ? (
          <button className="send stop" aria-label={t("agent.stop")} disabled={running.stopping} onClick={stopAnswer}>
            <Icon icon={Square} size="sm" />
          </button>
        ) : (
          <button className="send" aria-label={t("agent.send")} disabled={empty || !ready || target.state !== "ready"} onClick={send}>
            <Icon icon={ArrowUp} />
          </button>
        )}
      </div>
      {active && isExposed(active) && (
        <span className="dest" data-testid="agent-dest">
          <Icon icon={TriangleAlert} size="sm" />
          <span>{t("agent.dest.insecure", { host: active.host })}</span>
        </span>
      )}
      <div className="cbar">
        <div className="scope" role="group" aria-label={t("agent.scope.label")}>
          {(["book", "library"] as const).map((v) => (
            <button key={v} aria-pressed={effective === v} disabled={v === "book" && !tab && effective !== "book"} title={bound && v !== effective ? t("agent.scope.hint") : undefined} onClick={() => choose(v)}>
              {t(`agent.scope.${v}`)}
            </button>
          ))}
        </div>
        <ModelPicker provider={provider} area={area} />
      </div>
    </div>
  );
}
