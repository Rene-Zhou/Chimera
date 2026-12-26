/** 已保存服务的模型管理。网络命令只在点击时发出，绑定该次显示的服务和版本。 */
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import type { TFunction } from "i18next";
import { invokeAgent, type AgentErrorCode, type Provider } from "../../../../ipc/agent";
import { agentErrorCode, loadAiConfig, patchAiConfig, providerInput, providerModels, saveProvider, useAiConfig } from "../../state/aiConfig";

/** 单项服务的模型数上限。 */
export const MODEL_LIMIT = 256;

/** 按 Unicode 字符计数，与 IPC 一致。 */
export function validModelId(id: string) {
  return id.length > 0 && [...id].length <= 200 && !/\p{Cc}/u.test(id);
}

const reasons: Partial<Record<AgentErrorCode, string>> = {
  ai_disabled: "agent.error.disabled",
  credential_missing: "agent.error.keyMissing",
  credential_unavailable: "agent.error.keyUnavailable",
  credential_pending: "agent.error.keyPending",
  network_error: "agent.error.network",
  endpoint_denied: "agent.error.endpointDenied",
  timeout: "agent.error.timeout",
  tls_error: "agent.error.tls",
  response_too_large: "agent.error.responseTooLarge",
  busy: "agent.error.busy",
  provider_changed: "agent.settings.changed",
  provider_not_configured: "agent.form.gone",
  not_found: "agent.form.gone",
};

function failure(t: TFunction, error: unknown, fallback: string) {
  const code = agentErrorCode(error);
  return t(reasons[code] ?? fallback);
}

function httpError(t: TFunction, status: number, list: boolean) {
  if (status === 401 || status === 403) return t("agent.settings.unauthorized", { status });
  if (status === 429 || status === 402) return t(`agent.error.http${status}`);
  if (status >= 500) return t("agent.error.http5xx", { status });
  if (list) return t("agent.settings.listFailed");
  if (status >= 400) return t(status === 404 ? "agent.error.http404" : "agent.error.http4xx", { status });
  return t("agent.settings.testFailed");
}

interface ModelProps {
  provider: Provider;
  enabled: boolean;
}

function TestModel({ provider: { id, revision }, enabled, model }: ModelProps & { model: string }) {
  const { t } = useTranslation();
  const [result, setResult] = useState<"busy" | "ok" | { error: string } | null>(null);
  const check = async () => {
    setResult("busy");
    try {
      const { ok, status } = await invokeAgent("ai_model_test", { id, revision, model });
      setResult(ok ? "ok" : { error: httpError(t, status, false) });
    } catch (e) {
      setResult({ error: failure(t, e, "agent.settings.testFailed") });
    }
  };
  useEffect(() => {
    if (result !== "ok") return;
    const timer = setTimeout(() => setResult(null), 5000);
    return () => clearTimeout(timer);
  }, [result]);

  return (
    <>
      <button className="btn ghost" disabled={!enabled || result === "busy"} aria-label={t("agent.settings.testNamed", { model })} onClick={() => void check()}>
        {t("agent.settings.test")}
      </button>
      <span role="status" className={result && typeof result === "object" ? "err" : "hint"}>
        {result === "busy" ? t("agent.settings.testing") : result === "ok" ? t("agent.settings.available") : result?.error}
      </span>
    </>
  );
}

interface Catalog {
  ids: string[];
  truncated: boolean;
}

