/** 渲染受限 Markdown。只产生 React 文本节点：没有 HTML、图片或可点击的链接。 */
import { Fragment, memo, useMemo, type ReactNode } from "react";
import { parseMarkdown, type Block, type Inline } from "../../lib/markdown";

type RenderCite = (number: number, key: string) => ReactNode;

function inline(nodes: Inline[], cite: RenderCite, prefix = ""): ReactNode[] {
  return nodes.map((n, i) => {
    const key = `${prefix}${i}`;
    switch (n.t) {
      case "text":
        return <Fragment key={key}>{n.text}</Fragment>;
      case "code":
        return <code key={key}>{n.text}</code>;
      case "strong":
        return <strong key={key}>{inline(n.children, cite, key + ".")}</strong>;
      case "em":
        return <em key={key}>{inline(n.children, cite, key + ".")}</em>;
      case "cite":
        return cite(n.number, key);
    }
  });
}

function blocks(list: Block[], cite: RenderCite): ReactNode[] {
  return list.map((b, i) => {
    switch (b.t) {
      case "p":
        return <p key={i}>{inline(b.children, cite)}</p>;
      case "quote":
        return <blockquote key={i}>{inline(b.children, cite)}</blockquote>;
      case "heading":
        // 面板标题是 h2，回答内的标题从 h3 起。
        return <p key={i} className="md-h" role="heading" aria-level={Math.min(6, b.level + 2)}>{inline(b.children, cite)}</p>;
      case "code":
        return <pre key={i} tabIndex={0}><code>{b.text}</code></pre>;
      case "list": {
        const items = b.items.map((item, k) => (
          <li key={k}>
            {inline(item.children, cite)}
            {blocks(item.nested, cite)}
          </li>
        ));
        return b.ordered ? <ol key={i} start={b.start}>{items}</ol> : <ul key={i}>{items}</ul>;
      }
      case "table":
        return (
          <div key={i} className="md-table" tabIndex={0}>
            <table>
              <thead>
                <tr>{b.head.map((c, k) => <th key={k}>{inline(c, cite)}</th>)}</tr>
              </thead>
              <tbody>
                {b.rows.map((row, r) => <tr key={r}>{row.map((c, k) => <td key={k}>{inline(c, cite)}</td>)}</tr>)}
              </tbody>
            </table>
          </div>
        );
    }
  });
}

export const Markdown = memo(function Markdown({ text, cite }: { text: string; cite: RenderCite }) {
  const parsed = useMemo(() => parseMarkdown(text), [text]);
  return <>{blocks(parsed, cite)}</>;
});
