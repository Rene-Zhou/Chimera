/**
 * 底部弹出层（DESIGN §4.19）：只承载轻量操作——阅读设置（“更多”）、书签编辑、快速设置、书的操作。
 * 顶部抓手、背后遮罩；点遮罩、系统返回或 Esc 关闭；打开时焦点移入，关闭后回到触发按钮。
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight, Quote, Redo2, TextSearch, Undo2 } from "lucide-react";
import { resolvedMode } from "../app/appearance";
import { PageSwatches, SchemeCards, useSchemeLabel } from "../components/Appearance";
import { Icon } from "../components/Icon";
import { useCanCover } from "../reader/surface";
import { useOccluder } from "../components/ReadingSurface";
import { Seg } from "../components/SettingsDialog";
import type { ContentFont, UiTheme } from "../design";
import { openFind } from "../reader/find";
import { useSystemDarkValue } from "../reader/theme";
import { useBookmarks } from "../state/bookmarks";
import { useLibrary } from "../state/library";
import { startEdit } from "../state/schemeDraft";
import { effectiveScheme, useSettings, type Language } from "../state/settings";
import { activeTab } from "../state/tabs";
import { notify, toast, useUi } from "../state/ui";
import { citationLink } from "../lib/citation";
import { canReaderBack, canReaderForward, openSheet, phoneForward, popTo, usePhoneNav, type Sheet } from "./nav";
import { relocateBook } from "./flows";
import { goHistory } from "../reader";
import { useBookTitle } from "./parts";

const SHEET_DISMISS_DY = 70;
const TABBABLE = 'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])';

function tabbableIn(root: HTMLElement): HTMLElement[] {
  return [...root.querySelectorAll<HTMLElement>(TABBABLE)].filter((el) => {
    if (el.closest("[inert],[hidden]")) return false;
    const rect = el.getBoundingClientRect();
    return rect.width > 0 || rect.height > 0;
  });
}

/** 仅滚动弹出层自身容器，把焦点目标带入可视区域，避免 preventScroll 导致越界且不扰动底层页面滚动。 */
function revealInSheet(container: HTMLElement, target: HTMLElement) {
  const pad = 12;
  const c = container.getBoundingClientRect();
  const r = target.getBoundingClientRect();
  const topLimit = c.top + pad;
  const bottomLimit = c.bottom - pad;
  if (r.top < topLimit) {
    container.scrollTop = Math.max(0, container.scrollTop - (topLimit - r.top));
  } else if (r.bottom > bottomLimit) {
    container.scrollTop += r.bottom - bottomLimit;
  }
}