function Discovery({ provider, enabled }: ModelProps) {
  const { t } = useTranslation();
  const [catalog, setCatalog] = useState<Catalog | null>(null);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string[]>([]);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState<"fetch" | "save" | null>(null);
  const generation = useRef(0);
  const trigger = useRef<HTMLButtonElement>(null);
  const saved = providerModels(provider);
  const existing = new Set(saved.map((m) => m.id));
  const full = existing.size + selected.length >= MODEL_LIMIT;
  const open = !!(catalog || busy || error);

  const fetchList = async () => {
    const request = ++generation.current;
    setBusy("fetch");
    setError("");
    try {
      const { status, models, truncated } = await invokeAgent("ai_models_list", { id: provider.id, revision: provider.revision });
      if (request !== generation.current) return;
      if (status < 200 || status >= 300) return setError(httpError(t, status, true));
      const ids = [...new Set(models.map((m) => m.trim()).filter(validModelId))];
      setCatalog({ ids, truncated });
    } catch (e) {
      if (request === generation.current) setError(failure(t, e, "agent.settings.listFailed"));
    } finally {
      if (request === generation.current) setBusy(null);
    }
  };
  const cancel = () => {
    generation.current++;
    setCatalog(null);
    setQuery("");
    setSelected([]);
    setError("");
    setBusy(null);
    requestAnimationFrame(() => trigger.current?.focus());
  };
  const add = async () => {
    setBusy("save");
    setError("");
    try {
      const models = [...saved, ...selected.map((id) => ({ id }))];
      await saveProvider({ ...providerInput(provider), models, model: provider.model || models[0]!.id }, provider.id, provider.revision);
      cancel();
    } catch (e) {
      setError(failure(t, e, "agent.settings.saveFailed"));
      setBusy(null);
    }
  };
  // 过滤和刷新都不撤销已勾选的模型，服务端不再返回的已选项仍能取消。
  const filter = query.trim().toLowerCase();
  const visible = [...new Set([...(catalog?.ids ?? []), ...selected])].filter((id) => id.toLowerCase().includes(filter));
  return (
    <div className="model-discovery">
      <div className="model-actions">
        <button ref={trigger} className="btn" disabled={!enabled || !!busy || existing.size >= MODEL_LIMIT} aria-expanded={open} onClick={() => void fetchList()}>
          {t(catalog ? "agent.settings.refresh" : "agent.settings.fetch")}
        </button>
        {busy === "fetch" && <span className="hint" role="status">{t("agent.settings.fetching")}</span>}
        {open && <button className="btn ghost" disabled={busy === "save"} onClick={cancel}>{t("common.cancel")}</button>}
      </div>
      {error && <p className="err" role="alert">{error}</p>}
      {catalog && (
        <>
          {!!(catalog.ids.length || selected.length) && (
            <input type="search" className="txt" autoComplete="off" spellCheck={false} aria-label={t("agent.settings.search")} placeholder={t("agent.settings.search")} value={query} onChange={(e) => setQuery(e.target.value)} />
          )}
          {visible.length ? (
            <div className="model-list" role="group" aria-label={t("agent.settings.catalog")}>
              {visible.map((id) => {
                const included = existing.has(id);
                const checked = included || selected.includes(id);
                return (
                  <label key={id}>
                    <input type="checkbox" checked={checked} disabled={included || (!checked && full) || busy === "save"}
                      onChange={() => setSelected(checked ? selected.filter((v) => v !== id) : [...selected, id])} />
                    <bdi>{id}</bdi>
                  </label>
                );
              })}
            </div>
          ) : <p className="hint" role="status">{t(filter ? "agent.settings.noMatches" : "agent.settings.noModels")}</p>}
          {catalog.truncated && <p className="hint" role="status">{t("agent.settings.truncated")}</p>}
          {!!selected.length && <button className="btn primary" disabled={!!busy} onClick={() => void add()}>{t("agent.settings.addSelected", { count: selected.length })}</button>}
        </>
      )}
      {full && <p className="hint" role="status">{t("agent.form.limit")}</p>}
    </div>
  );
}

/** 每个服务一组已保存模型。测试不切换模型，选择时一次提交服务和模型。 */
export function ModelSettings({ provider, onAdd, keyVersion }: { provider: Provider; onAdd: () => void; keyVersion: number }) {
  const { t } = useTranslation();
  const config = useAiConfig((s) => s.config);
  const group = useId();
  const list = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = list.current;
    const row = el?.querySelector("input:checked")?.closest<HTMLElement>(".model-item");
    if (!el || !row) return;
    if (row.offsetTop < el.scrollTop || row.offsetTop + row.offsetHeight > el.scrollTop + el.clientHeight) {
      el.scrollTop = row.offsetTop - (el.clientHeight - row.offsetHeight) / 2;
    }
  }, [provider.model, config?.activeProvider]);
  const [error, setError] = useState("");
  const [switching, setSwitching] = useState(false);
  const enabled = !!config?.enabled;
  const models = providerModels(provider);
  // 请求结果只属于发起时的配置。切换服务、模型、Key 或启用状态后卸载原请求的界面。
  const version = JSON.stringify([provider.revision, provider.model, provider.keyStatus, keyVersion, config?.activeProvider, enabled]);
  const select = async (model: string) => {
    setSwitching(true);
    setError("");
    try {
      await patchAiConfig({ selection: { id: provider.id, revision: provider.revision, model } });
    } catch (e) {
      setError(failure(t, e, "agent.settings.saveFailed"));
      await loadAiConfig();
    } finally {
      setSwitching(false);
    }
  };
  return (
    <div className="model-settings">
      {!!models.length && (
        <div ref={list} className="model-list" role="group" aria-label={t("agent.settings.models", { name: provider.name })}>
          {models.map(({ id }) => (
            <div className="model-item" key={id}>
              <label>
                <input type="radio" name={group} checked={config?.activeProvider === provider.id && id === provider.model}
                  aria-disabled={switching} onChange={() => { if (!switching) void select(id); }} />
                <bdi>{id}</bdi>
              </label>
              <TestModel key={version} provider={provider} model={id} enabled={enabled} />
            </div>
          ))}
        </div>
      )}
      {error && <p className="err" role="alert">{error}</p>}
      <div className="model-tools">
        <button className="btn" disabled={models.length >= MODEL_LIMIT} onClick={onAdd}>{t("agent.settings.manual")}</button>
        <Discovery key={version} provider={provider} enabled={enabled} />
      </div>
    </div>
  );
}
