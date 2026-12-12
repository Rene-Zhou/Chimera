/** i18next（DESIGN §7）：简体中文与英文，默认跟随系统。界面文字一律经 `t()`，不硬编码。 */
import i18n from "i18next";
import { initReactI18next } from "react-i18next";
import { en } from "./en";
import { zhCN } from "./zh-CN";

export type UiLanguage = "zh-CN" | "en";

/** 系统语言：中文（任何地区）用简体中文，其余用英文。 */
export function systemLanguage(languages: readonly string[] = globalThis.navigator?.languages ?? []): UiLanguage {
  return languages[0]?.toLowerCase().startsWith("zh") ? "zh-CN" : "en";
}

export function resolveLanguage(pref: "system" | UiLanguage): UiLanguage {
  return pref === "system" ? systemLanguage() : pref;
}

void i18n.use(initReactI18next).init({
  resources: { "zh-CN": { translation: zhCN }, en: { translation: en } },
  lng: systemLanguage(),
  fallbackLng: "zh-CN",
  interpolation: { escapeValue: false },
  initAsync: false,
  returnNull: false,
});

export function applyLanguage(pref: "system" | UiLanguage) {
  const lng = resolveLanguage(pref);
  if (i18n.language !== lng) void i18n.changeLanguage(lng);
  document.documentElement.lang = lng;
}

export default i18n;
