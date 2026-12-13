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
import { createRateLimiter, RATE, type RateLimiter } from "../bridge/rateLimit";
import { errorCode, invokeCommand } from "../ipc/client";
import { isMac } from "../lib/platform";
import { fileName, pathKey } from "../lib/paths";
import { canonicalPath, nodeForPath } from "../lib/sitemap";
import i18n from "../i18n";
import { adoptOpened, connectionFor, loadIndex, openExternal, openPage, revealInTab, sessionOf } from "./actions";
import { bookData, tocModel } from "./books";
import { callHooks } from "./readerHooks";
import { runShortcut } from "./shortcuts";
import { tabById, useTabs, type Tab } from "./tabs";
import { notify, useUi } from "./ui";

interface Limits {
  navigate: RateLimiter;
  sensitive: RateLimiter;
  state: RateLimiter;
}

const limits = new Map<string, Limits>();

function limitsFor(tabId: string): Limits {
  let l = limits.get(tabId);
  if (!l) {
    l = {
      navigate: createRateLimiter(RATE.navigate.capacity, RATE.navigate.perSecond),
      sensitive: createRateLimiter(RATE.sensitive.capacity, RATE.sensitive.perSecond),
      state: createRateLimiter(RATE.state.capacity, RATE.state.perSecond),
    };
    limits.set(tabId, l);
  }
  return l;
}

/** 绑定仍然有效：标签存在、会话一致、是该 iframe 当前的加载代次。 */
function boundTab(binding: FrameBinding): Tab | null {
  const tab = tabById(binding.tabId);
  if (!tab || tab.kind !== "page" || tab.session !== binding.session || tab.bookId !== binding.bookId) return null;
  const conn = connectionFor(tab.id);
  if (!conn || conn.currentGeneration !== binding.generation) return null;
  return tab;
}

/** 规范化页面标题：去掉控制字符，合并空白。 */
export function cleanTitle(title: string): string {
  // eslint-disable-next-line no-control-regex
  return title.replace(/[\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim();
}

let crossBookBusy = false;

export function handleContentMessage(message: ContentToHost, binding: FrameBinding, now = performance.now()) {
  const tab = boundTab(binding);
  if (!tab) return;
  const lim = limitsFor(tab.id);
  switch (message.type) {
    case "ready": {
      const model = tocModel(tab.bookId);
      const path = canonicalPath(model, message.payload.path);
      const node = model ? nodeForPath(model, path) : null;
      const title = cleanTitle(message.payload.title) || (node !== null && model ? model.nodes[node]!.title : "") || fileName(path);
      const pending = tab.pendingReveal;
      useTabs.getState().update(tab.id, { ready: true, path, title, headings: message.payload.headings, error: null, pendingReveal: null });
      if (pending && pathKey(pending.path) === pathKey(path)) revealInTab(tab.id, { ...pending.locator, path }, pending.highlight);
      const updated = tabById(tab.id);
      if (updated) callHooks("onReady", updated, message.payload);
      return;
    }
    case "navigate": {
      if (!lim.navigate.take(now)) return;
      const s = sessionOf(tab);
      if (!s) return;
      const decision = classifyNavigate(message.payload.href, s.contentBase);
      const newTab = message.payload.newTab;
      switch (decision.kind) {
        case "page":
          if (newTab && !lim.sensitive.take(now)) return;
          void openPage(tab.id, { path: decision.path, fragment: decision.fragment, url: decision.url, newTab });
          return;
        case "open-book":
          if (!lim.sensitive.take(now) || crossBookBusy) return;
          crossBookBusy = true;
          invokeCommand("resolve_open_book", { session: tab.session, href: decision.href })
            .then((opened) => {
              const current = tabById(tab.id);
              if (!current || current.session !== tab.session) {
                // 来源标签已关闭或换书：在新标签打开（用户点击的结果不丢弃）。
                adoptOpened(opened, { newTab: true });
                return;
              }
              adoptOpened(opened, { newTab, replace: current });
            })
            .catch((e) => notify(i18n.t(`errors.crossBook.${errorCode(e)}`, { defaultValue: i18n.t("errors.crossBook.default") })))
            .finally(() => {
              crossBookBusy = false;
            });
          return;
        case "klink":
          if (!lim.sensitive.take(now)) return;
          void showKlink(tab, decision.type, decision.keywords);
          return;
        case "external":
          if (!lim.sensitive.take(now)) return;
          void openExternal(tab.session, decision.url);
          return;
        case "reject":
          return;
      }
      return;
    }
    case "position":
      if (!lim.state.take(now)) return;
      useTabs.getState().update(tab.id, { position: { ...message.payload.locator, book: tab.bookId } });
      callHooks("onPosition", tabById(tab.id)!);
      return;
    case "selection":
      if (!lim.state.take(now)) return;
      useTabs.getState().update(tab.id, {
        selection: { text: message.payload.text, locator: message.payload.locator ? { ...message.payload.locator, book: tab.bookId } : null },
      });
      return;
    case "scroll":
      if (!lim.state.take(now)) return;
      useTabs.getState().update(tab.id, { scroll: message.payload });
      return;
    case "key": {
      if (!lim.state.take(now)) return;
      const action = contentShortcut(message.payload, isMac());
      if (action && useTabs.getState().activeId === tab.id) runShortcut(action);
      return;
    }
    case "swipe":
      if (!lim.state.take(now)) return;
      callHooks("onSwipe", tab, message.payload);
      return;
    case "findResult":
      callHooks("onFindResult", tab, message.payload);
      return;
    case "revealResult":
      callHooks("onRevealResult", tab, message.payload);
      return;
  }
}

/**
 * HHCtrl ALink/KLink 降级链接：只在当前书的关键词索引中查询这些关键词，列出页面让用户选择。
 * 契约没有提供 ALink（关联主题）数据，ALink 也按关键词索引查询。
 */
async function showKlink(tab: Tab, type: "alink" | "klink", keywords: string[]) {
  await loadIndex(tab);
  const index = bookData(tab.bookId).index;
  const targets: { title: string; path: string; fragment: string | null }[] = [];
  if (index.status === "ready") {
    const wanted = new Set(keywords.map((k) => k.toLowerCase()));
    const seen = new Set<string>();
    for (const node of index.value.nodes) {
      if (!node.path || !wanted.has(node.title.trim().toLowerCase())) continue;
      const key = pathKey(node.path) + "#" + (node.fragment ?? "");
      if (seen.has(key)) continue;
      seen.add(key);
      targets.push({ title: node.title, path: node.path, fragment: node.fragment });
      if (targets.length >= 200) break;
    }
  }
  useUi.getState().set({ klink: { tabId: tab.id, type, keywords, targets } });
}
