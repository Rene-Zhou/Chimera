/**
 * 设置（持久化经 IPC `settings_get` / `settings_merge`，按顶层键浅合并，macOS 双窗口下 reading.defaults 按字段合并）。
 *
 * 顶层键（DESIGN §3.5.1 的四项加上外壳自己的偏好）：
 * `appearance.mode`、`appearance.scheme`、`appearance.customSchemes`、`reading.pageScheme`、
 * `reading.defaults`（字体、字号、行高、行宽、优化排版；WP2.5 读取后经 `buildThemePayload()` 下发书页）、
 * `ui.language`、`toc.autoReveal`（C8 开关）、`layout.panels`、`reading.zoom`（书页缩放百分比）、
 * `session.tabs`（重启后恢复的标签，见 reader/restore.ts）、`onboarding.v1Import`（v1 导入引导的结果）、
 * `phone.recentPages`（手机外壳的最近页面记录，见 state/recent.ts）。
 * 读取时逐项校验，非法值回退默认值（设置库也可能含 v1 导入或旧版本写入的键）。
 *
 * WP2.4 曾用 `bookmarks.notes`、`toc.expanded` 暂存书签备注与目录展开状态；WP2.2b 契约提供了
 * `bookmark_update` 与 `toc_expansion_get/set` 之后，这两个键只在启动时由 reader/migrate.ts 迁移并清空。
 */
import { create } from "zustand";
import {
  buildCustomScheme,
  defaultReadingSettings,
  isCustomSchemeId,
  isHex6,
  layout,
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
import type { Locator } from "../../../bridge/protocol";
import { invokeCommand, type Json, type JsonObject } from "../ipc/client";
import { clampZoom, ZOOM_DEFAULT } from "../reader/zoom";
import { v1Display } from "./v1Settings";
import { isDocumentQuery } from "../lib/paths";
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
  /** 书页缩放（百分比，50–200）。 */
  zoom: number;
  /** 上次关闭时打开的标签（重启后恢复）；null 表示没有记录。 */
  sessionTabs: SavedTabs | null;
  /** v1 导入引导：`done` 已导入，`dismissed` 用户选择暂不导入，null 未询问。 */
  v1Import: "done" | "dismissed" | null;
  /** 最近页面记录（手机外壳的“最近页面”，见 state/recent.ts）。 */
  recentPages: SavedRecentPage[];
}

/** 一条最近页面记录：BookId、Locator 写法的路径、原始查询串、标题、上级章节与停留位置（不含会话凭证）。 */
export interface SavedRecentPage {
  book: string;
  path: string;
  /** 原始查询串（不含问号）；null 表示无查询。 */
  query: string | null;
  title: string;
  section: string[];
  locator: Locator | null;
  /** 最近一次显示的时间（毫秒）。 */
  at: number;
}

/** 最近页面上限（DESIGN §10 决定 3）。 */
export const MAX_RECENT_PAGES = layout.phone.recentPagesMax;

/** 重启后恢复的标签：书文件路径、BookId 与阅读位置（不含任何会话凭证）。 */
export interface SavedTab {
  file: string;
  book: string;
  kind: "home" | "page";
  locator: Locator | null;
  /** 原始查询串，不含问号。空字符串表示末尾的问号，缺省表示无查询。 */
  query?: string;
}

export interface SavedTabs {
  tabs: SavedTab[];
  active: number;
}

/** 恢复的标签数上限。 */
export const MAX_SAVED_TABS = 24;

export const SETTING_KEYS = {
  mode: "appearance.mode",
  scheme: "appearance.scheme",
  customSchemes: "appearance.customSchemes",
  pageScheme: "reading.pageScheme",
  reading: "reading.defaults",
  language: "ui.language",
  autoReveal: "toc.autoReveal",
  panels: "layout.panels",
  zoom: "reading.zoom",
  sessionTabs: "session.tabs",
  v1Import: "onboarding.v1Import",
  recentPages: "phone.recentPages",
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
  zoom: ZOOM_DEFAULT,
  sessionTabs: null,
  v1Import: null,
  recentPages: [],
};

