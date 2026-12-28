/**
 * API Key 的状态与录入（docs/WP5_AGENT.md §3）。所有接触 Key 的界面都在本文件中。
 *
 * Key 只写不读：密码框是非受控输入，提交时取值并立即清空，成功、失败、关闭或切换页面都不保留。
 * 它不进入 React 状态、Zustand、存储、提示文字或日志。保存后只显示“已保存”。
 */
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { KeyRound, LoaderCircle, TriangleAlert } from "lucide-react";
import type { AgentErrorCode, Provider } from "../../../../ipc/agent";
import { agentErrorCode, clearKey, isExposed, isLocalHost, keyMissing, loadAiConfig, saveKey, validKey } from "../../state/aiConfig";
import { openSettings } from "../../app/desktop";
import { Icon } from "../Icon";
import { ConfirmButton } from "./ConfirmButton";

const SAVE_ERROR: Partial<Record<AgentErrorCode, string>> = {
  invalid_input: "format",
  provider_changed: "changed",
  not_found: "gone",
  provider_not_configured: "gone",
  credential_unavailable: "unavailable",
};

/** 密码框。`provider` 在录入期间不变：`revision` 变化时外层换一个新的表单。旁边显示的 origin 与随 Key 提交的 revision 属于同一份配置。 */
function KeyForm({ provider, autoFocus, error, onError, onSaved, onCancel, onEdit }: {
  provider: Provider;
  autoFocus: boolean;
  /** 说明由外层保存：目标地址变化时本表单会重建，说明仍要留下。 */
  error: string | null;
  onError: (text: string | null) => void;
  onSaved: () => void;
  onEdit: (dirty: boolean) => void;
  onCancel?: (() => void) | undefined;
}) {
  const { t } = useTranslation();
  const input = useRef<HTMLInputElement>(null);
  const live = useRef(true);
  const [busy, setBusy] = useState(false);
  const hint = useId();
  const exposed = isExposed(provider);

  useEffect(() => {
    const el = input.current;
    live.current = true;
    const wipe = () => {
      if (el) el.value = "";
      onEdit(false);
    };
    window.addEventListener("pagehide", wipe);
    return () => {
      live.current = false;
      window.removeEventListener("pagehide", wipe);
      wipe();
    };
  }, [onEdit]);

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const el = input.current;
    if (!el || busy) return;
    const key = el.value.trim();
    el.value = "";
    onEdit(false);
    if (!validKey(key)) {
      onError(t(key ? "agent.key.error.format" : "agent.key.error.empty"));
      return;
    }
    setBusy(true);
    onError(null);
    try {
      await saveKey(provider.id, provider.revision, key);
      onSaved();
    } catch (err) {
      // 结果未定，不能说成没有保存。状态已变为 pending，由外层说明。
      if (agentErrorCode(err) === "credential_pending") return onSaved();
      onError(t(`agent.key.error.${SAVE_ERROR[agentErrorCode(err)] ?? "failed"}`));
      // 禁用解除之后再聚焦。
      setTimeout(() => input.current?.focus());
    } finally {
      if (live.current) setBusy(false);
    }
  };

  return (
    <form className="key-form" autoComplete="off" onSubmit={(e) => void submit(e)}>
      <label className="sr" htmlFor={`${hint}-i`}>{t("agent.key.label", { host: provider.host })}</label>
      <input
        ref={input}
        id={`${hint}-i`}
        className="txt"
        type="password"
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        spellCheck={false}
        data-1p-ignore=""
        data-lpignore="true"
        enterKeyHint="done"
        placeholder={t("agent.key.placeholder")}
        aria-describedby={hint}
        aria-invalid={error ? true : undefined}
        disabled={busy}
        onInput={(e) => onEdit(!!e.currentTarget.value)}
        autoFocus={autoFocus}
      />
      <button className="btn primary" type="submit" disabled={busy}>{t("agent.key.save")}</button>
      {onCancel && <button className="btn" type="button" onClick={onCancel}>{t("common.cancel")}</button>}
      <p className={exposed ? "warn insecure" : "hint"} id={hint}>
        {exposed && <Icon icon={TriangleAlert} size="sm" />}
        {t(exposed ? "agent.key.sentToInsecure" : "agent.key.sentTo", { origin: provider.origin })}
      </p>
      {error && <p className="err" role="alert">{error}</p>}
    </form>
  );
}

