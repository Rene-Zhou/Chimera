/**
 * 设置 › 问答（WP5.5，DESIGN §4.15）。主窗口对话框与 macOS 独立设置窗口共用，只调用
 * PREFERENCES_AGENT_COMMANDS 中的命令。
 */
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { ChevronLeft, ChevronRight, Plus, TriangleAlert, X } from "lucide-react";
import type { AgentErrorCode, AiEndpoint, Provider, ProviderInput } from "../../../../ipc/agent";
import { clearConversations } from "../../state/agent";
import { agentErrorCode, checkBaseUrl, isExposed, loadAiConfig, originChanged, patchAiConfig, providerInput, providerModels, removeProvider, saveProvider, useAiConfig } from "../../state/aiConfig";
import { providerPresets } from "../../state/agentRuntime";
import { toast } from "../../state/ui";
import { Icon } from "../Icon";
import { Seg, Switch } from "../SettingsDialog";
import { ConfirmButton } from "./ConfirmButton";
import { KeyStatus } from "./KeyStatus";
import { MODEL_LIMIT, ModelSettings, validModelId } from "./ModelSettings";
import { destination } from "./parts";

interface Draft {
  id?: string;
  input: ProviderInput;
  before?: Provider;
  append?: boolean;
}

type Page = { kind: "main" } | { kind: "choose" } | { kind: "edit"; draft: Draft };

const PENDING_POLL_MS = 2000;

