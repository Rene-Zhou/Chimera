import type { ReaderChange, ReaderId, ReaderLayout, ReaderPage, ReaderUnload } from "../../../../ipc/mobile-reader";
import { parsePageLocator } from "../../bridge/validate";
import { errorCode, invokeCommand } from "../../ipc/client";
import { recordPosition, setReaderRelease } from "../../state/actions";
import { savedLocator } from "../../state/credentials";
import { flushRecent } from "../../state/recent";
import { flushSettings } from "../../state/settings";
import { activeTab, isPreviewTab, tabById, useTabs, type Tab } from "../../state/tabs";
import { flushTocExpansion } from "../../state/toc";
import { flushPositions, rememberPosition, updateFirstReadPosition } from "../positions";
import { canSaveTabs, saveTabsNow } from "../restore";
import { hostLifecycle, nativeReader, surfaceShowing, useReadingSurface } from "../surface";
import { NativeDocument, resolvePage } from "./document";
import { measure, viewport } from "./layout";
import { COMMAND_LIMIT, startPolling, type ViewEvent } from "./poll";

const surface = useReadingSurface.getState;

/** 布局应答期限，与单条宿主命令的等待期限一致。见 `COMMAND_LIMIT`。 */
const LAYOUT_LIMIT = COMMAND_LIMIT;

/** 宿主注销回执的等待期限。超过即视为失联，进入 stalled。 */
const REMOVAL_LIMIT = 1200;

/** `bounded` 期满时的拒绝值。宿主自身返回的错误不会是同一对象。 */
const EXPIRED: { readonly code: "content_unavailable" } = Object.freeze({ code: "content_unavailable" });

/**
 * 宿主也有独立期限。IPC 本身没有结算时，不能把串行队列一直挂起。
 * 期满后宿主仍可能结算：迟到的结果交给 `late`，迟到的拒绝交给 `refused`，二者都不再影响返回值。
 */
function bounded<T>(task: Promise<T>, ms: number, late?: (result: T) => void, refused?: (error: unknown) => void): Promise<T> {
  return new Promise((resolve, reject) => {
    let expired = false;
    const timer = setTimeout(() => {
      expired = true;
      reject(EXPIRED);
    }, ms);
    task.then(value => {
      clearTimeout(timer);
      if (expired) late?.(value);
      else resolve(value);
    }, (error: unknown) => {
      clearTimeout(timer);
      if (expired) refused?.(error);
      else reject(error);
    });
  });
}

function samePage(a: Tab, b: Tab | null) {
  return b?.id === a.id && b.session === a.session && b.bookId === a.bookId && b.nav === a.nav && b.docUrl === a.docUrl;
}

function sameId(a: ReaderId, b: ReaderId) {
  return a.bind === b.bind && a.doc === b.doc && a.load === b.load;
}

function desired(): Tab | null {
  const s = surface(), tab = activeTab();
  return s.visible && s.tabId === tab?.id && tab.kind === "page" && !tab.closing && !tab.error ? tab : null;
}

function pending() {
  if (surface().presentation === "shown") useReadingSurface.setState({ presentation: "pending" });
}

function markFailed(tab: Tab) {
  if (samePage(tab, tabById(tab.id))) {
    useTabs.getState().update(tab.id, { ready: false, error: { kind: "open", code: "native" } });
  }
}

interface View {
  id: ReaderId;
  /** 绑定交给宿主时的挂载代次。同一绑定的换页、重载沿用。 */
  epoch: number;
  seq: number;
  received: number;
  doc: NativeDocument;
  changes: ReaderChange[];
  layout: { seq: number; key: string; visible: boolean } | null;
  deadline?: ReturnType<typeof setTimeout> | undefined;
  dispose?: boolean;
}

/**
 * 宿主可能仍持有、尚未确认移除的绑定：注销中的视图、挂载在途时切页得到的新绑定，
 * 以及期限内未应答的挂载。确认前宿主仍被占用，禁止任何新挂载。
 */
