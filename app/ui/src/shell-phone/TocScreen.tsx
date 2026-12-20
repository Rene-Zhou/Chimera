/**
 * 目录层级页（DESIGN §5.3）：大标题、上级路径（可点）、“阅读本章概述”（条目本身有页面时）、子条目列表（“在读”标记）。
 * 整页展示，层层进入；长列表按需渲染（content-visibility）。
 */
import { useTranslation } from "react-i18next";
import { ChevronRight, FileText } from "lucide-react";
import { Icon } from "../components/Icon";
import { ancestors } from "../lib/sitemap";
import { useBooks } from "../state/books";
import { useTabs } from "../state/tabs";
import { push, replaceTop, type StackEntry } from "./nav";
import { childrenOf, openInBook, readingChild } from "./flows";
import { TopBar, useBookTitle } from "./parts";

export function TocScreen({ entry, book, node }: { entry: StackEntry; book: string; node: number | null }) {
  const { t } = useTranslation();
  const toc = useBooks((s) => s.data[book]?.toc);
  useTabs((s) => s.tabs);
  const model = toc?.status === "ready" ? toc.value : null;
  const bookTitle = useBookTitle(book);
  const self = model && node !== null ? model.nodes[node] : null;
  const title = self?.title ?? t("phone.toc.title");
  const kids = model ? childrenOf(book, node) : [];
  const here = readingChild(book, kids);
  const chain = model && node !== null ? ancestors(model, node) : [];
  /** 上级路径：在当前位置换到那一层（返回仍回到进入目录之前的页面）。 */
  const goLevel = (target: number | null) => replaceTop({ kind: "toc", book, node: target });

  return (
    <>
      <TopBar entry={entry} lined title={title} />
      <div className="ph-body">
        <div className="ph-wrap">
          <div className="ph-lt" style={{ paddingTop: 14 }}>
            <h1 style={{ fontSize: 24 }}>{title}</h1>
          </div>
          {node !== null && (
            <nav className="ph-crumbs" aria-label={t("phone.toc.parents")}>
              <button onClick={() => goLevel(null)}>{bookTitle || t("phone.toc.title")}</button>
              {chain.map((a) => (
                <span key={a} style={{ display: "contents" }}>
                  <span className="sep" aria-hidden="true">›</span>
                  <button onClick={() => goLevel(a)}>{model!.nodes[a]!.title}</button>
                </span>
              ))}
            </nav>
          )}
          {toc?.status === "error" && <p className="ph-note" role="alert">{t("phone.toc.error")}</p>}
          {model && kids.length === 0 && !self?.path && <p className="ph-note">{t("phone.toc.empty")}</p>}
          {self?.path && (
            <ul className="ph-group" style={{ marginBottom: 12 }}>
              <li className="ph-row-w">
                <button className="ph-row" onClick={() => void openInBook(book, { path: self.path!, query: self.query ?? null, fragment: self.fragment }, entry.id)}>
                  <Icon icon={FileText} size="sm" />
                  <span className="tx">
                    <span className="t">{t("phone.toc.overview")}</span>
                  </span>
                  <Icon icon={ChevronRight} size="sm" />
                </button>
              </li>
            </ul>
          )}
          {model && kids.length > 0 && (
            <ul className="ph-group ph-lazy" aria-label={title}>
              {kids.map((id) => {
                const n = model.nodes[id]!;
                const count = model.childCount[id] ?? 0;
                return (
                  <li key={id} className="ph-row-w">
                    <button
                      className="ph-row"
                      aria-current={here === id && !count ? true : undefined}
                      onClick={() => {
                        if (count) push({ kind: "toc", book, node: id });
                        else if (n.path) void openInBook(book, { path: n.path, query: n.query ?? null, fragment: n.fragment }, entry.id);
                      }}
                    >
                      <span className="tx">
                        <span className="t">{n.title}</span>
                      </span>
                      {here === id && <span className="here">{t("phone.book.reading")}</span>}
                      {count > 0 && <span className="n">{count}</span>}
                      {count > 0 && <Icon icon={ChevronRight} size="sm" />}
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      </div>
    </>
  );
}
