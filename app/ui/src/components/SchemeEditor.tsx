/** 配色编辑器（DESIGN §3.5.6）：改背景、文字、强调色、链接色，实时作用于整个应用，并显示对比度清单。 */
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Info, TriangleAlert } from "lucide-react";
import { checkVariant, contrastRatio, formatRatio, isHex6, presetSchemeIds, type PresetSchemeId, type SchemeSeeds } from "../design";
import { buildSpec, useSettings } from "../state/settings";
import { linkFromDraft, seedValue, setBase, setLabel, setSeed, setSeedError, setSlot } from "../state/schemeDraft";
import { Icon } from "./Icon";

const SEEDS: (keyof SchemeSeeds)[] = ["background", "text", "accent", "link"];

function HexInput({ k, value, disabled, label }: { k: keyof SchemeSeeds; value: string; disabled: boolean; label: string }) {
  const [text, setText] = useState(value);
  useEffect(() => setText(value), [value]);
  const commit = () => {
    const v = text.trim();
    if (isHex6(v)) setSeed(k, v);
    else if (v !== value) setSeedError(k, true);
  };
  return (
    <input
      className="hex"
      value={text}
      maxLength={7}
      spellCheck={false}
      autoComplete="off"
      disabled={disabled}
      aria-label={label}
      onChange={(e) => setText(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") commit();
      }}
    />
  );
}

export function SchemeEditor() {
  const { t } = useTranslation();
  const draft = useSettings((s) => s.draft);
  if (!draft) return null;
  const built = buildSpec(draft.spec);
  const variant = built ? built.scheme[draft.slot] : null;

  return (
    <div className="ce">
      <div className="ce-top">
        <label className="ce-name">
          <span>{t("editor.name")}</span>
          <input value={draft.spec.label} maxLength={24} onChange={(e) => setLabel(e.target.value)} />
        </label>
        <label className="ce-name">
          <span>{t("editor.base")}</span>
          <select value={draft.spec.base} onChange={(e) => setBase(e.target.value as PresetSchemeId)}>
            {presetSchemeIds.map((id) => (
              <option key={id} value={id}>
                {t(`schemes.${id}.name`)}
              </option>
            ))}
          </select>
        </label>
      </div>
      <div className="seg ce-slot" role="group" aria-label={t("editor.variant")}>
        {(["light", "dark"] as const).map((slot) => (
          <button key={slot} aria-pressed={draft.slot === slot} onClick={() => setSlot(slot)}>
            {t(`theme.${slot}`)}
            {draft.spec[slot] ? " ·" : ""}
          </button>
        ))}
      </div>
      <div className="ce-seeds">
        {SEEDS.map((k) => {
          const v = seedValue(k);
          const follow = k === "link" && !v;
          const own = Boolean(draft.spec[draft.slot]?.[k]);
          const name = t(`editor.seed.${k}`);
          return (
            <div className="ce-seed" key={k} data-follow={follow}>
              <span className="l">{name}</span>
              {k === "link" && (
                <label className="ce-follow">
                  <input type="checkbox" checked={follow} onChange={(e) => setSeed("link", e.target.checked ? null : linkFromDraft())} />
                  {t("editor.followAccent")}
                </label>
              )}
              <input type="color" value={v ?? seedValue("accent") ?? "#000000"} disabled={follow} aria-label={t("editor.pick", { name })} onChange={(e) => setSeed(k, e.target.value)} />
              <HexInput k={k} value={v ?? ""} disabled={follow} label={t("editor.hex", { name })} />
              <button className="ce-link" disabled={!own} onClick={() => setSeed(k, null)}>
                {t("editor.reset")}
              </button>
              {draft.errors[k] && <span className="err">{t("editor.hexError")}</span>}
            </div>
          );
        })}
      </div>
      {variant && (
        <>
          <div className="ce-prev" aria-hidden="true" style={{ background: variant.ui["bg-chrome"], borderColor: variant.ui["border-strong"] }}>
            <div className="side" style={{ color: variant.ui["fg-muted"] }}>
              <span>{t("editor.preview.prev")}</span>
              <span style={{ background: variant.ui["bg-selected"], color: variant.ui.accent, fontWeight: 500 }}>{t("editor.preview.current")}</span>
              <span>{t("editor.preview.next")}</span>
            </div>
            <div className="pg" style={{ background: variant.page.paper, color: variant.page.ink, borderColor: variant.ui.border }}>
              {t("editor.preview.before")}
              <mark style={{ background: variant.page.hit, color: variant.page.ink }}>{t("editor.preview.hit")}</mark>
              {t("editor.preview.middle")}
              <a style={{ color: variant.page.link }}>{t("editor.preview.link")}</a>
              <span className="m" style={{ color: variant.page.inkMuted }}>
                {t("editor.preview.muted")}
              </span>
              <span className="pbtn2" style={{ background: variant.ui.accent, color: variant.ui["fg-on-accent"] }}>
                {t("editor.preview.button")}
              </span>
            </div>
          </div>
          <details><summary>{t("editor.contrast")}</summary><Checks /></details>
        </>
      )}
    </div>
  );
}

