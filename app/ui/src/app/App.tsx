/**
 * 应用入口组件：启动时读取设置与书库、轮询系统打开请求，应用外观与语言，注册全局快捷键与系统返回。
 * 外壳选择（DESIGN §5.1 `shellFor(width, height)`，state/shell.ts）：手机外壳（shell-phone）或宽屏外壳（shell-wide）。
 * 两套外壳共用 state/；切换前为书页记下语义位置（书页在新外壳的阅读容器中重新加载后回到同一段落）。
 */
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { CommandPalette } from "../components/CommandPalette";
import { KlinkDialog } from "../components/KlinkDialog";
import { ConfirmSend } from "../components/agent/ConfirmSend";
import { SettingsDialog } from "../components/SettingsDialog";
import { Toast } from "../components/Toast";
import { applyLanguage } from "../i18n";
import { backendAvailable, invokeCommand, type JsonObject } from "../ipc/client";
import { installNativeReader } from "../reader/native";
import { nativeReader, readerUnavailable, useCanCover, useReadingSurface } from "../reader/surface";
import { installReader, startReader } from "../reader";
import { V1ImportDialog } from "../reader/V1ImportDialog";
import { handleOpenRequests } from "../state/actions";
import { historyClearedElsewhere, useAgent, watchAgentConfig } from "../state/agent";
import { loadAiConfig, refreshAiConfig } from "../state/aiConfig";
import { useLayout } from "../state/layout";
import { useLibrary } from "../state/library";
import { effectiveScheme, flushSettings, refreshPreferences, useSettings } from "../state/settings";
import { handleKeydown } from "../state/shortcuts";
import { flushTocExpansion } from "../state/toc";
import { openV1Import } from "../reader/v1Import";
import { cancelDraft } from "../state/schemeDraft";
import { finishPreferences } from "./desktop";
import { notify, useUi } from "../state/ui";
import { WideShell } from "../shell-wide/WideShell";
import { PhoneShell } from "../shell-phone/PhoneShell";
import { useOccluder } from "../components/ReadingSurface";
import { prepareFramesForRemount } from "../state/actions";
import { watchRecent } from "../state/recent";
import { useShell, watchShell } from "../state/shell";
import { useV1Import } from "../reader/v1Import";
import { applyAppearance } from "./appearance";
import { watchSystemBack } from "./back";

const OPEN_POLL_MS = 500;

