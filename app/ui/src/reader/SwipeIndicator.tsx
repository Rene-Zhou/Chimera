/** 横滑翻页的视觉反馈（F8）：文档区左右边缘的圆形箭头，随位移移入并淡入，到阈值时变为强调色。 */
import { useRef } from "react";
import { useOverlayRect } from "../components/ReadingSurface";
import { useTranslation } from "react-i18next";
import { ArrowLeft, ArrowRight } from "lucide-react";
import { Icon } from "../components/Icon";
import { useSwipe } from "./swipe";

export function SwipeIndicator({ tabId }: { tabId: string }) {
  const { t } = useTranslation();
  const s = useSwipe();
  const ref = useRef<HTMLDivElement>(null);
  const show = s.tabId === tabId && s.direction !== null && s.progress > 0;
  useOverlayRect(ref, "wide.swipe", show);
  if (!show || s.direction === null) return null;
  const back = s.direction < 0;
  const ready = s.progress >= 1;
  const shift = Math.round(-44 + 60 * s.progress);
  return (
    <div
      ref={ref}
      className="swipe-ind"
      data-side={back ? "left" : "right"}
      data-ready={ready}
      data-committed={s.committed}
      aria-hidden="true"
      data-testid="swipe-indicator"
      title={back ? t("pagebar.back") : t("pagebar.forward")}
      style={{ opacity: Math.min(1, 0.25 + s.progress), [back ? "left" : "right"]: shift }}
    >
      <Icon icon={back ? ArrowLeft : ArrowRight} />
    </div>
  );
}
