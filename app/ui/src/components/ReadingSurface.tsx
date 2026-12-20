/**
 * 阅读容器（reader/surface.ts）：两套外壳放置书页的唯一位置。
 *
 * 默认渲染为现有的 `ContentFrame`（每个书页标签一个 iframe，后台标签隐藏），DOM 与宽屏外壳原来的 `.doc`
 * 完全相同；容器把可见性、当前标签与矩形发布给 `useReadingSurface`，外壳用 {@link useOccluder} 与
 * {@link useOverlayRect} 登记覆盖或压在正文上的界面，供原生阅读视图按同一来源摆放、裁切或隐藏。
 */
import { useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { nativeReader, readerUnavailable, registerPopup, useCanCover, publishSurface, rectOf, setOccluder, setOverlay, useReadingSurface, type Occluder } from "../reader/surface";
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
  const { t } = useTranslation();
  const tabs = useTabs((s) => s.tabs);
  const activeId = useTabs((s) => s.activeId);
  const sessions = useBooks((s) => s.sessions);
  const pageVars = usePageVars();
  const stalled = useReadingSurface((s) => s.stalled);
  const ref = useRef<HTMLDivElement>(null);
  const active = tabs.find((x) => x.id === activeId) ?? null;
  const showing = visible && active?.kind === "page" ? active.id : null;

  useLayoutEffect(() => {
    if (nativeReader && showing && ref.current) publishSurface({ rect: rectOf(ref.current) });
  });
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const publish = () => publishSurface({ shell, visible: showing !== null, tabId: showing, rect: showing !== null ? rectOf(el) : null });
    publish();
    const ro = typeof ResizeObserver === "function" ? new ResizeObserver(publish) : null;
    ro?.observe(el);
    // 位移动画（手机沉浸模式）不触发 ResizeObserver，动画结束后再取一次。
    el.addEventListener("transitionend", publish);
    const off = watchViewport(publish);
    return () => {
      ro?.disconnect();
      el.removeEventListener("transitionend", publish);
      off();
    };
  }, [shell, showing]);

  useLayoutEffect(() => () => publishSurface({ visible: false, tabId: null, rect: null, shell: null }), []);

  return (
    <div ref={ref} className={className} style={{ ...pageVars, ...style }} data-surface={shell}>
      {/* 注销失联：确认移除前不能重新挂载任何书页，普通重试无效。迟到确认到达后自动恢复。 */}
      {nativeReader && showing && stalled && (
        <div className="native-error" role="alert" data-testid="native-stalled">
          <span>{t("nativeReader.stalled")}</span>
          <button className="btn" onClick={() => location.reload()}>
            {t("nativeReader.reload")}
          </button>
        </div>
      )}
      {/* 原生视图失败、意外关闭或布局确认超时：清除错误即由适配器重新挂载并回到最后记录的位置。 */}
      {nativeReader && showing && !stalled && active?.error?.code === "native" && (
        <div className="native-error" role="alert" data-testid="native-error">
          <span>{t("nativeReader.failed")}</span>
          <button className="btn" onClick={() => useTabs.getState().update(active.id, { error: null })}>
            {t("nativeReader.retry")}
          </button>
        </div>
      )}
      {/* 宿主预检未通过：本代主窗口不能再启用原生视图，只能重新加载主界面再做一次预检。 */}
      {readerUnavailable && showing && (
        <div className="native-error" role="alert" data-testid="native-unavailable">
          <span>{t("nativeReader.unavailable")}</span>
          <button className="btn" onClick={() => location.reload()}>
            {t("nativeReader.reload")}
          </button>
        </div>
      )}
      {!nativeReader && !readerUnavailable && tabs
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
  useLayoutEffect(() => {
    setOccluder(key, kind);
    return () => setOccluder(key, null);
  }, [key, kind]);
}

/** 平板的菜单和弹层先申请遮挡，等宿主停用正文输入后才打开。 */
export function useReaderPopup(key: string) {
  const [requested, setRequested] = useState(false);
  const canCover = useCanCover();
  useOccluder(key, requested ? "popover" : null);
  useLayoutEffect(() => {
    if (!nativeReader || !requested) return;
    return registerPopup(() => setRequested(false));
  }, [requested]);
  return [requested && canCover, setRequested] as const;
}

function watchViewport(publish: () => void) {
  window.addEventListener("resize", publish);
  if (nativeReader) {
    window.addEventListener("scroll", publish, true);
    window.visualViewport?.addEventListener("resize", publish);
    window.visualViewport?.addEventListener("scroll", publish);
  }
  return () => {
    window.removeEventListener("resize", publish);
    window.removeEventListener("scroll", publish, true);
    window.visualViewport?.removeEventListener("resize", publish);
    window.visualViewport?.removeEventListener("scroll", publish);
  };
}

/** 登记压在正文上的外壳元素矩形（元素存在且 `active` 时），尺寸或位置变化后更新。 */
export function useOverlayRect(ref: RefObject<HTMLElement | null>, key: string, active = true) {
  // 例如页末卡片切换沉浸模式时只改变 bottom，ResizeObserver 不一定收到通知。
  useLayoutEffect(() => {
    if (nativeReader && active && ref.current) setOverlay(key, rectOf(ref.current));
  });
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
    const off = watchViewport(publish);
    return () => {
      ro?.disconnect();
      el.removeEventListener("transitionend", publish);
      off();
      setOverlay(key, null);
    };
  }, [ref, key, active]);
}
