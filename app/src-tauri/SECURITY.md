# Tauri 外壳安全设计

## 内容会话

内容地址前缀为 `chm://localhost/<BookId>/<会话凭证>/`，Windows 在 WebView 中使用 `http://chm.localhost/<BookId>/<会话凭证>/`。每次打开都生成独立的 256 位随机凭证。BookId 可以公开。地址凭证是持有者凭证，书页能从自己的 URL 读取它。主界面只将前缀用于对应标签，禁止通过消息、DOM、其他标签、外链、持久化或日志传播。协议层以 WebView 标签、BookId、凭证和当前登记校验请求归属，不使用 Referer、Origin 或自定义请求头作授权依据。

主界面创建 `sandbox="allow-scripts"` 的 iframe，并设置 `referrerpolicy="no-referrer"`。每次 iframe 加载后，主界面用 `targetOrigin = "*"` 将新的 MessagePort 和独立的随机握手 ID 交给本次加载的 `contentWindow`。导航、关闭或替换 iframe 时释放旧端口。前台标签保留的上一份复杂文档没有活动端口。仅在同会话且地址一致的历史导航中允许它通过上次握手 ID 接受新端口，重新生成握手 ID。重载后旧文档失效，备用页超时则新建 iframe。握手 ID 仅用于防止串用，不能替代协议层的访问控制。握手消息不含地址凭证和 IPC 授权值。接收端把每条 bridge 消息当作不可信输入，只允许当前前缀内的导航、经过 `resolve_open_book` 的跨书跳转，以及由 Rust 原生对话框确认的外链。不同书使用不同 iframe，避免同一浏览上下文的 `window.name` 跨书继承。Rust 原生对话框显示规范化后的 URL。凭证绑定窗口加载代次和来源会话，两分钟内仅能提交一次。仅在用户明确选择打开且窗口和会话仍有效时调用系统 opener。

主界面处理已授权的同书 `navigate`（`newTab`）时，用 `fork_session` 取得独立会话再创建标签。Rust 在登记新凭证时复核来源会话和窗口代次。两份凭证分别计入 64 个会话的上限，分别撤销，并且都只授权各自登记的书。

主界面把获授权的同书地址交给 `resolve_page_target`。Rust 复核窗口代次、活跃会话和完整内容前缀，与内容协议共用路径解码、保留目录过滤和条目查找。命令用实际条目路径和原始查询重建同一会话的地址，锚点按书的路径编码解码并重新编码。相对地址、其他会话地址和保留目录均被拒绝。此命令仅授予本地 `main` WebView，并使用同一 IPC 授权值。

关闭会话或重载主界面的撤销生效点是持注册表写锁删除记录。协议响应在读取前确认会话，在交付给 WebView 的 responder 前持同一注册表的读锁复核会话并交付。先撤销时，以 403 替代未交付的内容。先交付时，关闭标签会移除已收到内容的 iframe。跨书打开在注册目标会话的同一次写锁内复核来源和窗口代次。每个会话独立缓存至多四份已改写 HTML（合计 1 MiB），命中也要经过相同的授权和交付复核。两个工作线程处理读取与改写，队列满时返回 503。所有响应含 `no-store`、`no-referrer` 与 `nosniff`，授权拒绝的响应体为空。

## 平台与导航

| 平台 | Wry 0.58.2 的初始化脚本 | 导航拦截 |
| --- | --- | --- |
| macOS WKWebView | 使用 `WKUserScript` 的 main-frame-only 参数。脚本由 WebView 注册，无 HTML 响应注入。 | Wry 的 WK navigation delegate 将顶层和子框架以 URL 传给同一回调，Tauri 没有目标 frame 字段。回调允许主界面文档与格式正确的内容地址，拒绝其他地址。依靠 iframe sandbox 阻止正文发起顶层导航，并以主界面 CSP 限定 iframe 来源。 |
| Linux WebKitGTK | 使用 `UserContentInjectedFrames::TopFrame`。脚本由 WebView 注册，无 HTML 响应注入。 | Wry 的 WebKitGTK navigation-action 回调也只传 URL。采用与 macOS 相同的过滤、CSP 和 sandbox。 |
| Windows WebView2 | Wry 对初始化脚本调用 `AddScriptToExecuteOnDocumentCreated`，子框架也会执行。脚本在 `window === window.top` 和精确主界面地址两项检查后才安装 IPC 函数。WebView2 注册脚本，无 HTML 响应注入。 | Wry 回调绑定顶层 `NavigationStarting`，仅允许主界面文档。子框架的离线限制由主界面和书页 CSP、iframe sandbox 与内容改写共同执行。 |
| Android / iOS | 移动端内容协议在第 4 阶段的隔离方案通过安全评审前返回 501，打开书页返回 `content_unavailable`。Android 缺少 `DOCUMENT_START_SCRIPT` 时，Wry 的 HTML 回退会在自定义协议响应中内嵌初始化脚本。Tauri 2.13.0 也会将注册的 `chm` 协议分类为 Local。 | 移动端只允许主界面文档导航。 |

