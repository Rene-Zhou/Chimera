/** 书签（DESIGN §4.7，F9）：列表、添加当前页、编辑备注、删除；点击回到 Locator 位置。 */
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Pencil, Plus, Trash2 } from "lucide-react";
import { documentQuery } from "../lib/paths";
import { formatShortcut } from "../lib/platform";
import { ancestors } from "../lib/sitemap";
import { tocNodeFor } from "../reader/tocSync";
import { relativeTime } from "../lib/time";
import { addBookmark } from "../state/bookmarkActions";
import { bookmarkForPage, useBookmarks } from "../state/bookmarks";
import { useBooks } from "../state/books";
import { openLocator } from "../state/openHit";
import { NOTE_MAX } from "../state/settings";
import { shortcutFor } from "../state/shortcuts";
import { useTabs } from "../state/tabs";
import { notify, toast } from "../state/ui";
import { Icon } from "./Icon";

export function BookmarksPanel({ book }: { book: string }) {
  const { t, i18n } = useTranslation();
  const list = useBookmarks((s) => s.byBook[book]);
  const status = useBookmarks((s) => s.status[book]);
  const toc = useBooks((s) => s.data[book]?.toc);
  const model = toc?.status === "ready" ? toc.value : null;
  const tab = useTabs((s) => s.tabs.find((x) => x.id === s.activeId));
  const [editing, setEditing] = useState<number | null>(null);
  const [draft, setDraft] = useState("");
  const key = shortcutFor("bookmark.toggle");

  useEffect(() => {
    void useBookmarks.getState().load(book);
  }, [book]);

  const sorted = [...(list ?? [])].sort((a, b) => b.created_at - a.created_at);
  // 加号只添加：当前页已有书签或列表尚未加载完成时禁用。
  const query = documentQuery(tab?.docUrl ?? null);
  const canAdd = tab?.kind === "page" && tab.ready && !tab.closing && Boolean(tab.path && tab.docUrl) && tab.bookId === book && status === "ready" && !bookmarkForPage(list, book, tab.path, query);

  return (
    <>
      <div className="ph">
        <h2>{t("views.bookmarks")}</h2>
        <button className="ibtn" aria-label={t("bookmarks.addCurrent")} data-tip={`${t("bookmarks.addCurrent")} ${key ? formatShortcut(key) : ""}`} data-tip-pos="end" disabled={!canAdd} onClick={() => void addBookmark()}>
          <Icon icon={Plus} />
        </button>
      </div>
      <div className="pbody">
        {status === "error" && <p className="note">{t("bookmarks.error")}</p>}
        {status === "ready" && sorted.length === 0 && <p className="note">{t("bookmarks.empty", { key: key ? formatShortcut(key) : "" })}</p>}
        <ul role="list" style={{ listStyle: "none", margin: 0, padding: "0 0 12px" }}>
          {sorted.map((b) => {
            const node = model ? tocNodeFor(model, b.locator.path, b.locator.fragment ?? null, b.query) : null;
            const section = model && node !== null ? ancestors(model, node).map((i) => model.nodes[i]!.title).join(" › ") : "";
            const note = b.note;
            const current = tab?.bookId === book && tab.docUrl !== null && tab.path === b.locator.path && query === (b.query ?? null);
            return (
              <li key={b.id} className="bm" aria-current={current}>
                <button className="t" title={b.title} onClick={(e) => void openLocator(b.locator, { query: b.query ?? null, newTab: e.metaKey || e.ctrlKey, highlight: false })}>
                  {b.title}
                </button>
                <div className="acts">
                  <button
                    className="ibtn"
                    aria-label={t("bookmarks.editNote")}
                    onClick={() => {
                      setEditing(b.id);
                      setDraft(note ?? "");
                    }}
                  >
                    <Icon icon={Pencil} size="sm" />
                  </button>
                  <button
                    className="ibtn"
                    aria-label={t("bookmarks.delete")}
                    onClick={() => void useBookmarks.getState().remove(b.id, book).then((ok) => ok && toast(t("bookmarks.removed")))}
                  >
                    <Icon icon={Trash2} size="sm" />
                  </button>
                </div>
                <div className="p">
                  <span>{section || t("bookmarks.root")}</span>
                  <span className="when">{relativeTime(b.created_at, i18n.language)}</span>
                </div>
                {editing === b.id ? (
                  <div className="edit">
                    <input
                      autoFocus
                      value={draft}
                      maxLength={NOTE_MAX}
                      placeholder={t("bookmarks.notePlaceholder")}
                      aria-label={t("bookmarks.editNote")}
                      onChange={(e) => setDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                          const id = b.id;
                          setEditing(null);
                          void useBookmarks.getState().setNote(id, book, draft).then((ok) => !ok && notify(t("bookmarks.noteFailed")));
                        } else if (e.key === "Escape") {
                          setEditing(null);
                          e.stopPropagation();
                        }
                      }}
                      onBlur={() => setEditing(null)}
                    />
                  </div>
                ) : (
                  note && <div className="n">{note}</div>
                )}
              </li>
            );
          })}
        </ul>
      </div>
    </>
  );
}
