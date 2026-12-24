/** 问答面板内容（DESIGN §4.13）。宽屏右栏与手机整页共用，外壳只提供标题栏与容器。 */
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { ArrowDown, Copy, History as HistoryIcon, MessageCircleQuestionMark, SquarePen, TriangleAlert } from "lucide-react";
import type { StoredMessage } from "../../agent/types";
import { openSettings } from "../../app/desktop";
import { chatScroll, loadOlderMessages, newConversation, retryAnswer, setAgentView, useAgent, type ChatMessage } from "../../state/agent";
import { activeProvider, loadAiConfig, useAiConfig } from "../../state/aiConfig";
import { toast } from "../../state/ui";
import { Icon } from "../Icon";
import { AnswerView } from "./AnswerView";
import { Announcer } from "./Announcer";
import { Boundary } from "./Boundary";
import { Composer, useTarget } from "./Composer";
import { History } from "./History";
import { PlainText } from "./Markdown";

/** 标题栏上的“新对话”与“历史”。 */
export function AgentActions({ className }: { className: string }) {
  const { t } = useTranslation();
  const view = useAgent((s) => s.view);
  const fresh = useAgent((s) => s.messages.length === 0);
  return (
    <>
      <button className={className} aria-label={t("agent.new")} title={t("agent.new")} disabled={fresh && view === "chat"} onClick={() => newConversation()}>
        <Icon icon={SquarePen} />
      </button>
      <button className={className} aria-label={t("agent.history.title")} title={t("agent.history.title")} aria-pressed={view === "history"} onClick={() => setAgentView(view === "history" ? "chat" : "history")}>
        <Icon icon={HistoryIcon} />
      </button>
    </>
  );
}

export function AgentView({ cli = false }: { cli?: boolean }) {
  const { t } = useTranslation();
  const view = useAgent((s) => s.view);
  return (
    <div className="agent" data-view={view}>
      <Boundary
        resetKey={view}
        fallback={(retry) => (
          <div className="agent-scroll">
            <div className="agent-empty" role="alert">
              <h3>{t("agent.broken.panel")}</h3>
              <div className="acts"><button className="btn" onClick={retry}>{t("agent.broken.retry")}</button></div>
            </div>
          </div>
        )}
      >
        {view === "history" ? <History /> : <Chat cli={cli} />}
      </Boundary>
    </div>
  );
}

function Chat({ cli }: { cli: boolean }) {
  const { t } = useTranslation();
  const { status, config, error } = useAiConfig();
  const messages = useAgent((s) => s.messages);
  const unavailable = useAgent((s) => s.unavailable);
  const unsaved = useAgent((s) => s.unsaved);
  const provider = activeProvider(config);
  useEffect(() => {
    if (useAiConfig.getState().status === "idle") void loadAiConfig();
  }, []);

  if (!config) {
    return (
      <div className="agent-scroll">
        {status === "error" ? (
          <div className="agent-empty" role="alert">
            <h3>{t(error === "credential_unavailable" ? "agent.config.keychain" : "agent.config.error")}</h3>
            <div className="acts"><button className="btn" onClick={() => void loadAiConfig()}>{t("agent.reload")}</button></div>
          </div>
        ) : (
          <p className="a-empty" role="status">{t("common.loading")}</p>
        )}
      </div>
    );
  }
  const setup = !config.enabled ? "disabled" : !provider ? "unconfigured" : null;
  return (
    <>
      {messages.length ? <Messages messages={messages} /> : setup ? <div className="agent-scroll"><Setup kind={setup} cli={cli} /></div> : <Welcome />}
      {unsaved && <p className="a-note bar" data-tone="warning" role="status"><Icon icon={TriangleAlert} size="sm" /><span>{t("agent.unsaved")}</span></p>}
      {unavailable && <p className="a-note bar" data-tone="danger" role="alert"><Icon icon={TriangleAlert} size="sm" /><span>{t("agent.unavailable")}</span></p>}
      {provider && !setup ? (
        <Composer provider={provider} />
      ) : messages.length > 0 && (
        <div className="composer">
          <div className="a-note" data-tone="muted">
            <div>
              <p>{t(setup === "disabled" ? "agent.setup.offNow" : "agent.setup.noProvider")}</p>
              <div className="acts"><button className="btn" onClick={() => void openSettings("agent")}>{t("agent.setup.open")}</button></div>
            </div>
          </div>
        </div>
      )}
    </>
  );
}

