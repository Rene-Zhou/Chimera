/**
 * 阅读设置弹层（Aa，DESIGN §4.12）：书页配色色块、字号滑杆、行距、字体、行宽、“优化排版”开关；
 * 最下面一行“界面配色方案：Nord ›”打开设置。改动即时生效，只影响书页。
 *
 * 用不依赖额外组件库的轻量弹层：Esc 或点击外部关闭，关闭后焦点回到 Aa 按钮（DESIGN §6）。
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ALargeSmall } from "lucide-react";
import { resolvedMode } from "../app/appearance";
import type { ContentFont, ContentWidth } from "../design";
import { PageSwatches, useSchemeLabel } from "../components/Appearance";
import { Icon } from "../components/Icon";
import { Seg, Switch } from "../components/SettingsDialog";
import { effectiveScheme, useSettings } from "../state/settings";
import { useUi } from "../state/ui";
import { useSystemDarkValue } from "./theme";

export function ReadingButton() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const close = (restoreFocus: boolean) => {
    setOpen(false);
    if (restoreFocus) button.current?.focus();
  };
  return (
    <>
      <button
        ref={button}
        className="ibtn"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={t("pagebar.reading")}
        data-tip={open ? undefined : t("pagebar.reading")}
        data-tip-pos="end"
        onClick={() => setOpen((o) => !o)}
      >
        <Icon icon={ALargeSmall} />
      </button>
      {open && <ReadingPopover anchor={button} onClose={close} />}
    </>
  );
}

function ReadingPopover({ anchor, onClose }: { anchor: React.RefObject<HTMLButtonElement | null>; onClose: (restoreFocus: boolean) => void }) {
  const { t } = useTranslation();
  const settings = useSettings();
  const dark = useSystemDarkValue();
  const label = useSchemeLabel();
  const mode = resolvedMode(settings.mode, dark);
  const r = settings.reading;
  const setReading = (patch: Partial<typeof r>) => settings.set("reading", { ...r, ...patch });
  const ref = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const [pos, setPos] = useState<{ top: number; right: number } | null>(null);

  useLayoutEffect(() => {
    const place = () => {
      const a = anchor.current?.getBoundingClientRect();
      if (a) setPos({ top: Math.round(a.bottom + 6), right: Math.max(8, Math.round(window.innerWidth - a.right)) });
    };
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [anchor]);

  useEffect(() => {
    ref.current?.querySelector<HTMLElement>('[aria-pressed="true"]')?.focus();
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node;
      if (ref.current?.contains(target) || anchor.current?.contains(target)) return;
      closeRef.current(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      closeRef.current(true);
    };
    // 书页 iframe 获得焦点（点击书页）也关闭。
    const onBlur = () => setTimeout(() => document.activeElement instanceof HTMLIFrameElement && closeRef.current(false), 0);
    document.addEventListener("pointerdown", onDown, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", onBlur);
    return () => {
      document.removeEventListener("pointerdown", onDown, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", onBlur);
    };
  }, [anchor]);

  return (
    <div
      ref={ref}
      className="pop aa"
      role="dialog"
      aria-label={t("aa.label")}
      style={{ position: "fixed", top: pos?.top ?? -9999, right: pos?.right ?? 8 }}
      data-testid="reading-popover"
    >
      <div>
        <div className="lab">
          <span>{t("appearance.pageScheme")}</span>
          <span>{t("aa.pageOnly")}</span>
        </div>
        <PageSwatches mode={mode} />
      </div>
      <div>
        <div className="lab">
          <span>{t("reading.fontSize")}</span>
          <span>{t("aa.px", { size: r.fontSize })}</span>
        </div>
        <div className="slider">
          <span className="a">A</span>
          <input type="range" min={12} max={28} step={1} value={r.fontSize} aria-label={t("reading.fontSize")} onChange={(e) => setReading({ fontSize: Number(e.target.value) })} />
          <span className="a big">A</span>
        </div>
      </div>
      <div>
        <div className="lab">
          <span>{t("reading.lineHeight")}</span>
        </div>
        <Seg value={r.lineHeight} label={t("reading.lineHeight")} onChange={(v) => setReading({ lineHeight: v })} options={[[1.5, t("reading.lh.tight")], [1.75, t("reading.lh.medium")], [2, t("reading.lh.loose")]]} />
      </div>
      <div>
        <div className="lab">
          <span>{t("reading.font")}</span>
        </div>
        <Seg<ContentFont> value={r.font} label={t("reading.font")} onChange={(v) => setReading({ font: v })} options={[["book", t("reading.fonts.book")], ["sans", t("reading.fonts.sans")], ["serif", t("reading.fonts.serif")]]} />
      </div>
      <div>
        <div className="lab">
          <span>{t("reading.width")}</span>
        </div>
        <Seg<ContentWidth> value={r.width} label={t("reading.width")} onChange={(v) => setReading({ width: v })} options={[["narrow", t("reading.widths.narrow")], ["medium", t("reading.widths.medium")], ["wide", t("reading.widths.wide")], ["full", t("reading.widths.full")]]} />
      </div>
      <div className="check">
        <span style={{ flex: 1 }}>
          {t("reading.refine")}
          <small>{t("aa.refineHint")}</small>
        </span>
        <Switch checked={r.refineTypography} label={t("reading.refine")} onChange={(v) => setReading({ refineTypography: v })} />
      </div>
      <button
        className="more-link"
        onClick={() => {
          onClose(false);
          useUi.getState().set({ settings: "appearance", palette: false });
        }}
      >
        {t("aa.uiScheme", { name: label(effectiveScheme(settings)) })}
      </button>
    </div>
  );
}