interface Removal {
  /** 用于注销的当前身份。挂载未应答时为 null，迟到的绑定到达后立即注销。 */
  id: ReaderId | null;
  tab: Tab;
  /** 绑定交给宿主时的挂载代次，用于隔离旧轮询的失联。 */
  epoch: number;
  /**
   * 已派发的注销被同绑定的新加载（同文档重载，或超时后仍生效的换页）抢先。
   * 等紧邻的 loading 或迟到的换页回执后以新身份重试，期间有期限。
   */
  stale: boolean;
  timer?: ReturnType<typeof setTimeout> | undefined;
  /** 未能确认移除（对应阅读容器的 stalled）。值表示错误是否由此标记，确认后应撤销。 */
  stalled?: { marked: boolean };
}

/** 一个 main 只有一个视图。操作串行，事件可在命令返回之前到达。 */
class ReaderWindow {
  private view: View | null = null;
  /** 与 view 互斥。存在时 step 不发起任何挂载。 */
  private removal: Removal | null = null;
  private running: Promise<void> | null = null;
  private dirty = false;
  private stopped = false;
  private focused = true;
  private frame = 0;
  private mounting: Tab | null = null;
  /** 最近一次提交给宿主的挂载代次。轮询发起时读取，用于隔离旧轮询的失联。 */
  private epoch = 0;
  /** 在途挂载的代次。尚未提交 reader_mount 时为 Infinity：此前发起的轮询无从牵连它。 */
  private mountEpoch = Infinity;

  private layout(view: View): ReaderLayout | null {
    if (!this.focused || document.hidden || !samePage(view.doc.tab, desired())) return null;
    return measure(surface(), viewport(), view.doc.canShow);
  }

  // 普通测量每帧合并。意图改变即撤销可见资格，失焦和遮挡不等下一帧。
  readonly measure = () => {
    const v = this.view;
    if (!v || this.stopped) return;
    const layout = this.layout(v);
    if (v.layout?.key === JSON.stringify(layout)) return;
    pending();
    v.layout = null;
    if (!layout) this.request();
    else if (!this.frame) this.frame = requestAnimationFrame(() => {
      this.frame = 0;
      this.request();
    });
  };

  readonly visibility = () => this.measure();
  readonly blur = () => { this.focused = false; this.measure(); };
  readonly focus = () => { this.focused = true; this.measure(); };

  readonly request = () => {
    if (this.stopped) return;
    if (this.view && !samePage(this.view.doc.tab, desired())) pending();
    this.dirty = true;
    if (!this.running) {
      this.running = Promise.resolve().then(async () => {
        while (this.dirty && !this.stopped) {
          this.dirty = false;
          await this.step();
        }
      }).finally(() => {
        this.running = null;
        if (this.dirty && !this.stopped) this.request();
      });
    }
  };

  // close_session 可能来自关闭标签、跨书替换或书库撤销。等待当前串行操作收尾。
  readonly release = async (session: string) => {
    if (this.view?.doc.tab.session !== session && this.mounting?.session !== session &&
        this.removal?.tab.session !== session) return;
    this.request();
    await this.running;
  };

  private attach(id: ReaderId, tab: Tab, page: ReaderPage, previous: View | null, reload = false, epoch = previous?.epoch ?? this.epoch) {
    clearTimeout(previous?.deadline);
    const doc = new NativeDocument(tab, page, reload, change => {
      if (this.view !== v || v.doc !== doc) return;
      if (v.changes.length >= 128) return this.fail(v);
      v.changes.push(change);
      this.request();
    }, this.measure, () => this.fail(v));
    const v: View = {
      id, epoch, doc, seq: previous?.seq ?? 0, received: previous?.received ?? 0,
      layout: null, changes: [],
    };
    this.view = v;
    this.measure();
    return v;
  }

