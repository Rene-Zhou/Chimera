/**
 * 书页 iframe（protocol.ts 握手）。每个标签一个 iframe 元素；标签换书（会话变化）时父组件以新的 key 换一个元素，
 * 不同书不共享浏览上下文（SECURITY.md：避免 window.name 跨书继承）。
 *
 * - `sandbox="allow-scripts"`（不透明 origin，书页不能访问主界面或其他书的 DOM 与存储）、`referrerpolicy="no-referrer"`；
 * - 地址只写入本元素的 `src`（含会话凭证，不进入任何其他 DOM 属性）；
 * - 主界面发起的跨文档导航由 `tab.nav` 递增触发；同文档锚点导航不经过这里（见 actions.openPage）。
 */
import { useEffect, useRef } from "react";
import { FrameConnection } from "../bridge/connection";
import { registerConnection, unregisterConnection, connectionFor } from "../state/actions";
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
  const ref = useRef<HTMLIFrameElement>(null);
  const loadedNav = useRef(0);

  useEffect(() => {
    const iframe = ref.current;
    if (!iframe) return;
    const conn = new FrameConnection(iframe, { tabId: tab.id, bookId: tab.bookId, session: tab.session }, handleContentMessage);
    registerConnection(tab.id, conn);
    return () => unregisterConnection(tab.id, conn);
  }, [tab.id, tab.bookId, tab.session]);

  useEffect(() => {
    if (!tab.url || tab.nav === loadedNav.current) return;
    loadedNav.current = tab.nav;
    connectionFor(tab.id)?.navigate(tab.url);
  }, [tab.id, tab.nav, tab.url]);

  return (
    <iframe
      ref={ref}
      sandbox="allow-scripts"
      referrerPolicy="no-referrer"
      title={tab.title}
      lang={lang}
      hidden={!active}
      data-testid="content-frame"
    />
  );
}
