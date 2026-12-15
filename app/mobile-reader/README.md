# Chimera 移动端阅读容器固定父页原型（WP4.2b）

本目录是移动端独立阅读视图（见 [SECURITY.md](../src-tauri/SECURITY.md) WP4.1a 移动方案）所用的**共用固定父页原型**。本包尚未接入产品，不改动产品开关、共享契约、权限、桌面 UI、`app/bridge`、原生工程、锁文件或全局配置。

## 目录结构

| 路径 | 职责 |
| --- | --- |
| `www/index.ios.html` | iOS 固定顶层文档（供 `chimera-reader://localhost/index.html`）：不含 `<script>`，`script-src 'none'`、`frame-src chm://localhost`、`worker-src 'none'` |
| `www/index.android.html` | Android 固定顶层文档（供 `http://reader.localhost/index.html`）：加载 `reader.js`，`script-src 'self'`、`frame-src http://chm.localhost`、`worker-src 'none'` |
| `www/reader.css` | 固定父页样式；以 `visibility: hidden` 隐藏未确认正文，使隐藏期间布局、配色和定位仍可完成 |
| `www/reader.js` | 固定父页转发与生命周期脚本（`@ts-check`）：管理原生信道、单 iframe、`bridge v1` 握手、代次、主题/定位揭页与限流合并 |
| `tests/harness.ts` | 进程内 Playwright 测试替身，不启服务、不占端口，使用 A 层 `anchors` 样本、合成页与真实 `app/bridge/dist/_chimera/bridge.js` |
| `tests/reader.spec.ts` | Chromium 与 WebKit 容器回归测试 |
| `tsconfig.json`、`playwright.config.ts` | 本目录独立的类型检查与 Playwright 配置 |

两端顶层 HTML 均声明 `default-src 'none'`、`style-src 'self'`、`worker-src 'none'`、`base-uri 'none'`、`form-action 'none'`、`object-src 'none'` 与 `referrerpolicy="no-referrer"`。原生响应头另需附加 `frame-ancestors 'none'`、`Cache-Control: no-store`、`X-Content-Type-Options: nosniff`、`Referrer-Policy: no-referrer`。

## 双信道与平台入口（v0 试验约定）

脚本启动前逐项核对 `window === window.top`、精确来源（`chimera-reader://localhost` 或 `http://reader.localhost`）、精确路径 `/index.html` 且无查询串，以及 `#stage` 容器存在且尚未挂载。原生信道与正文信道完全隔离，正文永远拿不到原生信道。

- **iOS**：由原生以仅主帧的 `WKUserScript` 将 `reader.js` 注入独立 `WKContentWorld`，仅在该世界注册 `webkit.messageHandlers.chimeraReader`。脚本就绪后在全局定义只读的 `chimeraReaderReceive(text)`（供原生通过同一世界主帧的 `callAsyncJavaScript` 下发结构化字符串），并发送 `{ r: 1, kind: "boot" }` 等待一次性 `init`。`index.ios.html` 本身无任何 page-world 脚本。
- **Android**：`index.android.html` 加载 `reader.js`。仅在 `document.readyState === "complete"`、尚未绑定、且尚无子框架（`!stage.childElementCount && !window.length`）时，接受**唯一一次**原生 `WebView.postWebMessage` 投递到精确来源 `http://reader.localhost` 的消息（`event.isTrusted === true`、`event.source === null`、`event.ports.length === 1`、完整合法的 `init` JSON）。接受后立即 `stopImmediatePropagation()` 并移除 `window` `message` 监听，此后仅经该 `MessagePort` 与原生通信。
- **正文信道**：每次 iframe 触发 `load` 时关闭旧端口、新建 `MessageChannel`，向 `sandbox="allow-scripts"`、`referrerpolicy="no-referrer"` 的 iframe `contentWindow` 发送 [bridge v1](../bridge/protocol.ts) `hello` 握手（`targetOrigin = "*"`，依赖父页 CSP `frame-src` 限定内容源与原生请求层会话前缀校验）。父页不把普通 `window` 消息转发给宿主。

## 协议与状态机

### 信封、绑定与代次

除 iOS 的 `boot` 外，原生上下行消息均为 JSON 文本信封 `{ r: 1, bind, seq, kind, ... }`：

- `bind`：本次原生视图绑定实例的唯一随机标识（16–128 位 URL 安全字符），由一次性 `init` 确立，后续逐条核对。
- `seq`：上下行各自独立、从 1 起单调递增的安全整数；下行首条 `init` 必须使用 `seq: 1`，后续下行严格大于上一条已接受序号，上行除 iOS 的 `boot` 外从 `attached`（`seq: 1`）起逐条递增；过期、重复、倒序或超出 `Number.MAX_SAFE_INTEGER` 一律拒绝，耗尽时重建绑定，不循环复用。
- `doc`：宿主每次 `load` 递增的文档代次。每次 `load` 先关闭旧端口并销毁旧 iframe，再创建新 iframe；旧 `doc` 的上下行消息全部丢弃。
- `load`：同一 iframe 内的加载次数（从 1 起）。书页自行导航或调用 `location.reload()` 时递增，用于隔离同一 `doc` 内的新旧文档实例。