/** 一项服务的 Key 状态与操作。`fresh`：刚新建或刚更改地址，直接聚焦密码框。 */
export function KeyStatus({ provider, fresh = false, onChange }: { provider: Provider; fresh?: boolean; onChange?: () => void }) {
  const { t } = useTranslation();
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const optional = provider.insecure || isLocalHost(provider.host);
  const { keyStatus, revision } = provider;
  const present = keyStatus === "present";
  const unknown = keyStatus === "unavailable";
  // 上一次写入或删除可能仍会生效，得到答复之前不能再录入或删除。由 AgentSettings 定时重新读取。
  const pending = keyStatus === "pending";
  if (pending && editing) setEditing(false);
  const form = !pending && (editing || (keyStatus === "missing" && !optional));
  // 录入期间配置变了（多半来自另一个窗口）：下面的 key 会换掉整个密码框，已输入的内容随之清空，这里说明原因。
  const [dirty, setDirty] = useState(false);
  const [pinned, setPinned] = useState(provider);
  if (pinned.revision !== revision) {
    setPinned(provider);
    setError(form && dirty ? t(pinned.baseUrl === provider.baseUrl ? "agent.key.error.revised" : "agent.key.error.changed") : null);
  }
  const recheck = async () => {
    setBusy(true);
    setError(null);
    await loadAiConfig();
    setBusy(false);
  };
  const remove = async () => {
    setBusy(true);
    setError(null);
    try {
      await clearKey(provider.id);
      onChange?.();
      setEditing(false);
    } catch (e) {
      if (agentErrorCode(e) !== "credential_pending") setError(t("agent.key.clearFailed"));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div ref={root} tabIndex={-1} className="key-status" data-testid="key-status">
      <span className="s" role={pending ? "status" : undefined}>
        {pending ? <LoaderCircle className="i spin" aria-hidden="true" /> : !present && !optional && <Icon icon={KeyRound} size="sm" />}
        {t(present ? "agent.key.saved" : pending ? "agent.key.pending" : unknown ? "agent.key.unknown" : optional ? "agent.key.optional" : "agent.key.none")}
      </span>
      {unknown && !form && <button className="btn" disabled={busy} onClick={() => void recheck()}>{t("agent.key.recheck")}</button>}
      {!unknown && !pending && !form && <button className="btn" onClick={() => setEditing(true)}>{t(present ? "agent.key.replace" : "agent.key.enter")}</button>}
      {present && !form && <ConfirmButton label={t("agent.key.clear")} confirm={t("agent.key.clearConfirm")} disabled={busy} onConfirm={() => void remove()} />}
      {error && !form && <p className="err" role="alert">{error}</p>}
      {/* 配置变化后换一个空的密码框，避免把为旧地址输入的 Key 发往新地址。 */}
      {form && (
        <KeyForm
          key={revision}
          provider={provider}
          autoFocus={editing || fresh}
          error={error}
          onError={setError}
          onEdit={setDirty}
          onSaved={() => {
            onChange?.();
            setEditing(false);
            // 密码框随即消失，焦点留在这一项的操作上。
            setTimeout(() => (root.current?.querySelector("button") ?? root.current)?.focus());
          }}
          onCancel={keyStatus !== "missing" || optional ? () => { setEditing(false); setError(null); } : undefined}
        />
      )}
    </div>
  );
}

/** 问答输入区上方的提示：当前服务可能缺少 Key。不阻止提问，是否放行由 Rust 决定。 */
export function KeyBanner({ provider }: { provider: Provider }) {
  const { t } = useTranslation();
  if (!keyMissing(provider)) return null;
  return (
    <div className="a-note" data-tone="warning" data-testid="agent-key-missing">
      <Icon icon={KeyRound} size="sm" />
      <div>
        <p>{t("agent.key.missing", { host: provider.host })}</p>
        <div className="acts">
          <button className="btn" onClick={() => void openSettings("agent")}>{t("agent.key.goto")}</button>
        </div>
      </div>
    </div>
  );
}
