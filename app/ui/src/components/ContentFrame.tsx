/**
 * 书页 iframe（protocol.ts 握手）。每个标签只接受当前文档的动作，前台标签可保留上一份复杂文档；标签换书（会话变化）时父组件以新的 key 换一个元素，
 * 不同书不共享浏览上下文（SECURITY.md：避免 window.name 跨书继承）。
 *
 * - `sandbox="allow-scripts"`（不透明 origin，书页不能访问主界面或其他书的 DOM 与存储）、`referrerpolicy="no-referrer"`；
 * - 地址只写入本元素的 `src`（含会话凭证，不进入任何其他 DOM 属性）；
 * - 主界面发起的跨文档导航由 `tab.nav` 递增触发；同文档锚点导航不经过这里（见 actions.openPage）。
 */
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { ContentToHost } from "../../../bridge/protocol";
import { FrameConnection, requestId, type StagedHit } from "../bridge/connection";
import { confirmDocument, registerConnection, unregisterConnection } from "../state/actions";
import { handleContentMessage } from "../state/contentHost";
import { savedLocator } from "../state/credentials";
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

interface Candidate {
  hit: StagedHit;
  slot: number;
  retry: boolean;
}

interface Frames {
  /** 独立于导航代次，试载、重试也各自申请一个新的 iframe。 */
  serial: number;
  pending?: Candidate;
  /** 提交时沿用试载时的 effect，不能因状态切换再导航一次。 */
  prepared?: Candidate;
  nav: number;
  current: number;
  shown: Page | null;
  spare: Page | null;
}

export function ContentFrame({ tab, active, lang }: { tab: Tab; active: boolean; lang: string | undefined }) {
  const [frames, setFrames] = useState<Frames>({ serial: 1, nav: tab.nav, current: 1, shown: null, spare: null });
  // 更换目标、标签关闭或换书时也要结束原调用，不能让它等一个已卸载的 iframe。
  const pending = useRef<StagedHit | null>(null);
  const stage = useCallback((hit: StagedHit) => {
    pending.current?.finish(null);
    pending.current = hit;
    setFrames(f => {
      const slot = f.spare?.url === hit.url ? f.spare.key : f.serial + 1;
      return { ...f, serial: Math.max(slot, f.serial), spare: null, pending: { hit, slot, retry: false } };
    });
  }, []);
  useLayoutEffect(() => () => {
    pending.current?.finish(null);
    pending.current = null;
  }, [tab.nav]);
  const failed = useCallback((c: Candidate, cancel = false) => {
    if (pending.current !== c.hit) return;
    if (cancel || c.retry || !c.hit.current) {
      pending.current = null;
      c.hit.finish(cancel ? null : false);
      setFrames(f => {
        if (f.pending !== c) return f;
        const { pending: _, ...rest } = f;
        return rest;
      });
    } else {
      setFrames(f => f.pending !== c ? f : {
        ...f, serial: f.serial + 1, pending: { ...c, slot: f.serial + 1, retry: true },
      });
    }
  }, []);
  const show = useCallback((nav: number, url: string | null) => {
    setFrames((f) => f.nav === nav ? {
      ...f,
      shown: { key: f.current, url },
      spare: f.shown?.url && f.shown.key !== f.current ? f.shown : null,
    } : f);
  }, []);
  const reload = useCallback((nav: number, slot: number) => {
    // 重连无响应时换一个全新元素。对带锚点的旧元素重设相同 src 可能不触发 load。
    setFrames((f) => f.nav === nav && f.current === slot ? { ...f, serial: f.serial + 1, current: f.serial + 1 } : f);
  }, []);
  const discard = useCallback((key: number) => {
    setFrames((f) => ({
      ...f,
      shown: f.shown?.key === key ? { key, url: null } : f.shown,
      spare: f.spare?.key === key ? null : f.spare,
    }));
  }, []);
  if (frames.nav !== tab.nav) {
    const prepared = tab.hitPrepared && tab.url === frames.pending?.hit.url ? frames.pending : undefined;
    const hit = active && tab.historyNavigation && tab.url && frames.spare?.url === tab.url;
    const current = prepared?.slot ?? (hit ? frames.spare!.key : frames.serial + 1);
    setFrames({ nav: tab.nav, serial: Math.max(current, frames.serial), current,
      shown: frames.shown, spare: null, ...(prepared && { prepared }) });
  } else if (!active && frames.spare) {
    setFrames({ ...frames, spare: null });
  }
  // 始终按创建顺序排列。DOM 移动会导致 WebKit 重载 iframe。
  const keys = new Set([frames.current]);
  if (frames.pending) keys.add(frames.pending.slot);
  if (frames.shown) keys.add(frames.shown.key);
  if (frames.spare) keys.add(frames.spare.key);
  return [...keys].sort((a, b) => a - b).map((key) => (
    <PageFrame key={key} slot={key} tab={tab} active={active} lang={lang} current={key === frames.current}
      stage={stage} failed={failed} candidate={frames.pending?.slot === key ? frames.pending : frames.current === key ? frames.prepared : undefined}
      visible={key === frames.shown?.key} show={show} discard={discard} reload={reload} />
  ));
}

