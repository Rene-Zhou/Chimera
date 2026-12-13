import { describe, expect, it } from "vitest";
import { defaultSettings, parseSettings } from "./settings";

describe("v1 显示设置", () => {
  it("直接读取 Swift 写入的键，并换算字号、行宽与缩放单位", () => {
    expect(parseSettings({
      appearance: "dark", language: "zh-Hans", fontSize: 20, fontFamily: "Songti SC",
      lineHeight: 1.8, contentMaxWidth: 900, defaultZoom: 1.25,
    })).toMatchObject({
      mode: "dark", language: "zh-CN", zoom: 125,
      reading: { font: "serif", fontSize: 20, lineHeight: 1.8, width: "wide" },
    });
    expect(parseSettings({ language: "en", fontFamily: "PingFang SC", contentMaxWidth: 0 }))
      .toMatchObject({ language: "en", reading: { font: "sans", width: "full" } });
  });

  it("v2 已有的选择优先，未知字体与非法值不会进入样式", () => {
    expect(parseSettings({
      appearance: "light", language: "en", fontSize: 22, defaultZoom: 1.5,
      "appearance.mode": "system", "ui.language": "zh-CN", "reading.zoom": 90,
      "reading.defaults": { fontSize: 15 },
    })).toMatchObject({ mode: "system", language: "zh-CN", zoom: 90, reading: { fontSize: 15 } });
    expect(parseSettings({ fontFamily: "url(x)", contentMaxWidth: -1, defaultZoom: -1, language: "fr" }))
      .toEqual(defaultSettings);
  });
});
