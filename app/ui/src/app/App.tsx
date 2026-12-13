/**
 * 应用入口组件：启动时读取设置与书库、轮询系统打开请求，应用外观与语言，注册全局快捷键。
 * 外壳选择（DESIGN §5.1 `shellFor`）：本阶段只有宽屏外壳；手机外壳（shell-phone）在第 4 阶段实现。
 */
import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { CommandPalette } from "../components/CommandPalette";
import { KlinkDialog } from "../components/KlinkDialog";
import { SettingsDialog } from "../components/SettingsDialog";
import { Toast } from "../components/Toast";
import { applyLanguage } from "../i18n";
import { backendAvailable, invokeCommand } from "../ipc/client";
import { handleOpenRequests } from "../state/actions";
import { useLayout } from "../state/layout";
import { useLibrary } from "../state/library";
import { effectiveScheme, flushSettings, useSettings } from "../state/settings";
import { handleKeydown } from "../state/shortcuts";
import { notify } from "../state/ui";
import { WideShell } from "../shell-wide/WideShell";
import { applyAppearance } from "./appearance";

const OPEN_POLL_MS = 500;

function useBootstrap() {
  const { t } = useTranslation();
  useEffect(() => {
    if (!backendAvailable()) {
      notify(t("errors.noBackend"), "info");
      return;
    }
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    (async () => {
      try {
        useSettings.getState().hydrate(await invokeCommand("settings_get"));
      } catch {
        useSettings.setState({ loaded: true });
      }
      const p = useSettings.getState().panels;
      useLayout.getState().patch({ leftOpen: p.leftOpen, leftWidth: p.leftWidth, leftView: p.leftView, rightOpen: p.rightOpen, rightWidth: p.rightWidth });
      void useLibrary.getState().refresh();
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
    const flush = () => void flushSettings();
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

export function App() {
  useBootstrap();
  usePanelPersistence();
  useAppearance();
  useKeyboard();
  return (
    <>
      <WideShell />
      <CommandPalette />
      <SettingsDialog />
      <KlinkDialog />
      <Toast />
    </>
  );
}
