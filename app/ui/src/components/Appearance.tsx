/** 外观小部件：方案缩略预览、方案卡片、书页配色色块（DESIGN §3.5.6，与原型一致）。 */
import { useTranslation } from "react-i18next";
import { Pencil, Plus, SquarePen } from "lucide-react";
import { presetSchemeIds, presetSchemes, readingSchemeIds, readingSchemes, resolveVariant, type ColorScheme, type PageColors, type PageSchemeChoice, type SchemeMode } from "../design";
import { effectiveScheme, MAX_CUSTOM_SCHEMES, schemeById, useSettings } from "../state/settings";
import { Icon } from "./Icon";

export function useSchemeLabel() {
  const { t } = useTranslation();
  return (scheme: ColorScheme) => (scheme.id in presetSchemes ? t(`schemes.${scheme.id}.name`) : scheme.label);
}

/** 方案缩略预览：侧栏 + 文档区 + 一行强调色“当前行” + 一处命中 + 主按钮。 */
export function Thumb({ scheme, mode }: { scheme: ColorScheme; mode: SchemeMode }) {
  const { t } = useTranslation();
  const u = resolveVariant(scheme, mode).ui;
  return (
    <span className="thumb" aria-hidden="true" style={{ background: u["bg-surface"], borderColor: u["border-strong"] }}>
      <i style={{ background: u["bg-chrome"], borderRight: `1px solid ${u.border}` }}>
        <b style={{ background: u["bg-selected"], color: u.accent }}>—</b>
        <b style={{ background: "transparent", color: u["fg-muted"] }}>—</b>
      </i>
      <i>
        <b style={{ color: u.fg }}>{t("thumb.text")}</b>
        <b style={{ background: u.mark, color: u["mark-fg"] }}>{t("thumb.hit")}</b>
        <b style={{ background: u.accent, color: u["fg-on-accent"], borderRadius: 3 }}>{t("thumb.button")}</b>
      </i>
    </span>
  );
}

export function SchemeCards({ mode, onEdit }: { mode: SchemeMode; onEdit: (id: string, isNew: boolean) => void }) {
  const { t } = useTranslation();
  const settings = useSettings();
  const label = useSchemeLabel();
  const selected = settings.draft ? settings.draft.spec.id : settings.scheme;
  const list = [...presetSchemeIds.map((id) => ({ id, custom: false })), ...settings.customSchemes.map((c) => ({ id: c.id, custom: true }))];
  return (
    <div className="scards">
      {list.map(({ id, custom }) => {
        const scheme = schemeById(settings, id);
        return (
          <div className="scard-w" key={id}>
            <button className="scard" aria-pressed={selected === id} onClick={() => settings.set("scheme", id)} data-scheme-card={id}>
              <Thumb scheme={scheme} mode={mode} />
              <span className="n">
                {label(scheme)}
                {id === "nord" && <small>{t("appearance.default")}</small>}
              </span>
              <span className="d">{custom ? t("appearance.basedOn", { name: t(`schemes.${settings.customSchemes.find((c) => c.id === id)?.base ?? "nord"}.name`) }) : t(`schemes.${id}.desc`)}</span>
            </button>
            <button className="scard-x" aria-label={custom ? t("appearance.editScheme", { name: label(scheme) }) : t("appearance.customizeFrom", { name: label(scheme) })} title={custom ? undefined : t("appearance.customizeHint")} onClick={() => onEdit(id, !custom)}>
              <Icon icon={custom ? Pencil : SquarePen} size="sm" />
            </button>
          </div>
        );
      })}
      <div className="scard-w">
        <button className="scard add" disabled={settings.customSchemes.length >= MAX_CUSTOM_SCHEMES} title={settings.customSchemes.length >= MAX_CUSTOM_SCHEMES ? t("editor.tooMany", { count: MAX_CUSTOM_SCHEMES }) : undefined} onClick={() => onEdit(settings.scheme in presetSchemes ? settings.scheme : "nord", true)}>
          <span className="thumb add">
            <Icon icon={Plus} />
          </span>
          <span className="n">{t("appearance.custom")}</span>
          <span className="d">{t("appearance.customDesc")}</span>
        </button>
      </div>
    </div>
  );
}

/** 书页配色色块：跟随界面、四个阅读方案、书的原样。 */
export function PageSwatches({ mode }: { mode: SchemeMode }) {
  const { t } = useTranslation();
  const settings = useSettings();
  const label = useSchemeLabel();
  const current = effectiveScheme(settings);
  const choices: [PageSchemeChoice, string, PageColors | null][] = [
    ["follow", t("pageScheme.follow"), resolveVariant(current, mode).page],
    ...readingSchemeIds.map((id): [PageSchemeChoice, string, PageColors] => [id, t(`pageScheme.${id}`), readingSchemes[id].page]),
    ["original", t("pageScheme.original"), null],
  ];
  return (
    <div className="swatches" role="group" aria-label={t("appearance.pageScheme")}>
      {choices.map(([k, name, page]) => (
        <button key={k} className="sw" aria-pressed={settings.pageScheme === k} title={k === "follow" ? t("pageScheme.followTitle", { name: label(current) }) : name} onClick={() => settings.set("pageScheme", k)}>
          <span className={`s${page ? "" : " orig"}`} style={page ? { background: page.paper, color: page.ink } : undefined}>
            {t("pageScheme.glyph")}
          </span>
          <span className="n">{name}</span>
          {k === "follow" && <span className="sub">{label(current)}</span>}
        </button>
      ))}
    </div>
  );
}
