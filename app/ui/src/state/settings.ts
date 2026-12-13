/**
 * 设置（持久化经 IPC `settings_get` / `settings_merge`，后者按顶层键浅合并）。
 *
 * 顶层键（DESIGN §3.5.1 的四项加上外壳自己的偏好）：
 * `appearance.mode`、`appearance.scheme`、`appearance.customSchemes`、`reading.pageScheme`、
 * `reading.defaults`（字体、字号、行高、行宽、优化排版；WP2.5 读取后经 `buildThemePayload()` 下发书页）、
 * `ui.language`、`toc.autoReveal`（C8 开关）、`layout.panels`、`bookmarks.notes`、`toc.expanded`。
 * 读取时逐项校验，非法值回退默认值（设置库也可能含 v1 导入或旧版本写入的键）。
 */
import { create } from "zustand";
import {
  buildCustomScheme,
  defaultReadingSettings,
  isCustomSchemeId,
  isHex6,
  presetSchemeIds,
  presetSchemes,
  readingSchemeIds,
  type ColorScheme,
  type ContentFont,
  type ContentWidth,
  type CustomSchemeSpec,
  type DeriveReport,
  type PageSchemeChoice,
  type PresetSchemeId,
  type ReadingSettings,
  type SchemeMode,
  type SchemeSeeds,
  type UiTheme,
} from "../design";
import { invokeCommand, type Json, type JsonObject } from "../ipc/client";
import { layoutLimits, type LeftView } from "./layout";

export type Language = "system" | "zh-CN" | "en";
export type ReadingDefaults = Omit<ReadingSettings, "pageScheme">;

export interface PanelPrefs {
  leftOpen: boolean;
  leftWidth: number;
  leftView: LeftView;
  rightOpen: boolean;
  rightWidth: number;
}

export interface Settings {
  mode: UiTheme;
  scheme: string;
  customSchemes: CustomSchemeSpec[];
  pageScheme: PageSchemeChoice;
  reading: ReadingDefaults;
  language: Language;
  autoReveal: boolean;
  panels: PanelPrefs;
  bookmarkNotes: Record<string, string>;
  tocExpanded: Record<string, number[]>;
}

export const SETTING_KEYS = {
  mode: "appearance.mode",
  scheme: "appearance.scheme",
  customSchemes: "appearance.customSchemes",
  pageScheme: "reading.pageScheme",
  reading: "reading.defaults",
  language: "ui.language",
  autoReveal: "toc.autoReveal",
  panels: "layout.panels",
  bookmarkNotes: "bookmarks.notes",
  tocExpanded: "toc.expanded",
} as const satisfies Record<keyof Settings, string>;

const { pageScheme: _omit, ...readingDefaults } = defaultReadingSettings;

export const defaultSettings: Settings = {
  mode: "system",
  scheme: "nord",
  customSchemes: [],
  pageScheme: "follow",
  reading: readingDefaults,
  language: "system",
  autoReveal: true,
  panels: { leftOpen: true, leftWidth: 288, leftView: "toc", rightOpen: false, rightWidth: 360 },
  bookmarkNotes: {},
  tocExpanded: {},
};

/** 记住展开状态的书数与每本书的节点数上限（设置库不宜过大）。 */
export const TOC_EXPANDED_LIMITS = { books: 24, nodes: 4000 } as const;
export const NOTE_MAX = 500;
/** 自定义配色方案的数量上限（读取与保存一致）。 */
export const MAX_CUSTOM_SCHEMES = 32;

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const clamp = (v: number, min: number, max: number) => Math.min(max, Math.max(min, v));

function seeds(v: unknown): Partial<SchemeSeeds> | undefined | null {
  if (v === undefined) return undefined;
  if (!isObj(v)) return null;
  const out: { -readonly [K in keyof SchemeSeeds]?: string } = {};
  for (const k of ["background", "text", "accent", "link"] as const) {
    const value = v[k];
    if (value === undefined) continue;
    if (typeof value !== "string" || !isHex6(value)) return null;
    out[k] = value.toLowerCase();
  }
  return out;
}

