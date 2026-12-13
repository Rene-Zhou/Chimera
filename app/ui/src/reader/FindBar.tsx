/**
 * 页内查找条（F6，DESIGN §4.11）：页面工具栏下方 38px。输入框 + “2 / 5”计数（aria-live）+ 上一个 / 下一个 + 关闭。
 * Enter 下一个，Shift+Enter 上一个，Esc 关闭并清除高亮。
 */
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { ChevronDown, ChevronUp, TextSearch, X } from "lucide-react";
import { Icon } from "../components/Icon";
import type { Tab } from "../state/tabs";
import { closeFind, findStep, matchesFindSource, setFindQuery, useFind } from "./find";

export function FindBar({ tab }: { tab: Tab }) {
  const { t } = useTranslation();
  const s = useFind();
  const input = useRef<HTMLInputElement>(null);
  const visible = s.open && matchesFindSource(s.source, tab);
  useEffect(() => {
    if (!visible) return;
    input.current?.focus();
    input.current?.select();
  }, [visible, s.focusSeq]);
  if (!visible) return null;
  const searching = s.pending !== null;
  const count = !s.query || s.paused ? "" : searching && s.total === 0 ? "…" : s.total ? t("find.count", { index: s.index, total: s.total }) : t("find.none");
  const canStep = tab.ready && (s.paused || s.total > 0);
  return (
    <div className="findbar" role="search" aria-label={t("find.label")}>
      <label className="field">
        <Icon icon={TextSearch} size="sm" />
        <span className="sr">{t("find.label")}</span>
        <input
          ref={input}
          value={s.query}
          placeholder={t("find.placeholder")}
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => setFindQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Enter") {
              findStep(tab.id, e.shiftKey ? "prev" : "next");
              e.preventDefault();
            } else if (e.key === "Escape") {
              closeFind();
              e.preventDefault();
              e.stopPropagation();
            }
          }}
        />
      </label>
      <span className="cnt" aria-live="polite" data-testid="find-count">
        {count}
      </span>
      <button className="ibtn" aria-label={t("find.prev")} disabled={!canStep} onClick={() => findStep(tab.id, "prev")}>
        <Icon icon={ChevronUp} />
      </button>
      <button className="ibtn" aria-label={t("find.next")} disabled={!canStep} onClick={() => findStep(tab.id, "next")}>
        <Icon icon={ChevronDown} />
      </button>
      <span className="sp" />
      <button className="ibtn" aria-label={t("find.close")} onClick={closeFind}>
        <Icon icon={X} />
      </button>
    </div>
  );
}
