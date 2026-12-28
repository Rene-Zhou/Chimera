/**
 * 回答用的受限 Markdown（docs/WP5_AGENT.md §5）。输入不可信，只产生数据结构，由组件渲染为文本节点。
 *
 * 支持段落、标题、列表、引用块、代码块、表格，以及粗体、斜体、行内代码和 [^n] 引用标记。
 * HTML 原样显示为文字，链接只留文字，图片只留替代文字。扫描均有窗口上限，畸形输入不会引起平方级耗时。
 */
export type Inline =
  | { t: "text"; text: string }
  | { t: "code"; text: string }
  | { t: "strong" | "em"; children: Inline[] }
  | { t: "cite"; number: number };

export interface ListItem {
  children: Inline[];
  nested: Block[];
}

export type Block =
  | { t: "p" | "quote"; children: Inline[] }
  | { t: "heading"; level: number; children: Inline[] }
  | { t: "code"; text: string }
  | { t: "list"; ordered: boolean; start: number; items: ListItem[] }
  | { t: "table"; head: Inline[][]; rows: Inline[][][] };

/** 单条回答的渲染预算。超出时整条按纯文本显示（{@link plainChunks}）。 */
const MAX_CHARS = 100_000;
const MAX_NODES = 10_000;

let nodesLeft = Infinity;

/** 计入一个要渲染的节点。 */
function spend(count = 1) {
  nodesLeft -= count;
  if (nodesLeft < 0) throw new RangeError("markdown budget");
}

/** 在预算内解析一条回答。超出预算或解析出错时返回 null。 */
export function parseAnswer(src: string): Block[] | null {
  if (src.length > MAX_CHARS) return null;
  nodesLeft = MAX_NODES;
  try {
    return parseMarkdown(src);
  } catch {
    return null;
  } finally {
    nodesLeft = Infinity;
  }
}

const CHUNK = 16_384;

/** 把纯文本分块，优先在换行处断开。末尾追加内容时，前面的块不变，不必重新渲染。 */
export function plainChunks(src: string): string[] {
  const out: string[] = [];
  let from = 0;
  while (src.length - from > CHUNK) {
    const line = src.lastIndexOf("\n", from + CHUNK - 1);
    let end = line >= from ? line + 1 : from + CHUNK;
    // 不拆开代理对。
    if (line < from && /[\ud800-\udbff]/.test(src[end - 1]!)) end -= 1;
    out.push(src.slice(from, end));
    from = end;
  }
  out.push(src.slice(from));
  return out;
}

/** 成对记号之间的最大距离。 */
const WINDOW = 2000;
const MAX_NEST = 6;
const MAX_COLUMNS = 24;

function findClose(src: string, mark: string, from: number): number {
  const at = src.slice(from, from + WINDOW).indexOf(mark);
  return at < 0 ? -1 : from + at;
}

/** 强调的结尾：前面不是空白，单个记号不与双记号混用。只在一个窗口内查找。 */
function closeEmphasis(src: string, mark: string, inside: number): number {
  const c = mark[0]!;
  const area = src.slice(inside, inside + WINDOW);
  let at = area.indexOf(mark, 1);
  while (at > 0) {
    const doubled = mark.length === 1 && area[at + 1] === c;
    if (!isSpace(area[at - 1]) && !doubled && !(c === "_" && isWord(src[inside + at + mark.length]))) return inside + at;
    at = area.indexOf(mark, at + (doubled ? 2 : 1));
  }
  return -1;
}

const isWord = (c: string | undefined) => c !== undefined && /[\p{L}\p{N}]/u.test(c);
const isSpace = (c: string | undefined) => c === undefined || /\s/.test(c);

