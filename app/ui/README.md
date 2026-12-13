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

## 给 WP2.5 的接口

- `registerReaderHooks()`（`state/readerHooks.ts`）：`onReady`（下发 theme、C8、F11）、`onPosition`、`beforeNavigate`（历史）、
  `onSwipe`、`onFindResult`、`onRevealResult`、`onShortcut`（历史、查找、缩放）、`canGo`；状态变化后调 `notifyReaderChanged()` 刷新工具栏按钮。
- `sendToTab(tabId, message)`、`revealInTab()`、`connectionFor(tabId).requestPosition()`（`state/actions.ts`）。
- `openPage(tabId, { path, fragment, reveal, newTab })`：同一文档只发 `reveal`，跨文档先取位置再导航。
- 目录同步：`setTocCurrent(book, node)`、`revealTocNode(book, node)`（`state/toc.ts`），开关为设置 `autoReveal`。
- 阅读设置：`readingSettings(useSettings.getState())` 与 `effectiveScheme()`、`resolvedMode()`，交给 `buildThemePayload()`。
