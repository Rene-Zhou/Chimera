# WP5 内置问答共享契约

> 配套：[PRD §6.8、§7](PRD.md) · [架构 §7](ARCHITECTURE.md) · [设计 §4.13](DESIGN.md) · [开发计划](DEV_PLAN.md)
> 线格式以 [`app/ipc/agent.ts`](../app/ipc/agent.ts) 为准，运行时与界面的接口以 [`app/ui/src/agent/types.ts`](../app/ui/src/agent/types.ts) 为准。本文规定两者无法表达的行为。

## 1. 技术验证结论（2026-12-24）

采用 Vercel AI SDK 7，不切换到 `rig`。Chat Completions、Responses、Messages 三类接口的自定义 `fetch`、流式工具循环和取消在 Playwright Chromium 与 WebKit 上全部通过（48/48）。最低版本的 iOS 与 Android 原生宿主尚未验证，列入 WP5.2 联调。

| 项 | 决定 |
|---|---|
| 依赖 | `ai@7.1.20`、`@ai-sdk/openai@4.0.144`、`@ai-sdk/anthropic@4.0.128`、`zod@4.6.7`，锁定精确版本。只有兼容服务确有需要时才加 `@ai-sdk/openai-compatible` |
| 体积 | JS 增加约 904 KB（gzip 219 KB），必须动态导入，不进入首屏包 |
| 兼容 | 加载 SDK 前补齐 `AbortSignal.any`（iOS 17.0–17.3 缺少）。缺少流或解码能力时，问答显示为不可用，不影响阅读 |
| CSP | 主界面禁止 `eval`。技术验证未覆盖此项，WP5.1 须在正式 CSP 下验证，并为 zod 关闭 JIT |
| 传输 | 前端轮询，不使用 Tauri Channel（见[桌面安全设计](../app/src-tauri/SECURITY.md)） |
| 重试 | SDK 设 `maxRetries: 0`，Rust 也不重放，避免重复计费 |

## 2. 请求代理 `ai_fetch_*`

1. 前端只传提供方编号、端点枚举和请求体。URL、请求头和鉴权都由 Rust 从已保存的配置生成，前端提供的头全部丢弃。
2. 端点路径固定：`chat` → `/chat/completions`，`responses` → `/responses`，`messages` → `/messages`。
3. `chat` 与 `responses` 使用 `Authorization: Bearer`，`messages` 使用 `x-api-key` 和 `anthropic-version: 2023-06-01`。
4. 每次发送须带用户确认去向时的配置版本 `revision`。Rust 在读取 Key 和联网前核对，不符返回 `provider_changed`，整轮问答终止，由用户重新确认后再发。
5. 仅允许 `https`。明文 `http` 仅限回环与私有网段，须检查实际连接的地址，避免域名解析绕过。不跟随重定向。
6. 上限：请求体 2 MiB，响应 16 MiB，单块 32 KiB，待读队列有界。连接 15 秒，首字节 120 秒，流空闲 120 秒，总时长 10 分钟。60 秒无人轮询即释放。
7. 主界面重载、窗口关闭或 AI 被停用时，取消全部活动请求，此前发起但尚未登记的请求也不得在之后发出。取消可以先于对应的 start 到达。
8. 日志与错误不得含 Key、请求体、响应体或完整 URL。

9. **发送时复核**：每次发送须带本轮授权 `grant`、正文全部来源书 `books` 和确认状态 `confirmation`。Rust 在读取 Key、解析域名之后，写出请求正文之前，再次核对启用状态、`revision`、授权、来源书和当前的发送前确认设置。前端的检查只用于尽早提示。
10. 关闭书、移出书库、停用问答、开启发送前确认或修改提供方的操作一旦成功返回，此后不得再开始发送与之冲突的请求。关闭书或移出书库同时取消来源含该书的活动请求。
11. 请求体与会话正文不得含有效的书页会话凭证，Rust 发现即拒绝。

## 3. 提供方配置与 Key

