/**
 * 迁移 WP2.4 暂存在设置中的数据（启动时执行一次）：
 * - `bookmarks.notes`（书签 ID → 备注）→ `bookmark_update { note }`；书签已不存在（not_found）时丢弃；
 * - `toc.expanded`（BookId → 展开的先序序号）→ 与已保存的 `toc_expansion` 取并集后 `toc_expansion_set`。
 * 全部成功的项从旧键中删除；旧键清空后写为 null。其他错误保留该项，下次启动重试。
 */
import { errorCode, invokeCommand, type JsonObject } from "../ipc/client";
import { LEGACY_KEYS, NOTE_MAX, persistRaw } from "../state/settings";
import { TOC_EXPANSION_MAX } from "../state/toc";

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);

export interface MigrationResult {
  notes: number;
  books: number;
}

export async function migrateLegacySettings(raw: JsonObject): Promise<MigrationResult> {
  const result: MigrationResult = { notes: 0, books: 0 };
  const notes = raw[LEGACY_KEYS.bookmarkNotes];
  if (isObj(notes)) {
    const keep: Record<string, string> = {};
    for (const [key, value] of Object.entries(notes)) {
      if (!/^\d{1,15}$/.test(key) || typeof value !== "string") continue;
      const text = [...value.trim()].slice(0, NOTE_MAX).join("");
      if (!text) continue;
      try {
        await invokeCommand("bookmark_update", { id: Number(key), patch: { note: text } });
        result.notes += 1;
      } catch (e) {
        if (errorCode(e) !== "not_found" && errorCode(e) !== "invalid_input") keep[key] = value;
      }
    }
    persistRaw(LEGACY_KEYS.bookmarkNotes, Object.keys(keep).length ? keep : null);
  }
  const expanded = raw[LEGACY_KEYS.tocExpanded];
  if (isObj(expanded)) {
    const keep: Record<string, number[]> = {};
    for (const [book, ids] of Object.entries(expanded)) {
      if (!/^[0-9a-f]{64}$/.test(book) || !Array.isArray(ids)) continue;
      const legacy = ids.filter((i): i is number => Number.isInteger(i) && (i as number) >= 0 && (i as number) < TOC_EXPANSION_MAX);
      try {
        const saved = await invokeCommand("toc_expansion_get", { book });
        const merged = [...new Set([...saved, ...legacy])].sort((a, b) => a - b).slice(0, TOC_EXPANSION_MAX);
        await invokeCommand("toc_expansion_set", { book, ids: merged });
        result.books += 1;
      } catch {
        keep[book] = legacy;
      }
    }
    persistRaw(LEGACY_KEYS.tocExpanded, Object.keys(keep).length ? keep : null);
  }
  return result;
}
