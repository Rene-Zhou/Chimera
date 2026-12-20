/**
 * 搜索结果的滚动位置（宽窄切换与手机整页返回时保持）：记下列表顶部那一条结果的键（`data-anchor`），
 * 结果列表重新挂载时滚到同一条。两套外壳的行高不同，所以按结果而不是按像素恢复。
 */
import { useEffect, useLayoutEffect, type RefObject } from "react";
import type { SearchReport } from "../ipc/client";
import { resultAnchorFor, setResultAnchor } from "../state/search";

/** 键的上一级（逐处命中 → 所在页面），找不到逐处命中时退回页面。 */
function parentKey(key: string): string | null {
  const parts = key.split("\u0001");
  return parts.length > 2 ? parts.slice(0, 2).join("\u0001") : null;
}

function find(container: HTMLElement, key: string): HTMLElement | null {
  for (const el of container.querySelectorAll<HTMLElement>("[data-anchor]")) if (el.dataset.anchor === key) return el;
  return null;
}

export function useResultAnchor(ref: RefObject<HTMLElement | null>, report: SearchReport | null, offset = 0) {
  // 恢复：在结果绘制后、首帧之前定位，避免闪动。
  useLayoutEffect(() => {
    const el = ref.current;
    const key = resultAnchorFor(report);
    if (!el || !key) return;
    const target = find(el, key) ?? (parentKey(key) ? find(el, parentKey(key)!) : null);
    if (!target) return;
    const top = target.getBoundingClientRect().top - el.getBoundingClientRect().top + el.scrollTop - offset;
    el.scrollTop = Math.max(0, top);
  }, [ref, report, offset]);

  // 记录：滚动停下后取顶部第一条结果。
  useEffect(() => {
    const el = ref.current;
    if (!el || !report) return;
    let frame = 0;
    const record = () => {
      frame = 0;
      if (el.scrollTop <= 0) {
        setResultAnchor(report, null);
        return;
      }
      const edge = el.getBoundingClientRect().top + offset;
      for (const item of el.querySelectorAll<HTMLElement>("[data-anchor]")) {
        if (item.getBoundingClientRect().bottom > edge + 1) {
          setResultAnchor(report, item.dataset.anchor ?? null);
          return;
        }
      }
    };
    const onScroll = () => {
      if (!frame) frame = requestAnimationFrame(record);
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      el.removeEventListener("scroll", onScroll);
      if (frame) cancelAnimationFrame(frame);
    };
  }, [ref, report, offset]);
}
