/**
 * 开发用走查（不进入正式构建）：`VITE_CHIMERA_WALKTHROUGH=1 pnpm --filter @chimera/ui build` 后运行应用，
 * 在真实 WebView 中依次点击目录、搜索命中、书签、标签、索引并切换配色方案，把结果显示在右下角面板。
 * 只记录计数、路径是否一致与定位结果，不显示书的正文。日志同时写入设置键 `dev.walkthrough`
 * （运行时请把 CHIMERA_STATE_DIR 指向临时目录）。
 */
import { entryPath } from "../lib/paths";
import type { Locator } from "../../../bridge/protocol";
import { closeV1Import } from "../reader/v1Import";
import { openLocator } from "../state/openHit";
import { invokeCommand } from "../ipc/client";
import { registerReaderHooks } from "../state/readerHooks";
import { useBooks } from "../state/books";
import { useBookmarks } from "../state/bookmarks";
import { showLeft } from "../state/layout";
import { useSearch } from "../state/search";
import { flushSettings, useSettings } from "../state/settings";
import { useUi } from "../state/ui";
import { activeTab, useTabs } from "../state/tabs";
import { revealTocNode, useTocUi } from "../state/toc";
import { closeFind, findStep, openFind, setFindQuery, useFind } from "../reader/find";
import { goHistory } from "../reader";
import { flushPositions } from "../reader/positions";
import { peekHistory } from "../reader/history";
import { closeTab, connectionFor, openBookFile } from "../state/actions";
import { useLibrary } from "../state/library";
import { runShortcut } from "../state/shortcuts";

const lines: string[] = [];
let panel: HTMLPreElement | null = null;

function log(line: string) {
  lines.push(line);
  if (!panel) {
    panel = document.createElement("pre");
    Object.assign(panel.style, { position: "fixed", right: "8px", bottom: "30px", zIndex: "99", maxWidth: "460px", maxHeight: "60vh", overflow: "auto", margin: "0", padding: "8px 10px", font: "11px/1.45 ui-monospace, monospace", background: "var(--ch-bg-elevated)", color: "var(--ch-fg)", border: "1px solid var(--ch-border-strong)", borderRadius: "8px", whiteSpace: "pre-wrap" });
    panel.dataset.walkthrough = "1";
    document.body.append(panel);
  }
  panel.textContent = lines.join("\n");
  // 屏幕锁定时无法截图：同时写入设置库（仅开发走查，状态目录应指向临时目录）。
  void invokeCommand("settings_merge", { patch: { "dev.walkthrough": [...lines] } }).catch(() => {});
}

/** 让出一次事件循环。窗口被遮挡（例如屏幕锁定）时 WebKit 会大幅节流定时器，这里用一次 IPC 往返代替 setTimeout。 */
const tick = () => invokeCommand(window.chimeraMacWindow === "preferences" ? "settings_get" : "library_list").then(() => undefined, () => undefined);

/** 在真实 WebView 中限时等待走查条件，避开被遮挡时的定时器节流。 */
export async function until<T>(what: string, fn: () => T | null | undefined | false, ms = 20_000): Promise<T> {
  const t0 = performance.now();
  for (;;) {
    const v = fn();
    if (v) return v;
    if (performance.now() - t0 > ms) throw new Error("timeout: " + what);
    await tick();
  }
}

async function sleep(ms: number) {
  const t0 = performance.now();
  while (performance.now() - t0 < ms) await tick();
}
const samePath = (a: string | null | undefined, b: string) => a === b;

