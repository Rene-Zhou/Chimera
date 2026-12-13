# Chimera 主界面（app/ui）

React + TypeScript + Vite，Tailwind v4（`src/design/tokens.css` + `theme.css`，与 `tailwind-preset.ts` 等价），
Radix UI、TanStack Virtual、cmdk、Zustand、i18next。规格见 `docs/DESIGN.md`，原型见 `docs/design/prototype/`。

```sh
pnpm --filter @chimera/ui build      # 生成 dist/，Tauri 嵌入它（tauri.conf.json frontendDist）
pnpm --filter @chimera/ui test       # Vitest，再构建 bridge 与 ui，跑 Playwright（Chromium、WebKit）
pnpm --filter @chimera/ui lint       # oxlint
pnpm --filter @chimera/ui typecheck
```

先 `pnpm --filter @chimera/bridge exec playwright install chromium webkit`（与 bridge 共用同一版本的浏览器）。

**在应用中运行**：WP2.2b 合入前，Rust 外壳只在 `tauri://localhost` 下安装 IPC，`tauri.conf.json` 里的 devUrl
（Vite 开发服务器）还拿不到后端。开发运行请用 `pnpm --filter @chimera/ui build && cargo run -p chimera-app`。
WP2.2b 会让调试构建只接受与 devUrl 完全一致的 origin，之后可以用 `cargo tauri dev`。

## 目录

| 路径 | 内容 |
|---|---|
| `src/design/` | WP2.1b 设计令牌与配色方案（本包不修改） |
| `src/bridge/` | 主界面一侧的 bridge 协议：`connection.ts` 握手与端口绑定，`validate.ts` 消息结构校验，`navigation.ts` 授权规则 1–6（纯函数），`keys.ts` 组合键白名单，`rateLimit.ts` 限流 |
| `src/state/` | Zustand 状态与动作：`tabs`、`books`（内容会话与目录/索引缓存）、`layout`、`settings`、`search`、`bookmarks`、`library`、`toc`、`ui`；`actions.ts` 打开书与导航，`contentHost.ts` 处理内容消息（授权规则落地处），`readerHooks.ts` 给 WP2.5 的接入点 |
| `src/components/`、`src/shell-wide/` | 共用组件与宽屏外壳（手机外壳在第 4 阶段加入 `src/shell-phone/`） |
| `src/i18n/` | 中文与英文文案（键按位置命名；`i18n.test.ts` 检查两种语言键一致、源码用到的键都存在） |
| `src/dev/walkthrough.ts` | 开发走查：仅在构建时设置 `VITE_CHIMERA_WALKTHROUGH=1` 才打包，在真实应用中自动点击并把结果写入设置键 `dev.walkthrough` |
| `tests/e2e/` | Playwright：浏览器中模拟 IPC，书页用 A 层样本与真实 bridge.js |

## 会话与授权（WP2.4 评审后）

- 每个标签独占一个内容会话：新标签（目录 ⌘/Ctrl+点击、书页请求的新标签、新建书籍首页、命令面板 ⌘↵）经
  `fork_session` 取得同一本书的新会话，凭证不在标签之间复用；标签关闭或换书时关闭它自己的会话（`closeSession`，
  失败时提示）。`fork_session` 由 WP2.2b 实现，合入前在真实应用中新开同书标签会失败并提示。
- 异步动作（跨书、新标签 fork、外链凭证、klink 查询与选择）完成时用 `bindingCurrent()` 重新核对来源绑定
  （标签、会话、BookId、加载代次、连接实例），过期结果丢弃并关闭为它创建的会话。
- 限流：每个标签各自的预算加窗口级共享预算（`state/limits.ts`）；后台标签不能新开标签、弹出外链或 klink 列表。
- 同文档判断：`documentKey()` 比较去掉锚点后的地址（路径解码后区分大小写，含查询参数）；目录与书签按
  精确路径优先、再大小写不敏感匹配，与 Rust `PathIndex::lookup` 一致。无法安全规范化的路径
  （反斜杠、`%2f`/`%5c`、点段、空段、字面 `%`）一律拒绝。

## 给 WP2.5 的接口

- `registerReaderHooks()`（`state/readerHooks.ts`）：`onReady`（下发 theme、C8、F11）、`onPosition`、`beforeNavigate`（历史）、
  `onSwipe`、`onFindResult`、`onRevealResult`、`onShortcut`（历史、查找、缩放）、`canGo`；状态变化后调 `notifyReaderChanged()` 刷新工具栏按钮。
- `sendToTab(tabId, message)`、`revealInTab()`、`connectionFor(tabId).requestPosition()`（`state/actions.ts`）。
- `openPage(tabId, { path, fragment, reveal, newTab })`：同一文档只发 `reveal`，跨文档先取位置再导航。
- 目录同步：`setTocCurrent(book, node)`、`revealTocNode(book, node)`（`state/toc.ts`），开关为设置 `autoReveal`。
- 阅读设置：`readingSettings(useSettings.getState())` 与 `effectiveScheme()`、`resolvedMode()`，交给 `buildThemePayload()`。
- **位置持久化（F11）**：位置只经 `recordPosition(tabId, pageLocator)` 进入标签状态（补全 book、去重），每个新位置调用
  一次 `onPosition(tab)`，`tab.position` 即完整 Locator。来源包括书页上报的 `position`、跨文档导航前与关闭标签前
  有时限（150ms）的 `requestPosition`。WP2.5 在 `onPosition` 里节流写入 `position_set`，并在关闭标签时得到最后一次位置。
  切换文档时 `position`/`selection`/`scroll` 会清空。
- **搜索逐处命中**：现契约每页一段摘要和一个定位，结果项是 `SearchPanel` 中的 `HitButton`。WP2.2b 补充每处命中的
  定位后，在 `groupHits()` 的每页下展开前三处（DESIGN §4.5），点击仍走 `openLocator(locator, { highlight: true })`。
  页数用 `total_pages`，被截断时显示提示（`summarize()`）。
- **ALink**：WP2.2b 的 `alink_lookup` 合入前，ALink 与 KLink 一样在关键词索引中查询（`contentHost.showKlink`），
  合入后在那里改为调用新命令；列表的来源绑定与点击时的复核保持不变。