/** 旧设置键（WP2.4），只用于迁移。 */
export const LEGACY_KEYS = { bookmarkNotes: "bookmarks.notes", tocExpanded: "toc.expanded" } as const;
/** 书签备注上限（契约：至多 2000 个 Unicode 字符）。 */
export const NOTE_MAX = 2000;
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
  const legacy = v1Display(raw);
  const mode = raw[k.mode] ?? legacy.mode;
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
  const reading = raw[k.reading];
  s.reading = parseReading(isObj(reading) ? { ...legacy.reading, ...reading } : legacy.reading);
  const lang = raw[k.language] ?? legacy.language;
  if (lang === "system" || lang === "zh-CN" || lang === "en") s.language = lang;
  if (typeof raw[k.autoReveal] === "boolean") s.autoReveal = raw[k.autoReveal] as boolean;
  s.panels = parsePanels(raw[k.panels]);
  s.zoom = clampZoom(raw[k.zoom] ?? legacy.zoom);
  s.sessionTabs = parseSavedTabs(raw[k.sessionTabs]);
  const v1 = raw[k.v1Import];
  if (v1 === "done" || v1 === "dismissed") s.v1Import = v1;
  s.recentPages = parseRecentPages(raw[k.recentPages]);
  return s;
}

/** 解析最近页面记录（逐项校验，非法项与重复项丢弃）。 */
export function parseRecentPages(v: unknown): SavedRecentPage[] {
  if (!Array.isArray(v)) return [];
  const out: SavedRecentPage[] = [];
  const seen = new Set<string>();
  for (const raw of v.slice(0, MAX_RECENT_PAGES)) {
    if (!isObj(raw) || typeof raw.book !== "string" || !BOOK_ID.test(raw.book)) continue;
    if (typeof raw.path !== "string" || !raw.path.startsWith("/") || raw.path.length > 1024) continue;
    const query = raw.query === null || raw.query === undefined ? null : isDocumentQuery(raw.query) ? raw.query : undefined;
    if (query === undefined) continue;
    const title = typeof raw.title === "string" ? raw.title.slice(0, 600) : "";
    const section = Array.isArray(raw.section) ? raw.section.filter((x): x is string => typeof x === "string").slice(0, 16).map((x) => x.slice(0, 300)) : [];
    const locator = raw.locator == null ? null : parseLocator(raw.locator, raw.book);
    if (locator && locator.path !== raw.path) continue;
    const at = typeof raw.at === "number" && Number.isFinite(raw.at) && raw.at > 0 ? raw.at : 0;
    const key = JSON.stringify([raw.book, raw.path, query]);
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({ book: raw.book, path: raw.path, query, title, section, locator, at });
  }
  return out;
}

const BOOK_ID = /^[0-9a-f]{64}$/;

/** 结构校验 Locator（只用于从设置恢复；打开时 Rust 还会再校验一次）。 */
export function parseLocator(v: unknown, book?: string): Locator | null {
  if (!isObj(v) || typeof v.book !== "string" || !BOOK_ID.test(v.book) || (book !== undefined && v.book !== book)) return null;
  if (typeof v.path !== "string" || !v.path.startsWith("/") || v.path.length > 1024) return null;
  const out: Locator = { book: v.book, path: v.path };
  if (typeof v.fragment === "string" && v.fragment.length <= 1024) out.fragment = v.fragment;
  if (typeof v.css === "string" && v.css.length <= 1024) out.css = v.css;
  if (typeof v.progress === "number" && v.progress >= 0 && v.progress <= 1) out.progress = v.progress;
  const q = v.quote;
  if (isObj(q) && typeof q.exact === "string" && q.exact.length > 0 && q.exact.length <= 16384) {
    out.quote = { exact: q.exact };
    if (typeof q.prefix === "string" && q.prefix.length <= 1024) out.quote.prefix = q.prefix;
    if (typeof q.suffix === "string" && q.suffix.length <= 1024) out.quote.suffix = q.suffix;
  }
  return out;
}

