import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Brain, Check, ChevronDown, Search, Settings, Star } from "lucide-react";
import type { AiEffort, AiModel, Provider } from "../../../../ipc/agent";
import { effortOptions, selectedEffort } from "../../agent/effort";
import { openSettings } from "../../app/desktop";
import { formatShortcut, isMac, matchShortcut } from "../../lib/platform";
import { registerPopup } from "../../reader/surface";
import { changeAgentModel, hasModel, useAgent } from "../../state/agent";
import { useAiConfig } from "../../state/aiConfig";
import { Icon } from "../Icon";

const shortcut = { mod: true, shift: true, key: "m" };
const keyOf = (id: string, model: string) => JSON.stringify([id, model]);
const target = ({ id, revision }: Provider, model: string) => ({ id, revision, model });

function choices(providers: Provider[]) {
  return providers.flatMap((provider) => {
    const models: AiModel[] = provider.models ?? (provider.model ? [{ id: provider.model }] : []);
    return models.map((model) => ({
      provider, model, key: keyOf(provider.id, model.id),
      search: [model.id, provider.name, provider.host].join(" ").toLowerCase(),
    }));
  }).sort((a, b) => Number(!!b.model.favorite) - Number(!!a.model.favorite));
}

type Choice = ReturnType<typeof choices>[number];
type Picker = "model" | "effort";

function Models({ rows, current, close }: { rows: Choice[]; current: string | null; close(): void }) {
  const { t } = useTranslation();
  const [query, setQuery] = useState("");
  const [cursor, setCursor] = useState(current);
  const input = useRef<HTMLInputElement>(null);
  const activeRow = useRef<HTMLDivElement>(null);
  const id = useId();
  const terms = query.toLowerCase().trim().split(/\s+/);
  const matches = rows.filter((r) => terms.every((term) => r.search.includes(term)));
  const index = Math.max(0, matches.findIndex((r) => r.key === cursor));
  const active = matches[index];
  const busy = useAgent((s) => s.savingModel);
  const choose = (row: Choice) => {
    if (busy) return;
    if (row.key !== current) void changeAgentModel({ selection: target(row.provider, row.model.id) });
    close();
  };
  useLayoutEffect(() => {
    activeRow.current?.scrollIntoView({ block: "nearest" });
  }, [index, active?.key, query]);

  const navigate = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing || e.keyCode === 229 || !active) return;
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      const next = (index + (e.key === "ArrowUp" ? -1 : 1) + matches.length) % matches.length;
      setCursor(matches[next]!.key);
      input.current?.focus({ preventScroll: true });
    } else if (e.key === "Enter" && e.target === input.current) {
      e.preventDefault();
      if (!e.repeat) choose(active);
    }
  };

  return (
    <div className="ask-picker-list" onKeyDown={navigate}>
      <label className="model-filter">
        <Icon icon={Search} size="sm" />
        <input ref={input} type="text" role="combobox" aria-haspopup="grid" aria-controls={id} aria-expanded="true"
          aria-activedescendant={active ? id + "-" + index : undefined} aria-autocomplete="list"
          aria-label={t("agent.picker.search")} placeholder={t("agent.picker.search")} autoComplete="off" autoCapitalize="off" spellCheck={false}
          value={query} onChange={(e) => { setQuery(e.target.value); setCursor(null); }} />
      </label>
      <div id={id} role="grid" className="model-results" aria-label={t("agent.picker.choose")} aria-busy={busy}>
        {matches.map((row, i) => {
          const { provider, model, key } = row;
          const label = model.id + " · " + provider.name;
          const action = t(model.favorite ? "agent.picker.unpin" : "agent.picker.pin");
          return (
            <div key={key} role="row" id={id + "-" + i} ref={i === index ? activeRow : null} data-active={i === index || undefined}
              aria-selected={key === current} onFocus={() => setCursor(key)}>
              <div role="gridcell">
                <button tabIndex={i === index ? 0 : -1} aria-disabled={busy} title={label + " · " + provider.host}
                  onClick={() => choose(row)}>
                  <span>{model.id}</span><span>{provider.name}</span>
                  {key === current && <Icon icon={Check} size="sm" />}
                </button>
              </div>
              <div role="gridcell">
                <button className="model-star" tabIndex={i === index ? 0 : -1} aria-disabled={busy} aria-pressed={!!model.favorite}
                  title={action} aria-label={action + " · " + label} onClick={() => {
                    setCursor(key);
                    void changeAgentModel({ favorite: { ...target(provider, model.id), favorite: !model.favorite } });
                  }}>
                  <Icon icon={Star} />
                </button>
              </div>
            </div>
          );
        })}
      </div>
      {!matches.length && <p role="status">{t("agent.picker.noMatch")}</p>}
      <button className="ask-picker-settings" onClick={() => { close(); void openSettings("agent"); }}>
        <Icon icon={Settings} size="sm" />{t("agent.setup.open")}
      </button>
    </div>
  );
}