/** 只在独立设置窗口内验证原生窗口的偏好读写和最小权限。 */
export async function checkPreferences() {
  if (import.meta.env.VITE_CHIMERA_PHASE3_DIR) return;
  await until("native appearance", () => document.querySelector(".native [data-scheme-card]"));
  const raw = await invokeCommand("settings_get");
  if ("dev.walkthrough" in raw || document.querySelector(".dclose, iframe")) throw new Error("preferences scope");
  if (await invokeCommand("library_list").then(() => true, () => false)) throw new Error("library access");
  const target = useSettings.getState().scheme === "solarized" ? "github" : "solarized";
  const button = document.querySelector<HTMLButtonElement>('.native [data-scheme-card="' + target + '"]');
  if (!button) throw new Error("scheme missing");
  button.click();
  await flushSettings();
  if ((await invokeCommand("settings_get"))["appearance.scheme"] !== target) throw new Error("save failed");
  await invokeCommand("desktop_window", { action: "close" });
}

export async function runWalkthrough() {
  if (import.meta.env.VITE_CHIMERA_PHASE3_DIR) {
    const { runPhase3 } = await import("./phase3");
    return runPhase3(import.meta.env.VITE_CHIMERA_PHASE3_DIR);
  }
  const reveals: string[] = [];
  const violations: string[] = [];
  document.addEventListener("securitypolicyviolation", (e) => violations.push(`${e.effectiveDirective}:${e.blockedURI.split(":")[0]}`));
  registerReaderHooks({ onRevealResult: (_tab, p) => reveals.push(`${p.found ? "found" : "missing"}/${p.resolvedBy}`) });
  try {
    const t0 = performance.now();
    const tab0 = await until("first page ready", () => { const t = activeTab(); return t?.ready ? t : null; }, 60_000);
    closeV1Import(); // 隔离的空状态目录会触发首次启动引导，走查不导入真实数据。
    log(`1 打开书：标签就绪 ${Math.round(performance.now() - t0)}ms，标题非空=${tab0.title.length > 0}`);
    const toc = await until("toc", () => { const d = useBooks.getState().data[tab0.bookId]?.toc; return d?.status === "ready" ? d.value : null; });
    log(`2 目录：${toc.nodes.length} 项，顶层 ${toc.roots.length} 项`);
    // 目录：选一个深层且有页面的节点，展开祖先后点击 DOM 行
    const deep = toc.nodes.findIndex((n, i) => toc.depth[i]! >= 2 && n.path && /\.html?$/i.test(n.path) && n.path !== entryPath(tab0.path ?? ""));
    showLeft("toc");
    revealTocNode(tab0.bookId, deep);
    const row = await until("toc row", () => document.querySelector<HTMLElement>(`.row[data-node="${deep}"]`));
    const r0 = performance.now();
    row.click();
    const target = toc.nodes[deep]!.path!;
    await until("toc page", () => { const t = activeTab(); return t?.ready && t.path && entryPath(t.path) === target ? t : null; });
    log(`3 点击目录第 ${deep} 项（深度 ${toc.depth[deep]}）：页面已显示 ${Math.round(performance.now() - r0)}ms，高亮=${row.getAttribute("aria-selected")}`);
    // 搜索：点击第一条命中
    useSearch.getState().set({ query: "法术", scope: "book", exact: true });
    showLeft("search");
    const unsub = useSearch.subscribe((st, prev) => {
      if (st.status !== prev.status || (st.progress && st.progress.pages_done !== prev.progress?.pages_done && st.progress.pages_done % 1000 < 50))
        log(`  搜索状态 ${st.status}${st.progress ? ` ${st.progress.pages_done}/${st.progress.pages_total}` : ""}${st.error ? " " + st.error : ""}`);
    });
    await until("search finished", () => useSearch.getState().status === "done" || useSearch.getState().status === "error", 120_000);
    unsub();
    const report = useSearch.getState().report!;
    const hits = report.groups.reduce((n, g) => n + g.hits.length, 0);
    log(`4 搜索：${hits} 页命中，${document.querySelectorAll(".sgroup").length} 个章节分组`);
    const multi = report.groups.flatMap((g) => g.hits).sort((a, b) => b.matches_total - a.matches_total)[0]!;
    const sample = multi.matches.at(-1)?.locator ?? multi.locator;
    const button = await until("hit button", () => document.querySelector<HTMLButtonElement>(".hit-page > button.hit:not(.match)"));
    const before = reveals.length;
    button.click();
    const hit = report.groups[0]!.hits[0]!;
    await until("hit page", () => { const t = activeTab(); return t?.ready && samePath(t.path, hit.path) ? t : null; });
    await until("reveal result", () => reveals.length > before, 5000);
    log(`5 点击第一条命中：页面一致=true，reveal=${reveals[reveals.length - 1]}`);
    await sleep(800);
    // 书签：添加、列出、删除
    const page = activeTab()!;
    document.querySelector<HTMLButtonElement>('.pagebar button[aria-pressed]')!.click();
    await until("bookmark", () => (useBookmarks.getState().byBook[page.bookId] ?? []).some((b) => samePath(b.locator.path, page.path!)));
    const bm = useBookmarks.getState().byBook[page.bookId]!.find((b) => samePath(b.locator.path, page.path!))!;
    log(`6 书签：已添加（Locator 含 ${Object.keys(bm.locator).join("/")}）`);
    showLeft("bookmarks");
    await until("bookmark row", () => document.querySelector("li.bm"));
    await useBookmarks.getState().remove(bm.id, page.bookId);
    log(`7 书签：已删除，剩余 ${(useBookmarks.getState().byBook[page.bookId] ?? []).length}`);
    // 标签：⌘/Ctrl+点击目录在新标签打开、新建首页、切换、关闭
    showLeft("toc");
    const other = toc.roots.find((id) => {
      const path = toc.nodes[id]!.path;
      return path && /\.html?$/i.test(path) && path !== target && path !== entryPath(sample.path) && path !== entryPath(page.path!);
    })!;
    revealTocNode(page.bookId, other);
    const row2 = await until("row2", () => document.querySelector<HTMLElement>(`.row[data-node="${other}"]`));
    row2.dispatchEvent(new MouseEvent("click", { bubbles: true, metaKey: true, ctrlKey: true }));
    await until("new tab", () => useTabs.getState().tabs.length === 2);
    await until("new tab ready", () => useTabs.getState().tabs[1]?.ready);
    document.querySelector<HTMLButtonElement>(".tab-add")!.click();
    await until("home tab", () => document.querySelector(".home-head"));
    log(`8 标签：${useTabs.getState().tabs.length} 个（新标签页=书籍首页 ${Boolean(document.querySelector(".home-head"))}）`);
    await sleep(1200);
    (document.querySelectorAll<HTMLElement>(".tab")[1])!.click();
    await until("switch", () => useTabs.getState().activeId === useTabs.getState().tabs[1]!.id);
    log(`9 切换到第 2 个标签：标题=${Boolean(activeTab()?.title)}`);
    // 索引
    showLeft("index");
    const kw = await until("index rows", () => document.querySelector<HTMLButtonElement>("button.kw:not([disabled])"));
    log(`10 索引：${document.querySelectorAll("button.kw").length} 行已渲染`);
    kw.click();
    await sleep(1500);
    // 设置对话框与命令面板（Radix / cmdk 在生产 CSP 下）
    useUi.getState().set({ settings: "appearance" });
    await until("settings", () => document.querySelector('[data-testid="settings"]'));
    const cards = document.querySelectorAll("[data-scheme-card]").length;
    useUi.getState().set({ settings: null, palette: true });
    await until("palette", () => document.querySelector("[cmdk-root]"));
    const items = document.querySelectorAll("[cmdk-item]").length;
    useUi.getState().set({ palette: false });
    log(`10b 设置对话框：方案卡片 ${cards} 张；命令面板：${items} 项；CSP 违规 ${violations.length}${violations.length ? "（" + [...new Set(violations)].join("，") + "）" : ""}`);
    if (window.chimeraMacWindow === "main") {
      await flushSettings();
      const target = useSettings.getState().scheme === "solarized" ? "github" : "solarized";
      await invokeCommand("desktop_window", { action: "appearance" });
      await until("native preference sync", () => useSettings.getState().scheme === target);
      if ((await invokeCommand("settings_get"))["appearance.scheme"] !== target) throw new Error("persist failed");
      log("10c 原生设置窗口打开、权限隔离、配色同步通过");
    }
    // 配色方案
    useSettings.getState().set("scheme", "github");
    await sleep(300);
    const chrome = getComputedStyle(document.documentElement).getPropertyValue("--ch-bg-chrome").trim();
    log(`11 配色方案：data-scheme=${document.documentElement.dataset.scheme}，--ch-bg-chrome=${chrome}（GitHub 浅 #f6f8fa / 深 #010409）；主界面 CSP 违规 ${violations.length}${violations.length ? "（" + [...new Set(violations)].join("，") + "）" : ""}`);
    await sleep(2500);
    useSettings.getState().set("scheme", "nord");
    showLeft("toc");
    // 目录也可指向非 HTML 资源。历史与目录同步使用上面已完成 bridge 握手的两个目录项。
    await readerWalkthrough(reveals, sample, [other, deep]);
    log("走查完成");
  } catch (e) {
    log("走查失败：" + (e instanceof Error && e.message.startsWith("timeout: ") ? e.message : "操作未完成"));
  }
}

