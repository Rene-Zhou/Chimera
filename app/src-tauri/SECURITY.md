# Tauri 外壳安全设计

## 内容会话

内容地址前缀为 `chm://localhost/<BookId>/<会话凭证>/`，Windows 在 WebView 中使用 `http://chm.localhost/<BookId>/<会话凭证>/`。每次打开都生成独立的 256 位随机凭证。BookId 可以公开。地址凭证是持有者凭证，书页能从自己的 URL 读取它。主界面只将前缀用于对应标签，禁止通过消息、DOM、其他标签、外链、持久化或日志传播。协议层以 WebView 标签、BookId、凭证和当前登记校验请求归属，不使用 Referer、Origin 或自定义请求头作授权依据。

主界面创建 `sandbox="allow-scripts"` 的 iframe，并设置 `referrerpolicy="no-referrer"`。每次 iframe 加载后，主界面用 `targetOrigin = "*"` 将新的 MessagePort 和独立的随机握手 ID 交给本次加载的 `contentWindow`。导航、关闭或替换 iframe 时释放旧端口。前台标签保留的上一份复杂文档没有活动端口。同一标签前进、后退或跳转引用时，仅在会话和完整地址均相同的情况下，允许备用文档凭上次握手 ID 接受新端口，并生成新的握手 ID。重载后旧文档失效，备用页超时则新建 iframe。握手 ID 仅用于防止串用，不能替代协议层的访问控制。握手消息不含地址凭证和 IPC 授权值。接收端把每条 bridge 消息当作不可信输入，只允许当前前缀内的导航、经过 `resolve_open_book` 的跨书跳转，以及由 Rust 原生对话框确认的外链。不同书使用不同 iframe，避免同一浏览上下文的 `window.name` 跨书继承。Rust 原生对话框显示规范化后的 URL。凭证绑定窗口加载代次和来源会话，两分钟内仅能提交一次。仅在用户明确选择打开且窗口和会话仍有效时调用系统 opener。

试载引用页与当前页使用不同的沙箱和端口。接管前只处理候选文档的 `ready` 和本次定位请求对应的 `revealResult`，不分派它发出的导航、快捷键或其他动作。提交时复核来源标签、会话、连接和加载代次。旧请求的迟到结果不能接管已切换的文档。

主界面处理已授权的同书 `navigate`（`newTab`）时，用 `fork_session` 取得独立会话再创建标签。Rust 在登记新凭证时复核来源会话和窗口代次。两份凭证分别计入 64 个会话的上限，分别撤销，并且都只授权各自登记的书。

主界面把获授权的同书地址交给 `resolve_page_target`。Rust 复核窗口代次、活跃会话和完整内容前缀，与内容协议共用路径解码、保留目录过滤和条目查找。命令用实际条目路径和原始查询重建同一会话的地址，锚点按书的路径编码解码并重新编码。相对地址、其他会话地址和保留目录均被拒绝。此命令仅授予本地 `main` WebView，并使用同一 IPC 授权值。

关闭会话或重载主界面的撤销生效点是持注册表写锁删除记录。协议响应在读取前确认会话，在交付给 WebView 的 responder 前持同一注册表的读锁复核会话并交付。先撤销时，以 403 替代未交付的内容。先交付时，关闭标签会移除已收到内容的 iframe。跨书打开在注册目标会话的同一次写锁内复核来源和窗口代次。每个会话独立缓存至多四份已改写 HTML（合计 1 MiB），命中也要经过相同的授权和交付复核。两个工作线程处理读取与改写，队列满时返回 503。所有响应含 `no-store`、`no-referrer` 与 `nosniff`，授权拒绝的响应体为空。

## 平台与导航

| 平台 | 主窗口 IPC 初始化（Wry 0.58.2） | 导航拦截 |
| --- | --- | --- |
| macOS WKWebView | 使用 `WKUserScript` 的 main-frame-only 参数。脚本由 WebView 注册，无 HTML 响应注入。 | Wry 的 WK navigation delegate 将顶层和子框架以 URL 传给同一回调，Tauri 没有目标 frame 字段。回调允许主界面文档与格式正确的内容地址，拒绝其他地址。依靠 iframe sandbox 阻止正文发起顶层导航，并以主界面 CSP 限定 iframe 来源。 |
| Linux WebKitGTK | 使用 `UserContentInjectedFrames::TopFrame`。脚本由 WebView 注册，无 HTML 响应注入。 | Wry 的 WebKitGTK navigation-action 回调也只传 URL。采用与 macOS 相同的过滤、CSP 和 sandbox。 |
| Windows WebView2 | Wry 对初始化脚本调用 `AddScriptToExecuteOnDocumentCreated`，子框架也会执行。脚本在 `window === window.top` 和精确主界面地址两项检查后才安装 IPC 函数。WebView2 注册脚本，无 HTML 响应注入。 | Wry 回调绑定顶层 `NavigationStarting`，仅允许主界面文档。子框架的离线限制由主界面和书页 CSP、iframe sandbox 与内容改写共同执行。 |
| Android / iOS | 主窗口内容协议永久返回 501。移动书页使用独立原生阅读视图，无 Tauri 初始化脚本、IPC 或插件。 | 移动主窗口只允许主界面文档导航。阅读视图另行限制父页与当前正文。 |

### 书页网络限制（WP5 H1）