  private async open(tab: Tab, v: View | null) {
    this.mounting = tab;
    // 换页沿用已有绑定，原轮询的失联同样波及它。新挂载在提交前不受任何轮询牵连。
    this.mountEpoch = v ? v.epoch : Infinity;
    try {
      const page = await bounded(resolvePage(tab), 10_000);
      if (this.stopped || !samePage(tab, desired()) || this.view !== v) return;
      let id: ReaderId;
      if (v) {
        const before = v.id;
        id = await this.update(v, { kind: "load", page });
        if (this.stopped || this.view !== v || before !== v.id) return;
        if (id.bind !== before.bind || id.doc !== before.doc + 1 || id.load !== 1) throw new Error();
        v.id = id;
        v.doc.detach();
      } else {
        const epoch = this.mountEpoch = ++this.epoch;
        const mount = invokeCommand("reader_mount", { request: { session: tab.session, page } });
        id = await bounded(mount, 10_500).catch((e: unknown) => {
          // 期限内未应答不表示宿主没有挂上。结算前占用宿主，迟到的绑定只用于注销。
          if (e === EXPIRED && !this.stopped) this.occupy(tab, epoch, mount);
          throw e;
        });
        if (this.stopped) return;
        if (!/^[A-Za-z0-9_-]{43}$/.test(id.bind) || id.doc !== 1 || id.load !== 1) throw new Error();
      }
      if (!samePage(tab, desired())) {
        // 挂载在途时已切页或切书。新身份只用于注销，不能注册到复用该标签的另一会话。
        if (v) {
          clearTimeout(v.deadline);
          this.view = null;
        }
        await this.discard({ id, tab, epoch: this.mountEpoch, stale: false });
        return;
      }
      useReadingSurface.setState({ presentation: "hidden" });
      this.attach(id, tab, page, v, false, this.mountEpoch);
    } catch {
      if (!this.stopped) {
        markFailed(tab);
        if (v && this.view === v) this.request();
      }
    } finally {
      this.mounting = null;
      this.mountEpoch = Infinity;
    }
  }

  private update(v: View, change: ReaderChange) {
    const update = invokeCommand("reader_update", { request: { current: v.id, seq: ++v.seq, change } });
    return bounded(update, COMMAND_LIMIT, id => {
      // 仅换页会推进 doc。已超时的预留若迟到，只能以新身份清理。
      if (this.stopped || change.kind !== "load") return;
      // 换页超时后视图已转入注销：旧身份会被宿主拒绝，以迟到的新 doc 收尾。
      const r = this.removal, old = r?.id;
      if (r && old && id.bind === old.bind) {
        if (id.doc > old.doc || (id.doc === old.doc && id.load > old.load)) this.advance(r, id);
        return;
      }
      if (this.view !== v || id.bind !== v.id.bind || id.doc !== v.id.doc + 1) return;
      v.id = id;
      v.dispose = true;
      this.request();
    });
  }

  private async step() {
    if (this.removal) return;
    const tab = desired(), v = this.view;
    if (!v) {
      if (tab) await this.open(tab, null);
      return;
    }
    if (!tab || v.dispose || (v.doc.isClosed && samePage(v.doc.tab, tab)) || v.doc.tab.session !== tab.session || v.doc.tab.id !== tab.id || v.seq >= 0x7fff_fffe ||
        (!samePage(v.doc.tab, tab) && !v.doc.loading)) {
      return this.unmount(v);
    }
    if (!samePage(v.doc.tab, tab)) return this.open(tab, v);

    const layout = this.layout(v);
    const key = JSON.stringify(layout);
    // 保证隐藏优先。同一加载的 confirm、theme、content 按产生顺序交付。
    let change: ReaderChange | undefined;
    if (v.layout?.key !== key && (!layout || (!this.frame && !v.changes.length))) {
      const visible = layout?.visible ?? false;
      v.layout = { seq: v.seq + 1, key, visible };
      if (visible || surface().presentation !== "hidden") useReadingSurface.setState({ presentation: "pending" });
      v.deadline ??= setTimeout(() => this.fail(v), LAYOUT_LIMIT);
      change = { kind: "layout", layout };
    } else change = v.changes.shift();
    if (!change) return;
    const before = v.id;
    try {
      const accepted = await this.update(v, change);
      if (this.view === v && v.id === before && !sameId(before, accepted)) this.fail(v);
    } catch {
      if (this.view === v && v.id === before) this.fail(v);
    }
    this.request();
  }

