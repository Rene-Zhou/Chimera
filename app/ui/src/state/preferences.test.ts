import { afterEach, expect, it } from "vitest";
import { installIpc } from "../test/ipc";
import { flushSettings, refreshPreferences, useSettings } from "./settings";
import { cancelDraft, startEdit } from "./schemeDraft";

afterEach(async () => {
  await flushSettings();
  delete window.chimeraMacWindow;
  useSettings.getState().hydrate({});
});

it("两窗口并发调整字号和行距，仅写改动字段，等待在途提交后再同步", async () => {
  let release!: () => void;
  const first = new Promise<void>((resolve) => { release = resolve; });
  const writes: unknown[] = [];
  installIpc({
    settings_merge: (args) => {
      writes.push(args);
      if (writes.length === 1) return first;
    },
    settings_get: () => ({ "reading.defaults": { fontSize: 21, lineHeight: 2 } }),
  });
  window.chimeraMacWindow = "preferences";
  const setSize = (fontSize: number) => useSettings.getState().set("reading", { ...useSettings.getState().reading, fontSize });
  setSize(20);
  const saving = flushSettings();
  setSize(21);
  const syncing = refreshPreferences();
  expect(writes).toEqual([{ patch: { "reading.defaults": { fontSize: 20 } } }]);
  release();
  await Promise.all([saving, syncing]);
  expect(writes[1]).toEqual({ patch: { "reading.defaults": { fontSize: 21 } } });
  expect(useSettings.getState().reading).toMatchObject({ fontSize: 21, lineHeight: 2 });
});

it("取消草稿保留另一窗口选定的主题，不回写旧值", async () => {
  const ipc = installIpc({ settings_get: () => ({ "appearance.mode": "dark", "appearance.scheme": "github" }) });
  window.chimeraMacWindow = "preferences";
  startEdit("nord", true, () => "draft");
  await refreshPreferences();
  cancelDraft();
  await flushSettings();
  expect(useSettings.getState()).toMatchObject({ draft: null, mode: "dark", scheme: "github" });
  expect(ipc.calls.map((c) => c.command)).toEqual(["settings_get"]);
});

it("读取期间本地调整字号，仍采纳对端行距", async () => {
  let resolve!: (raw: unknown) => void;
  const raw = new Promise((done) => { resolve = done; });
  let started!: () => void;
  const reading = new Promise<void>((done) => { started = done; });
  installIpc({ settings_get: () => { started(); return raw; }, settings_merge: () => null });
  window.chimeraMacWindow = "main";
  const sync = refreshPreferences();
  await reading;
  useSettings.getState().set("reading", { ...useSettings.getState().reading, fontSize: 24 });
  resolve({ "reading.defaults": { fontSize: 17, lineHeight: 2 } });
  await sync;
  expect(useSettings.getState().reading).toMatchObject({ fontSize: 24, lineHeight: 2 });
});

it("关闭设置窗口等待在途写入和排队修改", async () => {
  const { finishPreferences } = await import("../app/desktop");
  let release!: () => void;
  const delayed = new Promise<void>((done) => { release = done; });
  const ipc = installIpc({ settings_merge: () => delayed, desktop_window: () => null });
  window.chimeraMacWindow = "preferences";
  useSettings.getState().set("mode", "dark");
  const writing = flushSettings();
  useSettings.getState().set("mode", "light");
  const closing = finishPreferences();
  expect(ipc.calls.map((c) => c.command)).toEqual(["settings_merge"]);
  release();
  await Promise.all([writing, closing]);
  expect(ipc.calls.map((c) => c.command)).toEqual(["settings_merge", "settings_merge", "desktop_window"]);
});