所有平台在文档开始时对所有阅读框架注册[固定脚本](../bridge/offline.js)，将标准、WebKit 和 Mozilla 前缀的 PeerConnection 构造器设为不可写、不可配置的 undefined。脚本只使用 Web 平台对象，不含凭证、标识、消息通道和宿主回调。桌面通过 Tauri 的全帧初始化注册，原有 IPC 初始化单独保留。书页的 CSP 仍允许内联和 eval，增加 `worker-src 'none'`。内容服务在 HTML 分词时处理预连接、DNS 预取、预加载、推测规则、ping 和相关 meta，协议层拒绝传入的 Link 与 DNS 预取覆盖头，并强制 `X-DNS-Prefetch-Control: off`。

- **macOS、Linux** 在主窗口的 WebKit 内容控制器上安装只针对子框架的 HTTP(S)、WS(S)、FTP 拦截规则。编译异步进行，协议工作线程等待最多 5 秒，尚未安装则返回 503。Linux 同时关闭 WebRTC 和 DNS 预取设置。
- **Windows** 的内嵌资源构建设置 WebView2 代理、禁用 DNS 预取、限制主机解析及非代理 WebRTC UDP。开发服务器模式保留原连接方式。命令行参数能否生效取决于运行时，须执行真实 WebView2 回环验收。
- **Android、Windows** 的 HTTP 映射书页要求 Trusted Types，只允许 default 策略。在完成构造器限制的子框架里才注册透传策略，保留旧页的动态脚本、事件和 HTML 写入。策略不承担净化职责。实测 Android 在单独使用文档开始脚本时，初始空框架中的 javascript: 仍可见 WebRTC。加入该 CSP 后，此用例不再回报脚本执行。没有策略的文档可能拒绝旧式写入。
- **iOS** 沿用独立非持久 WKWebView 与内容规则，在首次加载前将脚本装进所有框架的页面世界。固定父页的专用处理器只在原隔离世界、主帧和匹配的视图上处理消息。
- **Android** 独立阅读视图要求 `DOCUMENT_START_SCRIPT`、`PROXY_OVERRIDE` 及全来源的文档开始脚本。预检等待 ProxyController 将进程内 WebView 代理指向 `127.0.0.1:0`，删除隐式绕行，不设直连回退。Rust 问答客户端不使用这个 WebView 设置。缺少能力或注册失败会拒绝挂载。没有新建代理服务。

