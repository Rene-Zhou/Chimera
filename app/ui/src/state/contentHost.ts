/**
 * 主界面处理内容消息（protocol.ts “主界面的授权规则”逐条实现处）。
 *
 * 入口 {@link handleContentMessage} 收到的消息已经过 validate.ts 的结构校验。这里先核对绑定
 * （标签仍存在、会话未变、加载代次是当前代次），再按类型处理：
 * - ready：更新标签标题与规范化路径，执行待定的 reveal（C10），通知 WP2.5；
 * - navigate：限流后经 navigation.ts 分类，只执行六条规则允许的动作；
 * - key：白名单映射；position / selection / scroll：只更新当前标签状态（限流）；
 * - 内容消息永远不会触发：打开文件、访问设置或钥匙串、调用 AI、发起网络请求（外链只交给 Rust 确认流程）。
 */
import type { ContentToHost } from "../../../bridge/protocol";
import type { FrameBinding } from "../bridge/connection";
import { contentShortcut } from "../bridge/keys";
import { classifyNavigate } from "../bridge/navigation";
import { errorCode, invokeCommand, type OpenedBook } from "../ipc/client";
import { isMac } from "../lib/platform";
import { documentQuery, fileName } from "../lib/paths";
import { tocNodeFor } from "../reader/tocSync";
import { sendTheme } from "../reader/theme";
import { stepZoom, ZOOM_DEFAULT } from "../reader/zoom";
import { useSettings } from "./settings";
import i18n from "../i18n";
import { adoptOpened, bindingCurrent, capturePositionOf, closeSession, confirmDocument, forgetRecordedPosition, isActiveTab, loadIndex, newHomeTab, openExternal, openPage, recordPosition, revealInTab, sessionOf } from "./actions";
import { bookData, tocModel } from "./books";
import { savedLocator } from "./credentials";
import { limitsFor, takeNavigate, takeSensitive } from "./limits";
import { libraryFile, useLibrary, withBookOperation } from "./library";
import { callHooks } from "./readerHooks";
import { runShortcut } from "./shortcuts";
import { tabById, useTabs, type Tab } from "./tabs";
import { notify, useUi, type KlinkChoice } from "./ui";