function Setup({ kind, cli }: { kind: "disabled" | "unconfigured"; cli: boolean }) {
  const { t } = useTranslation();
  const command = t("agent.cli.command");
  return (
    <div className="agent-empty" data-testid="agent-setup" data-kind={kind}>
      <span className="badge"><Icon icon={MessageCircleQuestionMark} size="lg" /></span>
      <h3>{t(`agent.setup.${kind}`)}</h3>
      <ul>
        <li>{t("agent.setup.cited")}</li>
        <li>{t("agent.setup.excerpts")}</li>
        <li>{t("agent.setup.key")}</li>
      </ul>
      <div className="acts"><button className="btn primary" onClick={() => void openSettings("agent")}>{t("agent.setup.open")}</button></div>
      {cli && (
        <div className="cli">
          <p>{t("agent.cli.title")}</p>
          <div className="code">
            {command}
            <button className="ibtn" aria-label={t("agent.cli.copy")} onClick={() => void navigator.clipboard?.writeText(command).then(() => toast(t("agent.cli.copied")), () => {})}>
              <Icon icon={Copy} size="sm" />
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function Welcome() {
  const { t } = useTranslation();
  const target = useTarget();
  const library = target.state === "ready" && target.stored.type === "library";
  const none = target.state === "none";
  return (
    <div className="agent-scroll">
      <div className="agent-empty">
        <h3>{t(none ? "agent.welcome.none" : library ? "agent.welcome.library" : "agent.welcome.book")}</h3>
        {!none && <p>{t("agent.welcome.hint")}</p>}
      </div>
    </div>
  );
}

function UserMessage({ message }: { message: Extract<StoredMessage, { role: "user" }> }) {
  const { t } = useTranslation();
  return (
    <div className="msg-u">
      <span className="sr">{t("agent.you")}</span>
      <div className="x">{message.text}</div>
      {message.context.map((c, i) => (
        <div key={i} className="c">
          {t(c.kind === "page" ? "agent.context.page" : "agent.context.selection")} {c.kind === "page" ? c.title : c.text!.replace(/\s+/g, " ")}
        </div>
      ))}
    </div>
  );
}

/** 一条消息渲染出错时显示它的原文，其余消息照常。 */
function BrokenMessage({ message }: { message: StoredMessage }) {
  const { t } = useTranslation();
  return (
    <div data-testid="agent-broken">
      <p className="a-note" data-tone="warning"><Icon icon={TriangleAlert} size="sm" /><span>{t("agent.broken.message")}</span></p>
      <div className="answer"><PlainText text={message.role === "user" ? message.text : message.answer.text} /></div>
    </div>
  );
}

const NEAR_BOTTOM = 40;
const NEAR_TOP = 80;

function Messages({ messages }: { messages: ChatMessage[] }) {
  const { t } = useTranslation();
  const running = useAgent((s) => s.running);
  const older = useAgent((s) => s.older);
  const ref = useRef<HTMLDivElement>(null);
  /** 插入更早的消息之前的滚动高度与位置。 */
  const anchor = useRef<{ height: number; top: number } | null>(null);
  const loadOlder = () =>
    void loadOlderMessages(() => {
      const el = ref.current;
      if (!el) return;
      anchor.current = { height: el.scrollHeight, top: el.scrollTop };
      // 全部读完后按钮消失，焦点留在消息区。
      if (document.activeElement?.closest(".older")) el.focus({ preventScroll: true });
    });
  const [pinned, setPinned] = useState(chatScroll.pinned);
  const last = messages.at(-1);
  const answer = last?.message?.role === "assistant" ? last.message.answer : null;
  // 只播报本次打开后产生的回答，打开历史时不朗读。
  const [announce, setAnnounce] = useState<number | null>(null);
  if (running && announce !== running.answerId) setAnnounce(running.answerId);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.scrollTop = chatScroll.pinned ? el.scrollHeight : chatScroll.top;
    chatScroll.top = el.scrollTop;
  }, []);
  // 停在末尾时跟随新内容。用户向上翻看后不再移动，直到自己回到末尾或发出新问题。
  useLayoutEffect(() => {
    const el = ref.current;
    if (el && anchor.current) {
      // 上方插入内容后，正在看的消息留在原处。
      el.scrollTop = anchor.current.top + el.scrollHeight - anchor.current.height;
      chatScroll.top = el.scrollTop;
      anchor.current = null;
    } else if (el && chatScroll.pinned) {
      el.scrollTop = el.scrollHeight;
      chatScroll.top = el.scrollTop;
      setPinned(true);
    }
  }, [messages, running]);
  // 输入框变高或窗口缩小时，末尾不被挡住。
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const observer = new ResizeObserver(() => {
      if (chatScroll.pinned) el.scrollTop = el.scrollHeight;
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const body: ReactNode = messages.map((m, i) => {
    if (!m.message) return <p key={m.id} className="a-note" data-tone="muted">{t("agent.unreadable")}</p>;
    return (
      <Boundary key={m.id} resetKey={m.message} fallback={<BrokenMessage message={m.message} />}>
        {m.message.role === "user" ? <UserMessage message={m.message} /> : <AnswerView answer={m.message.answer} running={running?.answerId === m.id} last={i === messages.length - 1} />}
        {m.unsaved && <p className="a-note" data-tone="warning" data-testid="agent-unsaved-round"><Icon icon={TriangleAlert} size="sm" /><span>{t("agent.unsavedRound")}</span></p>}
      </Boundary>
    );
  });
  return (
    <div className="agent-main">
      <div
        ref={ref}
        className="agent-scroll"
        role="log"
        aria-live="off"
        aria-label={t("agent.messages")}
        tabIndex={0}
        data-testid="agent-messages"
        onScroll={(e) => {
          const el = e.currentTarget;
          const up = el.scrollTop < chatScroll.top;
          chatScroll.top = el.scrollTop;
          // 滚动事件晚于内容更新到达时，离末尾变远不代表用户向上翻看。
          if (el.scrollHeight - el.clientHeight - el.scrollTop <= NEAR_BOTTOM) chatScroll.pinned = true;
          else if (up) chatScroll.pinned = false;
          setPinned(chatScroll.pinned);
          // 失败后不随滚动反复重试，由按钮重试。
          if (up && el.scrollTop < NEAR_TOP && older.before !== null && older.status === "idle") loadOlder();
        }}
      >
        {older.before !== null && (
          <div className="older">
            {older.status === "error" && <p className="hint" role="alert">{t("agent.older.error")}</p>}
            <button className="btn ghost" aria-disabled={older.status === "loading"} onClick={loadOlder}>{t(older.status === "loading" ? "common.loading" : older.status === "error" ? "agent.retry" : "agent.older.load")}</button>
          </div>
        )}
        {body}
        {last?.message?.role === "user" && (
          <div className="a-note" data-tone="muted">
            <div>
              <p>{t("agent.noAnswer")}</p>
              <div className="acts"><button className="btn" onClick={() => void retryAnswer()}>{t("agent.retry")}</button></div>
            </div>
          </div>
        )}
      </div>
      {!pinned && (
        <button
          className="to-end"
          aria-label={t("agent.toEnd")}
          onClick={() => {
            const el = ref.current;
            if (!el) return;
            chatScroll.pinned = true;
            el.scrollTop = el.scrollHeight;
          }}
        >
          <Icon icon={ArrowDown} size="sm" />
        </button>
      )}
      {answer && announce === last!.id && (
        <Boundary key={last!.id} resetKey={answer} fallback={null}>
          <Announcer answer={answer} running={running?.answerId === last!.id} />
        </Boundary>
      )}
    </div>
  );
}
