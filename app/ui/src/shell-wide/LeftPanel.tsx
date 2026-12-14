/** 左栏（DESIGN §4.3）：按活动栏视图显示目录、搜索、索引、书签、书库；停靠时可拖动宽度。 */
import { useTranslation } from "react-i18next";
import { BookmarksPanel } from "../components/BookmarksPanel";
import { IndexPanel } from "../components/IndexPanel";
import { LibraryPanel } from "../components/LibraryPanel";
import { ResizeHandle } from "../components/ResizeHandle";
import { SearchPanel } from "../components/SearchPanel";
import { TocPanel } from "../components/TocPanel";
import { layoutLimits, useLayout, type LeftView } from "../state/layout";
import { useTabs } from "../state/tabs";

function NoBook({ view }: { view: LeftView }) {
  const { t } = useTranslation();
  return (
    <>
      <div className="ph">
        <h2>{t(`views.${view}`)}</h2>
      </div>
      <p className="note">{t("panel.noBook")}</p>
    </>
  );
}

export function LeftPanel({ overlay }: { overlay: boolean }) {
  const { t } = useTranslation();
  const view = useLayout((s) => s.leftView);
  const width = useLayout((s) => s.leftWidth);
  const width0 = useLayout((s) => s.width);
  const book = useTabs((s) => s.tabs.find((x) => x.id === s.activeId)?.bookId ?? null);
  const w = overlay ? Math.min(width, width0 - 44 - 40) : width;
  let body;
  if (view === "library") body = <LibraryPanel />;
  else if (view === "search") body = <SearchPanel book={book} />;
  else if (!book) body = <NoBook view={view} />;
  else if (view === "toc") body = <TocPanel book={book} />;
  else if (view === "index") body = <IndexPanel key={book} book={book} />;
  else body = <BookmarksPanel book={book} />;
  return (
    <aside className={`panel left${overlay ? " overlay" : ""}`} style={{ width: w }} aria-label={t(`views.${view}`)} data-testid="left-panel">
      {body}
      {!overlay && (
        <ResizeHandle side="left" width={width} min={layoutLimits.left.min} max={layoutLimits.left.max} label={t("panel.resize")} onChange={(v) => useLayout.getState().patch({ leftWidth: v })} />
      )}
    </aside>
  );
}