  private fail(v: View) {
    if (this.stopped || this.view !== v) return;
    pending();
    v.doc.close();
    markFailed(v.doc.tab);
    this.request();
  }

  /** 轮询发起时的代次。 */
  readonly current = () => this.epoch;

  /**
   * 轮询失联只作用于发起时已交给宿主的视图和挂载。用户重试或切页后才提交的挂载，
   * 不能因旧轮询的超时或迟到失败被标记为失败。
   */
  readonly lost = (epoch: number) => {
    const v = this.view;
    if (v && v.epoch <= epoch) this.fail(v);
    if (this.mounting && this.mountEpoch <= epoch) markFailed(this.mounting);
    // 等待 loading 的注销已无法按期收到它。立即提供重新加载入口，仍等真实移除确认。
    const r = this.removal;
    if (r?.stale && r.epoch <= epoch) this.stall(r);
  };

  /** 活动视图被宿主关闭（closed）。 */
  private removed(v: View) {
    if (this.view !== v) return;
    clearTimeout(v.deadline);
    v.doc.detach();
    this.view = null;
    useReadingSurface.setState({ presentation: "hidden" });
    this.request();
  }

  private async unmount(v: View) {
    pending();
    clearTimeout(v.deadline);
    const doc = v.doc, tab = doc.tab;
    const capture = doc.viewed && doc.isReady;
    doc.detach();
    this.view = null;
    const r: Removal = { id: v.id, tab, epoch: v.epoch, stale: false };
    const result = await this.discard(r, capture);
    if (result && !this.stopped) this.captured(tab, result);
  }

  /** 登记待移除绑定并注销。 */
  private discard(r: Removal, capture = false) {
    clearTimeout(this.removal?.timer);
    this.removal = r;
    return this.sweep(r, capture);
  }

  /** 挂载未在期限内应答：占用宿主直到它结算，迟到的绑定立即注销。 */
  private occupy(tab: Tab, epoch: number, mount: Promise<ReaderId>) {
    const r: Removal = { id: null, tab, epoch, stale: false };
    clearTimeout(this.removal?.timer);
    this.removal = r;
    this.stall(r);
    mount.then(id => {
      if (this.stopped || this.removal !== r) return;
      r.id = id;
      void this.sweep(r);
    }, () => this.settle(r));
  }

  /**
   * 以当前身份注销。返回本次身份下宿主确认的结果；未确认或身份已变时返回 null。
   * 宿主超时并不表示真正移除：确认前仍禁止重新挂载，只能等迟到回执或 closed 解除占用，
   * 期间由阅读容器提供重新加载主界面的入口。
   */
  private async sweep(r: Removal, capture = false): Promise<ReaderUnload | null> {
    const current = r.id;
    if (!current) return null;
    try {
      const unloading = invokeCommand("reader_unmount", { request: { current, capture } });
      // 期满后已进入 stalled。迟到的 session_closed 同样要处理，否则占用无从解除。
      const result = await bounded(unloading, REMOVAL_LIMIT, () => this.settle(r), e => void this.refused(r, current, e));
      if (this.stopped || this.removal !== r) return null;
      this.settle(r);
      return capture && r.id === current ? result : null;
    } catch (e) {
      return this.refused(r, current, e);
    }
  }

  /** 以 `current` 派发的注销被拒或期满。 */
  private async refused(r: Removal, current: ReaderId, e: unknown): Promise<null> {
    if (this.stopped || this.removal !== r) return null;
    if (errorCode(e) !== "session_closed") this.stall(r);
    // 同绑定的新加载（重载或换页）先行，旧身份不能撤销它。已得知新身份则立即重试，
    // 否则等紧邻的 loading 或迟到的换页回执。
    else if (r.id !== current) await this.sweep(r);
    else {
      r.stale = true;
      clearTimeout(r.timer);
      // 已处于 stalled 时保持，新身份到达后仍自动重试。
      if (!r.stalled) r.timer = setTimeout(() => this.stall(r), COMMAND_LIMIT);
    }
    return null;
  }

