/**
 * 设置对话框（DESIGN §4.15）：通用、外观与阅读（明暗、配色方案与编辑器、书页配色、阅读默认值、目录自动定位）、
 * 搜索、问答与隐私、快捷键。设置经 `settings_merge` 持久化。
 */
import * as Dialog from "@radix-ui/react-dialog";
import { useTranslation } from "react-i18next";
import type { LucideIcon } from "lucide-react";
import { ALargeSmall, ChevronLeft, Keyboard, Search, Settings, ShieldCheck, X } from "lucide-react";
import { useSyncExternalStore } from "react";
import type { ContentFont, ContentWidth, UiTheme } from "../design";
import { formatShortcut } from "../lib/platform";
import { resolvedMode, systemDark } from "../app/appearance";
import { cancelDraft, deleteDraft, saveDraft, startEdit } from "../state/schemeDraft";
import { effectiveScheme, MAX_CUSTOM_SCHEMES, useSettings, type Language } from "../state/settings";
import { notify } from "../state/ui";
import { SHORTCUTS } from "../state/shortcuts";
import { useUi, type SettingsSection } from "../state/ui";
import { PageSwatches, SchemeCards, Thumb } from "./Appearance";
import { Icon } from "./Icon";
import { SchemeEditor } from "./SchemeEditor";
import { openV1Import } from "../reader/v1Import";

const NAV: [SettingsSection, LucideIcon][] = [
  ["general", Settings],
  ["appearance", ALargeSmall],
  ["search", Search],
  ["ai", ShieldCheck],
  ["keys", Keyboard],
];

function subscribeDark(cb: () => void) {
  const mq = matchMedia("(prefers-color-scheme: dark)");
  mq.addEventListener("change", cb);
  return () => mq.removeEventListener("change", cb);
}

export function useSystemDark() {
  return useSyncExternalStore(subscribeDark, systemDark, () => false);
}

export function Switch({ checked, label, onChange }: { checked: boolean; label: string; onChange: (v: boolean) => void }) {
  return <button className="switch" role="switch" aria-checked={checked} aria-label={label} onClick={() => onChange(!checked)} />;
}

export function Seg<T extends string | number>({ value, options, label, onChange }: { value: T; options: [T, string][]; label: string; onChange: (v: T) => void }) {
  return (
    <div className="seg" role="group" aria-label={label}>
      {options.map(([v, n]) => (
        <button key={String(v)} aria-pressed={value === v} onClick={() => onChange(v)}>
          {n}
        </button>
      ))}
    </div>
  );
}

