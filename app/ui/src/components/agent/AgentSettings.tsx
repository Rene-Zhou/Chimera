/**
 * 设置 › 问答与隐私（WP5.5，DESIGN §4.15）。主窗口对话框与 macOS 独立设置窗口共用，只调用
 * PREFERENCES_AGENT_COMMANDS 中的命令。
 */
import { useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { ChevronLeft, ChevronRight, Plus, TriangleAlert } from "lucide-react";
import type { AiEndpoint, Provider, ProviderInput } from "../../../../ipc/agent";
import { clearConversations } from "../../state/agent";
import { agentErrorCode, checkBaseUrl, isExposed, loadAiConfig, originChanged, patchAiConfig, removeProvider, saveProvider, useAiConfig } from "../../state/aiConfig";
import { providerPresets, type ProviderPreset } from "../../state/agentRuntime";
import { toast } from "../../state/ui";
import { Icon } from "../Icon";
import { Seg, Switch } from "../SettingsDialog";
import { ConfirmButton } from "./ConfirmButton";
import { KeyStatus } from "./KeyStatus";
import { destination } from "./parts";

interface Draft {
  id?: string;
  input: ProviderInput;
  preset?: ProviderPreset;
  before?: Provider;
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
            <span className="d">{t("agent.settings.enableHint")}</span>
          </div>
          <div className="set">
            <span className="l">{t("agent.settings.confirm")}</span>
            <span className="c">
              <Switch checked={config.confirmBeforeSend} label={t("agent.settings.confirm")} onChange={(confirmBeforeSend) => void attempt(() => patchAiConfig({ confirmBeforeSend }))} />
            </span>
            <span className="d">{t("agent.settings.confirmHint")}</span>
          </div>
          <div className="set stack">
            <span className="l" id="ai-providers">{t("agent.settings.providers")}</span>
            <span className="d">{t("agent.settings.providersHint")}</span>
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
                    onEdit={() => {
                      const { name, endpoint, baseUrl, model, preset } = p;
                      setPage({ kind: "edit", draft: { id: p.id, before: p, input: { name, endpoint, baseUrl, model, ...(preset !== undefined && { preset }) } } });
                    }}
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
      <span className="d">{t("agent.settings.clearHint")}</span>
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
  onEdit: () => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  return (
    <li className="provider" data-active={active || undefined} data-testid="provider">
      <label className="pick">
        <input type="radio" name="ai-provider" checked={active} onChange={onActivate} />
        <span className="tx">
          <span className="t">{provider.name}</span>
          <span className="p">{destination(provider.host, t)} · {provider.model} · {t(`agent.endpoint.${provider.endpoint}`)}</span>
        </span>
      </label>
      <div className="acts">
        <button className="btn ghost" aria-label={t("agent.settings.editNamed", { name: provider.name })} onClick={onEdit}>{t("agent.settings.edit")}</button>
        <ConfirmButton icon label={t("agent.settings.removeNamed", { name: provider.name })} confirm={t("agent.settings.removeConfirm")} onConfirm={onRemove} />
      </div>
      {isExposed(provider) && <p className="warn"><Icon icon={TriangleAlert} size="sm" />{t("agent.settings.insecure")}</p>}
      {rekey && <p className="warn" role="status"><Icon icon={TriangleAlert} size="sm" />{t("agent.key.rekey")}</p>}
      <KeyStatus provider={provider} fresh={fresh} />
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
            <button onClick={() => onPick({ preset: p, input: { name: p.name, endpoint: p.endpoint, baseUrl: p.baseUrl, model: p.model, preset: p.id } })}>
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

function ProviderForm({ draft, onBack, onSaved }: { draft: Draft; onBack: () => void; onSaved: (provider: Provider) => void }) {
  const { t } = useTranslation();
  const [input, setInput] = useState(draft.input);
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
    const clean = { ...input, name: input.name.trim(), baseUrl: input.baseUrl.trim(), model: input.model.trim() };
    if (!clean.name || !clean.model) return setError(t("agent.form.required"));
    if (url === "invalid") return setError(t("agent.form.badUrl"));
    setBusy(true);
    setError(null);
    try {
      onSaved(await saveProvider(clean, draft.id));
    } catch (err) {
      const code = agentErrorCode(err);
      if (code === "credential_pending") void loadAiConfig();
      setError(t(code === "invalid_input" || code === "endpoint_denied" ? "agent.form.badUrl" : code === "not_found" || code === "provider_not_configured" ? "agent.form.gone" : code === "credential_unavailable" ? "agent.form.keychain" : code === "credential_pending" ? "agent.settings.pending" : "agent.settings.saveFailed"));
      setBusy(false);
    }
  };
  const field = (key: "name" | "baseUrl" | "model", max: number, hint?: string) => (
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
      <button type="button" className="ce-back" onClick={onBack}><Icon icon={ChevronLeft} size="sm" />{t("common.back")}</button>
      <h3 ref={heading} tabIndex={-1}>{t(draft.id ? "agent.form.editTitle" : "agent.form.newTitle")}</h3>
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
      {field("model", 200)}
      {draft.preset?.keyUrl && <p className="hint">{t("agent.form.keyUrl")} <span className="url">{draft.preset.keyUrl}</span></p>}
      {!draft.id && <p className="hint">{t("agent.form.next")}</p>}
      {error && <p className="err" role="alert">{error}</p>}
      <div className="ce-foot">
        <button type="button" className="btn" onClick={onBack}>{t("common.cancel")}</button>
        <button type="submit" className="btn primary" disabled={busy}>{t("common.save")}</button>
      </div>
    </form>
  );
}