export function parseCustomScheme(v: unknown): CustomSchemeSpec | null {
  if (!isObj(v) || typeof v.id !== "string" || !isCustomSchemeId(v.id)) return null;
  if (typeof v.label !== "string" || v.label.length > 40) return null;
  if (typeof v.base !== "string" || !presetSchemeIds.includes(v.base as PresetSchemeId)) return null;
  const light = seeds(v.light);
  const dark = seeds(v.dark);
  if (light === null || dark === null) return null;
  const spec: { -readonly [K in keyof CustomSchemeSpec]: CustomSchemeSpec[K] } = { id: v.id, label: v.label, base: v.base as PresetSchemeId };
  if (light) spec.light = light;
  if (dark) spec.dark = dark;
  return spec;
}

function parseReading(v: unknown): ReadingDefaults {
  const d = readingDefaults;
  if (!isObj(v)) return d;
  const fonts: ContentFont[] = ["book", "sans", "serif"];
  const widths: ContentWidth[] = ["narrow", "medium", "wide", "full"];
  return {
    font: fonts.includes(v.font as ContentFont) ? (v.font as ContentFont) : d.font,
    fontSize: typeof v.fontSize === "number" && Number.isFinite(v.fontSize) ? clamp(Math.round(v.fontSize), 12, 28) : d.fontSize,
    lineHeight: typeof v.lineHeight === "number" && Number.isFinite(v.lineHeight) ? clamp(v.lineHeight, 1.4, 2.2) : d.lineHeight,
    width: widths.includes(v.width as ContentWidth) ? (v.width as ContentWidth) : d.width,
    refineTypography: typeof v.refineTypography === "boolean" ? v.refineTypography : d.refineTypography,
  };
}

function parsePanels(v: unknown): PanelPrefs {
  const d = defaultSettings.panels;
  if (!isObj(v)) return d;
  const views: LeftView[] = ["toc", "search", "index", "bookmarks", "library"];
  const num = (x: unknown, lim: { min: number; max: number }, fallback: number) =>
    typeof x === "number" && Number.isFinite(x) ? clamp(Math.round(x), lim.min, lim.max) : fallback;
  return {
    leftOpen: typeof v.leftOpen === "boolean" ? v.leftOpen : d.leftOpen,
    leftWidth: num(v.leftWidth, layoutLimits.left, d.leftWidth),
    leftView: views.includes(v.leftView as LeftView) ? (v.leftView as LeftView) : d.leftView,
    rightOpen: typeof v.rightOpen === "boolean" ? v.rightOpen : d.rightOpen,
    rightWidth: num(v.rightWidth, layoutLimits.right, d.rightWidth),
  };
}

/** 从 settings_get 的结果解析设置；非法项回退默认值。 */
export function parseSettings(raw: JsonObject): Settings {
  const s = { ...defaultSettings };
  const k = SETTING_KEYS;
  const mode = raw[k.mode];
  if (mode === "system" || mode === "light" || mode === "dark") s.mode = mode;
  const customs = raw[k.customSchemes];
  if (Array.isArray(customs)) {
    const seen = new Set<string>();
    s.customSchemes = customs.map(parseCustomScheme).filter((c): c is CustomSchemeSpec => {
      if (!c || seen.has(c.id)) return false;
      seen.add(c.id);
      return true;
    }).slice(0, MAX_CUSTOM_SCHEMES);
  }
  const scheme = raw[k.scheme];
  if (typeof scheme === "string" && (scheme in presetSchemes || s.customSchemes.some((c) => c.id === scheme))) s.scheme = scheme;
  const page = raw[k.pageScheme];
  if (page === "follow" || page === "original" || readingSchemeIds.includes(page as never)) s.pageScheme = page as PageSchemeChoice;
  s.reading = parseReading(raw[k.reading]);
  const lang = raw[k.language];
  if (lang === "system" || lang === "zh-CN" || lang === "en") s.language = lang;
  if (typeof raw[k.autoReveal] === "boolean") s.autoReveal = raw[k.autoReveal] as boolean;
  s.panels = parsePanels(raw[k.panels]);
  const notes = raw[k.bookmarkNotes];
  if (isObj(notes)) {
    s.bookmarkNotes = Object.fromEntries(
      Object.entries(notes).filter(([id, n]) => /^\d{1,15}$/.test(id) && typeof n === "string" && n.length <= NOTE_MAX),
    ) as Record<string, string>;
  }
  const expanded = raw[k.tocExpanded];
  if (isObj(expanded)) {
    s.tocExpanded = Object.fromEntries(
      Object.entries(expanded)
        .filter(([book, ids]) => /^[0-9a-f]{64}$/.test(book) && Array.isArray(ids))
        .slice(-TOC_EXPANDED_LIMITS.books)
        .map(([book, ids]) => [book, (ids as unknown[]).filter((i): i is number => Number.isInteger(i) && (i as number) >= 0).slice(0, TOC_EXPANDED_LIMITS.nodes)]),
    );
  }
  return s;
}