### 下行命令（原生 → 父页）

| `kind` | 关键字段 | 行为 |
| --- | --- | --- |
| `init` | `prefix`、`label?`、`timeouts?` | 仅接受一次且 `seq` 必须为 `1`；`prefix` 须匹配平台精确内容源 + `/<64 位小写 hex BookId>/<43 位凭证>/`；成功后回传 `attached`（上行 `seq: 1`） |
| `load` | `doc`、`url`、`theme?`、`background?`、`reveal?` | 递增 `doc`、重建隐藏 iframe；`url` 规范化后须仍位于本会话前缀内且非 `_chimera/`；不合法时直接上报 `failed(bad-load)` |
| `theme` | `doc`、`theme`、`background?` | 更新当前文档主题与纸色；若已 `ready` 立即下发，揭页前重设 `theme` 超时 |
| `confirm` | `doc`、`load` | 宿主确认与初始目标不符或书页自行重载/导航后的文档可以揭页；仅对当前 `load` 有效，不重放旧 `reveal` |
| `content` | `doc`、`load`、`message` | 仅转发当前 `doc` + `load` 已 `ready` 端口上的 `reveal`、`find`、`requestPosition`（主题须走 `theme` 命令） |
| `unload` | `doc`、`capture?` | 立即隐藏、停用交互、取消揭页计时并停止转发其他正文消息；`capture: true` 时限时请求一次 `position` 后销毁并报 `unloaded` |

### 上行事件（父页 → 原生）

| `kind` | 关键字段 | 说明 |
| --- | --- | --- |
| `boot` | `r` | iOS 独立 world 脚本就绪信号 |
| `attached` | `bridge: 1` | `init` 绑定完成 |
| `state` | `doc`、`load?`、`phase`、辅助字段 | `loading` / `ready`（`match`）/ `shown`（`reveal`、`via`）/ `degraded`（`reveal`、`via`）/ `failed`（`reason`）/ `unloaded`（`position`） |
| `content` | `doc`、`load`、`message` | 经白名单字段初筛、长度与深度检查、限流或合并后的 `bridge v1` 内容消息 |

### 关键时序与安全边界

1. **目标核对与意外文档**：仅当 `load === 1` 且 `ready.path` 与 `ready.query` 均与宿主已解析目标一致（严格区分 `null`、`""` 与缺失的 `undefined`）时标记 `match: true` 并允许自动揭页；其余情况（路径或查询串不符、旧式无 `query`、书页自行导航或 `location.reload()`）一律保持隐藏，待宿主显式 `confirm`，超时则销毁并报 `confirm-timeout`。
2. **文档内重新加载与隐藏边界**：因沙箱正文与父页跨域，父页无法拦截或感知子框架导航起始（`beforeunload` / `pagehide`），只能在新文档完成加载、iframe 触发 `load` 事件时立即隐藏并设 `inert`，随后关闭旧端口、重新握手并**重发当前最新主题**，清空且**不重放**旧 `reveal`、`find` 等请求，等待宿主确认。在脚本发起重载/跳转至 `load` 触发之间的窗口期内旧画面仍可见；若原生侧需要更早阻断或隐藏，须由原生导航回调处理。
3. **主题 `requestId` 规则与统一揭页**：
   - 移动适配器为 `load.theme` 与 `theme` 命令分配的 `requestId` 必须落在 `1..=2^31-1`（`MAX_ID`，正 32 位有符号整数；`0` 仅保留给 `bridge v1` 未指定回退）。同一绑定（`bind`）或同一文档（`doc`）内应单调递增分配，**禁止复用**仍可能有在途回执的旧编号（快速连续切换主题时，父页仅靠 `requestId` 匹配最新主题并丢弃过期回执）；仅在文档销毁新建或重建绑定时结束旧编号周期（文档内重载时父页在新建端口上重发当前保存的最新主题）。
   - 所有揭页路径统一经 `advance()` 同时核对 `ready`、最新主题已确认（`themeAcked`）、目标一致或已确认（`matched || confirmed`）以及初始定位已结束四项条件。即便初始定位进行中又切换了新主题，定位成功或超时也不会绕过最新主题确认或取消主题期限；最新主题未到前持续隐藏，超时则失败销毁，正常回执到达后只揭页一次。
4. **位置确认、超时终止与 `captured` 语义**：
   - 初始 `reveal` 仅在 `found` 或无定位（`none`）时上报 `phase: "shown"`，`not-found` 与 `timeout` 均上报 `phase: "degraded"`，不得将降级或超时当作成功可读测量；初始定位超时时同步从待回执集合移除该 `requestId` 并终止 pending，之后迟到的 `revealResult` 不上送、不重揭页，且不影响后续正常定位、重载与卸载。
   - `bridge v1` 的 `position` 消息不携带 `requestId`，无法在协议层一对一区分该消息是对 `requestPosition` 的应答还是书页刚上报的滚动位置；因此 `unload({ capture: true })` 上报的 `position: "captured"` 仅表示在 `captureMs` 时限内从当前活动端口收到了最新一条有效 `position`（跳过合并与字节预算立即转发），与 `timeout`、`none`、`aborted` 分开报告。