export function SheetLayer() {
  const sheet = usePhoneNav((s) => s.sheet);
  const [shown, setShown] = useState<Sheet | null>(sheet);
  const [open, setOpen] = useState(false);
  const [dragY, setDragY] = useState(0);
  const panel = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLElement | null>(null);
  const drag = useRef<{ y: number; x: number; active: boolean } | null>(null);
  const canCover = useCanCover();
  useOccluder("phone.sheet", sheet || shown ? "sheet" : null);

  useLayoutEffect(() => {
    if (sheet) {
      if (!shown) trigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      setShown(sheet);
      setDragY(0);
      drag.current = null;
      const frame = requestAnimationFrame(() => setOpen(true));
      return () => cancelAnimationFrame(frame);
    }
    setOpen(false);
    setDragY(0);
    drag.current = null;
    const timer = setTimeout(() => {
      const el = panel.current;
      const active = document.activeElement;
      // 若关闭动作已将焦点显式交接给其他交互控件（如切至页内查找框），不得再把焦点抢回原触发按钮。
      const shouldRestore = !active || active === document.body || (el ? el.contains(active) : false);
      setShown(null);
      const back = trigger.current;
      trigger.current = null;
      if (shouldRestore && back?.isConnected) back.focus({ preventScroll: true });
    }, 240);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sheet]);

  useEffect(() => {
    const el = panel.current;
    if (open && el && !el.contains(document.activeElement)) {
      const target = el.querySelector<HTMLElement>('[aria-pressed="true"], input, button');
      if (target) {
        target.focus({ preventScroll: true });
        revealInSheet(el, target);
      }
    }
  }, [open, canCover]);

  if (!shown || !canCover) return null;
  return (
    <div className="ph-sheet-layer" data-open={open && sheet !== null}>
      <div className="ph-sheet-scrim" onClick={() => openSheet(null)} aria-hidden="true" />
      <div
        ref={panel}
        className="ph-sheet"
        role="dialog"
        aria-modal="true"
        aria-labelledby="ph-sheet-title"
        data-testid="phone-sheet"
        style={dragY > 0 ? { transform: `translateY(${dragY}px)`, transition: "none" } : undefined}
        onTouchStart={(e) => {
          if (e.touches.length !== 1) return;
          const target = e.target;
          if (target instanceof HTMLInputElement && target.type === "range") return;
          if ((panel.current?.scrollTop ?? 0) > 0) return;
          const touch = e.touches[0]!;
          drag.current = { y: touch.clientY, x: touch.clientX, active: false };
        }}
        onTouchMove={(e) => {
          const d = drag.current;
          if (!d || e.touches.length !== 1) return;
          const touch = e.touches[0]!;
          const dy = touch.clientY - d.y;
          const dx = Math.abs(touch.clientX - d.x);
          if (!d.active) {
            if (dy <= 6 || dy <= dx || (panel.current?.scrollTop ?? 0) > 0) return;
            d.active = true;
          }
          setDragY(Math.max(0, dy));
        }}
        onTouchEnd={() => {
          const d = drag.current;
          drag.current = null;
          if (d?.active && dragY >= SHEET_DISMISS_DY) openSheet(null);
          setDragY(0);
        }}
        onTouchCancel={() => {
          drag.current = null;
          setDragY(0);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            openSheet(null);
            return;
          }
          if (e.key === "Tab" && panel.current) {
            e.preventDefault();
            const list = tabbableIn(panel.current);
            if (!list.length) return;
            const cur = document.activeElement instanceof HTMLElement ? document.activeElement : null;
            const idx = cur ? list.indexOf(cur) : -1;
            const next = idx < 0
              ? (e.shiftKey ? list[list.length - 1]! : list[0]!)
              : list[(idx + (e.shiftKey ? -1 : 1) + list.length) % list.length]!;
            next.focus({ preventScroll: true });
            revealInSheet(panel.current, next);
          }
        }}
      >
        <div className="ph-grab" aria-hidden="true" />
        {shown.kind === "reading" && <ReadingSheet />}
        {shown.kind === "bookmark" && <BookmarkSheet id={shown.id} book={shown.book} />}
        {shown.kind === "quick" && <QuickSheet />}
        {shown.kind === "book" && <BookSheet book={shown.book} />}
      </div>
    </div>
  );
}

