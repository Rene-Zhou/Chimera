/**
 * 最近页面（模态整页，DESIGN §5.3、§4.19）：自动保留最近浏览的页面（去重，至多 12 页）。卡片显示页面标题、章节路径、
 * 离开时位置附近的文字与相对时间；当前页带强调色描边和“正在阅读”。点卡片回到那一页的位置（阅读页增加一步）；
 * 其余卡片可单独移除，也可“清空其他页面”。仍打开的标签（来自宽屏）移除时一并关闭。
 */
import { useRef } from "react";
import { useTranslation } from "react-i18next";
import { X } from "lucide-react";
import { Icon } from "../components/Icon";
import { relativeTime } from "../lib/time";
import { closeTab } from "../state/actions";
import { forgetRecent, keepOnlyRecent, RECENT_MAX, type RecentItem } from "../state/recent";
import { navUp, type StackEntry } from "./nav";
import { openRecent } from "./flows";
import { useBookTitle, useRecentItems } from "./parts";

const SWIPE_DISMISS_PX = 70;

function remove(item: RecentItem) {
  forgetRecent(item.key);
  if (item.tabId) void closeTab(item.tabId);
}

export function RecentScreen({ entry }: { entry: StackEntry }) {
  const { t } = useTranslation();
  const items = useRecentItems();
  const current = items.find((i) => i.current) ?? null;
  const topTouch = useRef<{ x: number; y: number } | null>(null);
  return (
    <>
      <div
        className="ph-modal-top"
        onTouchStart={(e) => {
          if (e.touches.length === 1) topTouch.current = { x: e.touches[0]!.clientX, y: e.touches[0]!.clientY };
        }}
        onTouchEnd={(e) => {
          const start = topTouch.current;
          topTouch.current = null;
          const end = e.changedTouches[0];
          if (!start || !end) return;
          const dy = end.clientY - start.y;
          if (dy >= SWIPE_DISMISS_PX && dy > Math.abs(end.clientX - start.x)) navUp();
        }}
        onTouchCancel={() => {
          topTouch.current = null;
        }}
      >
        <h2 id="ph-recent-title">{t("phone.recent.title")}</h2>
        <button className="ph-txtbtn b" onClick={() => navUp()}>{t("phone.recent.done")}</button>
      </div>
      <p className="ph-note">{t("phone.recent.note", { count: RECENT_MAX })}</p>
      <div className="ph-body">
        <ul className="ph-wrap" aria-labelledby="ph-recent-title" style={{ listStyle: "none", padding: 0, margin: "0 auto" }}>
          {items.map((item) => (
            <RecentCard key={item.key} item={item} entryId={entry.id} />
          ))}
        </ul>
        {items.length > 1 && (
          <div style={{ textAlign: "center", padding: 8 }}>
            <button
              className="ph-txtbtn"
              onClick={() => {
                for (const item of items) if (!item.current && item.tabId) void closeTab(item.tabId);
                keepOnlyRecent(current?.key ?? null);
              }}
            >
              {t("phone.recent.clear")}
            </button>
          </div>
        )}
      </div>
    </>
  );
}

function RecentCard({ item, entryId }: { item: RecentItem; entryId: number }) {
  const { t, i18n } = useTranslation();
  const book = useBookTitle(item.book);
  const quote = item.locator?.quote?.exact.replace(/\s+/g, " ").trim() ?? "";
  const path = item.section.length ? item.section.join(" › ") : book;
  const cardTouch = useRef<{ x: number; y: number } | null>(null);
  return (
    <li
      className="ph-rp-w"
      onTouchStart={(e) => {
        if (!item.current && e.touches.length === 1) cardTouch.current = { x: e.touches[0]!.clientX, y: e.touches[0]!.clientY };
      }}
      onTouchEnd={(e) => {
        const start = cardTouch.current;
        cardTouch.current = null;
        const end = e.changedTouches[0];
        if (!start || !end || item.current) return;
        const dx = end.clientX - start.x;
        if (dx <= -SWIPE_DISMISS_PX && Math.abs(dx) > Math.abs(end.clientY - start.y)) remove(item);
      }}
      onTouchCancel={() => {
        cardTouch.current = null;
      }}
    >
      <button className="ph-rp" aria-current={item.current || undefined} onClick={() => void openRecent(item, entryId)}>
        {item.current && <span className="tag">{t("phone.recent.reading")}</span>}
        <span className="t">{item.title || item.path}</span>
        <span className="p">{path}</span>
        {quote && <span className="q">{quote}</span>}
        <span className="w">
          {item.at > 0 && <span>{relativeTime(Math.floor(item.at / 1000), i18n.language)}</span>}
          {item.section.length > 0 && book && <span>{book}</span>}
        </span>
      </button>
      {!item.current && (
        <button className="ph-rx" aria-label={t("phone.recent.remove", { title: item.title || item.path })} onClick={() => remove(item)}>
          <Icon icon={X} size="sm" />
        </button>
      )}
    </li>
  );
}