function Checks() {
  const { t } = useTranslation();
  const draft = useSettings((s) => s.draft);
  if (!draft) return null;
  const built = buildSpec(draft.spec);
  if (!built) return null;
  const v = built.scheme[draft.slot];
  const rep = built.reports[draft.slot] ?? null;
  const res = checkVariant(v);
  const min = (rule: string) => Math.min(...res.filter((x) => x.rule === rule).map((x) => x.ratio));
  const adj = (seed: string) => rep?.adjustments.find((a) => a.seed === seed) ?? null;
  const rows: [string, number, number, ReturnType<typeof adj>][] = [
    ["text", contrastRatio(v.page.ink, v.page.paper), 7, adj("text")],
    ["muted", min("fg-muted"), 4.5, null],
    ["accent", min("accent-text"), 4.5, adj("accent")],
    ["link", contrastRatio(v.page.link, v.page.paper), 4.5, adj("link")],
    ["onAccent", min("on-accent"), 4.5, null],
  ];
  const warnings = (rep?.warnings ?? []).filter((w) => w.kind === "mode-mismatch" || w.kind === "accent-near-hit" || w.kind === "unreachable");
  return (
    <ul className="ce-checks" aria-live="polite">
      {rows.map(([name, ratio, rec, a]) => {
        const state = a ? "adj" : ratio >= rec - 0.005 ? "ok" : ratio >= 4.5 - 0.005 ? "warn" : "bad";
        return (
          <li key={name} className="ce-chk" data-state={state}>
            <span className="ic">
              <Icon icon={state === "ok" ? Check : state === "adj" ? Info : TriangleAlert} size="sm" />
            </span>
            <span className="n">{t(`editor.check.${name}`)}</span>
            <span className="r">{formatRatio(ratio)}</span>
            {a ? (
              <span className="note2">
                {t("editor.adjusted", { color: a.to, before: formatRatio(a.ratioBefore), after: formatRatio(a.ratioAfter) })}
                <button className="ce-link" onClick={() => setSeed(a.seed, a.to)}>
                  {t("editor.adopt")}
                </button>
              </span>
            ) : state === "warn" ? (
              <span className="note2">{t("editor.belowRecommended", { ratio: rec })}</span>
            ) : state === "bad" ? (
              <span className="note2">{t("editor.belowMinimum")}</span>
            ) : null}
          </li>
        );
      })}
      {warnings.map((w, i) => (
        <li key={"w" + i} className="ce-chk" data-state="warn">
          <span className="ic">
            <Icon icon={TriangleAlert} size="sm" />
          </span>
          <span className="n" style={{ gridColumn: "2 / span 2" }}>
            {w.kind === "mode-mismatch"
              ? t("editor.modeMismatch", { slot: t(`theme.${w.slot}`), actual: t(`theme.${w.actual}`) })
              : w.kind === "accent-near-hit"
                ? t("editor.accentNearHit")
                : t("editor.unreachable")}
          </span>
        </li>
      ))}
    </ul>
  );
}
