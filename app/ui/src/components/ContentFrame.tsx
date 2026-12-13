/**
 * 书页 iframe（protocol.ts 握手）。每个标签只连接当前文档，前台标签可保留上一份复杂文档；标签换书（会话变化）时父组件以新的 key 换一个元素，
 * 不同书不共享浏览上下文（SECURITY.md：避免 window.name 跨书继承）。
 *
 * - `sandbox="allow-scripts"`（不透明 origin，书页不能访问主界面或其他书的 DOM 与存储）、`referrerpolicy="no-referrer"`；
 * - 地址只写入本元素的 `src`（含会话凭证，不进入任何其他 DOM 属性）；
 * - 主界面发起的跨文档导航由 `tab.nav` 递增触发；同文档锚点导航不经过这里（见 actions.openPage）。
 */
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import { FrameConnection } from "../bridge/connection";
import { registerConnection, unregisterConnection } from "../state/actions";
import { handleContentMessage } from "../state/contentHost";
import { documentUrl } from "../lib/paths";
import { tabById, type Tab } from "../state/tabs";

const LCID_LANG: Record<number, string> = {
  2052: "zh-Hans", 4100: "zh-Hans", 1028: "zh-Hant", 3076: "zh-Hant", 5124: "zh-Hant",
  1033: "en", 2057: "en", 1041: "ja", 1042: "ko", 1031: "de", 1036: "fr", 1049: "ru", 3082: "es",
};

export function langForLcid(lcid: number | null | undefined): string | undefined {
  return lcid ? LCID_LANG[lcid] : undefined;
}

interface Page {
  key: number;
  /** 仅对完成配色、验证了文档身份的复杂页面保存原地址。 */
  url: string | null;
}

interface Frames {
  nav: number;
  current: number;
  shown: Page | null;
  spare: Page | null;
}

export function ContentFrame({ tab, active, lang }: { tab: Tab; active: boolean; lang: string | undefined }) {
  const [frames, setFrames] = useState<Frames>({ nav: tab.nav, current: tab.nav, shown: null, spare: null });
  const show = useCallback((nav: number, url: string | null) => {
    setFrames((f) => f.nav === nav ? {
      ...f,
      shown: { key: f.current, url },
      spare: f.shown?.url && f.shown.key !== f.current ? f.shown : null,
    } : f);
  }, []);
  const reload = useCallback((nav: number, slot: number) => {
    // 重连无响应时换一个全新元素。对带锚点的旧元素重设相同 src 可能不触发 load。
    setFrames((f) => f.nav === nav && f.current === slot ? { ...f, current: nav } : f);
  }, []);
  const discard = useCallback((key: number) => {
    setFrames((f) => ({
      ...f,
      shown: f.shown?.key === key ? { key, url: null } : f.shown,
      spare: f.spare?.key === key ? null : f.spare,
    }));
  }, []);
  if (frames.nav !== tab.nav) {
    // 只有前台、同一标签和会话、前进后退的精确地址才可命中。跨书时父组件已换 key。
    const hit = active && tab.historyNavigation && tab.url && frames.spare?.url === tab.url;
    setFrames({ nav: tab.nav, current: hit ? frames.spare!.key : tab.nav, shown: frames.shown, spare: null });
  } else if (!active && frames.spare) {
    setFrames({ ...frames, spare: null });
  }
  // 始终按创建顺序排列。DOM 移动会导致 WebKit 重载 iframe。
  const keys = new Set([frames.current]);
  if (frames.shown) keys.add(frames.shown.key);
  if (frames.spare) keys.add(frames.spare.key);
  return [...keys].sort((a, b) => a - b).map((key) => (
    <PageFrame key={key} slot={key} tab={tab} active={active} lang={lang} current={key === frames.current}
      visible={key === frames.shown?.key} show={show} discard={discard} reload={reload} />
  ));
}