/** WP2.5 阅读功能：F6 页内查找、F8 历史、C8 目录同步、缩放、书页配色、F11 位置恢复。只记录计数与是否一致。 */
async function readerWalkthrough(reveals: string[], sample: Locator, nodeIds: [number, number]) {
  // 在已知包含多处精确命中的书页验证前后跳转，不依赖索引首项的内容。
  const navigateToSample = async () => {
    const before = reveals.length;
    await openLocator(sample, { newTab: false, highlight: true });
    await until("sample ready", () => activeTab()?.ready && activeTab()?.path === sample.path && reveals.length > before);
  };
  await navigateToSample();
  const tab = await until("active page", () => { const t = activeTab(); return t?.kind === "page" && t.ready ? t : null; });
  // F6
  openFind(tab.id);
  setFindQuery("法术", 0);
  await until("find result", () => useFind.getState().pending === null && useFind.getState().total > 1, 10_000);
  const total = useFind.getState().total;
  findStep(tab.id, "next");
  await until("find next", () => useFind.getState().pending === null, 5000);
  const second = useFind.getState().index;
  findStep(tab.id, "prev");
  await until("find prev", () => useFind.getState().pending === null, 5000);
  log(`12 页内查找：共 ${total} 处，下一个 → 第 ${second} 处，上一个 → 第 ${useFind.getState().index} 处`);
  closeFind();
  // F8 + C8：目录点两页，后退、前进
  const toc = useBooks.getState().data[tab.bookId]?.toc;
  const model = toc?.status === "ready" ? toc.value : null;
  if (!model) throw new Error("timeout: toc model");
  const pages = nodeIds.map((i) => [model.nodes[i]!, i] as const);
  for (const [n, id] of pages) {
    revealTocNode(tab.bookId, id);
    const row = await until("toc row " + id, () => document.querySelector<HTMLElement>(`.row[data-node="${id}"]`));
    const origin = activeTab()!;
    row.click();
    await until("toc page " + id, () => {
      const t = activeTab();
      return t?.ready && t.path && t.nav !== origin.nav && entryPath(t.path) === n.path;
    }).catch((error: unknown) => {
      const t = activeTab();
      log("目录跳转检查 节点=" + id + " 已导航=" + (t?.nav !== origin.nav) + " 就绪=" + t?.ready + " 同标签=" + (t?.id === tab.id) + " 条目匹配=" + (t?.path && entryPath(t.path) === n.path));
      throw error;
    });
    await sleep(600);
  }
  const target = pages[1]!;
  const current = useTocUi.getState().current[tab.bookId];
  const selected = document.querySelector(`.row[data-node="${target[1]}"]`)?.getAttribute("aria-selected");
  log(`13 目录同步：当前节点=${current === target[1]}，行高亮=${selected}`);
  const h = peekHistory(tab.id);
  const before = h?.entries.length ?? 0;
  const started = performance.now();
  goHistory(tab.id, -1);
  await until("back", () => { const t = activeTab(); return t?.ready && t.path && entryPath(t.path) === pages[0]![0].path ? t : null; });
  const visible = () => document.querySelector('iframe[data-testid="content-frame"]:not([hidden]):not([inert])');
  await until("back painted", visible);
  const back = performance.now();
  goHistory(tab.id, 1);
  await until("forward", () => { const t = activeTab(); return t?.ready && t.path && entryPath(t.path) === target[0].path ? t : null; });
  await until("forward painted", visible);
  log("14a 换页至可交互，后退 " + Math.round(back - started) + "ms，前进 " + Math.round(performance.now() - back) + "ms");
  log(`14 历史：${before} 项，后退与前进都回到对应页（reveal ${reveals[reveals.length - 1] ?? "无"}）`);
  // 缩放
  runShortcut("zoom.in");
  await sleep(200);
  const zoomText = document.querySelector('[data-testid="zoom-status"]')?.textContent;
  runShortcut("zoom.reset");
  await until("zoom reset", () => document.querySelector('[data-testid="zoom-status"]')?.textContent?.includes("100%"));
  log(`15 缩放：⌘+ 后状态栏“${zoomText}”，⌘0 后“${document.querySelector('[data-testid="zoom-status"]')?.textContent}”`);
  // 书页配色
  const doc = document.querySelector<HTMLElement>(".doc")!;
  const colors: string[] = [];
  for (const choice of ["sepia", "black", "original", "follow"] as const) {
    useSettings.getState().set("pageScheme", choice);
    await sleep(700);
    colors.push(`${choice}=${doc.style.getPropertyValue("--ch-frame-paper")}`);
  }
  log(`16 书页配色：${colors.join("，")}`);
  // F11：位置写入后关闭标签，再从书库打开回到同一页
  for (const t of useTabs.getState().tabs) if (t.id !== tab.id) await closeTab(t.id);
  await navigateToSample();
  await sleep(800);
  const page = activeTab()!;
  const pos = await connectionReport(page.id);
  await flushPositions();
  const saved = await invokeCommand("position_get", { book: page.bookId });
  log(`17 位置：已保存 ${saved ? "是" : "否"}，页面一致=${samePath(saved?.path, page.path ?? "")}，含 css=${Boolean(saved?.css)} progress=${saved?.progress !== undefined}${pos ? "" : "（未取到实时位置）"}`);
  const file = useLibrary.getState().books.find((b) => b.book === page.bookId)?.file;
  const open = useTabs.getState().tabs;
  for (const t of open) await closeTab(t.id);
  if (file && saved) {
    const before = reveals.length;
    await openBookFile(file);
    const reopened = await until("reopen", () => { const t = activeTab(); return t?.ready ? t : null; }, 30_000);
    await until("reveal", () => reveals.length > before, 5000);
    await sleep(800);
    const restored = await connectionReport(reopened.id);
    const sameBlock = Boolean(saved.css && restored?.css === saved.css);
    log("18 结构路径一致=" + sameBlock);
    log(`19 关闭后从书库重开：回到同一页=${samePath(reopened.path, saved?.path ?? "")}，定位 ${reveals[reveals.length - 1] ?? "无"}`);
  } else throw new Error("timeout: saved position");
}

async function connectionReport(tabId: string) {
  return connectionFor(tabId)?.requestPosition(500) ?? null;
}
