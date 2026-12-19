/**
 * 触控悬停陷阱的静态检查：靠 `:hover` 改变显隐（opacity、visibility、display）的规则只能写在
 * `@media (hover: hover) and (pointer: fine)` 中；被它显示的操作项在其他设备上不能默认隐藏。
 * 否则 iPadOS 会把首次点按当成悬停，只显示按钮，第二下才执行（见书库移除按钮的修复）。
 */
import { describe, expect, it } from "vitest";
import appCss from "./app.css?raw";
import phoneCss from "./phone.css?raw";

interface Rule {
  file: string;
  selectors: string[];
  body: string;
  media: string[];
}

/** 只解析本项目用到的 CSS 子集：块级 at 规则、普通规则与语句（@import）。 */
function parse(file: string, css: string): Rule[] {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const rules: Rule[] = [];
  const walk = (start: number, end: number, media: string[]) => {
    let i = start;
    while (i < end) {
      const open = text.indexOf("{", i);
      if (open < 0 || open >= end) return;
      const semi = text.indexOf(";", i);
      if (semi >= 0 && semi < open) {
        i = semi + 1;
        continue;
      }
      let depth = 1, j = open + 1;
      while (depth && j < end) {
        if (text[j] === "{") depth++;
        else if (text[j] === "}") depth--;
        j++;
      }
      const prelude = text.slice(i, open).trim().replace(/\s+/g, " ");
      if (prelude.startsWith("@")) {
        if (!prelude.startsWith("@keyframes")) walk(open + 1, j - 1, /^@(media|container|supports)/.test(prelude) ? [...media, prelude] : media);
      } else {
        rules.push({ file, selectors: prelude.split(",").map((s) => s.trim()), body: text.slice(open + 1, j - 1), media });
      }
      i = j;
    }
  };
  walk(0, text.length, []);
  return rules;
}

const rules = [...parse("app.css", appCss), ...parse("phone.css", phoneCss)];
const finePointer = (r: Rule) => r.media.some((m) => /\(hover:\s*hover\)/.test(m) && /\(pointer:\s*fine\)/.test(m));
const toggles = /(?:^|[;\s])(?:opacity|visibility|display)\s*:/;
const hidden = /(?:^|[;\s])(?:opacity\s*:\s*0(?:\s*[;!]|\s*$)|visibility\s*:\s*hidden|display\s*:\s*none)/;

describe("触控设备的悬停显隐", () => {
  const reveals = rules.filter((r) => r.selectors.some((s) => s.includes(":hover")) && toggles.test(r.body));

  it("找到了需要检查的悬停显隐规则", () => {
    expect(rules.length).toBeGreaterThan(200);
    expect(reveals.map((r) => r.selectors.join(", "))).toEqual(expect.arrayContaining([
      expect.stringContaining(".book:hover .acts"),
      expect.stringContaining(".bm:hover .acts"),
      expect.stringContaining(".tab:hover .x"),
      expect.stringContaining("[data-tip]:hover::after"),
    ]));
  });

  it("悬停显隐只对可悬停的精细指针生效", () => {
    expect(reveals.filter((r) => !finePointer(r)).map((r) => `${r.file}: ${r.selectors.join(", ")}`)).toEqual([]);
  });

  it("悬停才显示的操作项在触摸设备上默认可见", () => {
    const targets = new Set(reveals.flatMap((r) => r.selectors.filter((s) => s.includes(":hover")).map((s) => s.replace(/:hover/g, ""))));
    const offenders = rules.filter((r) => !finePointer(r) && hidden.test(r.body) &&
      r.selectors.some((s) => targets.has(s) && !s.includes("::")));
    expect(offenders.map((r) => `${r.file}: ${r.selectors.join(", ")}`)).toEqual([]);
  });
});
