/**
 * 阅读容器（reader/surface.ts）：两套外壳放置书页的唯一位置。
 *
 * 默认渲染为现有的 `ContentFrame`（每个书页标签一个 iframe，后台标签隐藏），DOM 与宽屏外壳原来的 `.doc`
 * 完全相同；容器把可见性、当前标签与矩形发布给 `useReadingSurface`，外壳用 {@link useOccluder} 与
 * {@link useOverlayRect} 登记覆盖或压在正文上的界面，供以后的原生阅读视图按同一来源摆放、裁切或隐藏。
 */
import { useEffect, useLayoutEffect, useRef, type CSSProperties, type ReactNode, type RefObject } from "react";
import { publishSurface, rectOf, setOccluder, setOverlay, type Occluder } from "../reader/surface";
import { usePageVars } from "../reader/theme";
import { useBooks } from "../state/books";
import { useTabs } from "../state/tabs";
import { ContentFrame, langForLcid } from "./ContentFrame";

export function ReadingSurface({ shell, visible, className = "doc", style, children }: {
  shell: "wide" | "phone";
  /** 书页区域在外壳中处于显示状态（例如手机阅读页在栈顶）。 */
  visible: boolean;
  className?: string;
  style?: CSSProperties;
  children?: ReactNode;
}) {
  const tabs = useTabs((s) => s.tabs);
  const activeId = useTabs((s) => s.activeId);
  const sessions = useBooks((s) => s.sessions);
  const pageVars = usePageVars();
  const ref = useRef<HTMLDivElement>(null);
  const active = tabs.find((x) => x.id === activeId) ?? null;
  const showing = visible && active?.kind === "page" ? active.id : null;

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const publish = () => publishSurface({ shell, visible: showing !== null, tabId: showing, rect: showing !== null ? rectOf(el) : null });
    publish();
    const ro = typeof ResizeObserver === "function" ? new ResizeObserver(publish) : null;
    ro?.observe(el);
    // 位移动画（手机沉浸模式）不触发 ResizeObserver，动画结束后再取一次。
    el.addEventListener("transitionend", publish);
    window.addEventListener("resize", publish);
    return () => {
      ro?.disconnect();
      el.removeEventListener("transitionend", publish);
      window.removeEventListener("resize", publish);
    };
  }, [shell, showing]);

  useLayoutEffect(() => () => publishSurface({ visible: false, tabId: null, rect: null, shell: null }), []);

  return (
    <div ref={ref} className={className} style={{ ...pageVars, ...style }} data-surface={shell}>
      {tabs
        .filter((x) => x.kind === "page")
        .map((x) => (
          <ContentFrame key={`${x.id}:${x.session}`} tab={x} active={x.id === activeId} lang={langForLcid(sessions[x.session]?.info.lcid)} />
        ))}
      {children}
    </div>
  );
}

/** 登记覆盖阅读区域的界面（打开期间）。 */
export function useOccluder(key: string, kind: Occluder | null) {
  useEffect(() => {
    setOccluder(key, kind);
    return () => setOccluder(key, null);
  }, [key, kind]);
}

/** 登记压在正文上的外壳元素矩形（元素存在且 `active` 时），尺寸或位置变化后更新。 */
export function useOverlayRect(ref: RefObject<HTMLElement | null>, key: string, active = true) {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el || !active) {
      setOverlay(key, null);
      return;
    }
    const publish = () => setOverlay(key, rectOf(el));
    publish();
    const ro = typeof ResizeObserver === "function" ? new ResizeObserver(publish) : null;
    ro?.observe(el);
    el.addEventListener("transitionend", publish);
    window.addEventListener("resize", publish);
    return () => {
      ro?.disconnect();
      el.removeEventListener("transitionend", publish);
      window.removeEventListener("resize", publish);
      setOverlay(key, null);
    };
  }, [ref, key, active]);
}