5. **失败与限流**：任意超时（`ready-timeout`、`theme-timeout`、`confirm-timeout`）、加载限频（`load-limit`）或非法 `load` 均立即销毁 iframe、保持隐藏并上报 `failed`，由宿主决定是否重试。父页对 `position`、`scroll`、`selection` 做 100 ms 合并，对 `navigate`、`key`、`swipe` 及总字节做令牌桶限流（`requestPosition` 与卸载取位应答不合并、不计预算）。父页检查仅作纵深防御，最终授权仍由主界面 `validate.ts` 与 `contentHost.ts` 执行。

## 独立检查与测试

先在仓库根目录构建真实 `bridge.js`（仅写入已忽略的 `app/bridge/dist/_chimera/bridge.js`），再在 `app/mobile-reader/` 独立运行 lint、类型检查和 Chromium / WebKit 测试。测试全程在进程内路由，不启动本地端口，不占用 `4173`。

```sh
pnpm --filter @chimera/bridge build
cd app/mobile-reader
../bridge/node_modules/.bin/oxlint --deny-warnings www/reader.js tests playwright.config.ts
../bridge/node_modules/.bin/tsc --noEmit -p tsconfig.json
../bridge/node_modules/.bin/playwright test -c playwright.config.ts --output /tmp/chimera-mobile-reader-results
```

## 当前验证范围与仍待原生验证事项

当前测试在桌面 Playwright（Chromium、WebKit）中，仅使用合成书页、A 层 `anchors` 样本与真实 `bridge.js` 验证了父页状态机、信封校验、代次切换、目标与查询串匹配、文档内重载、主题匹配、定位降级、卸载取位、限流合并、正文伪造阻断、Android 合成/窗口消息拒绝及两端 HTML/CSP 静态约束。

以下原生事项浏览器测试**无法覆盖**，必须在后续原生接入工作包中于真实 iOS / Android 运行时（最低支持版本与当前版本）逐项验证：

### iOS（WKWebView，iOS / iPadOS 17+）

- `chimera-reader://localhost/index.html` 与 `chm://localhost/<BookId>/<凭证>/…` 双自定义 `WKURLSchemeHandler` 路由、主线程任务登记/交付与 `stop` 取消竞态。
- 独立 `WKContentWorld` 与 page-world 的真实隔离：确认书页与主文档 page-world 均无法触达 `chimeraReaderReceive` 和 `webkit.messageHandlers.chimeraReader`。
- `WKUserScript(forMainFrameOnly: true)` 仅主帧注入时序，以及原生经 `callAsyncJavaScript` 传入结构化参数并核对 `frameInfo.isMainFrame`、视图对象与文档地址。
- `WKContentRuleList` 拦截全部 HTTP(S) 外网加载；导航 delegate 限定初始顶层与本会话子框架，拒绝新窗口、下载、系统跳转与权限请求。
- 非持久 `WKWebsiteDataStore`、`frame-ancestors` 响应头（仅允许 `chimera-reader://localhost` 与本会话 `chm://localhost`，排除应用与开发 origin）及渲染进程退出后的重建恢复。
- 同级原生视图布局换算、安全区只计一次、遮罩隐藏确认、系统边缘返回手势与 VoiceOver 可访问树切换。

### Android（android.webkit.WebView，API 29+）

- `WebView.createWebMessageChannel()` + `postWebMessage(msg, Uri.parse("http://reader.localhost"))` 的**真实正向初始化路径**（浏览器环境无法构造 `isTrusted === true && source === null` 的原生 `MessageEvent`，当前仅验证了拒绝路径），并核实各目标 WebView 版本上的 `event.source`、`event.origin` 与 `document.readyState === "complete"` 时序。
- `shouldInterceptRequest` 精确拦截 `http://reader.localhost/index.html` 与 `http://chm.localhost/<BookId>/<凭证>/…`，其余请求一律本地拒绝（不得返回 `null`），以及非 UI 线程限时等待与 `WebResourceResponse` 流关闭释放。
- `WebSettings`（`blockNetworkLoads = true`、关闭文件/content/DOM 存储与缓存复用、禁用 `addJavascriptInterface` 及 Wry 回退脚本）在 API 29+ 与常见 WebView 版本下与进程内虚拟地址的兼容性。
- `shouldOverrideUrlLoading` 顶层导航限制、不透明祖先下的沙箱/CSP 边界、顶层响应头 `frame-ancestors 'none'`，以及 Activity 重建不恢复 WebView 历史。
- 同级原生视图裁剪与遮罩隐藏确认、系统预测性返回手势与 TalkBack 可访问树切换。

### 跨端集成

- 真实 CHM 字节流分块交付、单段 Range（206 / 416）、在途字节预算、内存压力释放与按 Locator 重建，以及 PRD §8 实机冷启动与内存预算测量。