三平台均拒绝新窗口。书页 CSP 禁止连接外网、对象加载与表单提交。 Windows 的 Chromium 会拒绝有不透明祖先的嵌套框架通过 `frame-ancestors` 校验。Windows 书页响应保留 `sandbox allow-scripts`，同书嵌入由父页按会话限定的 `frame-src` 和协议层会话校验控制。opener 的 JavaScript 点击处理关闭，Rust 在原生确认后才将外链交给系统。冒烟用例通过 CSP 报告核验站外子框架导航受阻，用 sandbox 的 SecurityError 核验正文无法发起顶层导航。

## IPC 与 Tauri 内置命令

主窗口 capability 限于本地 `main` WebView，逐条列出应用命令。macOS 另设本地 `preferences` 窗口，使用独立授权值，只接受应用文档和三个命令（窗口操作、偏好读写）。Rust 过滤偏好键，设置窗口不能访问会话、书库、书页或直接执行导入。导入请求回到主窗口后仍需用户确认。因为注册的协议可能被视为 Local，应用在 Rust `invoke_handler` 中额外检查主窗口标签和随机 IPC 授权值。该值由初始化脚本封装在可信应用文档的函数中。协议层不使用该值，测试覆盖书页、保留资源、错误和拒绝响应体。调用文件相关命令需要主界面的用户操作。生产 capability、命令表和 TypeScript 契约均无冒烟命令。

Tauri 开发模式且编译启用 `debug_assertions` 时，主窗口导航和 IPC 初始化额外允许根配置 `build.devUrl` 的精确 origin `http://localhost:5173`，文档路径仍限于 `/` 与 `/index.html`。Tauri 将该开发地址识别为本地应用地址，应用继续检查主窗口和 IPC 授权值。开发模式下书页的 `frame-ancestors` 也允许这个 origin。正式构建与内嵌资源冒烟运行使用各平台的应用 origin。

Tauri 2.13.0 在进入应用 handler 前按下表处理插件命令。当前 capability 未授予任何插件权限。

| 入口 | 当前行为 |
| --- | --- |
| `plugin:__TAURI_CHANNEL__\|fetch` | Tauri 唯一绕过常规插件 ACL 的内置命令。Tauri 自身也可能为部分传输的大响应使用 Channel。应用在创建窗口前移除此插件，无法从它读取队列。桌面默认 IPC 使用自定义协议，回退到 postMessage 时 Tauri 禁用 Channel 提速。Android 显式用 postMessage 并禁用这条响应路径。冒烟要求返回插件不存在。 |
| 其他 `plugin:__TAURI_*` | Tauri 2.13.0 无其他注册在该命名空间的内置插件，未知命令走普通 ACL 判定。 |
| `plugin:event\|*`、`plugin:app\|*`、`plugin:path\|*` | 无监听、发送事件、读取应用状态或路径操作权限，冒烟验证代表命令的 ACL 拒绝。 |
| `plugin:window\|*`、`plugin:webview\|*`、`plugin:resources\|*`、`plugin:image\|*`、`plugin:menu\|*`、`plugin:tray\|*` | Tauri 内置插件均无 capability。冒烟覆盖窗口、WebView、资源、图像和菜单的代表命令。 |
| `plugin:dialog\|*`、`plugin:opener\|*`、`plugin:deep-link\|*`、`plugin:window-state\|*` | Rust 侧可调用已登记的插件。前端均无 capability。冒烟验证 dialog 与 opener 被拒绝。单实例通知走系统事件，无前端命令权限。 |

应用禁止使用 `tauri::ipc::Channel` 和 `tauri::ipc::JavaScriptChannelId`。检索用轮询。若将来引入 Channel，必须先确保 frame 级隔离，再做安全评审。

## 验证

`--features smoke` 且 `CHIMERA_SMOKE=1` 时，Rust 按固定阶段统计协议的会话判定及 HTTP 状态、命令是否进入应用 handler 及授权判定、导航决定。统计不含书名、URL、请求参数、凭证或内容。同书 script、iframe 和 fetch 各有成功对照，跨书负例要求 Rust 收到请求并返回 403。导航检查同时要求书页的站外 CSP 拒绝，以及 Rust 拒绝合成的顶层导航并允许主界面重载。重载后复核原会话已经失效。

应用 IPC 对照验证带授权调用成功、缺少授权调用被 Rust 拒绝。macOS 和 Linux 要求合成书页中不存在 Tauri 调用入口。Windows 用保留独立书页 origin 的合成子框架通过 Tauri 自定义协议调用应用和核心插件命令，分别核验 Rust 授权拒绝计数和 ACL 返回。另在保持生产 sandbox 的合成书页中触发 Tauri 原有的 postMessage 回退，在合成页记录 Tauri 调用 WebView2 原生发送函数的正向证据，同时要求应用 handler 计数保持不变。Wry 只给顶层消息事件注册 IPC handler，WebView2 将子框架消息投递至独立事件。子框架测试用的 CSP 和 origin 设置仅用于合成探针，WebKitGTK 也仅在冒烟启用探针 fetch 所需的 scheme CORS。

任一探针超时都判定失败。窗口提前销毁、事件循环提前结束或超时会输出固定原因并以非零状态退出。三平台 CI 同时要求退出码为 0、日志含完整最终 PASS 行且无 FAIL 行。CI 使用 A 层样本，本机可另外验证基准书。
