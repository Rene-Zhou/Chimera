/** 用命中黄标出匹配的文字（目录筛选、搜索摘要）。只渲染文本节点，不解析 HTML。 */
export function HighlightText({ text, query }: { text: string; query: string }) {
  const q = query.trim().toLowerCase();
  if (!q) return <>{text}</>;
  const i = text.toLowerCase().indexOf(q);
  if (i < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, i)}
      <mark className="hl">{text.slice(i, i + q.length)}</mark>
      {text.slice(i + q.length)}
    </>
  );
}

/** 按半开区间 [start, end)（UTF-16）标出摘要中的命中。区间越界或重叠时按能识别的部分显示。 */
export function Snippet({ text, highlights }: { text: string; highlights: readonly (readonly [number, number])[] }) {
  const parts: (string | { mark: string })[] = [];
  let pos = 0;
  const ranges = [...highlights]
    .filter(([s, e]) => Number.isInteger(s) && Number.isInteger(e) && s >= 0 && e > s && e <= text.length)
    .sort((a, b) => a[0] - b[0]);
  for (const [s, e] of ranges) {
    if (s < pos) continue;
    parts.push(text.slice(pos, s), { mark: text.slice(s, e) });
    pos = e;
  }
  parts.push(text.slice(pos));
  return (
    <>
      {parts.map((p, i) => (typeof p === "string" ? p : <mark key={i} className="hl">{p.mark}</mark>))}
    </>
  );
}
