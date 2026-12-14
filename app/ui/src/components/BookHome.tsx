/** 书籍首页（DESIGN §4.8、§10 决定 11）：封面、书名、搜本书、继续阅读、一级目录。 */
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { ArrowRight, Search } from "lucide-react";
import type { Locator } from "../../../bridge/protocol";
import { savedPosition } from "../reader/positions";
import { openDefaultPage, openPage } from "../state/actions";
import { useBooks } from "../state/books";
import { showLeft } from "../state/layout";
import { useSearch } from "../state/search";
import { requestFocus } from "../state/ui";
import { sectionPath } from "../lib/sitemap";
import { tocNodeFor } from "../reader/tocSync";
import { fileName } from "../lib/paths";
import { activeTab, type Tab } from "../state/tabs";
import { Cover } from "./Cover";
import { Icon } from "./Icon";
import { revealTocNode } from "../state/toc";

export function BookHome({ tab }: { tab: Tab }) {
  const { t } = useTranslation();
  const session = useBooks((s) => s.sessions[tab.session]);
  const toc = useBooks((s) => s.data[tab.bookId]?.toc);
  const model = toc?.status === "ready" ? toc.value : null;
  const [saved, setSaved] = useState<Locator | null>(null);
  const resume = saved?.book === tab.bookId ? saved : null;

  useEffect(() => {
    let live = true;
    void savedPosition(tab.bookId).then((loc) => {
      if (live) setSaved(loc);
    });
    return () => {
      live = false;
    };
  }, [tab.bookId]);

  if (!session) return null;
  const info = session.info;
  const resumeNode = resume && model ? tocNodeFor(model, resume.path, resume.fragment ?? null) : null;
  const resumeTitle = resume ? (resumeNode !== null && model ? sectionPath(model, resumeNode).join(" › ") : fileName(resume.path)) : "";

  return (
    <div className="sys" style={{ paddingTop: 48, maxWidth: 720 }}>
      <div className="home-head">
        <Cover book={info.book} title={info.title} />
        <div>
          <h1>{info.title}</h1>
          <div className="meta-row">
            {model && <span>{t("home.tocCount", { count: model.nodes.length })}</span>}
            <span>{t("home.keywordCount", { count: info.keyword_count })}</span>
            <span>{t("home.encoding", { encoding: info.encoding })}</span>
          </div>
        </div>
      </div>
      <button
        className="home-search"
        onClick={() => {
          useSearch.getState().set({ scope: "book" });
          showLeft("search");
          requestFocus("search");
        }}
      >
        <Icon icon={Search} size="lg" />
        {t("home.search")}
      </button>
      {resume && (
        <button
          className="resume"
          onClick={() => {
            const current = activeTab();
            if (current?.id !== tab.id || current.session !== tab.session || current.bookId !== resume.book || current.kind !== "home") return;
            const { book: _b, ...locator } = resume;
            void openPage(tab.id, { path: resume.path, fragment: resume.fragment ?? null, reveal: { locator, highlight: false } });
          }}
        >
          <span className="k">{t("home.resume")}</span>
          <span className="t">{resumeTitle}</span>
          <span className="go">
            <Icon icon={ArrowRight} size="lg" />
          </span>
        </button>
      )}
      <div className="acts" style={{ margin: "0 0 28px" }}>
        <button className="btn" onClick={() => openDefaultPage(tab.id)}>
          {t("home.openDefault")}
        </button>
      </div>
      {model && model.roots.length > 0 && (
        <>
          <div className="h3">{t("home.contents")}</div>
          <div className="chapters">
            {model.roots.slice(0, 200).map((id) => {
              const node = model.nodes[id]!;
              return (
                <button
                  key={id}
                  onClick={(e) => {
                    if (node.path) void openPage(tab.id, { path: node.path, query: node.query ?? null, fragment: node.fragment, newTab: e.metaKey || e.ctrlKey });
                    else {
                      showLeft("toc");
                      revealTocNode(tab.bookId, id, true);
                    }
                  }}
                >
                  <span title={node.title}>{node.title}</span>
                  <span className="c">{model.childCount[id] || ""}</span>
                </button>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
}