[完整应用验收](../../docs/WP4_READER.md#书页回环计量)只对固定目标端口计量。它不证明没有 DNS 查询、发往本机代理地址的连接尝试或其他未监测流量。书页与联网代理仍在同一应用权限范围内。主界面的独立联网能力也不在书页测量范围内。

桌面三平台均拒绝新窗口。书页 CSP 限制连接、对象加载与表单提交。Windows 的 Chromium 会拒绝有不透明祖先的嵌套框架通过 `frame-ancestors` 校验。Windows 书页响应保留 `sandbox allow-scripts`，同书嵌入由父页按会话限定的 `frame-src` 和协议层会话校验控制。opener 的 JavaScript 点击处理关闭，Rust 在原生确认后才将外链交给系统。冒烟用例通过 CSP 报告核验站外子框架导航受阻，用 sandbox 的 SecurityError 核验正文无法发起顶层导航。

## IPC 与 Tauri 内置命令

主窗口 capability 限于本地 `main` WebView，逐条列出应用命令。macOS 另设本地 `preferences` 窗口，使用独立授权值，只接受应用文档、窗口操作、偏好读写和下列九条问答管理命令。Rust 过滤偏好键，设置窗口不能读取问答历史、阅读会话、书库或书页。主窗口和设置窗口均不提供旧版数据导入。因为注册的协议可能被视为 Local，应用在 Rust `invoke_handler` 中额外检查主窗口标签和随机 IPC 授权值。该值由初始化脚本封装在可信应用文档的函数中。协议层不使用该值，测试覆盖书页、保留资源、错误和拒绝响应体。调用文件相关命令需要主界面的用户操作。生产 capability、命令表和 TypeScript 契约均无冒烟命令。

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

## WP5.2 内置问答

### 窗口与存储

问答默认关闭。本地 `main` 顶层文档可调用全部 24 条问答命令。macOS 本地 `preferences` 仅增加 `ai_config_get`、`ai_config_set`、`ai_provider_save`、`ai_provider_remove`、`ai_key_set`、`ai_key_clear`、`conversations_clear`、`ai_models_list`、`ai_model_test`。Tauri capability 与 Rust 分派器分别执行限制，窗口使用各自的随机授权值。配置写入成功后以无载荷的 `chimera-preferences` 通知另一窗口。清空会话成功后还向另一窗口发送独立的 `chimera-history-cleared`，供主窗口取消问答并丢弃旧结果。正文 iframe、原生阅读视图及阅读桥都没有问答入口。

书库数据库的迁移 009 保存提供方、问答设置和待清理的凭据账号，迁移 010 按服务保存模型列表。通用设置合并不能修改这些表。至多 50 个提供方，每个提供方至多 256 个模型，预设标识至多 64 个 ASCII 字符。会话和消息单独存入 `app_local_data_dir` 下的 `agent-history/history.sqlite`。Windows 使用本地数据目录。iOS 在打开 SQLite 前将整个目录标为排除备份，失败则拒绝打开。Android 使用系统的 `noBackupFilesDir` 子目录。两端均覆盖 WAL、SHM 和临时日志。会话标题限 1–200 个 Unicode 字符，消息限单条 1 MiB、每会话 500 条且正文合计 32 MiB。读取从最新消息往前，每页至多 4 MiB，按序号升序返回，`next_before` 为下一页的排他上界。

会话列表与随机代次 `epoch` 一起返回。主窗口在允许提问前取得代次，用户点击发送时固定该值，创建和 `agent_grant_open` 都必须提交它。旧代请求返回 `history_cleared`。签发授权先核对历史代次，慢检查后在请求表锁内再次核对，授权绑定该代次。清空先持历史代次锁执行删除，在 SQLite 提交前取得请求表锁，提交成功后在同一临界区换代、撤销全部授权、取消活动请求。提交失败则保留原代次和授权。清空不取会话注册表锁，窗口通知只负责刷新界面。会话 ID 不复用，清空后读取或追加旧 ID 返回 `not_found`。

历史库开启 `secure_delete`。单条删除和清空在同一事务中登记待清理任务，释放请求表锁后执行 `wal_checkpoint(TRUNCATE)`。清空还在截断前执行 `VACUUM` 回收旧版本遗留的空闲页。检查点返回忙或维护失败时在后台退避重试。重开只查询待清理标记，后台继续未完成的步骤。成功截断后按本次任务编号移除标记，随后再截断标记自身产生的 WAL。上述措施减少 SQLite 文件中的残留，不能保证存储介质或系统快照无法恢复。

### 凭据与版本

设置页密码框只经 `ai_key_set` 写入，提交时带开始录入时的 `revision`。Rust 去除首尾空白后仅接受 1–4096 个可见 ASCII 字符。提供方配置发生实际变更时，在写事务内生成新的 128 位随机版本。改名、修改预设、增删或切换模型、变更收藏和思考档位也在此列。恢复原值也换新版本。重复保存同样的内容沿用版本。录入时可显示含协议和有效非默认端口的 `origin`。配置只返回状态 `keyStatus` 和等价的 `hasKey`，不提供密钥读回命令。不读取环境变量中的密钥，不将其写入 SQLite、配置、日志或错误。

凭据账号由提供方 UUID 和规范化 origin 摘要组成。校验版本和写入在同一提供方的独占操作内完成，跨 origin 改址先清理旧凭据，清理失败或超时不提交新地址。删除提供方时在同一事务内撤销选中状态、删除配置并登记待清理账号。后台清理成功才移除记录，重启和读取配置时重试。重新创建提供方使用新 UUID，不会重用旧账号。

系统调用使用独立、有界的阻塞工作线程，最多等待 5 秒。读取超时返回 `credential_unavailable`，查询超时将单个状态标为 `unavailable`。写入、删除和跨 origin 清理超时返回 `credential_pending`，条目保持 `pending`，再次写入返回 `busy`。系统答复后工作线程更新状态、释放占用，macOS 通知两个窗口刷新。配置更新只需要最近的状态快照，停用和取消不等待凭据查询。迟到的状态不得覆盖此后写入的新状态。

- macOS 与 iOS 通过 Security.framework 存取通用密码。状态查询关闭交互且只请求属性，iOS 使用 `kSecAttrAccessibleWhenUnlockedThisDeviceOnly`。
  - macOS 由系统判断新进程能否沿用已有授权。应用标识相同仍可能因临时签名变更而被拒绝。[本机验收包](../../docs/RELEASE_V2.md#macos-本机打包和启动)复用同一签名身份，不放宽条目的访问控制，不修改用户信任设置。旧条目的授权由 macOS 决定。
  - 本机调试签名要求同时匹配调试包标识和本机叶证书。构建工具将私钥经管道导入独立的签名钥匙串，限定系统 `codesign` 签名。签名钥匙串和自动构建用的随机解锁文件同在用户私有目录，目录权限为 0700，文件为 0600。受保护的单位是该用户账号。这里不存模型服务的 API Key。签名后锁回专用钥匙串。
  - [跨构建测试](../../tools/macos-keychain-test/run.sh)在独立临时钥匙串写入合成凭据。测试进程关闭交互，先核对条目存在，再校验读回的内容。用 A 写入、A 复读、B 升级读取、A 回退复读，避免把条目不存在、钥匙串锁定或二进制未更换误判成授权问题。
- Windows 用 `CredWriteW` 写入 `CRED_PERSIST_LOCAL_MACHINE` 通用凭据。先写备用尾段，再切换首段编号，适配长密钥。存在性查询使用 `CredReadW`，系统返回的整条记录可能包含凭据缓冲区，应用仅判断是否成功并立即释放，不访问或复制凭据内容。
- Linux 通过加密会话访问 Secret Service，状态查询只取条目属性。Android 用 Keystore 生成不可导出的 AES 密钥，以账号作附加认证数据，随机 IV 和 AES-GCM 密文存入 `noBackupFilesDir` 的原子文件，状态只检查文件和别名。

### 只读工具与发送前复核

历史记录不授予阅读权限。普通 `search_status` 继续返回启动时的快照。问答使用 `agent_search_status`，按任务的原始范围和窗口代次领取。单书搜索核对原会话和内容身份。书库搜索在启动前记下登记版本，领取时重新打开候选书核验内容哈希，并检查书库可见性和登记变更。已移出、移出再加入、来源被替换的命中都不交付。Rust 先核验书籍，再按书轮流分配至多 8 页。每本书内部保留检索顺序，无命中和不可用的书不占名额，不返回不可用书目清单。

`agent_toc`、`agent_read` 和 `agent_cite` 在读取前和返回前核对授权。引文按折叠空白后逐字匹配，Locator 使用原文和相邻上下文。每轮由本地主窗口通过 `agent_grant_open` 领取随机授权和仍可用的历史来源子集。授权仅留在内存，每窗口保留最近 8 个，清空历史、重载、销毁或启用状态变化时清空。单书授权弱引用原会话，限定书籍 ID。书库授权在同一事务读取登记版本和当时的可见 ID，相同版本共享只读快照，排除之后新增、替换、移出再加入的书。运行时可以用 `agent_scope_check` 提前提示。发送时必须带 `grant` 和含历史在内的全部来源 `books`。三个入口的来源列表均限 256 项，按 12 步、每次检索至多 8 页估算，另为历史和上下文留出余量。Rust 按授权复核每本来源的内容身份、可见性与登记变化，失效即拒绝整批。

来源清单由可信主界面生成，代理不从模型协议中的自由文本推断出处。历史的 `sources` 必须覆盖同轮上下文、引用及各请求的全部原文片段。缺项或授权失效时整个问答只供本地查看，并计入 `omitted`。

发送前、追加消息、创建和重命名会话时检查所有活动书页凭证。扫描原始字节及每层解码结果，保留重复字段和 JSON 键，混合还原 ASCII 的 JSON 转义、百分号转义、HTML 数字实体和能组成凭证或转义的常见命名实体。最多解码 6 层，含末次检查累计输入至多 14 MiB，每层只缩短文本。命中或超限返回 `invalid_input`。这是对隔离书页动态字段的补充。

### 网络与生命周期

问答启用后，用户可提问（`ai_fetch_start`）、获取模型（`ai_models_list`）或测试模型（`ai_model_test`）。两个设置命令允许选择任一已保存的服务，常规提问仍限当前服务和选中模型。所有命令共用以下联网约束。同步 IPC 入口在调度前固定窗口代次与启用代次。登记和实际发送前再次核对，重载、销毁、停用都会撤销活动请求并使未登记的旧请求失效。请求须包含操作开始时的提供方版本。Rust 在读取凭据、联网和发送前复核版本，变化时返回 `provider_changed`。Rust 构造 URL 和请求头，将鉴权头标记为敏感。禁用重试和重定向。提问时核对固定端点和正文中唯一的 `model`，仅返回状态码、host、允许的响应头和分块字节，发现允许返回的响应头或跨块正文逐字回显密钥则中断。

带密钥的问答流在写入 IPC 队列前还会检查解码后的 JSON 字符串，包括错误响应。Rust 按 Chat Completions、Responses、Messages 各自的 SSE 格式跟踪正文增量。正文末尾仍可能是密钥前缀时，暂存相关事件，排除命中后按原顺序交付原始字节。推理片段和各工具的参数分别检查，不会打断正文的连续匹配。命中时终止本次流，向界面返回 `stream_error`。每个请求独立检查，仍受 16 MiB 响应总上限约束。

Chat 兼容服务可以省略后续工具参数的索引。按调用 ID 和索引关联已知调用，两者都缺失时只接受能唯一确定的续传。参数中的 JSON 转义在拼接时再次检查。单次请求至多跟踪 256 个工具调用和 256 个调用 ID，遇到关联冲突、歧义或超限时中断。

获取模型与测试模型仅接受服务 ID、版本和测试所需的模型 ID。Rust 向固定的 `/models` 路径发送 GET，分页只接受游标，最多 8 页、1024 个去重后的 ID，每页最多 4 MiB，合计最多 16 MiB。测试只允许调用服务已配置的非空模型，由 Rust 生成固定的 `Reply OK` 请求，输出上限 16 token，响应上限 256 KiB。两项操作不传入书籍授权、书页、对话或工具。返回前检查原始响应与解码后 JSON 中的密钥回显，界面只接收状态码及模型列表与截断标记，或测试是否通过。

用户发送问题后，工具循环无需再次确认。读取凭据前、读取后及解析本地地址后均检查配置。HTTP/1 客户端完成 TCP/TLS 建连后首次拉取正文，才在阻塞线程复核来源、活动凭证、当前提供方及其版本和启用状态。发送路径的磁盘读取、哈希、数据库查询和网络等待均不占用交付所需的注册表锁。

正文发送的生效点是 `CheckedBody::poll_frame` 向 HTTP 栈交付唯一的数据帧。慢检查开始前记下配置和登记的代次对象。交付时依次持会话注册表读锁、请求表锁，核对原会话、窗口、历史与启用代次、活动请求对象、授权和代次对象，在锁内取走正文。配置写入或书库登记在返回前持同一请求表锁更换代次对象，旧结果必须重验。允许两次重做以容纳接连发生的登记和配置变化，第三次变化返回 `busy`，每个请求在此阶段至多做三次整批哈希。

关书、移动阅读器退出及窗口重载在会话写锁内撤销。移出、重定位和登记替换按受影响的书籍 ID 撤销。撤销时摘除活动请求并唤醒待领取的响应。撤销先完成时，即使连接已建立、慢检查已通过，HTTP 栈也拿不到正文。已经交付的帧可能仍在网络缓冲区中，取消不能收回已交付数据。最终复核后其他程序改写、移动或删除文件不属于应用内撤销，留待下一次复核。

`ai_fetch_start` 只在正文交付已明确成功且响应头通过检查后返回成功。正文交付和提前响应竞争同一份一次性结果。响应先到时返回 `not_delivered`，丢弃响应并唤醒 HTTP 连接，即使稍后继续拉取也无法交付正文，前端不记为已发送。取消、超时、连接中断等无法确定是否送达的请求在内部标为 `uncertain`。界面不显示传输记录。

明文 HTTP、无密钥 HTTPS 和明确指定的本地服务只连接回环、IPv4 私网或 IPv6 ULA。还原 IPv4 映射地址，拒绝含任一非本地候选的解析结果，连接器仅能使用本次校验后的地址，禁用代理和二次解析。`localhost` 和 `.localhost` 即使使用带密钥的 HTTPS，也只给连接器 IPv6 和 IPv4 回环地址，不申请局域网权限，不使用系统代理或外部解析器。带密钥的公网 HTTPS 可以遵循系统代理。五端使用 reqwest、rustls、ring 与 webpki-roots 1.0.10，避免依赖目标设备上的 OpenSSL 或 Android 证书校验器的 Java 初始化，不自动信任系统新增的私有根证书。

Android API 37 在解析明确的局域网目标前申请本地网络权限，包括带密钥的 HTTPS。识别非回环私网 IP、单标签名称以及 `.local`、`.lan`、`.home.arpa`、`.internal` 后缀，排除 localhost 和回环地址。普通公网域名不触发预授权。仅靠域名无法预判自定义公网域名是否由内网 DNS 解析为私网地址。iOS 提供本地网络用途说明。

每窗口至多 2 个活动请求，每请求只允许一个未完成的长轮询。请求体 2 MiB、响应 16 MiB、块 32 KiB、待读队列 8 块。连接 15 秒，首个响应头和流空闲各 120 秒，总时限 10 分钟。返回响应头后 60 秒无轮询则释放，等待中的轮询计为有人读取。取消信号独立于数据队列，先于 start 到达的取消编号保留 10 分钟。应用不创建 Tauri Channel。

## WP4.1a 移动端书页隔离（已实现并通过独立安全复审）

**当前行为（2026-12-19 更新）**　iOS 和 Android 主窗口的 `CONTENT_ENABLED` 永久保持为假，Tauri 主窗口的 `chm` 回调直接返回空的 501（`text/plain`）且不启动桌面工作队列，移动目标编译时断言主窗口开关保持关闭。独立同级原生阅读视图（`chimera_mobile_reader`）已按本节方案与 [WP4_READER.md](../../docs/WP4_READER.md) 在 iOS/iPadOS 与 Android 常规构建中正式启用：四项 `reader_*` 命令仅授予移动端本地 `main`，且每代主窗口必须先完成实例 0 无资源预检后才开放阅读会话与 `window.chimeraNativeReader = 1`；预检失败或未就绪时仍返回 `content_unavailable`。以下为隔离架构设计详情。

### 建议采用一个独立的系统 WebView

保留 Tauri 2.13.0 / tauri-runtime-wry 2.13.0 / Wry 0.58.2 的 `main` 作为唯一移动应用界面。在相同原生容器里按需创建一个同级阅读视图，只显示当前会话。它用原生构造器创建，不加入 Tauri WebView 列表，不复制主视图配置、初始化脚本、消息处理器、插件、IPC 或 capability。两视图可以共享系统渲染进程，隔离依据是独立的加载器、授权与文档上下文。

| 层 | 可持有的数据和职责 |
| --- | --- |
| 主界面与 Rust | 主界面持有现有应用命令权限。Rust 管理书、会话、视图绑定、路径解析和交付，主界面保留标签、历史、定位、主题和全部操作判定。移动端 `main` 永远不呈现书页。 |
| 原生阅读视图的固定顶层 | 包内最小 HTML 和固定转发脚本，只承载一个 `sandbox="allow-scripts"`、`referrerpolicy="no-referrer"` 的 iframe。只接收本次绑定的正文地址、布局及桥接数据，不能发出应用命令。 |
| 书页和子框架 | 只读取本次绑定的 CHM 和 `_chimera/bridge.js`。沿用 [bridge v1](../bridge/protocol.ts) 的不透明 origin 和每次加载独立的 MessagePort。书页能看到自己的地址，不能选择原生视图、会话或消息接收方。 |

这样可以复用现有 HTML/CSS 改写、框架相对地址和握手。代价是多一个系统视图、一层消息转交和原生布局同步。复用主窗口的 iframe 或再建 Tauri 窗口仍需处理上表的 Local 分类和 Android 初始化回退。只要求 `DOCUMENT_START_SCRIPT` 无法解决前者。将正文直接作为顶层还会失去现有父帧握手和 iframe 沙箱。本方案不启动本机监听服务，不解包到磁盘，不使用文件 URL 或将正文送入 UI。

### 两端的最小原生实现

宿主在 `main` 就绪后用锁定版本的 `with_webview` 取得挂载位置。iOS 用 `PlatformWebview::inner()`、`view_controller()` 定位父容器，Android 用 `jni_handle().exec` 在视图线程取得 Activity 和主视图。仅在回调内借用平台对象，原生侧负责同级视图的创建、裁剪、销毁。后续平台工作包需接入 Swift 和 Kotlin 源文件及其 Rust 链接入口，不能替换主视图的 delegate、WebViewClient 或 IPC 实现。

**iOS / iPadOS 17+**

1. 新建 `WKWebViewConfiguration`、[非持久数据存储](https://developer.apple.com/documentation/webkit/wkwebsitedatastore/nonpersistent%28%29)和独立 `WKUserContentController`。先确认自定义 scheme 未被系统占用，再分别注册 [WKURLSchemeHandler](https://developer.apple.com/documentation/webkit/wkurlschemehandler)。`chimera-reader://localhost/index.html` 只返回固定顶层，`chm://localhost/<BookId>/<会话凭证>/…` 只交给绑定的 Rust 内容服务。主视图不注册阅读外壳。
2. 在首次加载前编译并安装 [WKContentRuleList](https://developer.apple.com/documentation/webkit/wkcontentruleliststore/compilecontentrulelist%28foridentifier%3Aencodedcontentrulelist%3Acompletionhandler%3A%29) 阻断 HTTP(S) 等网络加载。导航 delegate 限定首个顶层和本会话子框架，拒绝新窗口、下载、系统跳转和权限请求。自定义 scheme handler 只负责自定义协议，不能拦截系统的 HTTPS。
3. 固定转发脚本用 [仅主帧的 WKUserScript](https://developer.apple.com/documentation/webkit/wkuserscript/init%28source%3Ainjectiontime%3Aformainframeonly%3Ain%3A%29) 在单独的 `WKContentWorld` 运行。只在该世界注册[专用消息处理器](https://developer.apple.com/documentation/webkit/wkusercontentcontroller/add%28_%3Acontentworld%3Aname%3A%29)，仍逐次核对视图对象、`frameInfo.isMainFrame`、固定文档地址和代次。原生下行用同一世界主帧的固定函数和结构化参数，禁止把数据拼进脚本。销毁时移除处理器。
4. [WKURLSchemeTask](https://developer.apple.com/documentation/webkit/wkurlschemetask) 的 start 在主线程登记任务后异步读书。回到主线程按任务身份取回已复核的响应，交付 `HTTPURLResponse`、数据、完成，错误只结束一次。stop 同步移除任务并取消 Rust 请求，已停止的任务不再接收任何回调。每次发送前检查任务仍存活，不能把已排入主线程视为交付。

**Android API 29+**

1. 新建 `android.webkit.WebView` 和专属 client，启用脚本供 bridge 使用。[WebSettings](https://developer.android.com/reference/android/webkit/WebSettings) 关闭文件和 content 访问、DOM 存储、网络加载与缓存复用，禁止混合内容、下载、外部 Intent、新窗口和权限授予。保留系统安全设置，不改全局 Cookie、Service Worker 或缓存。WebView 进程级代理配置见上文。不得加入 `addJavascriptInterface`、Wry 初始化脚本或 HTML 回退。
2. [shouldInterceptRequest](https://developer.android.com/reference/android/webkit/WebViewClient#shouldInterceptRequest%28android.webkit.WebView,%20android.webkit.WebResourceRequest%29) 仅在初始主帧请求提供包内 `http://reader.localhost/index.html`。子资源沿用 `http://chm.localhost/<BookId>/<会话凭证>/…`，在本视图内精确匹配后按 `chm://localhost` 语义解析。两者均为进程内虚拟地址，不做 DNS、套接字、重定向或网络兜底。其他交给回调的请求返回本地拒绝响应，不能返回 `null`。顶层导航还由 `shouldOverrideUrlLoading` 和宿主发起加载前的校验限制。该回调和资源拦截各自覆盖有限，仍需沙箱、CSP 与 `blockNetworkLoads=true`。若某版本在此配置下不能加载虚拟地址，保持关闭。
3. 初始顶层加载成功、尚未创建 iframe 时，用 [createWebMessageChannel 和 postWebMessage](https://developer.android.com/reference/android/webkit/WebView#postWebMessage%28android.webkit.WebMessage,%20android.net.Uri%29) 把一个端口仅交给精确的 `http://reader.localhost`。顶层只接受这一次初始化，关闭窗口消息监听后才挂载 iframe。原生端口与书页端口分离，均随视图失效。重建 Activity 时重新创建，不恢复 WebView 历史。
4. 资源回调在非 UI 线程限时等待 Rust 处理，返回 [WebResourceResponse](https://developer.android.com/reference/android/webkit/WebResourceResponse)，分开设置 MIME、字符集、状态码、固定非空原因短语、响应头和只读流。超时取消并返回空 503。流关闭、视图销毁或失去绑定时释放原生句柄，后续读取终止。禁止 UI 线程同步等待队列或调用 JavaScript 等待响应。

### 宿主和 Rust 边界

下表是待编排者确认的最小操作集，名称用于设计讨论。书页不持有这些入口。现有 `open_book`、`fork_session`、`resolve_open_book`、`resolve_page_target` 和关闭会话的语义保持不变。

| 边界 | 输入与输出 | 校验和归属 |
| --- | --- | --- |
| 已授权的 `main` → Rust | 挂载（会话、已解析页面）、更新（视图编号、递增序号、布局或页面）、卸载、发送 `HostToContent`、轮询有限批次的 `ContentToHost` 与布局确认 | 复用主窗口授权，按窗口代次检查会话和页面前缀。宿主分配视图编号、文档代次，调用方不能指定加载器、目标窗口或任意脚本。沿用轮询，不引入 Tauri Channel。 |
| Rust ↔ 原生视图 | 创建、放置、隐藏、释放，收发带文档代次的类型化消息。宿主仅把绑定的 URL 交给固定顶层设置 iframe。 | 绑定来自原生实例和宿主注册表。布局、系统返回等原生事件与正文消息分队列。阅读视图无命令分派器，不能转交任意 invoke。 |
| Swift / Kotlin ↔ Rust 资源适配器 | 请求（原生绑定句柄、请求编号、方法、原始 URI、Range）、取消、领取响应（状态、头、只读字节）、释放 | iOS 通过私有 C ABI，Android 通过私有 JNI。句柄只在原生侧使用。传入数据有长度上限，异步使用前复制。响应由 Rust 持有，按句柄限量读取、显式释放一次，取消及释放幂等。禁止传文件路径、任意头、IPC 授权值或任意回调地址。 |

**主窗口协议和阅读会话分别授权**　移动主窗口的内容协议和正文导航始终关闭。将来的独立阅读后端须经评审后单独接入，不能翻转 `CONTENT_ENABLED` 或把原生请求伪装成 `MAIN`。由宿主把 `open_book` 和派生会话的前置条件改为“该平台有已评审且就绪的阅读后端”，保留主窗口协议、导航和工作队列的独立限制。每个平台默认无移动后端。先在不可见视图中确认原生适配器、离线规则、固定顶层、原生端口和随包 bridge 就绪，之后才允许打开或派生移动会话。未评审、能力缺失、初始化失败或失去就绪状态均返回 `content_unavailable`，释放未完成的绑定和会话，不退回应用 iframe、网络或文件加载。资源错误与单页 404 不改变应用权限。

**绑定与顺序**　宿主保存 `(窗口代次, 容器实例, 会话对象, 文档代次)`。每条消息在 v1 载荷之外由发送适配器附加本次绑定编号和单向递增序号，接收端用本地登记的完整绑定复核。两方向分别计数，过期、重复、倒序或属于旧端口的消息直接丢弃。丢失必要握手或控制确认则隐藏并重新绑定。布局另用单调版本号，延迟到达的显示确认不能覆盖后发的隐藏。原生请求编号在绑定内唯一，不能用 URL 取代任务身份。切换代次时废弃全部旧序列，编号耗尽时重建绑定，不循环复用。

**会话、切书与撤销**

1. Rust 在现有注册表内把一个原生绑定关联到窗口代次、原生实例代次、唯一的 `Arc<Session>` 和 BookId。路径里的凭证只用于匹配该会话。无论是否同书，不能仅按凭证查找另一个活跃会话。新标签仍用 `fork_session`，跨书仍由 `resolve_open_book` 在登记时复核来源。每次文档替换都关闭旧端口、推进文档代次并取消旧任务。
2. 切书前限时请求位置，隐藏视图并撤销旧绑定，销毁旧 WebView 后再绑定新实例。后台标签仅保留逻辑会话和阅读状态，不能继续读资源或提交消息。切回时重新绑定、重新握手，用 Locator 和原始 query 恢复。同一文档正常调整尺寸不换会话。
3. 读取前和交付时都核对实例、代次、会话对象、前缀及未取消的请求。复用 `Sessions::prepare` 和 `complete` 的读取与复核逻辑时，先拆出不依赖 Tauri 标签的公共部分。工作线程只发布待领取结果，不能把入队作为交付。原生端实际领取头或每段字节时在注册表读锁内复核并完成有限复制，再解锁调用平台 API。平台侧将失效通知和发送串行化，发送前再次检查任务。锁内不执行 UI、阻塞 I/O 或重入 Rust。
4. 关闭会话、窗口重载、视图销毁或渲染进程退出时，写锁内撤销对应绑定、取消待交付结果，窗口重载另调用 `clear` 推进代次。撤销先完成则未交付响应为空 403，已停止的任务直接丢弃，已开始的流不再交付后续字节。已交付的页面随旧视图移除。进程或 Activity 重建后只按 BookId、Locator 和 query 重新打开，禁止持久化内容 URL、握手值或端口。

**资源和消息**

- 虚拟地址先核对完整 scheme、authority 和本次会话前缀，保留原始转义、空查询与无查询的区别，片段只供定位。Rust 统一调用 `address`、`request_range`、`ContentService` 和响应构造逻辑，路径只解码一次。仅允许 GET / HEAD，其他方法 405。HTML、CSS 全量改写并忽略 Range。二进制资源支持单段 206、无效区间 416，保留 `Content-Range`、`Accept-Ranges`、`Content-Length`。HEAD 只交付对应 GET 的头。保留资源仅提供随包 bridge，禁止冒烟资源及任意文件读取。
- 固定顶层的 CSP 只允许包内固定脚本、样式和平台对应的精确内容 origin，禁止连接、表单、对象、worker 及外部嵌入。完成绑定前不创建 iframe，绑定后由加载器逐请求限定本会话前缀。正文保留本文的响应头、`sandbox allow-scripts`、会话级资源和嵌套框架前缀、`connect-src 'none'`，再禁用 worker。iOS 的 `frame-ancestors` 使用阅读外壳和内容 origin，排除应用和开发 origin。Android 沿用上文 Chromium 的不透明祖先处理，依靠父帧限定、沙箱和每次请求的原生绑定。拒绝响应为空且不可缓存，不开放 CORS。
- 固定顶层每次 iframe load 都重新执行 v1 握手。只转发当前端口、当前代次的白名单消息，不转发普通窗口消息。转发前限制结构、长度、频率和队列总字节，合并连续位置及滚动状态。主界面仍走 [结构校验](../ui/src/bridge/validate.ts) 和 [contentHost](../ui/src/state/contentHost.ts)，复核活动绑定、请求编号和权限，按会话补 BookId。跨书、KLink、同书和外链继续按协议顺序判定，外链仅经既有原生确认流程。书页消息不能充当原生布局确认、系统返回事件或挂载指令。

### 与主界面的布局和输入同步

- **放置**　UI 保留一个空白阅读矩形。尺寸观察、滚动、键盘、安全区或 `visualViewport` 变化后，每帧最多发送一份视口原点、尺寸、阅读矩形、裁剪区、可见性和布局序号。原生用主视图实际可见范围按两个方向分别换算 CSS 像素到点或物理像素，扣除视口偏移，安全区只计一次。拒绝非有限值、空区域和过期序号。先隐藏，待当前代次的布局与文档均确认后再显示并允许触摸。
- **遮罩**　原生同级视图位于应用 DOM 上方，CSS 层级不能遮住它。顶栏、工具栏、页末卡片和返回对话按钮由主界面绘制，按实际覆盖矩形裁剪原生容器并同步命中区域。页末按主题预留空白，裁剪不改变内部滚动视口，避免反复触发 `atEnd`。无法矩形裁剪的浮层、模态框、转场或失焦先请求隐藏，收到原生隐藏和禁用输入的确认后再展示遮罩。恢复时重测，超时保持隐藏。
- **手势与返回**　垂直滚动、文本选择和可横滚表格归正文，沿用 v1 的 `scroll` 和 `swipe`。宿主独占系统边缘手势，取消相应正文滑动，每次手势只提交一次历史操作。禁用 WebView 自带历史手势，按 [DESIGN §5.3](../../docs/DESIGN.md) 先关浮层，再处理引用返回对话、阅读历史和上层路由。左上角直接返回上一层，预测性返回只在提交时更新。v1 没有空白点击消息，最小实现保留主界面的显隐按钮，不根据任意原生点按猜测链接或选区。空白点击需后续单独确定适配方式。
- **旋转与辅助功能**　旋转、分屏或折叠时先隐藏，保存 Locator 和活动页，等待新布局序号确认。外壳切换不恢复旧的原生历史。可见时给正文容器设置阅读标签和合理的焦点顺序，隐藏时关闭交互并从 VoiceOver / TalkBack 的可访问树移除，焦点交还主界面的触发控件或对话框。恢复时只让当前正文参加遍历，支持系统字号、外接键盘和可见的返回控件。

### 开销与启用条件

包内新增的是平台适配代码和最小顶层资源。复用系统 WebView、现有 Rust 内容服务与单份 bridge，无新浏览器内核、服务进程或第二份 UI。按相同架构及发布配置对比 IPA / 分架构 APK 大小。运行时多一份视图、文档树和渲染缓冲，按一个活动阅读视图预算，禁止每个标签常驻一个实例。既有 HTML 缓存上限为每会话 1 MiB，64 个会话合计可达 64 MiB。单份改写结果或资源上限也是 64 MiB，两个工作线程和队列长度不能约束已完成、尚未领取的总字节。移动端应先限制并发与在途总字节，使用分块交付，后台清空非活动页缓存，内存压力下释放视图并用 Locator 重建。禁止通过 JSON 或 Base64 复制整份正文。

**独立评审和分端验收后才可启用**，一端通过不自动启用另一端。需核对主窗口仍禁用、阅读视图无应用入口、离线规则与队列就绪、关闭与取消顺序，再在各端最低支持版本和当前版本验证。以 A 层 `basic-utf8`、`anchors`、`cross-book-a/b` 核对脚本握手、图片及单段 Range、同书双开、切书、重载、取消与恢复。嵌套框架需另备合成样本。另验收遮罩无穿透、边缘返回、旋转、折叠、键盘和读屏。按 [PRD §8](../../docs/PRD.md) 记录冷启动到可读时间（< 3 s）、稳定阅读内存（< 300 MB）及连续切书峰值，分别列出宿主与可归属的渲染开销。只记录汇总值。当前没有移动端实测值。

当前在桌面用 `cargo test -p chimera-app --lib protocol::tests::mobile_content` 运行合成样本。它覆盖两种移动策略的关闭行为和桌面协议对照，不运行原生 WebView，也不构成启用依据。

## 桌面验证

`smoke`、`mobile-reader-test-host` 和 `reader-network-smoke` 都要求调试断言，发布构建启用其中任一功能将编译失败。

`--features smoke` 且 `CHIMERA_SMOKE=1` 时，Rust 按固定阶段统计协议的会话判定及 HTTP 状态、命令是否进入应用 handler 及授权判定、导航决定。统计不含书名、URL、请求参数、凭证或内容。同书 script、iframe 和 fetch 各有成功对照，跨书负例要求 Rust 收到请求并返回 403。导航检查同时要求书页的站外 CSP 拒绝，以及 Rust 拒绝合成的顶层导航并允许主界面重载。重载后复核原会话已经失效。

应用 IPC 对照验证带授权调用成功、缺少授权调用被 Rust 拒绝。macOS 和 Linux 要求合成书页中不存在 Tauri 调用入口。Windows 用保留独立书页 origin 的合成子框架通过 Tauri 自定义协议调用应用和核心插件命令，分别核验 Rust 授权拒绝计数和 ACL 返回。另在保持生产 sandbox 的合成书页中触发 Tauri 原有的 postMessage 回退，在合成页记录 Tauri 调用 WebView2 原生发送函数的正向证据，同时要求应用 handler 计数保持不变。Wry 只给顶层消息事件注册 IPC handler，WebView2 将子框架消息投递至独立事件。子框架测试用的 CSP 和 origin 设置仅用于合成探针，WebKitGTK 也仅在冒烟启用探针 fetch 所需的 scheme CORS。

任一探针超时都判定失败。窗口提前销毁、事件循环提前结束或超时会输出固定原因并以非零状态退出。三平台 CI 同时要求退出码为 0、日志含完整最终 PASS 行且无 FAIL 行。CI 使用 A 层样本，本机可另外验证基准书。