/** “更多”：书页配色、字号、行距、字体；后退、前进、查找、引用；界面配色入口。 */
function ReadingSheet() {
  const { t } = useTranslation();
  const settings = useSettings();
  const dark = useSystemDarkValue();
  const mode = resolvedMode(settings.mode, dark);
  const label = useSchemeLabel();
  const r = settings.reading;
  const setReading = (patch: Partial<typeof r>) => settings.set("reading", { ...r, ...patch });
  const tab = activeTab();
  const page = tab?.kind === "page" && tab.ready ? tab : null;
  const cite = async () => {
    if (!page?.path) return;
    const pos = page.position && page.position.path === page.path ? page.position : { book: page.bookId, path: page.path };
    try {
      await navigator.clipboard?.writeText(citationLink(pos));
      toast(t("pagebar.copied"));
    } catch {
      notify(t("phone.more.copyFailed"));
    }
    openSheet(null);
  };
  return (
    <>
      <h3 id="ph-sheet-title">{t("phone.more.title")}</h3>
      <div className="ph-srow">
        <div className="lab">
          <span>{t("appearance.pageScheme")}</span>
        </div>
        <PageSwatches mode={mode} />
      </div>
      <div className="ph-srow">
        <div className="lab">
          <span>{t("reading.fontSize")}</span>
          <span>{r.fontSize}</span>
        </div>
        <div className="slider">
          <span className="a" aria-hidden="true">A</span>
          <input type="range" min={12} max={28} step={1} value={r.fontSize} aria-label={t("reading.fontSize")} onChange={(e) => setReading({ fontSize: Number(e.target.value) })} />
          <span className="a big" aria-hidden="true">A</span>
        </div>
      </div>
      <div className="ph-srow">
        <div className="lab">
          <span>{t("reading.lineHeight")}</span>
        </div>
        <Seg value={r.lineHeight} label={t("reading.lineHeight")} onChange={(v) => setReading({ lineHeight: v })} options={[[1.5, t("reading.lh.tight")], [1.75, t("reading.lh.medium")], [2, t("reading.lh.loose")]]} />
      </div>
      <div className="ph-srow">
        <div className="lab">
          <span>{t("reading.font")}</span>
        </div>
        <Seg<ContentFont> value={r.font} label={t("reading.font")} onChange={(v) => setReading({ font: v })} options={[["book", t("reading.fonts.book")], ["sans", t("reading.fonts.sans")], ["serif", t("reading.fonts.serif")]]} />
      </div>
      <div className="ph-actions">
        <button
          disabled={!page || !canReaderBack()}
          onClick={() => {
            openSheet(null);
            if (page) goHistory(page.id, -1);
          }}
        >
          <Icon icon={Undo2} />
          {t("phone.more.back")}
        </button>
        <button
          disabled={!page || !canReaderForward()}
          onClick={() => {
            openSheet(null);
            phoneForward();
          }}
        >
          <Icon icon={Redo2} />
          {t("phone.more.forward")}
        </button>
        <button
          disabled={!page}
          onClick={() => {
            openSheet(null);
            if (page) openFind(page.id);
          }}
        >
          <Icon icon={TextSearch} />
          {t("phone.more.find")}
        </button>
        <button disabled={!page?.path} onClick={() => void cite()}>
          <Icon icon={Quote} />
          {t("phone.more.copy")}
        </button>
      </div>
      <button className="ph-li-row" onClick={() => openSheet({ kind: "quick" })}>
        {t("phone.more.uiScheme")}
        <span>
          {label(effectiveScheme(settings))}
          <Icon icon={ChevronRight} size="sm" />
        </span>
      </button>
    </>
  );
}

/** 书签编辑：名称、备注、删除。 */
function BookmarkSheet({ id, book }: { id: number; book: string }) {
  const { t } = useTranslation();
  const mark = useBookmarks((s) => s.byBook[book]?.find((b) => b.id === id));
  const [title, setTitle] = useState(mark?.title ?? "");
  const [note, setNote] = useState(mark?.note ?? "");
  if (!mark) return null;
  const save = async () => {
    const store = useBookmarks.getState();
    let ok = true;
    if (title.trim() && title.trim() !== mark.title) ok = await store.rename(id, book, title);
    if (ok && note.trim() !== (mark.note ?? "")) ok = await store.setNote(id, book, note);
    if (!ok) notify(t("phone.bookmarks.saveFailed"));
    openSheet(null);
  };
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <h3 id="ph-sheet-title">{t("phone.bookmarks.editTitle")}</h3>
      <label className="sr" htmlFor="ph-bm-title">{t("phone.bookmarks.name")}</label>
      <input id="ph-bm-title" className="ph-input" value={title} maxLength={1024} onChange={(e) => setTitle(e.target.value)} placeholder={t("phone.bookmarks.name")} />
      <label className="sr" htmlFor="ph-bm-note">{t("phone.bookmarks.note")}</label>
      <input id="ph-bm-note" className="ph-input" value={note} maxLength={2000} onChange={(e) => setNote(e.target.value)} placeholder={t("phone.bookmarks.note")} />
      <div className="ph-btnrow">
        <button
          type="button"
          className="ph-pbtn danger"
          onClick={async () => {
            if (await useBookmarks.getState().remove(id, book)) toast(t("bookmarks.removed"));
            openSheet(null);
          }}
        >
          {t("phone.bookmarks.delete")}
        </button>
        <button type="submit" className="ph-pbtn" disabled={!title.trim()}>
          {t("phone.bookmarks.done")}
        </button>
      </div>
    </form>
  );
}