function parseSavedTabs(v: unknown): SavedTabs | null {
  if (!isObj(v) || !Array.isArray(v.tabs)) return null;
  const tabs: SavedTab[] = [];
  for (const t of v.tabs.slice(0, MAX_SAVED_TABS)) {
    if (!isObj(t) || typeof t.file !== "string" || !t.file || t.file.length > 4096 || typeof t.book !== "string" || !BOOK_ID.test(t.book)) continue;
    const kind = t.kind === "home" ? "home" : "page";
    const locator = kind === "page" ? parseLocator(t.locator, t.book) : null;
    const tab: SavedTab = { file: t.file, book: t.book, kind, locator };
    if (locator && isDocumentQuery(t.query)) tab.query = t.query;
    tabs.push(tab);
  }
  const active = typeof v.active === "number" && Number.isInteger(v.active) ? clamp(v.active, 0, Math.max(0, tabs.length - 1)) : 0;
  return { tabs, active };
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
let saving: Promise<void> | null = null;

// 会话快照独占一个顶层键。旧请求的回执可能晚于 WebView 退出，
// 所以后续快照最多合并到本轮微任务，提交顺序由宿主保证。
let queuedTabs: Json | undefined;
const tabWrites = new Set<Promise<void>>();

// 即使合并已在 save 到达前完成，也不能把尚未写入的快照报告为成功。
const failedKeys = new Set<string>();
let latestTabs: Promise<void> | null = null;

function sendTabs() {
  if (queuedTabs === undefined) return;
  const patch = { [SETTING_KEYS.sessionTabs]: queuedTabs };
  queuedTabs = undefined;
  const write: Promise<void> = invokeCommand("settings_merge", { patch }).then(
    () => { if (latestTabs === write) failedKeys.delete(SETTING_KEYS.sessionTabs); },
    () => { if (latestTabs === write) failedKeys.add(SETTING_KEYS.sessionTabs); },
  ).finally(() => { tabWrites.delete(write); });
  latestTabs = write;
  tabWrites.add(write);
}

/** 写入任意键（迁移时清空旧键用）。 */
export function persistRaw(key: string, value: Json) {
  persist(key, value);
}

/** 等待本窗口的偏好与标签快照提交。 */
export async function flushSettings(): Promise<boolean> {
  if (flushTimer) clearTimeout(flushTimer);
  flushTimer = null;
  while (saving || pending.size || queuedTabs !== undefined || tabWrites.size) {
    sendTabs();
    if (!saving && pending.size) {
      const patch: JsonObject = Object.fromEntries(pending);
      pending.clear();
      saving = invokeCommand("settings_merge", { patch }).then(
        () => { for (const key of Object.keys(patch)) failedKeys.delete(key); },
        () => { for (const key of Object.keys(patch)) failedKeys.add(key); },
      ).finally(() => { saving = null; });
    }
    await Promise.all([saving, ...tabWrites]);
  }
  return failedKeys.size === 0;
}

function macWindow() {
  return typeof window !== "undefined" && window.chimeraMacWindow;
}

function persist(key: string, value: Json) {
  if (key === SETTING_KEYS.sessionTabs) {
    const scheduled = queuedTabs !== undefined;
    queuedTabs = value;
    if (!tabWrites.size) sendTabs();
    else if (!scheduled) queueMicrotask(sendTabs);
    return;
  }
  pending.set(key, value);
  if (flushTimer) clearTimeout(flushTimer);
  if (macWindow() && key !== SETTING_KEYS.panels) {
    queueMicrotask(() => void flushSettings());
    return;
  }
  flushTimer = setTimeout(() => void flushSettings(), 300);
}

export const useSettings = create<SettingsState>((set, get) => ({
  ...defaultSettings,
  loaded: false,
  draft: null,
  set(key, value) {
    const previous = get().reading;
    set({ [key]: value } as Partial<SettingsState>);
    // 编辑配色期间明暗与方案只是预览，保存或取消时再写入。
    if (get().draft && (key === "mode" || key === "scheme")) return;
    if (key === "reading" && macWindow()) {
      const changed = Object.entries(get().reading).filter(([field, next]) => previous[field as keyof ReadingDefaults] !== next);
      const queued = pending.get(SETTING_KEYS.reading);
      if (changed.length) persist(SETTING_KEYS.reading, { ...(isObj(queued) ? queued : {}), ...Object.fromEntries(changed) });
      return;
    }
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

let refreshId = 0;

/** 只同步另一窗口可编辑的字段，保留本窗口的标签、布局和待写入值。 */
export async function refreshPreferences() {
  const id = ++refreshId;
  await flushSettings();
  if (id !== refreshId) return;
  const before = useSettings.getState();
  const raw = await invokeCommand("settings_get").catch(() => null);
  if (!raw || id !== refreshId) return;
  const parsed = parseSettings(raw);
  const current = useSettings.getState();
  const patch: Partial<SettingsState> = {};
  for (const key of ["mode", "scheme", "customSchemes", "pageScheme", "reading", "language", "autoReveal"] as const) {
    if (current.draft && (key === "mode" || key === "scheme")) {
      patch.draft = { ...current.draft, prevMode: parsed.mode, prevScheme: parsed.scheme };
      continue;
    }
    if (key === "reading" && before.reading !== current.reading) {
      const reading = { ...parsed.reading };
      for (const field of Object.keys(current.reading) as (keyof ReadingDefaults)[]) {
        if (before.reading[field] !== current.reading[field]) Object.assign(reading, { [field]: current.reading[field] });
      }
      patch.reading = reading;
      continue;
    }
    if (before[key] !== current[key] || pending.has(SETTING_KEYS[key])) continue;
    if (JSON.stringify(current[key]) !== JSON.stringify(parsed[key])) Object.assign(patch, { [key]: parsed[key] });
  }
  if (Object.keys(patch).length) useSettings.setState(patch);
}