export function SettingsDialog() {
  const { t } = useTranslation();
  const section = useUi((s) => s.settings);
  const draft = useSettings((s) => s.draft);
  const close = () => {
    if (useSettings.getState().draft) cancelDraft();
    useUi.getState().set({ settings: null });
  };
  return (
    <Dialog.Root open={section !== null} onOpenChange={(o) => !o && close()}>
      <Dialog.Portal>
        <Dialog.Overlay className="overlay-wrap" style={{ zIndex: 50 }} />
        <Dialog.Content className="dialog" aria-describedby={undefined} data-testid="settings">
          <nav className="dnav" aria-label={t("settings.title")}>
            <Dialog.Title asChild>
              <h2>{t("settings.title")}</h2>
            </Dialog.Title>
            {NAV.map(([id, icon]) => (
              <button
                key={id}
                aria-current={section === id}
                onClick={() => {
                  if (draft && id !== "appearance") cancelDraft();
                  useUi.getState().set({ settings: id });
                }}
              >
                <Icon icon={icon} size="sm" />
                {t(`settings.nav.${id}`)}
              </button>
            ))}
          </nav>
          <div className="dbody">
            <Dialog.Close className="ibtn dclose" aria-label={t("settings.close")}>
              <Icon icon={X} />
            </Dialog.Close>
            {section === "general" && <General />}
            {section === "appearance" && (draft ? <EditorPage /> : <AppearancePage />)}
            {section === "search" && <SearchPage />}
            {section === "ai" && <AiPage />}
            {section === "keys" && <KeysPage />}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function General() {
  const { t } = useTranslation();
  const language = useSettings((s) => s.language);
  return (
    <>
      <h3>{t("settings.nav.general")}</h3>
      <div className="set">
        <span className="l">{t("settings.language")}</span>
        <span className="d">{t("settings.languageDesc")}</span>
        <span className="c">
          <select className="sel" aria-label={t("settings.language")} value={language} onChange={(e) => useSettings.getState().set("language", e.target.value as Language)}>
            <option value="system">{t("settings.languageSystem")}</option>
            <option value="zh-CN">简体中文</option>
            <option value="en">English</option>
          </select>
        </span>
      </div>
      <div className="set">
        <span className="l">{t("settings.external")}</span>
        <span className="d">{t("settings.externalDesc")}</span>
      </div>
      <div className="set">
        <span className="l">{t("settings.offline")}</span>
        <span className="d">{t("settings.offlineDesc")}</span>
      </div>
      <div className="set">
        <span className="l">{t("settings.v1Import")}</span>
        <span className="d">{t("settings.v1ImportDesc")}</span>
        <span className="c">
          <button className="btn" onClick={openV1Import}>
            {t("settings.v1ImportButton")}
          </button>
        </span>
      </div>
    </>
  );
}

function AppearancePage() {
  const { t } = useTranslation();
  const settings = useSettings();
  const dark = useSystemDark();
  const mode = resolvedMode(settings.mode, dark);
  const scheme = effectiveScheme(settings);
  const r = settings.reading;
  const setReading = (patch: Partial<typeof r>) => settings.set("reading", { ...r, ...patch });
  const modes: UiTheme[] = ["system", "light", "dark"];
  return (
    <>
      <h3>{t("settings.nav.appearance")}</h3>
      <div className="set stack">
        <span className="l">{t("appearance.mode")}</span>
        <div className="c theme-cards">
          {modes.map((m) => (
            <button key={m} className="tcard" aria-pressed={settings.mode === m} onClick={() => settings.set("mode", m)}>
              <span className={`prev${m === "system" ? " split" : ""}`}>
                <Thumb scheme={scheme} mode={m === "dark" ? "dark" : "light"} />
                {m === "system" && <Thumb scheme={scheme} mode="dark" />}
              </span>
              {t(`theme.${m}`)}
            </button>
          ))}
        </div>
      </div>
      <div className="set stack">
        <span className="l">{t("appearance.scheme")}</span>
        <span className="d">{t("appearance.schemeDesc")}</span>
        <div className="c">
          <SchemeCards mode={mode} onEdit={(id, isNew) => startEdit(id, isNew, (base) => t("editor.defaultName", { name: t(`schemes.${base}.name`) }))} />
        </div>
      </div>
      <div className="set stack">
        <span className="l">{t("appearance.pageScheme")}</span>
        <span className="d">{t("appearance.pageSchemeDesc")}</span>
        <div className="c">
          <PageSwatches mode={mode} />
        </div>
      </div>
      <div className="set">
        <span className="l">{t("reading.fontSize")}</span>
        <span className="d">{t("reading.fontSizeDesc", { size: r.fontSize })}</span>
        <span className="c">
          <input type="range" min={12} max={28} step={1} value={r.fontSize} aria-label={t("reading.fontSize")} onChange={(e) => setReading({ fontSize: Number(e.target.value) })} style={{ accentColor: "var(--ch-accent)" }} />
        </span>
      </div>
      <div className="set">
        <span className="l">{t("reading.lineHeight")}</span>
        <span className="c">
          <Seg value={r.lineHeight} label={t("reading.lineHeight")} onChange={(v) => setReading({ lineHeight: v })} options={[[1.5, t("reading.lh.tight")], [1.75, t("reading.lh.medium")], [2, t("reading.lh.loose")]]} />
        </span>
      </div>
      <div className="set">
        <span className="l">{t("reading.font")}</span>
        <span className="c">
          <Seg<ContentFont> value={r.font} label={t("reading.font")} onChange={(v) => setReading({ font: v })} options={[["book", t("reading.fonts.book")], ["sans", t("reading.fonts.sans")], ["serif", t("reading.fonts.serif")]]} />
        </span>
      </div>
      <div className="set">
        <span className="l">{t("reading.width")}</span>
        <span className="c">
          <Seg<ContentWidth> value={r.width} label={t("reading.width")} onChange={(v) => setReading({ width: v })} options={[["narrow", t("reading.widths.narrow")], ["medium", t("reading.widths.medium")], ["wide", t("reading.widths.wide")], ["full", t("reading.widths.full")]]} />
        </span>
      </div>
      <div className="set">
        <span className="l">{t("reading.refine")}</span>
        <span className="d">{t("reading.refineDesc")}</span>
        <span className="c">
          <Switch checked={r.refineTypography} label={t("reading.refine")} onChange={(v) => setReading({ refineTypography: v })} />
        </span>
      </div>
      <div className="set">
        <span className="l">{t("appearance.autoReveal")}</span>
        <span className="d">{t("appearance.autoRevealDesc")}</span>
        <span className="c">
          <Switch checked={settings.autoReveal} label={t("appearance.autoReveal")} onChange={(v) => settings.set("autoReveal", v)} />
        </span>
      </div>
    </>
  );
}

function EditorPage() {
  const { t } = useTranslation();
  const draft = useSettings((s) => s.draft);
  if (!draft) return null;
  return (
    <>
      <button className="ce-back" onClick={cancelDraft}>
        <Icon icon={ChevronLeft} size="sm" />
        {t("settings.nav.appearance")}
      </button>
      <h3>{draft.isNew ? t("editor.newTitle") : t("editor.editTitle")}</h3>
      <SchemeEditor />
      <div className="ce-foot">
        {!draft.isNew && (
          <button className="btn danger-text" onClick={deleteDraft}>
            {t("editor.delete")}
          </button>
        )}
        <button className="btn" onClick={cancelDraft}>
          {t("common.cancel")}
        </button>
        <button className="btn primary" onClick={() => saveDraft(t("editor.fallbackName")) || notify(t("editor.tooMany", { count: MAX_CUSTOM_SCHEMES }))}>
          {t("common.save")}
        </button>
      </div>
    </>
  );
}

function SearchPage() {
  const { t } = useTranslation();
  return (
    <>
      <h3>{t("settings.nav.search")}</h3>
      <div className="set">
        <span className="l">{t("settings.tc")}</span>
        <span className="d">{t("settings.tcDesc")}</span>
      </div>
      <div className="set">
        <span className="l">{t("settings.indexCache")}</span>
        <span className="d">{t("settings.indexCacheDesc")}</span>
      </div>
    </>
  );
}

function AiPage() {
  const { t } = useTranslation();
  return (
    <>
      <h3>{t("settings.nav.ai")}</h3>
      <div className="set">
        <span className="l">{t("settings.aiOff")}</span>
        <span className="d">{t("settings.aiOffDesc")}</span>
      </div>
    </>
  );
}

function KeysPage() {
  const { t } = useTranslation();
  return (
    <>
      <h3>{t("settings.nav.keys")}</h3>
      <p style={{ color: "var(--ch-fg-muted)", margin: "0 0 8px", fontSize: 12 }}>{t("settings.keysNote")}</p>
      <table className="keys">
        <tbody>
          {SHORTCUTS.map((s) => (
            <tr key={s.action}>
              <td>{t(`actions.${s.action}`)}</td>
              <td>
                {s.keys.slice(0, 2).map((k, i) => (
                  <kbd key={i} style={{ marginLeft: 4 }}>
                    {formatShortcut(k)}
                  </kbd>
                ))}
              </td>
            </tr>
          ))}
          <tr>
            <td>{t("actions.tab.nth")}</td>
            <td>
              <kbd>{formatShortcut({ mod: true, key: "1" })}…9</kbd>
            </td>
          </tr>
        </tbody>
      </table>
    </>
  );
}