- 配置存于 SQLite 独立表，不进入通用 `settings`，`settings_merge` 无法修改。
- **Key 只写不读**（首要用户 2026-12-24 确认，参考 Zed）：在设置页的密码框录入，旁边显示目标 origin（含协议），由 `ai_key_set` 交给 Rust 写入系统钥匙串。界面此后只显示是否已保存，可以替换或删除，没有读回命令。
- 密码框使用非受控输入，关闭自动填充、拼写检查和自动更正。提交时取值并立即清空，成功、失败或关闭页面都不保留。Key 不得进入 Zustand、localStorage、错误信息、日志或测试快照。
- `ai_key_set` 须带上开始录入时的 `revision`，Rust 核对与当前配置一致后才写入，防止录入期间另一窗口改了地址或协议。
- 单个条目状态未知时标为 `unavailable`，不影响读取配置、停用问答和删除提供方。查询状态不读取密钥明文。
- 与 Zed 不同，不读取环境变量中的 Key，避免在用户不知情时使用。
- 钥匙串条目绑定提供方编号和 origin。改动 scheme、host 或 port 即删除旧 Key，避免把 Key 发往新地址。
- 桌面使用系统钥匙串（macOS Keychain、Windows Credential Manager、Linux Secret Service），iOS 使用 Keychain（仅本机、解锁后可用），Android 使用 Keystore 加密后存于应用私有目录并排除备份。
- 写入或删除等待超时时返回 `credential_pending`，结果未定，操作之后仍可能生效。界面不得显示为“没有保存”，`keyStatus` 保持 `pending` 直到系统答复。
- 钥匙串不可用时返回 `credential_unavailable`，不得回退到明文存储。
- 没有 Key 的回环或私有网段服务允许发送且不带鉴权头，其他服务返回 `credential_missing`。
- macOS 独立设置窗口只获得 `PREFERENCES_AGENT_COMMANDS` 所列命令。

## 4. 只读工具

| 工具 | 后端 | 说明 |
|---|---|---|
| `search` | `search_start` / `agent_search_status` | 范围与会话一致，至多返回 8 页 |
| `read` | `agent_read` | 单次至多 8000 字符 |
| `toc` | `agent_toc` | 前端按深度和关键词裁剪后再交给模型 |
| `cite` | `agent_cite` | 逐字核验引文并生成 Locator |
| `open` | 仅记录建议 | 模型只能建议打开已签发的引用，界面显示按钮，用户点击才打开 |

- 范围由界面固定，模型参数中没有范围字段。Rust 每次重新检查书是否在范围内。每轮提问开始时用 `agent_grant_open` 取得授权，发送时由 Rust 按授权复核已收集原文的全部书，范围已撤销则终止本轮。
- 单个回答至多 12 步，工具返回合计至多 60000 字符。
- 工具返回和用户附加的上下文统一包进不可信数据标记。标记带每次提问随机生成的标识，数据内的 `<` 须转义，书中文字无法伪造边界。
- 没有写文件、执行命令、访问网络或读取设置的工具。

## 5. 引用与回答

1. 模型先 `read`，再以逐字引文调用 `cite`，成功后得到编号，在正文写 `[^n]`。
2. 运行时只保留本次已签发的编号，其余标记移除。界面只为 `citations` 中的条目生成卡片。
3. 找不到依据时，模型在首行单独输出 `[[CHIMERA_NOT_FOUND]]` 并用提问语言说明，运行时隐藏标记及其流式前缀，判为 `not_found`，有已核验引用时优先判为 `cited`。既无引用又无声明的回答标为 `uncited`，界面显示警示。
4. 回答按受限 Markdown 渲染为文本节点：不支持 HTML 和图片，链接只显示文字。
5. 预览与实际发送的工具数据由同一份结构化数据生成，凡发送的书中字段都须计入。每次 HTTP 请求前都生成 `OutgoingRequest`，工具循环的后续轮次也包含在内。开启“发送前显示原文片段”时，凡有新片段就先征得同意。历史从最近一轮起按完整问答保留至多 40000 个 Unicode 字符，跳过未完成或无有效正文的轮次，每次请求用 `OutgoingRequest.history` 记录实发历史的消息数和字符数。
6. 回答保存依据的全部来源书 `sources`，含所带历史的来源。来源书已不在范围内的历史轮次不再发送，但仍可在本机查看。
7. 确认框与已发内容清单须能展开查看每段原文的全部发送字段：书籍标识、路径、标题与正文。
8. 单条回答的渲染须有预算，超出或出错时降级为纯文本，不得影响阅读界面。

## 6. 会话存储

提供方与问答设置存于书库数据库。会话与消息含书中原文，单独存于本地数据目录的数据库，不进入 Windows 漫游配置，并排除 iOS 与 Android 备份。会话按 4 MiB 分页读取。移出书库不删除会话，回跳时书已不在则提示。用户可以删除单个会话或全部清空。

- 清空后换新 `HistoryEpoch`。清空前开始的创建、读取和写入全部作废，主窗口同时取消进行中的问答并清空当前对话，独立设置窗口发起时也一样。
- 数据库启用 `secure_delete`，删除后截断 WAL。界面只说明从 Chimera 中删除，不声称磁盘内容无法恢复。