function Efforts({ provider, close }: { provider: Provider; close(): void }) {
  const { t } = useTranslation();
  const current = selectedEffort(provider);
  const choose = (effort: AiEffort) => {
    if (effort !== current) void changeAgentModel({ selection: { ...target(provider, provider.model), effort } });
    close();
  };
  return (
    <div role="menu" aria-label={t("agent.picker.effort")} onKeyDown={(e) => {
      if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
      e.preventDefault();
      const items = Array.from(e.currentTarget.querySelectorAll("button"));
      const index = items.indexOf(e.target as HTMLButtonElement);
      items[(index + (e.key === "ArrowUp" ? -1 : 1) + items.length) % items.length]?.focus();
    }}>
      {effortOptions(provider).map((value) => (
        <button key={value} role="menuitemradio" aria-checked={current === value} onClick={() => choose(value)}>
          {t(`agent.picker.level.${value}`)}
          {current === value && <Icon icon={Check} size="sm" />}
        </button>
      ))}
    </div>
  );
}

/** 与输入框共用的模型和思考档位选择器。弹层限制在问答栏内，不覆盖原生书页。 */
export function ModelPicker({ provider, area }: { provider: Provider | null; area: RefObject<HTMLTextAreaElement | null> }) {
  const { t } = useTranslation();
  const providers = useAiConfig((s) => s.config?.providers);
  const rows = useMemo(() => choices(providers ?? []), [providers]);
  const [open, setOpen] = useState<Picker | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const modelButton = useRef<HTMLButtonElement>(null);
  const effortButton = useRef<HTMLButtonElement>(null);
  const focus = useRef<HTMLElement | null>(null);
  const running = useAgent((s) => !!s.running);
  const busy = useAgent((s) => s.savingModel);
  const active = hasModel(provider) ? provider : null;
  const effort = active && effortOptions(active).length > 1 ? t(`agent.picker.level.${selectedEffort(active)}`) : null;
  const label = active ? active.model + " · " + active.name : t("agent.picker.choose");
  const close = () => {
    setOpen(null);
    focus.current?.focus({ preventScroll: true });
  };
  const toggle = (picker: Picker) => {
    if (busy || running) return;
    focus.current = picker === "model" ? modelButton.current : effortButton.current;
    setOpen(open === picker ? null : picker);
  };

  useEffect(() => {
    const el = area.current;
    if (!el || !rows.length || running || busy) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.isComposing || !matchShortcut(e, shortcut)) return;
      e.preventDefault();
      focus.current = el;
      setOpen("model");
    };
    el.addEventListener("keydown", onKey);
    return () => el.removeEventListener("keydown", onKey);
  }, [area, rows.length, running, busy]);

  const available = rows.length > 0 && (open !== "effort" || !!effort);
  useLayoutEffect(() => {
    if (!open) return;
    const popup = root.current?.querySelector<HTMLElement>(".model-popup");
    if (!available || running || !popup) { setOpen(null); return; }
    const touch = matchMedia("(hover: none) and (pointer: coarse)").matches;
    const first = open === "effort" ? '[aria-checked="true"]' : touch ? '[data-active] button' : "input";
    popup.querySelector<HTMLElement>(first)?.focus({ preventScroll: true });
    const outside = (e: Event) => {
      if (e.target instanceof Node && !root.current?.contains(e.target)) setOpen(null);
    };
    const off = registerPopup(close);
    document.addEventListener("pointerdown", outside, true);
    document.addEventListener("focusin", outside, true);
    return () => {
      off();
      document.removeEventListener("pointerdown", outside, true);
      document.removeEventListener("focusin", outside, true);
    };
  }, [open, running, available]);

  if (!rows.length) return (
    <button className="picker-trigger" onClick={() => void openSettings("agent")}><Icon icon={Settings} size="sm" />{t("agent.setup.open")}</button>
  );
  // 和目录范围选择器一样，弹层打开时由自己处理 Escape（state/shortcuts.ts）。
  return (
    <div className={open ? "model-picker scope-picker" : "model-picker"} ref={root}
      onKeyDown={(e) => {
        if (open && e.key === "Escape" && !e.nativeEvent.isComposing && e.keyCode !== 229) {
          e.preventDefault();
          close();
        }
      }}>
      <button ref={modelButton} className="picker-trigger model-trigger" aria-haspopup="dialog" aria-expanded={open === "model"}
        aria-label={active ? t("agent.picker.choose") + " · " + label : label} title={label + " (" + formatShortcut(shortcut) + ")"}
        aria-keyshortcuts={(isMac() ? "Meta" : "Control") + "+Shift+M"} disabled={running} aria-disabled={busy || running} onClick={() => toggle("model")}>
        <span>{active?.model ?? label}</span><Icon icon={ChevronDown} size="sm" />
      </button>
      {effort && (
        <button ref={effortButton} className="picker-trigger effort-trigger" aria-haspopup="menu" aria-expanded={open === "effort"}
          aria-label={t("agent.picker.effort") + " · " + effort} title={t("agent.picker.effort")} disabled={running} aria-disabled={busy || running} onClick={() => toggle("effort")}>
          <Icon icon={Brain} size="sm" />{effort}
        </button>
      )}
      {open && (
        <div className={`model-popup ${open}`} role={open === "model" ? "dialog" : undefined} aria-label={open === "model" ? t("agent.picker.choose") : undefined}>
          {open === "model" ? <Models rows={rows} current={active && keyOf(active.id, active.model)} close={close} />
            : active && effort && <Efforts provider={active} close={close} />}
        </div>
      )}
    </div>
  );
}
