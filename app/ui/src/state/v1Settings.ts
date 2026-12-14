import { contentWidthEm, defaultReadingSettings, type ContentFont } from "../design";
import type { JsonObject } from "../ipc/client";

/** 将 Swift 版的显示偏好换算为 v2 可识别的值，交给设置解析器统一校验。 */
export function v1Display(raw: JsonObject) {
  const { fontFamily, fontSize, lineHeight, contentMaxWidth, defaultZoom } = raw;
  let font: ContentFont | undefined;
  if (fontFamily === "PingFang SC" || fontFamily === "STHeiti") font = "sans";
  if (fontFamily === "Songti SC" || fontFamily === "Kaiti SC" || fontFamily === "STFangsong") font = "serif";

  // v1 的 0 表示宽度不限。固定像素宽度按原字号换算为最接近的行长档位。
  let width;
  if (contentMaxWidth === 0) width = "full";
  else if (typeof contentMaxWidth === "number" && Number.isFinite(contentMaxWidth) && contentMaxWidth > 0) {
    const size = typeof fontSize === "number" && fontSize > 0 ? fontSize : defaultReadingSettings.fontSize;
    const em = contentMaxWidth / size;
    width = Object.entries(contentWidthEm).reduce((best, option) =>
      Math.abs(option[1] - em) < Math.abs(best[1] - em) ? option : best,
    )[0];
  }

  return {
    mode: raw.appearance,
    language: raw.language === "zh-Hans" ? "zh-CN" : raw.language,
    reading: { font, fontSize, lineHeight, width },
    zoom: typeof defaultZoom === "number" && defaultZoom > 0 ? defaultZoom * 100 : undefined,
  };
}
