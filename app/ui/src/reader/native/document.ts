import type { ContentToHost, HostToContent, PageLocator } from "../../../../bridge/protocol";
import type { ReaderChange, ReaderPage, ReaderState } from "../../../../ipc/mobile-reader";
import { requestId, type ContentConnection, type FrameBinding } from "../../bridge/connection";
import { parseContentMessage } from "../../bridge/validate";
import { invokeCommand } from "../../ipc/client";
import { documentQuery, documentUrl } from "../../lib/paths";
import { bindingCurrent, confirmDocument, registerConnection, unregisterConnection } from "../../state/actions";
import { handleContentMessage } from "../../state/contentHost";
import { useTabs, type Tab } from "../../state/tabs";
import { notify } from "../../state/ui";
import { useSettings } from "../../state/settings";
import { systemDark } from "../../app/appearance";
import i18n from "../../i18n";
import { currentTheme, pageVarsFor } from "../theme";

function background() {
  return pageVarsFor(useSettings.getState(), systemDark())["--ch-frame-paper"]!;
}

/** 默认页可能尚无 path。经既有会话解析实际条目，绝不向原生操作传内容地址。 */
export async function resolvePage(tab: Tab): Promise<ReaderPage> {
  if (!tab.docUrl || !tab.url) throw new Error();
  const target = await invokeCommand("resolve_page_target", { session: tab.session, href: tab.url });
  const { path, query } = target;
  if (!target.exists || (tab.path && tab.path !== path) || documentUrl(target.url) !== tab.docUrl ||
      documentQuery(tab.docUrl) !== query || confirmDocument(tab, path, query) !== tab.docUrl) throw new Error();
  const pending = tab.pendingReveal;
  if (pending && (pending.path !== path || pending.locator.path !== path)) throw new Error();
  const saved = tab.position?.book === tab.bookId && tab.position.path === path ? tab.position : null;
  const fragment = tab.fragment ?? (!tab.ready ? target.fragment : null);
  const locator = pending?.locator ?? saved ?? (fragment ? { path, fragment } : null);
  return {
    locator: { ...locator, path, book: tab.bookId }, query,
    theme: { ...currentTheme(tab.sessionZoom), requestId: requestId() }, background: background(),
    reveal: locator ? { requestId: requestId(), highlight: pending?.highlight ?? false } : null,
  };
}

type Ready = Extract<ContentToHost, { type: "ready" }>;
type Send = (change: ReaderChange) => void;

/** 每个加载一份连接。历史、查找、书签及导航继续通过原来的标签绑定。 */
export class NativeDocument implements ContentConnection {
  private ready: Ready | null = null;
  private readonly binding: FrameBinding;
  private readonly waiters = new Set<(position: PageLocator | null) => void>();
  private initial: "none" | "pending" | "found" | "not-found";
  private reveal: number | null = null;
  private applied = false;
  private shown = false;
  private timer: ReturnType<typeof setTimeout> | undefined;
  loading = false;
  isClosed = false;
  isReady = false;
  currentGeneration = 1;
  viewed = false;

  /** 注册到现有标签连接表，每份加载使用新的 connection 身份。 */
  constructor(
    readonly tab: Tab, readonly page: ReaderPage, readonly reload: boolean,
    private readonly post: Send, private readonly changed: () => void, private readonly fail: () => void,
  ) {
    this.initial = !reload && page.reveal ? "pending" : "none";
    this.binding = {
      tabId: tab.id, session: tab.session, bookId: tab.bookId, connection: this, generation: this.currentGeneration,
      native: { initialReveal: this.initial === "pending", reload },
    };
    registerConnection(tab.id, this);
    useTabs.getState().update(tab.id, {
      ready: false, selection: null, scroll: null, revealing: false, revealSettledAt: 0,
      ...(reload && { pendingReveal: null, position: null }),
    });
  }

  get canShow() {
    return !this.isClosed && this.isReady && this.applied && this.shown;
  }

  /** 隐藏预排版真正生效后才开始计算加载期限。 */
  delivered() {
    if (!this.loading && !this.timer) this.deadline(15_000);
  }

  private deadline(ms: number) {
    clearTimeout(this.timer);
    this.timer = ms ? setTimeout(this.fail, ms) : undefined;
  }