  /** 待移除绑定得知更新的身份。已派发的注销因旧身份被拒时，立即以新身份重试。 */
  private advance(r: Removal, id: ReaderId) {
    r.id = id;
    if (!r.stale) return;
    r.stale = false;
    clearTimeout(r.timer);
    void this.sweep(r);
  }

  /** 未能确认移除。保持占用，展示重新加载入口。 */
  private stall(r: Removal) {
    if (this.stopped || this.removal !== r) return;
    r.stalled ??= { marked: !tabById(r.tab.id)?.error };
    markFailed(r.tab);
    useReadingSurface.setState({ stalled: true });
  }

  /** 宿主确认移除（注销回执或 closed）。解除占用；仅由失联标记的错误随之撤销，原页面自动重新挂载。 */
  private settle(r: Removal) {
    if (this.removal !== r) return;
    clearTimeout(r.timer);
    this.removal = null;
    useReadingSurface.setState(this.view ? { stalled: false } : { presentation: "hidden", stalled: false });
    const tab = r.stalled?.marked ? tabById(r.tab.id) : null;
    if (tab && samePage(r.tab, tab) && tab.error?.code === "native") useTabs.getState().update(tab.id, { error: null });
    this.request();
  }

  /** 待移除绑定只关心 closed，以及紧邻的同文档重载或换页超时后新 doc 的 loading。 */
  private removalEvent(r: Removal, id: ReaderId, event: ViewEvent) {
    if (event.kind === "closed") return this.settle(r);
    if (event.kind !== "state" || event.state.phase !== "loading") return;
    const next = event.current;
    if (next.doc > id.doc || (next.doc === id.doc && next.load === id.load + 1)) this.advance(r, next);
  }

  private captured(tab: Tab, result: ReaderUnload) {
    const current = tabById(tab.id);
    const locator = result.position === "captured" && parsePageLocator(result.locator);
    if (!current || !samePage(tab, current) || !locator || current.path !== locator.path || !current.ready) return;
    recordPosition(tab.id, locator);
    const full = savedLocator({ ...locator, book: tab.bookId });
    if (!full) return;
    if (isPreviewTab(current)) return updateFirstReadPosition(tab.session, full);
    rememberPosition(full);
    void flushPositions();
    saveTabsNow();
  }

  readonly event = (event: ViewEvent) => {
    const r = this.removal;
    if (r?.id && event.current.bind === r.id.bind) return this.removalEvent(r, r.id, event);
    let v = this.view;
    if (!v || event.current.bind !== v.id.bind) return;
    if (event.kind === "closed") {
      // 绑定终止即整个原生视图已销毁。宿主可能清空队列后直接以更新的 doc 或 load 发送 closed。
      markFailed(v.doc.tab);
      this.removed(v);
      return;
    }
    if (event.current.doc !== v.id.doc) return;
    if (!Number.isInteger(event.seq) || event.seq <= 0 || event.seq > 0x7fff_ffff) return;
    if (event.kind === "layout") {
      const layout = v.layout;
      if (!sameId(event.current, v.id) || !layout || event.seq !== layout.seq ||
          layout.key !== JSON.stringify(this.layout(v))) return;
      if (layout.visible !== event.visible) return this.fail(v);
      if (!v.deadline) return;
      clearTimeout(v.deadline);
      v.deadline = undefined;
      if (layout.key !== "null") v.doc.delivered();
      if (layout.visible) {
        v.doc.viewed = true;
        useReadingSurface.setState({ presentation: "shown" });
        v.doc.send({ type: "requestPosition", payload: {} });
      } else useReadingSurface.setState({ presentation: "hidden" });
      return;
    }
    if (event.seq <= v.received || event.current.load < v.id.load) return;
    if (event.current.load !== v.id.load) {
      if (event.kind !== "state" || event.state.phase !== "loading" || !v.doc.loading ||
          event.current.load !== v.id.load + 1) return this.fail(v);
      pending();
      v.id = event.current;
      const { tab, page } = v.doc;
      v.doc.detach();
      if (!samePage(tab, desired())) return this.request();
      v = this.attach(v.id, tab, page, v, true);
    }
    if (v.doc.isClosed || !samePage(v.doc.tab, desired())) return;
    v.received = event.seq;
    if (event.kind === "state") v.doc.state(event.state);
    else v.doc.content(event.message, surfaceShowing(surface()));
  };