/** 快速设置：明暗、配色方案、语言；“全部设置…”打开完整设置。 */
function QuickSheet() {
  const { t } = useTranslation();
  const settings = useSettings();
  const dark = useSystemDarkValue();
  const mode = resolvedMode(settings.mode, dark);
  const modes: UiTheme[] = ["system", "light", "dark"];
  return (
    <>
      <h3 id="ph-sheet-title">{t("phone.quick.title")}</h3>
      <div className="ph-srow">
        <div className="lab">
          <span>{t("appearance.mode")}</span>
        </div>
        <Seg<UiTheme> value={settings.mode} label={t("appearance.mode")} options={modes.map((m) => [m, t(`theme.${m}`)])} onChange={(m) => settings.set("mode", m)} />
      </div>
      <div className="ph-srow">
        <div className="lab">
          <span>{t("appearance.scheme")}</span>
        </div>
        <SchemeCards
          mode={mode}
          onEdit={(id, isNew) => {
            startEdit(id, isNew, (base) => t("editor.defaultName", { name: t(`schemes.${base}.name`) }));
            openSheet(null);
            useUi.getState().set({ settings: "appearance" });
          }}
        />
      </div>
      <div className="ph-srow">
        <div className="lab">
          <span>{t("settings.language")}</span>
        </div>
        <Seg<Language> value={settings.language} label={t("settings.language")} options={[["system", t("settings.languageSystem")], ["zh-CN", "简体中文"], ["en", "English"]]} onChange={(v) => settings.set("language", v)} />
      </div>
      <button
        className="ph-li-row"
        onClick={() => {
          openSheet(null);
          useUi.getState().set({ settings: "general" });
        }}
      >
        {t("phone.quick.all")}
        <span>
          <Icon icon={ChevronRight} size="sm" />
        </span>
      </button>
    </>
  );
}

/** 书的操作：重新定位原书、从书库移出（保留书签与阅读位置）。 */
function BookSheet({ book }: { book: string }) {
  const { t } = useTranslation();
  const title = useBookTitle(book);
  return (
    <>
      <h3 id="ph-sheet-title">{title}</h3>
      <button
        className="ph-li-row"
        onClick={() => {
          const top = usePhoneNav.getState().stack.at(-1);
          const bookEntryId = top?.screen.kind === "book" && top.screen.book === book ? top.id : undefined;
          openSheet(null);
          void relocateBook(book, bookEntryId);
        }}
      >
        {t("phone.book.relocate")}
      </button>
      <button
        className="ph-li-row danger"
        onClick={async () => {
          openSheet(null);
          if (await useLibrary.getState().remove(book)) {
            toast(t("library.removed"));
            const nav = usePhoneNav.getState();
            const i = nav.stack.findIndex((e) => e.screen.kind === "book" && e.screen.book === book);
            if (i > 0) popTo(i - 1);
          }
        }}
      >
        {t("phone.book.remove")}
      </button>
      <p className="ph-note" style={{ padding: 0 }}>{t("phone.book.removeHint")}</p>
    </>
  );
}