  invalidate() {
    this.close();
  }

  close() {
    if (this.isClosed) return;
    this.isClosed = true;
    this.isReady = false;
    this.currentGeneration++;
    this.deadline(0);
    for (const done of this.waiters) done(null);
  }

  detach() {
    unregisterConnection(this.tab.id, this);
  }

  requestPosition(timeoutMs = 150): Promise<PageLocator | null> {
    if (!this.send({ type: "requestPosition", payload: {} })) return Promise.resolve(null);
    return new Promise(resolve => {
      const done = (value: PageLocator | null) => {
        clearTimeout(timer);
        this.waiters.delete(done);
        resolve(value);
      };
      const timer = setTimeout(() => done(null), timeoutMs);
      this.waiters.add(done);
    });
  }

  send(message: HostToContent): boolean {
    if (!this.isReady || this.isClosed) return false;
    if (message.type === "theme") {
      const { css, remap } = message.payload;
      const paper = background();
      const previous = this.page.theme;
      // ready 钩子再次下发同一主题时，父页已持有它。重载沿用最后一次主题。
      if (previous.css === css && JSON.stringify(previous.remap) === JSON.stringify(remap) && this.page.background === paper) return true;
      this.page.theme = { css, remap, requestId: requestId() };
      this.page.background = paper;
      this.applied = false;
      this.deadline(5000);
      this.post({ kind: "theme", theme: this.page.theme, background: paper });
      this.changed();
    } else {
      if (message.type === "reveal") this.reveal = message.payload.requestId;
      this.post({ kind: "content", message });
    }
    return true;
  }

  state(state: ReaderState) {
    if (state.phase === "loading") {
      if (this.loading) return this.fail();
      this.loading = true;
      this.deadline(15_000);
    } else if (state.phase === "ready") {
      if (!this.ready || this.isReady || state.match !== !this.reload) return this.fail();
      this.isReady = true;
      this.deadline(5000);
      if (this.reload) this.post({ kind: "confirm" });
      handleContentMessage(this.ready, this.binding);
    } else {
      const expected = this.initial === "pending" ? "timeout" : this.initial;
      if (!this.isReady || this.shown || state.via !== (this.reload ? "confirm" : "target") ||
          state.reveal !== expected || (state.phase === "degraded") !== (expected === "timeout" || expected === "not-found")) return this.fail();
      this.shown = true;
      if (this.applied) this.deadline(0);
      if (state.phase === "degraded") {
        if (expected === "timeout") useTabs.getState().update(this.tab.id, { revealing: false });
        notify(i18n.t("nativeReader.degraded"), "info");
      }
      this.changed();
    }
  }

  content(raw: unknown, interactive: boolean) {
    const tab = bindingCurrent(this.binding);
    if (!tab) return;
    const message = parseContentMessage(raw);
    if (!message) {
      if (raw && typeof raw === "object" && "type" in raw && raw.type === "ready") this.fail();
      return;
    }
    const path = this.page.locator.path;
    if (message.type === "ready") {
      const p = message.payload;
      if (!this.loading || this.ready || p.path !== path || p.query !== this.page.query ||
          confirmDocument(tab, p.path, p.query) !== tab.docUrl) return this.fail();
      this.ready = message;
      return;
    }
    if (!this.isReady || tab.path !== path || tab.docUrl !== this.tab.docUrl) return;
    switch (message.type) {
      case "themeApplied":
        if (message.payload.requestId !== this.page.theme.requestId || this.applied) return;
        this.applied = true;
        this.deadline(this.shown ? 0 : 4000);
        this.changed();
        break;
      case "revealResult":
        if (this.initial === "pending" && !this.shown && message.payload.requestId === this.page.reveal?.requestId) {
          this.initial = message.payload.found ? "found" : "not-found";
        } else if (message.payload.requestId === this.reveal) this.reveal = null;
        else return;
        break;
      case "position":
        if (message.payload.locator.path !== path || (this.initial === "pending" && !this.shown)) return;
        for (const done of this.waiters) done(message.payload.locator);
        break;
      case "selection":
        if (message.payload.locator && message.payload.locator.path !== path) return;
        break;
      case "navigate": case "key": case "swipe":
        if (!interactive) return;
        break;
    }
    handleContentMessage(message, this.binding);
  }
}
