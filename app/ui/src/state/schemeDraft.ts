/**
 * 配色编辑器的草稿操作（DESIGN §3.5.6，与原型 APPEARANCE 块的逻辑一致）：
 * 编辑期间整个应用就是预览；保存时只存用户给的基色（CustomSchemeSpec），取消时还原方案与明暗。
 */
import { presetSchemes, resolveVariant, type PresetSchemeId, type SchemeMode, type SchemeSeeds } from "../design";
import { resolvedMode } from "../app/appearance";
import { buildSpec, MAX_CUSTOM_SCHEMES, useSettings } from "./settings";

type SeedKey = keyof SchemeSeeds;

function newId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(4));
  return "custom:s" + Date.now().toString(36) + Array.from(bytes, (b) => b.toString(36)).join("").slice(0, 6);
}

/** 新建（基于预置或自定义方案）或编辑已保存的自定义方案。 */
export function startEdit(id: string, isNew: boolean, defaultLabel: (base: string) => string) {
  const s = useSettings.getState();
  if (isNew && s.customSchemes.length >= MAX_CUSTOM_SCHEMES) return;
  let spec;
  if (isNew) {
    const base: PresetSchemeId = id in presetSchemes ? (id as PresetSchemeId) : (s.customSchemes.find((c) => c.id === id)?.base ?? "nord");
    spec = { id: newId(), label: defaultLabel(base), base };
  } else {
    const found = s.customSchemes.find((c) => c.id === id);
    if (!found) return;
    spec = structuredClone(found);
  }
  s.setDraft({ spec, slot: resolvedMode(s.mode), isNew, prevScheme: s.scheme, prevMode: s.mode, errors: {} });
}

function updateDraft(fn: (d: NonNullable<ReturnType<typeof useSettings.getState>["draft"]>) => void) {
  const s = useSettings.getState();
  if (!s.draft) return;
  const d = structuredClone(s.draft);
  fn(d);
  s.setDraft(d);
}

/** 基色当前值：用户覆盖的值，否则为基础方案的值（背景、文字取调整后的界面值，与 buildCustomScheme 一致）。 */
export function seedValue(key: SeedKey, slot?: SchemeMode): string | null {
  const d = useSettings.getState().draft;
  if (!d) return null;
  const sl = slot ?? d.slot;
  const own = d.spec[sl]?.[key];
  if (own) return own;
  const base = presetSchemes[d.spec.base][sl];
  if (key === "background") return base.ui["bg-surface"];
  if (key === "text") return base.ui.fg;
  if (key === "accent") return base.seeds.accent;
  return null;
}

export function setSeed(key: SeedKey, value: string | null) {
  updateDraft((d) => {
    const over: Partial<Record<SeedKey, string>> = { ...d.spec[d.slot] };
    if (value === null) delete over[key];
    else over[key] = value.toLowerCase();
    const spec = d.spec as { -readonly [K in keyof typeof d.spec]: (typeof d.spec)[K] };
    if (Object.keys(over).length) spec[d.slot] = over;
    else delete spec[d.slot];
    d.errors[key] = false;
  });
}

export function setSeedError(key: SeedKey, bad: boolean) {
  updateDraft((d) => {
    d.errors[key] = bad;
  });
}

/** 切换变体：界面也切到该明暗，方便直接看到效果。 */
export function setSlot(slot: SchemeMode) {
  updateDraft((d) => {
    d.slot = slot;
  });
  useSettings.getState().set("mode", slot);
}

export function setBase(base: PresetSchemeId) {
  updateDraft((d) => {
    (d.spec as { base: PresetSchemeId }).base = base;
  });
}

export function setLabel(label: string) {
  updateDraft((d) => {
    (d.spec as { label: string }).label = label.slice(0, 40);
  });
}

/** “跟随强调色”关闭时，链接色从当前推导结果取初值。 */
export function linkFromDraft(): string | null {
  const d = useSettings.getState().draft;
  if (!d) return null;
  const built = buildSpec(d.spec);
  return built ? resolveVariant(built.scheme, d.slot).page.link : null;
}

/** 保存草稿。新建方案且已达上限时不保存，返回 false。 */
export function saveDraft(fallbackLabel: string): boolean {
  const s = useSettings.getState();
  const d = s.draft;
  if (!d) return false;
  const isNew = !s.customSchemes.some((c) => c.id === d.spec.id);
  if (isNew && s.customSchemes.length >= MAX_CUSTOM_SCHEMES) return false;
  const spec = { ...d.spec, label: d.spec.label.trim() || fallbackLabel };
  const customs = s.customSchemes.some((c) => c.id === spec.id) ? s.customSchemes.map((c) => (c.id === spec.id ? spec : c)) : [...s.customSchemes, spec];
  useSettings.setState({ draft: null, mode: d.prevMode });
  s.set("customSchemes", customs);
  s.set("scheme", spec.id);
  return true;
}

export function cancelDraft() {
  const s = useSettings.getState();
  const d = s.draft;
  if (!d) return;
  useSettings.setState({ draft: null, mode: d.prevMode, scheme: d.prevScheme });
}

export function deleteDraft() {
  const s = useSettings.getState();
  const d = s.draft;
  if (!d) return;
  const customs = s.customSchemes.filter((c) => c.id !== d.spec.id);
  const keep = d.prevScheme !== d.spec.id && (d.prevScheme in presetSchemes || customs.some((c) => c.id === d.prevScheme));
  useSettings.setState({ draft: null, mode: d.prevMode });
  s.set("customSchemes", customs);
  s.set("scheme", keep ? d.prevScheme : "nord");
}
