/**
 * 书页 iframe（protocol.ts 握手）。每个标签只连接当前文档，换页时短暂保留上一帧；标签换书（会话变化）时父组件以新的 key 换一个元素，
 * 不同书不共享浏览上下文（SECURITY.md：避免 window.name 跨书继承）。
 *
 * - `sandbox="allow-scripts"`（不透明 origin，书页不能访问主界面或其他书的 DOM 与存储）、`referrerpolicy="no-referrer"`；
 * - 地址只写入本元素的 `src`（含会话凭证，不进入任何其他 DOM 属性）；
 * - 主界面发起的跨文档导航由 `tab.nav` 递增触发；同文档锚点导航不经过这里（见 actions.openPage）。
 */
import { useLayoutEffect, useRef, useState } from "react";
import { FrameConnection } from "../bridge/connection";
import { registerConnection, unregisterConnection } from "../state/actions";
import { handleContentMessage } from "../state/contentHost";
import type { Tab } from "../state/tabs";

const LCID_LANG: Record<number, string> = {
  2052: "zh-Hans", 4100: "zh-Hans", 1028: "zh-Hant", 3076: "zh-Hant", 5124: "zh-Hant",
  1033: "en", 2057: "en", 1041: "ja", 1042: "ko", 1031: "de", 1036: "fr", 1049: "ru", 3082: "es",
};

export function langForLcid(lcid: number | null | undefined): string | undefined {
  return lcid ? LCID_LANG[lcid] : undefined;
}

export function ContentFrame({ tab, active, lang }: { tab: Tab; active: boolean; lang: string | undefined }) {
  // 仅保留最后一次已显示的文档。下一页就绪前它不可交互，端口和监听已关闭。
  // 两帧按加载顺序排列，避免移动已挂载 iframe 导致 WebKit 重载。
  const [shown, setShown] = useState<number | null>(null);
  const frames = shown !== null && shown !== tab.nav ? [shown, tab.nav] : [tab.nav];
  return frames.map((nav) => (
    <PageFrame key={nav} tab={tab} active={active} lang={lang} current={nav === tab.nav} visible={nav === shown} show={setShown} />
  ));
}

function PageFrame({ tab, active, lang, current, visible, show }: {
  tab: Tab; active: boolean; lang: string | undefined; current: boolean; visible: boolean; show: (nav: number) => void;
}) {
  const ref = useRef<HTMLIFrameElement>(null);
  const { id, bookId, session, nav, url } = tab;
  useLayoutEffect(() => {
    const iframe = ref.current;
    if (!iframe || !current || !url) return;
    let presented = false;
    const present = () => {
      if (presented) return;
      presented = true;
      clearTimeout(timer);
      show(nav);
    };
    // 资源页可能没有 bridge。收到 load 后给正常页面留出握手时间，也为无 load 的旧页面设上限。
    let timer = setTimeout(present, 3000);
    const loaded = () => {
      clearTimeout(timer);
      if (!presented) timer = setTimeout(present, 350);
    };
    const conn = new FrameConnection(iframe, { tabId: id, bookId, session }, (message, binding) => {
      handleContentMessage(message, binding);
      // onReady 在 reveal 和 theme 之后请求首个位置。收到回报时不会露出未排版的首帧。
      if (message.type === "position" && conn.isReady) present();
    });
    iframe.addEventListener("load", loaded);
    registerConnection(id, conn);
    conn.navigate(url);
    return () => {
      clearTimeout(timer);
      iframe.removeEventListener("load", loaded);
      unregisterConnection(id, conn);
    };
  }, [id, bookId, session, nav, url, current, show]);

  return (
    <iframe
      ref={ref}
      sandbox="allow-scripts"
      referrerPolicy="no-referrer"
      title={tab.title}
      lang={lang}
      hidden={!active}
      inert={!current || !visible}
      style={{ opacity: visible ? 1 : 0, pointerEvents: current && visible ? "auto" : "none" }}
      aria-hidden={!current || !visible}
      data-testid={current ? "content-frame" : undefined}
    />
  );
}