  readonly save = async () => {
    const v = this.view;
    if (v?.doc.viewed && v.doc.isReady && samePage(v.doc.tab, desired())) {
      const doc = v.doc;
      const pos = await doc.requestPosition(200);
      const tab = tabById(doc.tab.id);
      if (pos && tab && !doc.isClosed && samePage(doc.tab, tab)) {
        const full = savedLocator({ ...pos, book: tab.bookId });
        if (full && isPreviewTab(tab)) updateFirstReadPosition(tab.session, full);
        else if (full) rememberPosition(full);
      }
    }
    if (this.stopped) return false;
    if (this.removal) await this.running;
    const saved = await flushPositions();
    if (this.stopped || !canSaveTabs()) return false;
    saveTabsNow();
    flushRecent();
    flushTocExpansion();
    return await flushSettings() && saved && !this.removal;
  };

  stop() {
    this.stopped = true;
    cancelAnimationFrame(this.frame);
    clearTimeout(this.view?.deadline);
    clearTimeout(this.removal?.timer);
    this.view?.doc.detach();
    this.view = null;
    this.removal = null;
  }
}

/** 主窗口挂载时启动一次，书库、搜索和卸载期间继续接收系统事件。 */
export function installNativeReader() {
  if (!nativeReader) return;
  const reader = new ReaderWindow();
  setReaderRelease(reader.release);
  const offPoll = startPolling({
    event: reader.event, epoch: reader.current, lost: reader.lost, save: reader.save,
    back: () => !window.dispatchEvent(new Event("chimera-back", { cancelable: true })),
  });
  const offSurface = useReadingSurface.subscribe((s, prev) => {
    if (s.tabId !== prev.tabId || s.visible !== prev.visible) reader.request();
    if (s.rect !== prev.rect || s.occluders !== prev.occluders || s.overlays !== prev.overlays || s.shell !== prev.shell) reader.measure();
  });
  const offTabs = useTabs.subscribe((s, prev) => {
    const tab = activeTab();
    const before = prev.tabs.find(t => t.id === prev.activeId);
    if (s.activeId !== prev.activeId || tab?.session !== before?.session || tab?.nav !== before?.nav ||
        tab?.closing !== before?.closing || tab?.error !== before?.error) reader.request();
  });
  document.addEventListener("visibilitychange", reader.visibility);
  // 平台在失活时同步隐藏并取消输入。点正文会使主 WebView 自身失焦，
  // 不能据此取消刚刚交给同级 WebView 的触摸序列。
  if (!hostLifecycle) window.addEventListener("blur", reader.blur);
  window.addEventListener("focus", reader.focus);
  window.visualViewport?.addEventListener("scroll", reader.measure);
  window.visualViewport?.addEventListener("resize", reader.measure);
  reader.request();
  const stop = () => {
    offPoll();
    offSurface();
    offTabs();
    setReaderRelease(null);
    document.removeEventListener("visibilitychange", reader.visibility);
    window.removeEventListener("blur", reader.blur);
    window.removeEventListener("focus", reader.focus);
    window.visualViewport?.removeEventListener("scroll", reader.measure);
    window.visualViewport?.removeEventListener("resize", reader.measure);
    window.removeEventListener("pagehide", hide);
    reader.stop();
  };
  const hide = (e: PageTransitionEvent) => { if (!e.persisted) stop(); };
  window.addEventListener("pagehide", hide);
  return stop;
}