export function parseInline(src: string, depth = 0): Inline[] {
  const out: Inline[] = [];
  let text = "";
  const push = (node: Inline) => {
    spend();
    out.push(node);
  };
  const flush = () => {
    if (text) push({ t: "text", text });
    text = "";
  };
  let i = 0;
  while (i < src.length) {
    const c = src[i]!;
    if (c === "\\" && /[\\`*_{}[\]()#+\-.!|>~]/.test(src[i + 1] ?? "")) {
      text += src[i + 1];
      i += 2;
      continue;
    }
    if (c === "`") {
      let ticks = 1;
      while (src[i + ticks] === "`") ticks += 1;
      const mark = "`".repeat(ticks);
      const end = findClose(src, mark, i + ticks);
      if (end > 0) {
        flush();
        push({ t: "code", text: src.slice(i + ticks, end).trim() });
        i = end + ticks;
      } else {
        text += mark;
        i += ticks;
      }
      continue;
    }
    if (c === "[" || (c === "!" && src[i + 1] === "[")) {
      const cite = c === "[" ? /^\[\^(\d{1,4})\]/.exec(src.slice(i, i + 8)) : null;
      if (cite) {
        flush();
        push({ t: "cite", number: Number(cite[1]) });
        i += cite[0].length;
        continue;
      }
      const open = c === "!" ? i + 2 : i + 1;
      const mid = findClose(src, "](", open);
      const end = mid > 0 ? findClose(src, ")", mid + 2) : -1;
      if (end > 0 && !src.slice(open, mid).includes("[") && !/\s\S*\s/.test(src.slice(mid + 2, end).replace(/"[^"]*"/, ""))) {
        flush();
        const label = src.slice(open, mid);
        if (c === "!" || depth >= MAX_NEST) push({ t: "text", text: label });
        else for (const node of parseInline(label, depth + 1)) out.push(node);
        i = end + 1;
        continue;
      }
      text += c;
      i += 1;
      continue;
    }
    if ((c === "*" || c === "_") && depth < MAX_NEST) {
      const mark = src[i + 1] === c ? c + c : c;
      const inside = i + mark.length;
      // 下划线只在词边界生效，避免 snake_case 变斜体。
      if (!isSpace(src[inside]) && !(c === "_" && isWord(src[i - 1]))) {
        const end = closeEmphasis(src, mark, inside);
        if (end > 0) {
          flush();
          push({ t: mark.length === 2 ? "strong" : "em", children: parseInline(src.slice(inside, end), depth + 1) });
          i = end + mark.length;
          continue;
        }
      }
      text += mark;
      i += mark.length;
      continue;
    }
    text += c;
    i += 1;
  }
  flush();
  return out;
}

const FENCE = /^ {0,3}(`{3,}|~{3,})/;
const HEADING = /^ {0,3}(#{1,6})\s+(.*)$/;
const ITEM = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const RULE = /^ {0,3}(?:(?:- *){3,}|(?:\* *){3,}|(?:_ *){3,})$/;

function cells(line: string): string[] {
  const out: string[] = [];
  let cur = "";
  const body = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  for (let i = 0; i < body.length; i += 1) {
    if (body[i] === "\\" && body[i + 1] === "|") {
      cur += "|";
      i += 1;
    } else if (body[i] === "|") {
      out.push(cur);
      cur = "";
    } else cur += body[i];
  }
  out.push(cur);
  return out.slice(0, MAX_COLUMNS).map((s) => s.trim());
}

/** 去掉标题行尾的收尾 #。 */
function stripClosing(text: string): string {
  const body = text.trimEnd();
  let end = body.length;
  while (end > 0 && body[end - 1] === "#") end -= 1;
  return end < body.length && (end === 0 || isSpace(body[end - 1])) ? body.slice(0, end).trimEnd() : body;
}

const isDivider = (line: string | undefined) => line !== undefined && line.includes("-") && cells(line).every((c) => /^:?-+:?$/.test(c)) && line.includes("|");

const indentOf = (line: string) => {
  let n = 0;
  for (const c of line) {
    if (c === " ") n += 1;
    else if (c === "\t") n += 4;
    else break;
  }
  return n;
};

export function parseMarkdown(src: string, depth = 0): Block[] {
  const lines = src.replace(/\r\n?/g, "\n").split("\n");
  const out: Block[] = [];
  const push = (block: Block) => {
    spend();
    out.push(block);
  };
  let para: string[] = [];
  const flush = () => {
    if (para.length) push({ t: "p", children: parseInline(para.join("\n")) });
    para = [];
  };
  let i = 0;
  while (i < lines.length) {
    const line = lines[i]!;
    const fence = FENCE.exec(line);
    if (fence) {
      flush();
      const body: string[] = [];
      i += 1;
      // 流式输出时结尾围栏可能还没到，按代码块显示到末尾。
      while (i < lines.length && !(lines[i]!.trim().startsWith(fence[1]!) && /^[`~]+$/.test(lines[i]!.trim()))) body.push(lines[i++]!);
      i += 1;
      push({ t: "code", text: body.join("\n") });
      continue;
    }
    if (!line.trim()) {
      flush();
      i += 1;
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) {
      flush();
      push({ t: "heading", level: heading[1]!.length, children: parseInline(stripClosing(heading[2]!)) });
      i += 1;
      continue;
    }
    if (RULE.test(line)) {
      flush();
      i += 1;
      continue;
    }
    if (line.includes("|") && isDivider(lines[i + 1])) {
      flush();
      const head = cells(line);
      const rows: Inline[][][] = [];
      i += 2;
      while (i < lines.length && lines[i]!.trim() && lines[i]!.includes("|")) {
        const row = cells(lines[i++]!);
        spend(head.length + 1);
        rows.push(head.map((_, k) => parseInline(row[k] ?? "")));
      }
      push({ t: "table", head: head.map((c) => parseInline(c)), rows });
      continue;
    }
    if (/^ {0,3}>/.test(line)) {
      flush();
      const body: string[] = [];
      while (i < lines.length && /^ {0,3}>/.test(lines[i]!)) body.push(lines[i++]!.replace(/^ {0,3}> ?/, ""));
      push({ t: "quote", children: parseInline(body.join("\n")) });
      continue;
    }
    const item = ITEM.exec(line);
    if (item && depth < MAX_NEST) {
      flush();
      const base = indentOf(line);
      const ordered = /\d/.test(item[2]!);
      const items: ListItem[] = [];
      while (i < lines.length) {
        const m = ITEM.exec(lines[i]!);
        if (!m || indentOf(lines[i]!) > base + 1 || indentOf(lines[i]!) < base || /\d/.test(m[2]!) !== ordered) break;
        i += 1;
        const own: string[] = [m[3]!];
        const deeper: string[] = [];
        while (i < lines.length) {
          const l = lines[i]!;
          if (!l.trim()) {
            // 空行之后仍缩进的内容属于这一项。
            if (lines[i + 1] === undefined || !lines[i + 1]!.trim() || indentOf(lines[i + 1]!) <= base + 1) break;
            deeper.push("");
          } else if (indentOf(l) > base + 1) deeper.push(l);
          else if (ITEM.test(l) || HEADING.test(l) || FENCE.test(l)) break;
          else if (deeper.length) deeper.push(l);
          else own.push(l);
          i += 1;
        }
        let strip = Infinity;
        for (const l of deeper) if (l.trim()) strip = Math.min(strip, indentOf(l));
        const nested = deeper.length ? parseMarkdown(deeper.map((l) => l.replace(/\t/g, "    ").slice(Number.isFinite(strip) ? strip : 0)).join("\n"), depth + 1) : [];
        spend();
        items.push({ children: parseInline(own.join("\n")), nested });
        // 项与项之间的空行不拆开列表。
        if (i < lines.length && !lines[i]!.trim() && ITEM.test(lines[i + 1] ?? "") && indentOf(lines[i + 1]!) === base) i += 1;
      }
      push({ t: "list", ordered, start: ordered ? parseInt(item[2]!, 10) : 1, items });
      continue;
    }
    para.push(line.trim());
    i += 1;
  }
  flush();
  return out;
}