/** 规范化页面标题：去掉控制字符，合并空白。 */
export function cleanTitle(title: string): string {
  // eslint-disable-next-line no-control-regex
  return title.replace(/[\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim();
}

let crossBookBusy = false;

/** 外壳接管跨书结果（手机外壳：保留来源会话、位置与历史，以独立标签打开目标书）。返回 true 表示已处理。 */
export type CrossBookHandler = (
  opened: OpenedBook,
  current: Tab,
  opts: { newTab: boolean; binding: FrameBinding },
) => boolean;

let crossBookHandler: CrossBookHandler | null = null;
let crossBookGuard: (() => () => boolean) | null = null;

/** 登记或撤销外壳的跨书处理与发起期代次校验。宽屏外壳不登记，沿用原标签替换/新标签规则。 */
export function setCrossBookHandler(fn: CrossBookHandler | null, guard: (() => () => boolean) | null = null) {
  crossBookHandler = fn;
  crossBookGuard = fn ? guard : null;
}

/** 后台标签（非当前激活标签）不得发起新标签和弹窗类动作（外链确认、klink 列表）。 */
function isActive(tab: Tab): boolean {
  return useTabs.getState().activeId === tab.id;
}

export function handleContentMessage(message: ContentToHost, binding: FrameBinding, now = performance.now()) {
  const tab = bindingCurrent(binding);
  if (!tab) return;
  const lim = limitsFor(tab.id);
  switch (message.type) {
    case "ready": {
      const model = tocModel(tab.bookId);
      const path = message.payload.path;
      // 书中没有这样的路径，只可能是书页脚本伪造。不接受，也就不会写入最近页面和标签快照。
      if (!savedLocator({ book: tab.bookId, path })) return;
      const docUrl = confirmDocument(tab, path, message.payload.query);
      const node = model ? tocNodeFor(model, path, null, documentQuery(docUrl)) : null;
      const title = cleanTitle(message.payload.title) || (node !== null && model ? model.nodes[node]!.title : "") || fileName(path);
      // 脚本可能在握手前改了查询串。旧文档的锚点和待定定位都不属于新版本。
      const sameDocument = docUrl !== null && docUrl === tab.docUrl;
      const pending = sameDocument && !binding.native ? tab.pendingReveal : null;
      // 每次 ready 都是一次新的文档加载（含同路径重载、只改查询参数、书页自己导航）：
      // 上一个文档的位置、选区与滚动状态一律清空，位置去重记录失效。
      forgetRecordedPosition(tab.id);
      useTabs.getState().update(tab.id, {
        ready: true,
        path,
        title,
        docUrl,
        // 书页自己导航后不再沿用导航目标的锚点。
        ...(sameDocument ? {} : { fragment: null }),
        headings: message.payload.headings,
        error: null,
        pendingReveal: null,
        revealing: binding.native?.initialReveal ?? false,
        revealSettledAt: 0,
        position: null,
        selection: null,
        scroll: null,
      });
      const revealed = binding.native
        ? binding.native.initialReveal || binding.native.reload
        : binding.located || (pending?.path === path && revealInTab(tab.id, { ...pending.locator, path }, pending.highlight) !== null);
      const updated = tabById(tab.id);
      if (updated) callHooks("onReady", updated, message.payload, revealed);
      return;
    }
    case "navigate": {
      if (!takeNavigate(tab.id, now)) return;
      const s = sessionOf(tab);
      if (!s) return;
      const decision = classifyNavigate(message.payload.href, s.contentBase);
      const newTab = message.payload.newTab;
      switch (decision.kind) {
        case "page":
          if (newTab && (!isActive(tab) || !takeSensitive(tab.id, now))) return;
          void openPage(tab.id, { href: decision.href, newTab, binding });
          return;
        case "open-book":
          if ((newTab && !isActive(tab)) || !takeSensitive(tab.id, now) || crossBookBusy) return;
          crossBookBusy = true;
          void crossBook(tab, decision.href, newTab, binding).finally(() => {
            crossBookBusy = false;
          });
          return;
        case "klink":
          if (!isActive(tab) || !takeSensitive(tab.id, now)) return;
          void showKlink(tab, decision.type, decision.keywords, binding);
          return;
        case "external":
          if (!isActive(tab) || !takeSensitive(tab.id, now)) return;
          void openExternal(tab.session, decision.url, binding);
          return;
        case "reject":
          return;
      }
      return;
    }
    case "position":
      if (!lim.state.take(now)) return;
      // 隐藏后台标签（hidden / display:none）尺寸归零会触发 scrollTop=0 回报，不得覆盖已记录的阅读位置。
      if (!isActive(tab) && tab.position !== null) return;
      recordPosition(tab.id, message.payload.locator);
      return;
    case "selection":
      if (!lim.state.take(now)) return;
      useTabs.getState().update(tab.id, {
        selection: { text: message.payload.text, locator: message.payload.locator ? { ...message.payload.locator, book: tab.bookId } : null },
      });
      return;
    case "scroll":
      if (!isActive(tab) || !lim.state.take(now)) return;
      useTabs.getState().update(tab.id, { scroll: message.payload });
      return;
    case "key": {
      if (!lim.state.take(now)) return;
      const action = contentShortcut(message.payload, isMac());
      if (!action || !isActive(tab)) return;
      // 书页转发的“新建标签”与书页请求的新标签共用敏感预算（标签级 + 窗口级），并带上来源绑定。
      if (action === "tab.new") {
        if (!takeSensitive(tab.id, now)) return;
        void newHomeTab(tab.id, binding);
        return;
      }
      // 书页能自行构造 key 消息。缩放只影响发出请求的会话，不转交全局设置动作。
      if (action === "zoom.in" || action === "zoom.out" || action === "zoom.reset") {
        if (!tab.ready) return;
        const current = tab.sessionZoom ?? useSettings.getState().zoom;
        const sessionZoom = action === "zoom.reset" ? ZOOM_DEFAULT : stepZoom(current, action === "zoom.in" ? 1 : -1);
        if (sessionZoom !== current) {
          useTabs.getState().update(tab.id, { sessionZoom });
          sendTheme(tab.id);
        }
        return;
      }
      runShortcut(action);
      return;
    }
    case "swipe":
      if (!lim.swipe.take(now)) return;
      callHooks("onSwipe", tab, message.payload);
      return;
    case "findResult":
      callHooks("onFindResult", tab, message.payload);
      return;
    case "revealResult":
      // 预留 bridge 400ms position 节流窗口（theme/realign 触发的二次位置上报），避免定位落地后误隐藏手机工具栏。
      if (tab.revealing) useTabs.getState().update(tab.id, { revealing: false, revealSettledAt: now + 650 });
      callHooks("onRevealResult", tab, message.payload);
      return;
  }
}

/**
 * 跨书：只经 `resolve_open_book`。结果返回时重新核对完整绑定（标签、会话、BookId、加载代次、连接实例）：
 * 来源标签已关闭、已导航到别的页面或换了书时，结果一律丢弃，并关闭为它创建的目标会话。
 */
async function crossBook(tab: Tab, href: string, newTab: boolean, binding: FrameBinding) {
  const shellValid = crossBookGuard ? crossBookGuard() : () => true;
  return withBookOperation(undefined, "file", async (valid, finishWrite) => {
    if (!bindingCurrent(binding) || !shellValid()) return;
    let opened;
    try {
      opened = await invokeCommand("resolve_open_book", { session: tab.session, href });
    } catch (e) {
      finishWrite();
      if (errorCode(e) === "not_found" && bindingCurrent(binding)) await useLibrary.getState().refresh();
      if (bindingCurrent(binding)) notify(i18n.t(`errors.crossBook.${errorCode(e)}`, { defaultValue: i18n.t("errors.crossBook.default") }));
      return;
    }
    const { book, file, title } = opened.info;
    finishWrite({ book, file, title });
    if (valid()) void useLibrary.getState().refresh();
    let current = bindingCurrent(binding);
    if (valid() && current && !newTab) {
      // 在原标签换书：先采集原书的位置（F11），再核对一次绑定。
      await capturePositionOf(current);
      current = bindingCurrent(binding);
    }
    if (!current || !valid() || !shellValid() || libraryFile(book) !== file) {
      // 来源已失效、发起时的阅读代次已过期，或目标已移出/改址。释放从未交给任何标签的会话。
      void closeSession(opened.session);
      return;
    }
    if (crossBookHandler?.(opened, current, { newTab, binding })) return;
    // 请求发起后来源转到后台：新标签在后台打开，不抢占前台。
    if (newTab) adoptOpened(opened, { newTab: true, after: current.id, activate: isActiveTab(current.id) });
    else adoptOpened(opened, { newTab: false, replace: current });
  });
}

/**
 * HHCtrl ALink/KLink 降级链接：只在当前书中查询这些关键词，列出页面让用户选择。
 * - ALink：`alink_lookup`（关联主题数据）；书中没有受支持的 ALink 数据（`available: false`）或查询失败时，
 *   退化为在关键词索引中查询；
 * - KLink：在关键词索引（.hhk）中查询。
 * 列表保存来源绑定；查询完成与用户点击候选项时都重新核对，过期则丢弃。
 */
async function showKlink(tab: Tab, type: "alink" | "klink", keywords: string[], binding: FrameBinding) {
  let targets: KlinkChoice["targets"] | null = null;
  if (type === "alink") {
    try {
      const result = await invokeCommand("alink_lookup", { book: tab.bookId, keywords: keywords.slice(0, 32).map((k) => [...k].slice(0, 256).join("")) });
      if (result.available) targets = dedupeTargets(result.pages);
    } catch {
      targets = null;
    }
    if (!bindingCurrent(binding)) return;
  }
  if (targets === null) {
    await loadIndex(tab);
    if (!bindingCurrent(binding)) return;
    targets = indexTargets(tab.bookId, keywords);
  }
  if (!isActive(tab)) return;
  useUi.getState().set({ klink: { binding, type, keywords, targets } });
}

/** 候选项去重：按条目身份（路径原文、查询串与锚点）判断，不折叠大小写。 */
function dedupeTargets(pages: Readonly<KlinkChoice["targets"]>): KlinkChoice["targets"] {
  const seen = new Set<string>();
  const out: KlinkChoice["targets"] = [];
  for (const p of pages) {
    const key = JSON.stringify([p.path, p.query ?? null, p.fragment ?? ""]);
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(p);
    if (out.length >= 200) break;
  }
  return out;
}

/** 在关键词索引中查询（关键词大小写不敏感，目标按条目身份去重）。 */
function indexTargets(book: string, keywords: string[]): KlinkChoice["targets"] {
  const index = bookData(book).index;
  if (index.status !== "ready") return [];
  const wanted = new Set(keywords.map((k) => k.trim().toLowerCase()));
  const pages: KlinkChoice["targets"] = [];
  for (const node of index.value.nodes) {
    if (node.path && wanted.has(node.title.trim().toLowerCase())) pages.push({ title: node.title, path: node.path, ...(node.query != null && { query: node.query }), fragment: node.fragment });
  }
  return dedupeTargets(pages);
}

/** 用户在 klink 列表中选择候选项：绑定仍有效才在来源标签打开。 */
export function openKlinkTarget(target: { path: string; query?: string | null; fragment: string | null }) {
  const klink = useUi.getState().klink;
  useUi.getState().set({ klink: null });
  if (!klink || !bindingCurrent(klink.binding)) return;
  void openPage(klink.binding.tabId, { path: target.path, query: target.query ?? null, fragment: target.fragment, binding: klink.binding });
}

export { closeSession };