/** 编辑中的自定义方案（DESIGN §3.5.6：编辑器打开期间整个应用就是预览，取消时还原）。 */
export interface SchemeDraft {
  spec: CustomSchemeSpec;
  slot: SchemeMode;
  isNew: boolean;
  prevScheme: string;
  prevMode: UiTheme;
  /** 十六进制输入框校验失败的基色。 */
  errors: Partial<Record<keyof SchemeSeeds, boolean>>;
}

interface SettingsState extends Settings {
  loaded: boolean;
  draft: SchemeDraft | null;
  /** 修改并持久化。 */
  set<K extends keyof Settings>(key: K, value: Settings[K]): void;
  hydrate(raw: JsonObject): void;
  setDraft(draft: SchemeDraft | null): void;
}

const pending = new Map<string, Json>();
let flushTimer: ReturnType<typeof setTimeout> | null = null;

/** 立即写入尚未保存的设置（窗口关闭、测试中等待落盘时使用）。 */
export async function flushSettings(): Promise<void> {
  if (flushTimer) clearTimeout(flushTimer);
  flushTimer = null;
  if (!pending.size) return;
  const patch: JsonObject = Object.fromEntries(pending);
  pending.clear();
  try {
    await invokeCommand("settings_merge", { patch });
  } catch {
    // 存储失败不影响当前会话；下次修改时会再次写入整项。
  }
}

function persist(key: string, value: Json) {
  pending.set(key, value);
  if (flushTimer) clearTimeout(flushTimer);
  flushTimer = setTimeout(() => void flushSettings(), 300);
}

export const useSettings = create<SettingsState>((set, get) => ({
  ...defaultSettings,
  loaded: false,
  draft: null,
  set(key, value) {
    set({ [key]: value } as Partial<SettingsState>);
    // 编辑配色期间明暗与方案只是预览，保存或取消时再写入。
    if (get().draft && (key === "mode" || key === "scheme")) return;
    persist(SETTING_KEYS[key], value as unknown as Json);
  },
  hydrate(raw) {
    set({ ...parseSettings(raw), loaded: true });
  },
  setDraft(draft) {
    set({ draft });
  },
}));

const built = new Map<string, { key: string; result: ReturnType<typeof buildCustomScheme> | null }>();

/** 由规格生成自定义方案（按内容缓存）。规格不合法时返回 null。 */
export function buildSpec(spec: CustomSchemeSpec): ReturnType<typeof buildCustomScheme> | null {
  const key = JSON.stringify(spec);
  const hit = built.get(spec.id);
  if (hit && hit.key === key) return hit.result;
  let result: ReturnType<typeof buildCustomScheme> | null = null;
  try {
    result = buildCustomScheme(spec);
  } catch {
    result = null;
  }
  built.set(spec.id, { key, result });
  return result;
}

/** 按 ID 取方案：预置、已保存的自定义或编辑中的草稿；找不到时回退 Nord。 */
export function schemeById(state: Pick<SettingsState, "customSchemes" | "draft">, id: string): ColorScheme {
  if (state.draft && state.draft.spec.id === id) return buildSpec(state.draft.spec)?.scheme ?? presetSchemes[state.draft.spec.base];
  if (id in presetSchemes) return presetSchemes[id as PresetSchemeId];
  const spec = state.customSchemes.find((c) => c.id === id);
  if (!spec) return presetSchemes.nord;
  return buildSpec(spec)?.scheme ?? presetSchemes[spec.base];
}

/** 当前生效的界面方案（编辑中时为草稿）。 */
export function effectiveScheme(state: Pick<SettingsState, "customSchemes" | "draft" | "scheme">): ColorScheme {
  return schemeById(state, state.draft ? state.draft.spec.id : state.scheme);
}

/** 草稿当前变体的推导报告。 */
export function draftReport(draft: SchemeDraft): DeriveReport | null {
  return buildSpec(draft.spec)?.reports[draft.slot] ?? null;
}

/** WP2.5 读取：当前的完整阅读设置（书页配色 + 排版默认值）。 */
export function readingSettings(state: Pick<Settings, "pageScheme" | "reading">): ReadingSettings {
  return { pageScheme: state.pageScheme, ...state.reading };
}
