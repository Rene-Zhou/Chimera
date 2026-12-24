import { describe, expect, it } from "vitest";
import { parseAnswer, parseInline, parseMarkdown, plainChunks, type Block, type Inline } from "./markdown";

const text = (nodes: Inline[]): string => nodes.map((n) => (n.t === "cite" ? `[${n.number}]` : n.t === "text" || n.t === "code" ? n.text : text(n.children))).join("");

describe("受限 Markdown", () => {
  it("段落、标题、粗斜体、行内代码与引用标记", () => {
    expect(parseMarkdown("# 标题 #\n\n甲**乙***丙*`丁`[^12]")).toEqual([
      { t: "heading", level: 1, children: [{ t: "text", text: "标题" }] },
      { t: "p", children: [{ t: "text", text: "甲" }, { t: "strong", children: [{ t: "text", text: "乙" }] }, { t: "em", children: [{ t: "text", text: "丙" }] }, { t: "code", text: "丁" }, { t: "cite", number: 12 }] },
    ]);
  });

  it("列表、嵌套与起始编号", () => {
    const [list] = parseMarkdown("3. 甲\n   - 乙\n   - 丙\n4. 丁") as [Extract<Block, { t: "list" }>];
    expect(list).toMatchObject({ t: "list", ordered: true, start: 3 });
    expect(list.items.map((i) => text(i.children))).toEqual(["甲", "丁"]);
    expect(list.items[0]!.nested).toMatchObject([{ t: "list", ordered: false, items: [{}, {}] }]);
  });

  it("表格按表头列数补齐或截断，转义的竖线留在单元格内", () => {
    const [table] = parseMarkdown("| a | b |\n|---|:-:|\n| 1 |\n| x\\|y | 2 | 3 |") as [Extract<Block, { t: "table" }>];
    expect(table.rows.map((r) => r.map(text))).toEqual([["1", ""], ["x|y", "2"]]);
  });

  it("未闭合的代码块在流式过程中仍显示为代码", () => {
    expect(parseMarkdown("```js\nlet a = '**'")).toEqual([{ t: "code", text: "let a = '**'" }]);
  });

  it("HTML 原样成为文字，链接只留文字，图片只留替代文字", () => {
    const html = "<img src=x onerror=alert(1)><script>1</script>";
    expect(text((parseMarkdown(html)[0] as { children: Inline[] }).children)).toBe(html);
    const out = parseInline("[点我](https://evil.example/a) ![图](https://evil.example/b.png)");
    expect(text(out)).toBe("点我 图");
    expect(JSON.stringify(out)).not.toContain("evil");
  });

  it("下划线不拆词，单个星号与转义保持原样", () => {
    expect(text(parseInline("snake_case_name 2 * 3 \\*x\\*"))).toBe("snake_case_name 2 * 3 *x*");
    expect(parseInline("snake_case_name")).toHaveLength(1);
  });

  it("畸形长输入在合理时间内完成且不丢内容", () => {
    const start = performance.now();
    for (const piece of ["*", "[", "`", "**a", "![", "_", "> ", "- ", "|-", "#", "[^"]) parseMarkdown(piece.repeat(20_000));
    parseMarkdown("  - a\n".repeat(5000));
    expect(performance.now() - start).toBeLessThan(5000);
    expect(text(parseInline("[".repeat(50)))).toBe("[".repeat(50));
  });

  it("约 750 KB 的列表不抛错", () => {
    const list = "- a\n" + "  - b\n".repeat(125_000);
    expect(parseMarkdown(list)).toHaveLength(1);
  });

  it("超出渲染预算时返回 null，由界面按纯文本显示", () => {
    expect(parseAnswer("- a\n" + "  - b\n".repeat(125_000))).toBeNull();
    // 篇幅不长但节点很多。
    expect(parseAnswer("`a`".repeat(20_000))).toBeNull();
    expect(parseAnswer("| a | b |\n|---|---|\n" + "|\n".repeat(20_000))).toBeNull();
    expect(parseAnswer("普通回答\n\n".repeat(500))).toHaveLength(500);
  });

  it("纯文本分块不丢内容，已分好的块在追加后不变", () => {
    const src = "一行文字\n".repeat(10_000) + "x".repeat(50_000);
    const chunks = plainChunks(src);
    expect(chunks.length).toBeGreaterThan(2);
    expect(chunks.join("")).toBe(src);
    expect(plainChunks(src + "更多").slice(0, chunks.length - 1)).toEqual(chunks.slice(0, -1));
  });
});