/** 钥匙串尚未答复时定时重新读取配置，直到状态改变或离开设置页。上一次读取返回后才计时。 */
function usePendingKeys() {
  const pending = useAiConfig((s) => s.config?.providers.some((p) => p.keyStatus === "pending") ?? false);
  useEffect(() => {
    if (!pending) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let live = true;
    const wait = () => {
      timer = setTimeout(() => void loadAiConfig().then(() => live && wait()), PENDING_POLL_MS);
    };
    wait();
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [pending]);
}

const custom = (endpoint: AiEndpoint): ProviderInput => ({ name: "", endpoint, baseUrl: "", model: "" });

export function AgentSettings() {
  const { t } = useTranslation();
  const { config, error: loadError } = useAiConfig();
  const [page, setPage] = useState<Page>({ kind: "main" });
  /** 刚保存的服务：接着录入 Key。`rekey`：地址变化使原来的 Key 失效。 */
  const [saved, setSaved] = useState<{ id: string; rekey: boolean } | null>(null);
  const [error, setError] = useState<string | null>(null);

  usePendingKeys();
  // 每次进入都重新读取：另一个窗口可能改过。
  useEffect(() => {
    void loadAiConfig();
  }, []);

  const attempt = async (action: () => Promise<void>) => {
    setError(null);
    try {
      await action();
    } catch (e) {
      const code = agentErrorCode(e);
      setError(t(code === "credential_unavailable" ? "agent.config.keychain" : code === "credential_pending" ? "agent.settings.pending" : "agent.settings.saveFailed"));
      // 设置可能已写入，只是读回时失败；也可能已在别处删除。以重新读取的结果为准。
      await loadAiConfig();
    }
  };

  if (page.kind === "choose") return <Choose onBack={() => setPage({ kind: "main" })} onPick={(draft) => setPage({ kind: "edit", draft })} />;
  if (page.kind === "edit") {
    return (
      <ProviderForm
        draft={page.draft}
        onBack={() => setPage(page.draft.id ? { kind: "main" } : { kind: "choose" })}
        onSaved={(provider) => {
          const { before } = page.draft;
          setSaved({ id: provider.id, rekey: Boolean(before?.keyStatus === "present" && provider.keyStatus === "missing") });
          setPage({ kind: "main" });
        }}
      />
    );
  }
  return (
    <>
      <h3>{t("settings.nav.agent")}</h3>
      {(loadError || !config) && (loadError ? (
        <div className="a-note" data-tone="danger" role="alert" data-testid="ai-config-error">
          <div>
            <p>{t(loadError === "credential_unavailable" ? "agent.config.keychain" : "agent.config.error")}</p>
            <div className="acts"><button className="btn" onClick={() => void loadAiConfig()}>{t("agent.reload")}</button></div>
          </div>
        </div>
      ) : <p className="hint" role="status">{t("common.loading")}</p>)}
      {config && (
        <>
          <div className="set">
            <span className="l">{t("agent.settings.enable")}</span>
            <span className="c">
              <Switch checked={config.enabled} label={t("agent.settings.enable")} onChange={(enabled) => void attempt(() => patchAiConfig({ enabled }))} />
            </span>
          </div>
          <div className="set stack">
            <span className="l" id="ai-providers">{t("agent.settings.providers")}</span>
            <div className="c">
              {error && !loadError && <p className="err" role="alert">{error}</p>}
              <ul className="providers" aria-labelledby="ai-providers">
                {config.providers.map((p) => (
                  <ProviderRow
                    key={p.id}
                    provider={p}
                    active={p.id === config.activeProvider}
                    fresh={saved?.id === p.id}
                    rekey={saved?.id === p.id && saved.rekey && p.keyStatus === "missing"}
                    onActivate={() => void attempt(() => patchAiConfig({ activeProvider: p.id }))}
                    onEdit={(append = false) => setPage({ kind: "edit", draft: { id: p.id, before: p, input: providerInput(p), append } })}
                    onRemove={() => void attempt(() => removeProvider(p.id))}
                  />
                ))}
              </ul>
              <button className="btn" onClick={() => setPage({ kind: "choose" })}><Icon icon={Plus} size="sm" />{t("agent.settings.add")}</button>
            </div>
          </div>
          <ClearConversations />
        </>
      )}
    </>
  );
}

function ClearConversations() {
  const { t } = useTranslation();
  const [failed, setFailed] = useState(false);
  return (
    <div className="set">
      <span className="l">{t("agent.settings.clear")}</span>
      <span className="c">
        <ConfirmButton
          label={t("agent.settings.clearButton")}
          confirm={t("agent.settings.clearConfirm")}
          onConfirm={() => {
            setFailed(false);
            void clearConversations().then(() => toast(t("agent.settings.cleared")), () => setFailed(true));
          }}
        />
      </span>
      {failed && <span className="d err" role="alert">{t("agent.settings.clearFailed")}</span>}
    </div>
  );
}

function ProviderRow({ provider, active, fresh, rekey, onActivate, onEdit, onRemove }: {
  provider: Provider;
  active: boolean;
  fresh: boolean;
  rekey: boolean;
  onActivate: () => void;
  onEdit: (append?: boolean) => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const [keyVersion, setKeyVersion] = useState(0);
  return (
    <li className="provider" data-active={active || undefined} data-testid="provider">
      <label className="pick">
        <input type="radio" name="ai-provider" checked={active} onChange={onActivate} />
        <span className="tx">
          <span className="t">{provider.name}</span>
          <span className="p">{destination(provider.host, t)} · {t(`agent.endpoint.${provider.endpoint}`)}</span>
        </span>
      </label>
      <div className="acts">
        <button className="btn ghost" aria-label={t("agent.settings.editNamed", { name: provider.name })} onClick={() => onEdit()}>{t("agent.settings.edit")}</button>
        <ConfirmButton icon label={t("agent.settings.removeNamed", { name: provider.name })} confirm={t("agent.settings.removeConfirm")} onConfirm={onRemove} />
      </div>
      {isExposed(provider) && <p className="warn"><Icon icon={TriangleAlert} size="sm" />{t("agent.settings.insecure")}</p>}
      {rekey && <p className="warn" role="status"><Icon icon={TriangleAlert} size="sm" />{t("agent.key.rekey")}</p>}
      <KeyStatus provider={provider} fresh={fresh} onChange={() => setKeyVersion((v) => v + 1)} />
      <ModelSettings provider={provider} keyVersion={keyVersion} onAdd={() => onEdit(true)} />
    </li>
  );
}

function Back({ onBack }: { onBack: () => void }) {
  const { t } = useTranslation();
  return <button className="ce-back" onClick={onBack}><Icon icon={ChevronLeft} size="sm" />{t("common.back")}</button>;
}

function Choose({ onBack, onPick }: { onBack: () => void; onPick: (draft: Draft) => void }) {
  const { t } = useTranslation();
  const heading = useFocusHeading();
  return (
    <>
      <Back onBack={onBack} />
      <h3 ref={heading} tabIndex={-1}>{t("agent.settings.add")}</h3>
      <ul className="choices">
        {providerPresets.map((p) => (
          <li key={p.id}>
            <button onClick={() => onPick({ input: { name: p.name, endpoint: p.endpoint, baseUrl: p.baseUrl, model: p.model, preset: p.id } })}>
              <span className="t">{p.name}</span>
              <span className="p">{p.baseUrl}</span>
              <Icon icon={ChevronRight} size="sm" />
            </button>
          </li>
        ))}
      </ul>
      <p className="h3">{t("agent.settings.custom")}</p>
      <ul className="choices">
        {(["chat", "messages"] as const).map((endpoint) => (
          <li key={endpoint}>
            <button onClick={() => onPick({ input: custom(endpoint) })}>
              <span className="t">{t(endpoint === "chat" ? "agent.settings.openai" : "agent.settings.anthropic")}</span>
              <Icon icon={ChevronRight} size="sm" />
            </button>
          </li>
        ))}
      </ul>
    </>
  );
}

/** 切换子页后把焦点移到标题，键盘与读屏从新页面开始。 */
function useFocusHeading() {
  const ref = useRef<HTMLHeadingElement>(null);
  useEffect(() => ref.current?.focus(), []);
  return ref;
}

const SAVE_ERROR: Partial<Record<AgentErrorCode, string>> = {
  provider_changed: "agent.form.changed",
  invalid_input: "agent.form.badUrl",
  endpoint_denied: "agent.form.badUrl",
  not_found: "agent.form.gone",
  provider_not_configured: "agent.form.gone",
  credential_unavailable: "agent.form.keychain",
  credential_pending: "agent.settings.pending",
};

function ProviderForm({ draft, onBack, onSaved }: { draft: Draft; onBack: () => void; onSaved: (provider: Provider) => void }) {
  const { t } = useTranslation();
  const [input, setInput] = useState(draft.input);
  const original = providerModels(draft.input);
  const [rows, setRows] = useState(() => {
    const ids = original.map((m) => m.id);
    if (draft.append || !ids.length) ids.push("");
    return ids;
  });
  const [selected, setSelected] = useState(() => Math.max(0, rows.indexOf(input.model)));
  const editor = useRef<HTMLDivElement>(null);
  const focusRow = (index: number) => requestAnimationFrame(() => editor.current?.querySelectorAll<HTMLInputElement>(".txt")[index]?.focus());
  useEffect(() => {
    if (draft.append) focusRow(original.length);
  }, [draft.append, original.length]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const heading = useFocusHeading();
  const id = useId();
  const patch = (p: Partial<ProviderInput>) => setInput((cur) => ({ ...cur, ...p }));
  const url = checkBaseUrl(input.baseUrl);
  const losesKey = Boolean(draft.before && draft.before.keyStatus !== "missing" && url !== "invalid" && originChanged(draft.before.baseUrl, input.baseUrl.trim()));

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (busy) return;
    const ids = rows.map((v) => v.trim()).filter(Boolean);
    const saved = new Map(original.map((m) => [m.id, m]));
    const models = ids.map((id) => saved.get(id) ?? { id });
    const model = rows[selected]?.trim() || ids[0] || "";
    const clean = { ...input, name: input.name.trim(), baseUrl: input.baseUrl.trim(), model, models };
    if (!clean.name) return setError(t("agent.form.required"));
    if (!ids.every(validModelId)) return setError(t("agent.form.invalidModel"));
    if (new Set(ids).size !== ids.length) return setError(t("agent.form.duplicate"));
    if (url === "invalid") return setError(t("agent.form.badUrl"));
    setBusy(true);
    setError(null);
    try {
      onSaved(await saveProvider(clean, draft.id, draft.before?.revision));
    } catch (err) {
      const code = agentErrorCode(err);
      if (code === "credential_pending" || code === "provider_changed") void loadAiConfig();
      setError(t(SAVE_ERROR[code] ?? "agent.settings.saveFailed"));
      setBusy(false);
    }
  };
  const field = (key: "name" | "baseUrl", max: number, hint?: string) => (
    <div className="pf">
      <label htmlFor={`${id}-${key}`}>{t(`agent.form.${key}`)}</label>
      <input
        id={`${id}-${key}`}
        className="txt"
        value={input[key]}
        maxLength={max}
        autoComplete="off"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        inputMode={key === "baseUrl" ? "url" : undefined}
        placeholder={key === "baseUrl" ? "https://api.example.com/v1" : undefined}
        aria-describedby={hint ? `${id}-${key}-h` : undefined}
        onChange={(e) => patch({ [key]: e.target.value })}
      />
      {hint && <p className="hint" id={`${id}-${key}-h`}>{hint}</p>}
    </div>
  );
  return (
    <form className="provider-form" onSubmit={(e) => void submit(e)} noValidate>
      <button type="button" className="ce-back" disabled={busy} onClick={onBack}><Icon icon={ChevronLeft} size="sm" />{t("common.back")}</button>
      <h3 ref={heading} tabIndex={-1}>{t(draft.id ? "agent.form.editTitle" : "agent.settings.add")}</h3>
      {field("name", 80)}
      <div className="pf">
        <span className="lb">{t("agent.form.endpoint")}</span>
        <Seg<AiEndpoint>
          value={input.endpoint}
          label={t("agent.form.endpoint")}
          options={(["chat", "responses", "messages"] as const).map((e) => [e, t(`agent.endpoint.${e}`)])}
          onChange={(endpoint) => patch({ endpoint })}
        />
      </div>
      {field("baseUrl", 2000, t("agent.form.baseUrlHint"))}
      {url === "insecure" && <p className="warn" role="status"><Icon icon={TriangleAlert} size="sm" />{t("agent.settings.insecure")}</p>}
      {url === "public_http" && <p className="warn" role="status"><Icon icon={TriangleAlert} size="sm" />{t("agent.form.publicHttp")}</p>}
      {losesKey && <p className="warn" role="status" data-testid="loses-key"><Icon icon={TriangleAlert} size="sm" />{t("agent.form.losesKey")}</p>}
      <div className="model-editor" ref={editor} role="group" aria-labelledby={`${id}-models`}>
        <span className="lb" id={`${id}-models`}>{t("agent.form.model")}</span>
        <div className="model-list">
          {rows.map((value, index) => (
            <div className="model-edit-row" key={index}>
              <input type="radio" name={`${id}-selected`} checked={selected === index}
                aria-label={t("agent.form.select", { model: value || index + 1 })}
                onChange={() => setSelected(index)} />
              <input className="txt" value={value} autoComplete="off" autoCapitalize="off" autoCorrect="off" spellCheck={false}
                placeholder={!draft.id && index === 0 && !value ? t("agent.form.optional") : undefined}
                aria-label={rows.length === 1 ? t("agent.form.model") : t("agent.form.numbered", { index: index + 1 })}
                onChange={(e) => setRows(rows.map((v, i) => i === index ? e.target.value : v))} />
              <button className="ibtn" type="button" aria-label={t("agent.form.remove", { model: value || index + 1 })}
                onClick={() => {
                  setRows(rows.length === 1 ? [""] : rows.filter((_, i) => i !== index));
                  setSelected(selected === index ? 0 : selected > index ? selected - 1 : selected);
                  focusRow(Math.max(0, index - 1));
                }}>
                <Icon icon={X} size="sm" />
              </button>
            </div>
          ))}
        </div>
        {rows.length < MODEL_LIMIT ? (
          <button className="btn" type="button" onClick={() => {
            const empty = rows.findIndex((v) => !v.trim());
            if (empty === -1) setRows([...rows, ""]);
            focusRow(empty === -1 ? rows.length : empty);
          }}><Icon icon={Plus} size="sm" />{t("agent.form.add")}</button>
        ) : <p className="hint">{t("agent.form.limit")}</p>}
      </div>
      {error && <p className="err" role="alert">{error}</p>}
      <div className="ce-foot">
        <button type="button" className="btn" disabled={busy} onClick={onBack}>{t("common.cancel")}</button>
        <button type="submit" className="btn primary" disabled={busy}>{t("common.save")}</button>
      </div>
    </form>
  );
}