function PageFrame({ slot, tab, active, lang, current, visible, show, discard, reload, stage, failed, candidate }: {
  stage: (hit: StagedHit) => void;
  failed: (candidate: Candidate, cancel?: boolean) => void;
  candidate: Candidate | undefined;
  slot: number; tab: Tab; active: boolean; lang: string | undefined; current: boolean; visible: boolean;
  reload: (nav: number, slot: number) => void;
  show: (nav: number, url: string | null) => void; discard: (key: number) => void;
}) {
  const ref = useRef<HTMLIFrameElement>(null);
  const previous = useRef<string | undefined>(undefined);
  const { id, bookId, session } = tab;
  const nav = current ? tab.nav : tab.nav + 1;
  const url = candidate?.hit.url ?? tab.url;
  const connected = current || !!candidate;
  const connection = useRef<FrameConnection | null>(null);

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
    if (!connected) {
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
    let checking = candidate;
    let ready: Extract<ContentToHost, { type: "ready" }> | undefined;
    let reveal = 0;
    // load 也可能来自空响应或错误文档。引用只能在同一代端口确认地址和定位后接管。
    const onDeadline = () => {
      if (!checking) return present();
      conn.close();
      clearTimeout(timer);
      failed(checking);
    };
    let timer = setTimeout(onDeadline, 3000);
    const loaded = () => {
      if (presented) discard(slot);
      large = themed = positioned = false;
      cancelAnimationFrame(frame);
      frame = 0;
      clearTimeout(timer);
      ready = undefined;
      if (!presented) timer = setTimeout(onDeadline, checking ? 1000 : 350);
    };
    const conn = new FrameConnection(iframe, { tabId: id, bookId, session }, (message, binding) => {
      if (checking) {
        const { hit } = checking;
        if (!hit.current) return onDeadline();
        if (message.type === "ready") {
          const { path, query } = message.payload;
          if (ready || path !== hit.locator.path || !savedLocator({ book: bookId, path }) ||
              confirmDocument({ ...tab, docUrl: documentUrl(url) }, path, query) !== documentUrl(url)) return onDeadline();
          ready = message;
          reveal = requestId();
          conn.send({ type: "reveal", payload: { requestId: reveal, locator: hit.locator, highlight: true } });
          clearTimeout(timer);
          timer = setTimeout(onDeadline, 3000);
          return;
        }
        if (!ready || message.type !== "revealResult" || message.payload.requestId !== reveal) return;
        // agent_cite 同时携带 quote 和 progress；按进度滚动成功不代表书页存在该引文。
        const { found, resolvedBy } = message.payload;
        if (!found || resolvedBy === "none" || (hit.requireQuote && resolvedBy !== "quote")) return onDeadline();
        if (!hit.finish(true)) {
          conn.close();
          clearTimeout(timer);
          failed(checking, true);
          return;
        }
        checking = undefined;
        registerConnection(id, conn);
        handleContentMessage(ready, { ...binding, located: true });
        clearTimeout(timer);
        timer = setTimeout(present, 3000);
      }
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
    connection.current = conn;
    if (!checking) registerConnection(id, conn);
    if (reconnect) {
      clearTimeout(timer);
      timer = setTimeout(checking ? onDeadline : () => reload(nav, slot), 200);
      conn.resume(reconnect);
    } else conn.navigate(url);
    return () => {
      if (presented && large && themed && positioned) previous.current = conn.resumeKey;
      clearTimeout(timer);
      cancelAnimationFrame(frame);
      iframe.removeEventListener("load", loaded);
      connection.current = null;
      unregisterConnection(id, conn);
    };
  }, [id, bookId, session, nav, url, connected, show, slot, discard, reload, candidate, failed]);

  useLayoutEffect(() => {
    const conn = connection.current;
    if (!active || !current || !conn) return;
    conn.stageHit = stage;
    return () => {
      conn.cancelHit();
      delete conn.stageHit;
    };
  }, [active, current, stage, nav]);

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