## 7. 工作包与独占范围

| WP | 执行者 | 独占范围 |
|---|---|---|
| 5.2 后端 | GPT 6.3 Astra / xhigh | `crates/`、`app/src-tauri/`、`app/ipc/`（线格式样本与测试）、`Cargo.lock` |
| 5.1 运行时 | GPT 6.3 Astra / high | `app/ui/src/agent/`、`app/ui/package.json`、`pnpm-lock.yaml`、`app/ui/tests/agent/`、`app/ui/vite.config.ts`、`app/ui/playwright.config.ts`、`tools/agent-eval/` |
| 5.3 与 5.5 界面 | Claude Opus 5.6 / high | `app/ui/src/` 其余部分、`app/ui/tests/e2e/`、`docs/DESIGN.md` §4.13 与 §4.15 |
| 5.6 书页网络隔离 | GPT 6.3 Astra | `app/bridge/`、书页协议与原生阅读宿主、`crates/chimera-content/`、`tools/mobile-*`、CI 计量步骤 |
| 5.5 预设与兼容冒烟 | 预设表随 5.1，冒烟在集成后 | `app/ui/src/agent/presets.ts` |

契约文件（`app/ipc/agent.ts`、`app/ui/src/agent/types.ts`）只接受向后兼容的增量。破坏性改动先回报主代理。

集成后另行安排独立安全评审，范围含 capabilities、`ai_fetch`、钥匙串、Key 录入和提示注入防护。评审通过前不发起 `phase-5 → v2` 的 PR。

## 8. 首次安全评审（2026-12-24）

结论为暂不合入，4 项高危：移动端书页可经 WebRTC 与预连接产生网络流量（H1）、录入 Key 期间切换协议（H2）、确认后发送地址可变（H3）、移出书库的书仍可能进入请求（H4）。H2–H4 与中危项的修法已写入上文契约，运行时与后端已合入 `phase-5`，待复审。

H1 由 WP5.6 处理，已合入 `phase-5`。实测发现 macOS 桌面书页也有同样的泄漏。同一份样本向本机随机 TCP 与 UDP 端口发起连接，修复后 macOS、iOS、Android 在问答关闭和开启时收包均为 0（修复前三端均非 0）。做法见 [WP4_READER.md](WP4_READER.md) 与 `app/src-tauri/SECURITY.md`。尚未覆盖的部分：

- Windows 与 Linux 尚未编译和运行，由 `ci-v2.yml` 的「桌面书页回环计量」步骤验证。
- 计量只覆盖回环地址，未测 DNS 查询。隔离由 WebView 引擎设置与脚本共同实现，没有操作系统级的断网保证。首要用户已确认接受此方案（2026-12-24），不拆分独立的无网络阅读进程，以保留旧书脚本的兼容性。
- 移动端结果来自 WP5.6 分支，还需在集成后的完整安装包上复测。复测通过前不发起合入 `v2` 的 PR。

### 复审（2026-12-24，基于 `1b55670`）

结论为暂不合入。H1（限已测路径）、H2、H3 已修复。阻断项 3 个，根因都是授权与确认只在前端判断，发送时没有复核：

- **H4-A**：范围复核之后、发送之前关闭书或移出书库，原文仍会发出。
- **H4-B**：历史回答中的引文没有记录来源，书移出后仍随新提问发出。
- **H5**：在独立设置窗口开启发送前确认后，主窗口刷新完成前仍可直接发送。

中危：书页会话凭证经 `document.title` 进入请求（M1）、清空历史的竞态（M2）、删除后磁盘残留（M3）、凭据超时提示错误（M4）、超长列表使界面清空（M5）、确认清单缺少路径与书籍标识（M6）。低危：带 Key 的 `https://localhost` 未固定地址（L1）。修法见 §2 第 9–11 条、§3、§4、§5 第 6–8 条和 §6，修复后做针对性复审。

## 9. 验收

- 已保存的 Key 无法从 WebView 读回，也不出现在 SQLite、日志和错误中。未配置的端点、重定向和跨 origin 复用 Key 均被拒绝。
- 对抗性注入样本不会触发越权工具、范围外读取或伪造引用。
- 每个预设在本地兼容模拟服务上完成一次带工具调用的问答。真实服务的冒烟需要首要用户提供测试 Key。
- 在 iOS 与 Android 原生宿主上完成一次流式问答和一次取消。
- 👤 首要用户验收问答面板。验收通过前不发起 `phase-5 → v2` 的 PR（首要用户 2026-12-24 要求）。
