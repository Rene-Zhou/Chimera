import type { TextQuote } from "../protocol";

export interface Span { start: number; end: number }

/** 按字面量查找，使用原字符串的 UTF-16 偏移以便直接映射到 Text 节点。 */
export function matches(text: string, query: string): Span[] {
  if (!query.trim()) return [];
  // Unicode 模式不接受字符类外的 \-，用十六进制表示连字符。
  const pattern = query.replace(/[\\^$.*+?()[\]{}|/-]/g, c => c === "-" ? "\\x2d" : "\\" + c)
    .replace(/\s+/g, "\\s+");
  const spans: Span[] = [];
  for (const m of text.matchAll(new RegExp(pattern, "giu"))) {
    spans.push({ start: m.index, end: m.index + m[0].length });
    if (spans.length === 5000) break;
  }
  return spans;
}

/** 忽略排版空白。上下文平局时参考结构路径，或按正文进度选择最近的命中。 */
export function bestQuote(text: string, quote: TextQuote, preferred?: (offset: number) => boolean, progress?: number) {
  const compact = (s = "") => s.replace(/\s/g, "");
  const exact = compact(quote.exact);
  if (!exact) return;
  const before = compact(quote.prefix).slice(-128);
  const after = compact(quote.suffix).slice(0, 128);
  const haystack = compact(text);
  const offsets = new Uint32Array(haystack.length);
  const positions = !preferred && progress !== undefined ? new Uint32Array(haystack.length) : undefined;
  let position = 0, gap = false, offset = 0, compactOffset = 0;
  for (const char of text) {
    if (/\s/.test(char)) {
      gap = compactOffset > 0;
    } else {
      // 索引中的进度以折叠空白后的 Unicode 字符计数。DOM 区间仍用 UTF-16。
      if (gap) position++;
      gap = false;
      for (let unit = 0; unit < char.length; unit++) {
        if (positions) positions[compactOffset] = position;
        offsets[compactOffset++] = offset + unit;
      }
      position++;
    }
    offset += char.length;
  }
  const target = (progress ?? 0) * position;
  let best: Span | undefined;
  let bestScore = -1, bestDistance = Infinity;
  for (let i = haystack.indexOf(exact); i >= 0; i = haystack.indexOf(exact, i + 1)) {
    let left = 0, right = 0;
    const end = i + exact.length;
    while (left < before.length && before[before.length - left - 1] === haystack[i - left - 1]) left++;
    while (right < after.length && after[right] === haystack[end + right]) right++;
    const score = left + right + (preferred?.(offsets[i]) ? 0.5 : 0);
    const distance = positions ? Math.abs(positions[i] - target) : 0;
    if (score > bestScore || (score === bestScore && distance < bestDistance)) {
      bestScore = score;
      bestDistance = distance;
      best = { start: offsets[i], end: offsets[end - 1] + 1 };
      if (distance === 0 && score >= before.length + after.length + (preferred ? 0.5 : 0)) break;
    }
  }
  return best;
}