function useBootstrap() {
  const { t } = useTranslation();
  useEffect(() => {
    if (!backendAvailable()) {
      notify(t("errors.noBackend"), "info");
      return;
    }
    // 问答配置独立读取。失败时只影响问答，不影响阅读。
    void loadAiConfig();
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    (async () => {
      let raw: JsonObject = {};
      try {
        raw = await invokeCommand("settings_get");
        useSettings.getState().hydrate(raw);
      } catch {
        useSettings.setState({ loaded: true });
      }
      const p = useSettings.getState().panels;
      useLayout.getState().patch({ leftOpen: p.leftOpen, leftWidth: p.leftWidth, leftView: p.leftView, rightOpen: p.rightOpen, rightWidth: p.rightWidth });
      await useLibrary.getState().refresh();
      // 迁移旧设置、恢复上次的标签、首次启动的 v1 导入引导；完成后再处理系统打开请求。
      await startReader(raw);
      const poll = async () => {
        try {
          await handleOpenRequests();
        } catch {
          // 主界面重载或后端忙：下一轮重试。
        }
        if (!stopped) timer = setTimeout(poll, OPEN_POLL_MS);
      };
      void poll();
    })();
    const flush = () => {
      flushTocExpansion();
      void flushSettings();
    };
    window.addEventListener("pagehide", flush);
    return () => {
      stopped = true;
      if (timer) clearTimeout(timer);
      window.removeEventListener("pagehide", flush);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
}

/** 面板的打开状态、宽度与视图记入设置 `layout.panels`。 */
function usePanelPersistence() {
  useEffect(
    () =>
      useLayout.subscribe((s, prev) => {
        if (!useSettings.getState().loaded) return;
        if (s.leftOpen === prev.leftOpen && s.leftWidth === prev.leftWidth && s.leftView === prev.leftView && s.rightOpen === prev.rightOpen && s.rightWidth === prev.rightWidth) return;
        useSettings.getState().set("panels", { leftOpen: s.leftOpen, leftWidth: s.leftWidth, leftView: s.leftView, rightOpen: s.rightOpen, rightWidth: s.rightWidth });
      }),
    [],
  );
}

function useAppearance() {
  const mode = useSettings((s) => s.mode);
  const scheme = useSettings((s) => s.scheme);
  const customs = useSettings((s) => s.customSchemes);
  const draft = useSettings((s) => s.draft);
  const language = useSettings((s) => s.language);
  useEffect(() => {
    applyAppearance(mode, effectiveScheme({ scheme, customSchemes: customs, draft }));
  }, [mode, scheme, customs, draft]);
  useEffect(() => {
    applyLanguage(language);
  }, [language]);
}

function useKeyboard() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (handleKeydown(e)) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
}

/** 阅读功能（WP2.5）的钩子与订阅；须先于启动流程注册。 */
function useReader() {
  useEffect(() => installReader(), []);
}

/** 外壳选择、最近页面与系统返回（两套外壳共用）。 */
function useShellSelection() {
  const shell = useShell((s) => s.shell);
  useEffect(() => watchShell(nativeReader ? undefined : prepareFramesForRemount), []);
  useEffect(() => watchRecent(), []);
  useEffect(() => watchSystemBack(), []);
  useEffect(() => {
    document.documentElement.dataset.shell = shell;
  }, [shell]);
  return shell;
}

/** 覆盖阅读区域的对话框与浮层（reader/surface.ts），供原生阅读视图隐藏正文。 */
function useGlobalOccluders() {
  const settings = useUi((s) => s.settings !== null);
  const palette = useUi((s) => s.palette);
  const klink = useUi((s) => s.klink !== null);
  const overlay = useLayout((s) => s.overlay);
  const v1 = useV1Import((s) => s.open);
  const confirm = useAgent((s) => s.confirm !== null);
  const shell = useShell((s) => s.shell);
  useOccluder("app.settings", settings ? "dialog" : null);
  useOccluder("app.palette", palette ? "palette" : null);
  useOccluder("app.klink", klink ? "dialog" : null);
  useOccluder("app.v1import", v1 ? "dialog" : null);
  useOccluder("app.agentConfirm", confirm ? "dialog" : null);
  useOccluder("wide.overlay", shell === "wide" && overlay ? "panel" : null);
}

function ReaderApp() {
  const { t } = useTranslation();
  useReader();
  useBootstrap();
  usePanelPersistence();
  useKeyboard();
  useGlobalOccluders();
  const shell = useShellSelection();
  useEffect(installNativeReader, []);
  useEffect(() => watchAgentConfig(), []);
  const canCover = useCanCover();
  // 阅读区域可见时由阅读容器在正文位置提示，这里只在书库、主页等界面保留入口。
  const surfaceVisible = useReadingSurface((s) => s.visible);
  // 注销失联时宿主尚未确认移除，其他界面仍须等待隐藏回执，只能在这里提供重新加载。
  const stalled = useReadingSurface((s) => s.stalled);
  return (
    <>
      {readerUnavailable && !surfaceVisible && (
        <div className="native-retry" role="alert" data-testid="native-unavailable">
          <span>{t("nativeReader.unavailable")}</span>
          <button className="btn" onClick={() => location.reload()}>{t("nativeReader.reload")}</button>
        </div>
      )}
      {nativeReader && stalled && !surfaceVisible && (
        <div className="native-retry" role="alert" data-testid="native-stalled">
          <span>{t("nativeReader.stalled")}</span>
          <button className="btn" onClick={() => location.reload()}>{t("nativeReader.reload")}</button>
        </div>
      )}
      {shell === "phone" ? <PhoneShell /> : <WideShell />}
      {canCover && <>
        <CommandPalette />
        <SettingsDialog />
        <KlinkDialog />
        <V1ImportDialog />
        <ConfirmSend />
      </>}
      <Toast />
    </>
  );
}

function PreferencesApp() {
  const loaded = useSettings((s) => s.loaded);
  useEffect(() => {
    const choose = (section: unknown) => {
      if (section === "general" || section === "appearance" || section === "agent" || section === "keys") {
        if (section !== "appearance" && useSettings.getState().draft) cancelDraft();
        useUi.getState().set({ settings: section });
      }
    };
    choose((window as Window & { chimeraSection?: string }).chimeraSection ?? "general");
    const change = (e: Event) => choose((e as CustomEvent).detail);
    const close = (e: KeyboardEvent) => {
      if (e.metaKey && e.key.toLowerCase() === "w") {
        e.preventDefault();
        void finishPreferences();
      }
    };
    const nativeClose = (event: Event) => {
      event.preventDefault();
      void finishPreferences();
    };
    window.addEventListener("chimera-close", nativeClose);
    window.addEventListener("chimera-section", change);
    window.addEventListener("keydown", close);
    void invokeCommand("settings_get").then((raw) => useSettings.getState().hydrate(raw), () => useSettings.setState({ loaded: true }));
    return () => {
      window.removeEventListener("chimera-close", nativeClose);
      window.removeEventListener("chimera-section", change);
      window.removeEventListener("keydown", close);
    };
  }, []);
  return loaded ? <><SettingsDialog /><Toast /></> : null;
}

export function App() {
  useAppearance();
  const preferences = window.chimeraMacWindow === "preferences";
  useEffect(() => {
    if (!window.chimeraMacWindow) return;
    // 另一个窗口改了设置或问答配置。
    const changed = () => {
      void refreshPreferences();
      void refreshAiConfig();
    };
    const cleared = (e: Event) => historyClearedElsewhere((e as CustomEvent<unknown>).detail);
    window.addEventListener("chimera-preferences", changed);
    if (!preferences) {
      window.addEventListener("chimera-import", openV1Import);
      window.addEventListener("chimera-history-cleared", cleared);
    }
    return () => {
      window.removeEventListener("chimera-preferences", changed);
      window.removeEventListener("chimera-import", openV1Import);
      window.removeEventListener("chimera-history-cleared", cleared);
    };
  }, [preferences]);
  return preferences ? <PreferencesApp /> : <ReaderApp />;
}