function PageFrame({ slot, tab, active, lang, current, visible, show, discard, reload }: {
  slot: number; tab: Tab; active: boolean; lang: string | undefined; current: boolean; visible: boolean;
  reload: (nav: number, slot: number) => void;
  show: (nav: number, url: string | null) => void; discard: (key: number) => void;
}) {
  const ref = useRef<HTMLIFrameElement>(null);
  const previous = useRef<string | undefined>(undefined);
  const { id, bookId, session, nav, url } = tab;

  // 跨文档、复用旧页和同页锚点都在可交互后恢复翻页键。不要从输入框、目录或弹窗抢焦点。
  useLayoutEffect(() => {
    if (!active || !current || !visible || !tab.historyNavigation || tab.closing) return;
    const focused = document.activeElement;
    if (focused !== document.body && !focused?.matches('.tab[aria-selected="true"], [data-history-button]')) return;
    if (document.querySelector('[role="dialog"], [role="menu"]')) return;
    ref.current?.focus({ preventScroll: true });
  }, [active, current, visible, nav, tab.historyNavigation, tab.fragment, tab.closing]);

  useLayoutEffect(() => {
    const iframe = ref.current;
    if (!iframe || !url) return;
    if (!current) {
      const invalidate = () => {
        previous.current = undefined;
        discard(slot);
      };
      iframe.addEventListener("load", invalidate);
      return () => iframe.removeEventListener("load", invalidate);
    }
    const reconnect = previous.current;
    previous.current = undefined;
    let large = false;
    let presented = false;
    const present = () => {
      if (presented) return;
      presented = true;
      clearTimeout(timer);
      const currentTab = tabById(id);
      const verified = currentTab?.session === session && currentTab.nav === nav && currentTab.docUrl === documentUrl(url);
      show(nav, large && themed && positioned && verified ? url : null);
    };
    // 位置上报不代表异步配色已经完成。只在主题和首个位置都到达后提交新帧。
    let themed = false, positioned = false, frame = 0;
    let timer = setTimeout(present, 3000);
    const loaded = () => {
      if (presented) discard(slot);
      large = themed = positioned = false;
      cancelAnimationFrame(frame);
      frame = 0;
      clearTimeout(timer);
      if (!presented) timer = setTimeout(present, 350);
    };
    const conn = new FrameConnection(iframe, { tabId: id, bookId, session }, (message, binding) => {
      handleContentMessage(message, binding);
      if (presented || !conn.isReady) return;
      if (message.type === "ready") {
        themed = positioned = false;
        cancelAnimationFrame(frame);
        frame = 0;
        // 已握手的复杂页面不能在 load 后 350ms 强制揭开。为异常书页保留兜底。
        clearTimeout(timer);
        timer = setTimeout(present, 3000);
      }
      if (message.type === "position") positioned = true;
      if (message.type === "themeApplied") {
        themed = true;
        large = message.payload.large;
      }
      if (themed && positioned && conn.themeReady && !frame) {
        if (reconnect) return present();
        // 留出一次完整绘制，避免 WebKit 合成到未着色的底层。后台窗口可能暂停 rAF。
        clearTimeout(timer);
        const commit = () => {
          clearTimeout(timer);
          cancelAnimationFrame(frame);
          frame = 0;
          if (conn.themeReady) present();
          else timer = setTimeout(present, 3000);
        };
        timer = setTimeout(commit, 80);
        frame = requestAnimationFrame(() => { frame = requestAnimationFrame(commit); });
      }
    });
    iframe.addEventListener("load", loaded);
    registerConnection(id, conn);
    if (reconnect) {
      clearTimeout(timer);
      timer = setTimeout(() => reload(nav, slot), 200);
      conn.resume(reconnect);
    } else conn.navigate(url);
    return () => {
      if (presented && large && themed && positioned) previous.current = conn.resumeKey;
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      iframe.removeEventListener("load", loaded);
      unregisterConnection(id, conn);
    };
  }, [id, bookId, session, nav, url, current, show, slot, discard, reload]);

  return (
    <iframe
      ref={ref}
      sandbox="allow-scripts"
      referrerPolicy="no-referrer"
      title={tab.title}
      lang={lang}
      hidden={!active}
      data-staged={!visible || undefined}
      inert={!current || !visible}
      style={{ opacity: visible ? 1 : 0, pointerEvents: current && visible ? "auto" : "none" }}
      aria-hidden={!current || !visible}
      data-testid={current ? "content-frame" : undefined}
    />
  );
}
