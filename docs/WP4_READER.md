# WP4.1p 移动阅读视图接入契约

> **状态更新（2026-12-19）**：Phase 4 转正（WP4.4a/b/c + WP4.3 + WP4.2b）与独立安全复审（**PASS**）均已完成并合入 `phase-4`。移动原生阅读器已在常规 iOS/Android 调试包与分发包正式启用，前端轮询/更新/布局超时期限已统一对齐 Rust 2 秒交接期限（`COMMAND_LIMIT = 2500 ms`）并按挂载代次隔离，所有异常卸载路径由统一的 `removal` 占用与 `stalled` 恢复兜底。
>
> **现行跨端契约**：
> 1. **主窗口隔离不变**：移动端 `CONTENT_ENABLED = false` 永久保持，主窗口 `chm://` 永远返回 501 且不启动闲置桌面工作线程；四项 `reader_*` 权限仅由 `build.rs` 追加到移动构建的本地 `main` capability（不给桌面、`preferences` 或书页）。
> 2. **编译门控**：`build.rs` 在 `CARGO_CFG_TARGET_OS` 为 `android` 或 `ios` 且启用 `mobile-reader-runtime` + `custom-protocol`、未启用 `smoke` / `mobile-reader-test-host` 时设置 `cfg(chimera_mobile_reader)`；已移除 `book.rs` 样本硬校验，允许打开任意合法 CHM 文件。仍要求每代主窗口先完成实例 0 无资源预检再暴露 `window.chimeraNativeReader = 1`。
> 3. **内存压力跨端约定**：
>    - iOS C ABI（`ReaderPort.h` / `ios/abi.rs` / `ReaderStream.swift`）：`ReaderOp.trimMemory = 16`（主线程同步调用，无载荷，返回 0），由 `UIApplication.didReceiveMemoryWarningNotification` 触发。
>    - Android JNI（`android.rs` / `AndroidPort.kt` / `ReadingFlow.kt`）：`AndroidPort` 暴露 `trim_memory(owner: Long)`（`(J)V`）与 `activity_destroyed(owner: Long)`（`(J)V`），由 `ComponentCallbacks2.onTrimMemory` 与 Activity `onDestroy` 幂等触发。
>    - Rust `Runtime::trim_memory` 在视图线程仅做代次核对与轻量本地收缩，并通过后台原子合并任务异步调用 `Sessions::trim_memory()` 释放 HTML 页面缓存与 CHM LZX 块缓存，不阻塞视图线程。

[独立 TS 类型](../app/ipc/mobile-reader.ts)与 [Rust 镜像](../app/src-tauri/src/protocol/mobile/contract.rs)约定四个命令，[线格式向量](../app/ipc/mobile-reader-samples.json)只含合成数据。

## 书页回环计量

WP5 增加了问答联网权限。移动预检与实际挂载的私有原生 Init 控制对象新增 `offline` 固定脚本字段，仅供原生 WebView 注册。原生向父页发送的 `text`、书页 bridge、IPC 与 capability 均不变。书页仍可运行内联脚本、事件处理器、eval 和 document.write。Worker 被 CSP 禁止，预加载提示被移除。Android 缺少文档开始或代理覆盖能力时无法完成阅读预检。各平台细节见[安全设计](../app/src-tauri/SECURITY.md#书页网络限制wp5-h1)。

按[完整应用验收](../tools/mobile-reader-host/README.md#完整应用的书页网络验收)在独立模拟器中安装完整调试包。要求两轮真实问答状态复核、原生 TCP/UDP 阳性对照、合成书完成标记及零收包。桌面 CI 跑真实 WebView 计量，移动 CI 校验带探针和普通构建，设备计量另跑。只编译通过不能作为设备结果。

2026-12-24，本地测试以 4a47f46 加探针为基线。每格为 TCP 接受连接数 / UDP 数据报数，均只计向设备自身 127.0.0.1 测试端口的流量。每轮独立阳性对照为 1 / 1。

| 平台 | 修改前问答关 | 修改前问答开 | 修改后问答关 | 修改后问答开 |
| --- | --- | --- | --- | --- |
| Android API 37，WebView 145.0.7632.218 | 2 / 5 | 2 / 5 | 0 / 0 | 0 / 0 |
| iOS 27.3 模拟器 | 0 / 5 | 0 / 5 | 0 / 0 | 0 / 0 |
| macOS WKWebView | 4 / 5 | 4 / 4 | 0 / 0 | 0 / 0 |

三端对新空框架的同步访问被拒绝，弹窗未打开，Worker 被拒绝。同书子页在 macOS 报告构造器已移除，Android 的 srcdoc 也报告已移除。其余未回执的子页不推断为成功注入。另用 Chromium 和 WebKit 路由测试强制加载同书嵌套页，并核对 document.open/write 替换文档后的首段脚本和 eval。

本次未在 Windows、Linux、真机、最低支持系统或局域网授权切换后复测。没有独立计量 DNS、TCP 半连接和其他端口，也未证明系统级完全断网。若发布要求由操作系统强制无网络能力，仍需评估独立无网络权限的阅读环境及单独授权的问答代理。禁用任意书页脚本会影响 DHTML、内联处理器、eval 和脚本驱动的框架导航，尚未采用。

## 工作包边界

| 后续工作 | 接入点和交付条件 |
| --- | --- |
| 主窗口 | 以 `c42e0d8` 的 `ReadingSurface.tsx`、`reader/surface.ts` 为放置入口。手机与宽屏共用一个适配器。接入 `native` 时不再创建 `ContentFrame`，保留桌面的 `web` 路径。主窗口持有标签、历史、命令判定和持久化。 |
| Rust 宿主 | 沿用 [会话与窗口授权](../app/src-tauri/SECURITY.md)。持有唯一活动视图、原生实例、授权代次和有界队列。将已解析目标转成内部页面地址，复核交付与撤销。系统事件归主窗口。 |
| iOS / Android | 分别参照 `153002a` 的 `ReaderAdapter / ReaderWire / RustBook` 和 `de73ea7` 的 `ReaderChannel / ReaderProbe / ChmResources`。实现同级原生视图、布局与输入、固定父页收发、系统事件和独立资源适配。验收包的固定书目和调试按钮不进入产品。 |

## WP4.1r Rust 宿主实现

[Runtime](../app/src-tauri/src/protocol/mobile/runtime.rs) 是 crate 内部的视图线程调度器。显式 feature 只编译宿主，不暴露命令、C ABI 或 JNI，也不包含测试书目。它只接受主窗口内容协议已禁用的 `Arc<Sessions>`，并检查随包 bridge 存在。测试用 A 层样本直接登记真实 `Arc<Session>`。移动产品的 `Sessions::open` 仍拒绝创建会话。以后接入通过评审的后端时，需在已有打开和派生流程中按平台构造 Session，在同一注册表内用 `Registry::register` 复核来源与代次。不得复制会话表或把阅读视图当成 main。

### 平台适配顺序

1. 每个主窗口保留一份 Runtime。iOS 与 Android 各实现下文的 `Port`，共用 `Native<P>` 实现的 `Adapter`，将入口、计时器和原生回调串行送回视图线程。每次都带原始身份，禁止在回调时改取当前身份。不得在 `dispatch` 内重入。调用方从已授权主窗口取得 generation。mount、update、poll、unmount 使用下文的主窗口契约。mount 和 unmount 立即返回一次性结果接收端，在视图线程外等待。主窗口交接 poll 批次时只能做非阻塞投递，失败须返回错误。原生独立定时驱动 `tick`，停轮询、失焦或无视图时也要执行。
2. `Action::Init` 在隐藏视图中完成平台隔离和一次性 init。核对实例、主帧、来源和信封后回调 `attached`。每份 `Action::Post` 只序列化规定载荷，由原生添加固定父页信封和对应的 doc、load。原生在解析前限长，按信道逐条校验 bind 和序号，向 `parent` 传入原始 doc、可选 load、上行序号和类型化事件。解析失败、异步发送失败或渲染进程退出调用 `lost`。原生用加载器实际观察到的正文主文档实现 `document_url`，以便 Rust 在 ready、confirm 和显示前复核。
3. `Hide` 同步隐藏并停用触摸与读屏。`Prepare` 只测量，不改变可见性。带原绑定和 seq 回调 `layout_ready`。当前版本收到 `Apply` 后必须同步提交视口换算、覆盖区裁剪和输入状态，成功返回才算布局实际生效。不能同步确认就返回失败。Rust 只在有效隐藏布局生效后发一次 load。
4. 原生识别同一 iframe 自行导航起始时立即调用 `navigating`。同一目标先通过 `Rebind` 换掉私有资源绑定，让新的主文档能在 iframe load 前读取。主窗口身份等相邻 loading 才推进。没有提前通知时，收到 loading 再切换。注销中单独推进待收尾的 load，始终禁止资源领取。原生先移除监听、端口和视图，再用原绑定回调 `destroyed`。Rust 此后才交付卸载成功值或 closed，并允许新挂载。
5. 将 `Init` 的 `Weak<Resources>` 与原生实例关联，单次操作才升级为强引用。沿用 [Reader](../app/src-tauri/src/protocol/mobile.rs) 的 submit、Pending::wait_ready、claim_head、read_chunk、cancel 和 release。每次实际交付前再按任务和绑定复核。等待和后台 join 均不得阻塞视图线程。关闭会话或重载主窗口在后台调用已有 `Sessions::close / clear`，在同一注册表写锁内撤销视图和票据，随后通知视图线程执行 tick。服务退出前先完成销毁，再调用 shutdown，后台 join 完成后才重建。
6. 失焦和恢复调用 `focus`。提交系统返回、生命周期保存时分别调用 `back / save`，传平台剩余时限。按窗口代次接收 `Adapter::system`，仅 DefaultBack 允许默认返回，Disconnected 表示本次已超时，禁止补退。保存状态和首次阅读写入仍由主窗口处理。

### WP4.1v 共用原生适配入口

[native.rs](../app/src-tauri/src/protocol/mobile/runtime/native.rs) 和[信封编解码](../app/src-tauri/src/protocol/mobile/runtime/native/wire.rs)属于原生适配层，随 `mobile-reader-runtime` 编译。两端使用 `Runtime::start(sessions, platform, Native::new(port))`。原生私有胶水实现 `Port::deliver(binding, control)`、`document_url(binding)` 和 `system(generation, result)`。原始 Binding 作为独立的 Rust 身份随操作保留。只可把 Control 的 `text` 交给父页，不能把 Control 本身、资源入口或系统回执交给网页。

| 接入点 | 平台交接 |
| --- | --- |
| Swift | 接受 Init 后隐藏建视图，先核对视图对象、独立 world、主帧和固定文档，再用 `ios_boot(text)` 核对一次就绪信号。随后把 Init 的 text 作为结构化字符串参数发送一次。boot 不占序号，也不算 attached。 |
| Kotlin | 核对独立阅读视图对象与固定父页加载完成后，向精确的父页 origin 一次性发送 Init 的 text 和端口。此后只收原生侧对应端口的字符串。 |
| 上行 | 每条先由平台核对来源、实例与通道，再调用 `runtime.receive(原绑定, 原文)`。Rust 核对 bind、版本、计数器及载荷形状，将首条 attached 和其余 Parent 分开交给 Runtime。保留原始 doc、可省略的 load 和上行 seq。解析失败走原绑定的 lost。下行仅在 Init 重置序号，Post 从 2 继续，达到正 Int32 的终止值前停用。 |
| 放置与销毁 | Prepare 仅测量，随后调用 `layout_ready(原绑定, seq)`。Apply 和 Hide 必须同步生效。Init 即使拒收或只创建了部分对象，也要接受原绑定的 Hide、Destroy，确认已无监听、端口和视图后异步回 `destroyed`。不得在 deliver 内重入。 |
| 资源与自行重载 | Init 和 Rebind 附带不序列化的 `Source`。只有接受 Rebind 才替换它，拒收后仍以旧身份接收销毁。若先收到导航起始，调用 `navigating` 后资源绑定可能先于主窗口的 load 推进。下一个 loading 仍传父页原值。加载器通过 `runtime.native_port()` 按原绑定记录实际文档地址，不能照抄 Post 的预期 url。 |
| 任务 | `Source::submit` 返回后台限时等待的 Pending 和交付侧 Stream。用 `claim_head` 取头，`read_chunk` 按需读段。Pending 继续等通知，Ready(0) 才是 EOF，None 中断。停止先摘除任务再 cancel，丢弃 Stream 自动释放。来源和流仅持弱引用，等待时不保留服务。 |

**限额分两次检查。** 原生复制前沿用 Android 65,536、iOS 4 Mi 个 UTF-16 码元的上限。Rust 反序列化前检查整份原始信封至多 256 KiB UTF-8，Android 同时复核码元数。下行序列化后的父页文本至多 1 Mi 个 UTF-16 码元。轮询另按投影后的 ReaderEvent 序列化计费，含 current、数组括号和逗号，整批至多 256 KiB UTF-8。原文合格不保证投影能单独装入一批。单条超限不截断，关闭对应视图，保留窗口系统事件。旧实例或旧绑定的超限回调不能关闭新视图。

同一父页换页或重载后继续使用原上行序号。iOS 收到超过 Rust 字节预算、仍在平台与父页码元上限内的旧绑定消息时，仅核对旧信封的版本、绑定、文档、加载、类型和序号，跳过正文载荷。只消费紧邻的旧序号，不向主界面投递。重复、错绑或跳号的旧消息不能填补缺口，当前绑定超限或上行真正缺号仍关闭视图。

[合成回归](../app/src-tauri/src/protocol/mobile/runtime/native/tests.rs)用两端的虚拟地址、A 层 anchors 会话及真实资源线程，核对 Range 分段、接收失败、延迟回调、卸载与多字节标题列表的两道限额。平台操作由 Rust 替身记录。这里没有 C ABI、JNI、平台 UI 或设备验收。

### 生命周期交错与平台恢复

- **换绑拒收。** 换页和同页重载都以原生接收 `Rebind` 为准。拒收时 Rust 撤销新资源，原生保留上次接受的绑定。双方用该绑定完成隐藏、销毁和移除确认。旧资源已失效，不能恢复交付。
- **失焦后的布局确认。** 失焦立即取消待应用的布局并丢弃未投递的可见确认。已完成的隐藏确认仍须随下一批事件交付，即使最新主题还在等待回执。新布局请求会取代前一版本的确认。
- **揭页与换色。** 父页只报告一次揭页。Rust 分别记录本次 doc、load 的揭页结果和主题确认。某个已下发的旧主题回执可以证明该加载已启动初始定位，不能结算新主题。若先收到合法的 shown 或 degraded，保留原始上行序号，将此事件和后续父页事件留在有界队列内，收到最新主题确认后按原序放行。重复揭页不重复交付。窗口返回、保存及原生隐藏确认照常轮询。每次加载至多保留 128 个未确认的主题编号，满时返回 busy。最新主题超过 5 秒未确认即撤销。
- **何时可见。** 父页揭页和最新主题确认都具备后才允许可见布局。换色时正在测量的可见布局失效，主窗口应在新主题确认后带新 seq 重测。只有对应的可见 Apply 实际完成才交付可见布局确认。首次阅读仍要求这一确认和同页位置。
- **销毁恢复。** Destroy 按原生实例和绑定幂等。首次派发前已撤销资源。拒收后由 tick 每隔至少 100 ms 再试，已接收的请求至少等待 1 秒才重投。卸载的外层 1 秒从 unmount 起算，包含父页收尾和原生确认。到期仍未确认移除就向调用方返回一次 `content_unavailable`，丢弃待交付位置。父页取位超时但按期确认移除时仍可返回 `position: "timeout"`。到期后至多自动再投一次，不循环追赶。平台恢复时调用 `removal_ready(binding)` 唤醒原绑定的未完成销毁。只有实际移除才能调用 `destroyed(binding)`。确认前新挂载始终返回 busy，迟到确认只解除对应实例的占用，并在原窗口仍有效时补发 closed。旧回调不能移除新视图。
- **首次写入与撤销。** runtime 构建中，后台 `while_current` 在操作锁的读锁内短暂核对注册表，释放注册表后执行事务。close 和 clear 先等操作锁的写锁，再进注册表撤销。视图调度、轮询交接和资源领取只使用短时注册表锁，禁止在锁内调用平台或等待数据库。撤销与响应头、每段字节的领取仍通过同一注册表锁互斥。关闭会话和清空窗口可能等待已提交的首次写入，平台不得在视图线程同步等它们。

### Rust 验收

[调度测试](../app/src-tauri/src/protocol/mobile/runtime/tests.rs)使用可控时钟、双端地址策略、合成书和真实资源工作线程。显式测试需要同版既有的 `app/bridge/dist/_chimera/bridge.js`，可与独立测试宿主共用。下面的命令在仓库根目录执行。

```sh
export CARGO_BUILD_JOBS=2 CARGO_TARGET_DIR="$PWD/target/wp41r"
export CHIMERA_STATE_DIR="$PWD/target/wp41r-state" CHIMERA_CACHE_DIR="$PWD/target/wp41r-cache"
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
cargo clippy -p chimera-app --all-targets --features mobile-reader-runtime -- -D warnings
cargo test -p chimera-app --lib --features mobile-reader-runtime protocol::mobile::runtime::native::
cargo test -p chimera-app --lib --features mobile-reader-runtime protocol::mobile::runtime::tests::lifecycle::
cargo test -p chimera-app --lib --features mobile-reader-runtime protocol::
cargo test -p chimera-app --lib --features mobile-reader-runtime,mobile-reader-test-host protocol::
cargo test -p chimera-app --lib protocol::tests::mobile_content
cargo test -p chimera-app --lib --features mobile-reader-test-host protocol::
cargo test -p chimera-app --doc --features mobile-reader-test-host
```

[生命周期回归](../app/src-tauri/src/protocol/mobile/runtime/tests/lifecycle.rs)先在 `5bdcccb` 上加入 10 项，结果为 0 通过、10 失败。主题交错 5 项复现提前销毁或过期布局生效，销毁 3 项复现拒收后无重试或到期未结算，慢事务 2 项复现视图阻塞。修复中另用 1 项回归复现主题等待挡住了原生隐藏确认。修复后这 11 项及新增的有限重试、实际 SQLite 首次提交与撤销交错共 13 项通过。业务期限由可控时钟驱动，慢事务用同步屏障放行。

## 主窗口调用

每次只传 `{ request: … }`。表内列出 request 的内容。成功值直接返回，失败沿用 [CommandError](../app/ipc/commands.ts)。只有已授权的本地 `main` 可以调用。调用入口从当前窗口取得加载代次，异步完成时再次复核，调用者不能选择窗口、原生实例或代次。

| 命令 | request | 成功值 |
| --- | --- | --- |
| `reader_mount` | `{ session, page }` | 新建隐藏视图，核对 attached 并预留首个文档后返回 `{ bind, doc: 1, load: 1 }`。占用中返回 `busy`。 |
| `reader_update` | `{ current, seq, change }` | 返回接受该请求时的 ReaderId。仅换页推进 doc。返回不代表布局完成或页面已可读。 |
| `reader_poll` | `{ reply: null \| WindowReply }` | 先结算系统回执，再取一批 ReaderEvent，无事件返回 `[]`。不接受会话、绑定或调用者指定的批量。 |
| `reader_unmount` | `{ current, capture }` | 销毁后返回 `{ position: "captured", locator: PageLocator }` 或仅含 `position` 的 `none / timeout / aborted`。不关闭逻辑会话。 |

### 目标与身份

1. 沿用 `open_book`、`fork_session`、`resolve_open_book`。目录、书签、历史和已授权的链接先由既有路径解析逻辑取得实际页面。只用存在的页面构造 `page = { locator, query, theme, background, reveal }`。定位用完整 Locator，含会话 BookId、实际大小写的规范路径及可选锚点或语义位置。`reveal` 为 `null` 或 `{ requestId, highlight }`。有初始锚点、恢复位置或搜索命中时传后者。主题来自现有 UI 主题生成器，沿用 v1 CSS、remap 和必填 requestId，background 为纸色 `#rrggbb`。
2. `query` 必填。无问号传 `null`，末尾问号传 `""`，其余传不带分隔问号和片段的原始串，如 `a=+%2B&b=%2523`。禁止解码后重编、重排或合并。路径沿用 Locator 的 `%23 / %2523 / %2525` 约定。锚点已解码，交给 reveal。Rust 用当前会话复核 BookId、条目、页面类型、保留目录及重建后的路径、原始查询和地址。控制命令不收内容 URL、前缀、文件路径、脚本、资源、请求头或资源句柄。
3. Rust 将独立随机 `bind` 关联到窗口代次、原生实例、唯一 `Arc<Session>` 和 BookId。session 沿用已有凭证。bind 与系统事件 id 各自用宿主随机标识（43 位 URL 安全字符），不作授权。后台标签仅保留逻辑会话和阅读状态。同书的另一标签也要取位、卸载并以新 bind 挂载。
4. `current = { bind, doc, load }` 是期望身份，须全部匹配。主窗口将更新串行提交，seq 在整个 bind 内严格递增，布局复用该 seq 作版本。过期、重复、倒序或失效请求不产生副作用。无效参数返回 `invalid_input`，旧身份返回 `session_closed`。已接收的较新身份不能被迟到的命令结果回退。线格式计数器取双方共同支持的正 Int32，耗尽前换绑，禁止回绕。

### Rust 与原生的映射

原生在视图线程按实例串行处理创建、放置、发送和销毁。Rust 交付当前身份、私有资源绑定、由会话生成的 prefix 或页面 URL，以及下面列出的字段。只在原生侧组装[固定父页](../app/mobile-reader/README.md)已有的 JSON 文本信封 `{r:1,bind,seq,kind,…}`。父页上下行分别从 1 递增并逐条核对，与主窗口更新序号独立。原生只把核对后的结果送回 Rust。资源句柄、窗口授权值和 session 字段永不进父页信封。

| 触发 | 原生动作 / 父页 kind |
| --- | --- |
| mount | 隐藏创建独立系统 WebView。iOS 核对独立 world 主帧 boot，Android 向精确父页 origin 一次性交付原生端口。只发一次 `init{prefix}`，收到 `attached{bridge:1}` 才允许继续。握手超过 10 秒即释放并返回 `content_unavailable`。 |
| 首页或 `change.kind=load` | 先隐藏并撤销旧任务，换页成功时 doc 加一、load 置 1。Rust 先返回预留身份，主窗口立即发该身份的隐藏布局。原生在布局生效后才发 `load{doc,url,theme,background,reveal?}`，保证初次定位使用实际宽度。等待期间仅接受布局或注销。url 由 Rust 生成且不含片段。初始 reveal 从 page.locator 去掉 book，合入 requestId 与 highlight。无定位时省略 reveal。 |
| `layout` | 原生处理，不送父页。完成后回 `{kind:"layout",current,seq,visible}`。 |
| `theme` | 发 `theme{doc,theme,background}`。绑定内按递增 requestId 跟踪最新主题。 |
| `confirm` | 仅同一目标自行重载并重新核对后，发 `confirm{doc,load}`。 |
| `content` | 仅已 ready 的当前端口可收 `content{doc,load,message}`。message 限 [bridge v1](../app/bridge/protocol.ts) 的 reveal、find 和 requestPosition。reveal 只定位当前页，PageLocator 禁止 book。 |
| unmount | 立即停用。仅已向父页发出 load 的文档才发 `unload{doc,capture}`。预留期间直接销毁。 |

### 文档预留、交付和失败

原生在同一视图线程上串行处理布局回调、下发 load 和注销。主窗口收到的 doc 表示宿主已预留身份。父页只知道实际下发过的 doc。按以下顺序决定是否可以发送。

| 状态 | 可执行动作与收尾 |
| --- | --- |
| 已预留 | 首次挂载或换页预留后，旧页立即失效。仅当前身份最新的非空隐藏布局实际生效，才能交付一次 load。仅排入队列、收到 `layout:null` 或返回更新结果都不能交付。此时收到 unmount，立即撤销预留、取消布局任务和待发消息，直接销毁视图，销毁后返回 `{position:"none"}`，即使请求了 capture 也不发 unload。不向父页补发旧 doc 的命令。 |
| 已下发 | 在核对身份和布局版本后，将 load 交给原生发送通道。该通道接受发送时即进入此态，无需等到 loading 或 ready。先下发、后注销时按下文发送一次 unload 并限时收尾。重复布局确认不能再次发 load。 |
| 失败或已撤销 | 下发失败、交付归属不明、布局超时或收到父页 failed，均隐藏并注销，销毁视图。已返回身份的失败经 closed 通知主窗口，尚未返回身份则拒绝该请求。不得猜测父页的 doc 来取位。所有迟到布局、发送回调和正文消息均失效，重试须用新 bind。 |

**资源通路独立。** Swift / Kotlin 仅在本实例内经私有 C / JNI 适配器使用[资源宿主](../tools/mobile-reader-host/README.md)的 submit、wait、claim_head、read_chunk、cancel、release 语义。按身份和任务编号核对每次领取与实际交付。停止先移除任务再取消，流关闭幂等释放，已发头的流失效即中断。不得经 IPC、事件队列、JSON 或 Base64 交付书页字节。移动主窗口的协议、导航及工作队列保持关闭。

## 显示与导航顺序

- 父页 `state / content` 上行投影为 `{kind,current,seq,state或message}`，保留父页上行 seq，并按原顺序处理。首次 `loading` 不含 load，指向已预留的 1。首次 iframe 加载不再推进。同一 doc 只接受 `loading.load === 旧 load + 1`。导航开始先隐藏，撤销旧端口、在途任务及请求编号，重载时先换资源绑定，再发新身份的事件。不确定归属时关闭重建。旧回调不能套用新身份。
- 先收 `content.ready`，再收 `state.ready`。原生和 Rust 核对已授权的实际主文档和预期目标，主窗口再核对 ready 的 path 与 query。缺失 query、路径或查询不符均关闭。首载须 `match:true`，自行重载须 `match:false` 并显式 confirm。需要换目标的导航回到主窗口重新解析。书页上报的地址不授予权限。
- 每次加载重建 UI 的 FrameBinding，清除旧选区、位置和滚动状态。所有正文消息仍走 `parseContentMessage`、`bindingCurrent` 和 `contentHost` 授权。沿用跨书、KLink、保留目录、同书、外链确认、拒绝的判定顺序。异步结果失效时释放新建的孤立会话。初始主题和定位由父页编排，适配器须消费原有 pendingReveal，避免 ready 钩子重复发送。重载只重发最新主题，不重放旧定位和查找。
- 核对当前 requestId 的 themeApplied 和定位结果。父页 `shown` 仅对应 none / found，`degraded` 仅对应 not-found / timeout，后者可提示后显示，不算定位成功。父页默认期限为 ready 15 秒、主题 5 秒、定位 3 秒、confirm 10 秒。迟到回执失效。握手、主题或确认超时，以及原生失效、控制事件丢失都先隐藏并撤销，统一发 `closed`。失败不退回主窗口 iframe。
- 订阅 `ReadingSurface` 的活动标签、visible、rect、occluders、overlays，并补充 visualViewport、键盘、滚动和安全区变化。每帧至多提交一次常规布局。viewport 的 x/y 是可见视口相对布局视口的偏移，其余矩形与 getBoundingClientRect 同坐标系。原生先扣偏移，再按主视图可用宽高分别换算，安全区只计一次。矩形必须有限、尺寸为正，裁剪至可见范围。至多 16 个覆盖矩形。让出覆盖区的绘制和触摸，保持内部滚动尺寸。
- 先用 `visible:false` 在隐藏状态预排版。当前页面已核对、父页已揭页且主窗口允许交互后，再提交 `visible:true`。遮挡、失焦、转场、无有效矩形或无法裁剪时发 `layout:null`。原生按最新版本同时切换显示、触摸和读屏树，实际生效后才确认。旧版本不能重新显示。模态层先等本次隐藏确认再呈现，不能只依赖现有渲染后的遮挡登记。确认超过 1 秒则强制隐藏、注销，确认移除后才能继续。恢复时重测。

## 窗口轮询、系统返回和保存

1. **窗口拥有轮询。** 主窗口加载后启动一个非阻塞取批循环，完成一次再发下一次。前台有事件时立即续取，空批退避至 50 ms。无阅读视图、处于书库或搜索页、切书、正在卸载时都继续。不得等待系统操作完成才取下一批。收到 save 后可能还需轮询 position。主窗口进入后台前尽快排空，恢复先继续轮询。只在窗口重载或销毁时停止调度、撤销该代未结请求并清空该代队列。旧 Promise 即使返回也不再派发，旧取消不能影响新窗口。
2. **独立队列。** 单批至多 32 条、序列化后至多 256 KiB UTF-8。窗口控制优先，阅读队列保留父页先后次序，最多 128 条且合计 1 MiB。仅合并同身份连续的 position、scroll、selection，不越过确认或终态。当前身份在入队和取出时各核对一次。撤销时丢弃旧阅读事件，仅允许发该绑定的关闭通知，绝不清掉窗口事件。控制消息无法入队、单条过大或丢失影响顺序的批次时关闭对应视图，保留系统队列。父页本身的限流、原生解析前的长度限制和 UI 的限流继续生效。不使用 Channel、事件广播或正文可见的分派器。
3. **系统事件独立应答。** 原生将已提交的返回、生命周期保存登记在当前主窗口代次，分别带一次性随机 id。每类至多一个待答，保存合并到最新快照，返回处理中不重复提交同一手势。轮询持续返回未结事件，主窗口按 id 只处理一次，缓存处理结果，在下一次 poll 的 reply 交回同类别及 id。两类同时就绪时先回返回，再回保存。Rust 只消费匹配的首份回执，重复、过期或跨代回执无副作用。视图销毁不注销系统事件。原生必须允许无视图的窗口接收系统操作。
4. **返回。** 禁止阅读 WebView 的原生历史手势。宿主独占系统边缘手势，取消对应 swipe，预测性返回仅提交时发一次 back。主窗口走已有可取消 `chimera-back` / `systemBack()` **一次**，按对话框、浮层、手机路由或宽屏历史规则处理。回 `handled:true` 即结束，明确 `false` 才由原生执行一次平台默认行为。未建立窗口监听前由平台直接处理。已投递却无回执时不得再弹一次历史。超时解除等待并上报窗口失联，后续返回由系统接管至窗口恢复。阅读视图不能拦截、确认或吞掉系统返回。
5. **保存。** 原生失焦立即隐藏并禁止触摸。按下节排除预载会话后，主窗口保存标签、历史和已核对的位置，原始查询串跟随标签快照。有活动页且时间允许时用 requestPosition 限时取位，失败保留最近有效位置。无活动页也保存壳层状态。只有持久化成功才回 `saved:true`。系统可能直接挂起进程，继续沿用日常位置保存。系统回执等待上限为 1 秒或平台给出的更短时限，不阻塞 UI 线程。超时不宣称已保存，也不取消已提交的首次阅读写入。窗口重载使旧回执失效。

### 书籍主页预载与首次阅读

沿用 [cd48e17 的打开与位置命令](../app/ipc/commands.ts)，无需给四个候选命令添加保存参数。

1. 只有书籍主页预载传 `open_book({ path, expectedBook, recordOpen:false, locator? })`，书须仍在库且路径匹配。位置失效时只去掉 locator，保留 `expectedBook` 和 `recordOpen:false`，不更新原时间和位置。迟到且不再需要的结果关闭会话。
2. 加入标签前按 **session** 标记预载。同一 BookId 的正常阅读会话不受影响。首次写入成功前，预载会话不进入普通位置写入、最近页面或 `session.tabs` 快照。切换外壳、卸载取位、失焦、系统保存和退出均执行相同过滤。隐藏预排版、ready、父页 shown 和后台收到 position 都不能单独触发首次阅读。
3. 当前阅读容器已收到有效的可见布局确认，且已取得对应标签、会话、doc、load、路径和原始查询的同页位置时，立即按 BookId 与普通写入共用串行队列提交 `position_set({ locator, firstReadSession: session })`。由主窗口补 book。短页主动请求位置，不等待滚动、节流或 pagehide。每会话首次提交至多一个在途，时间与位置一起写入。主动关闭会话前等待该写入结束，再调用 `close_session`。
4. 成功后只解除该 session 的预载标记，刷新书库和标签快照。后续位置仅传 locator。保留排队期间更新的位置，不能让迟到回执清除其他会话的标记或覆盖新位置。失败时严禁删掉 firstReadSession 降级重发。`storage` 回滚后可用同一有效会话和最新位置重试。`session_closed` 终止旧会话，`not_found` 重新核对书库归属，`invalid_input` 复核位置、书籍及首次提交状态。

## 注销和恢复

- 切页前按需取位。换书、换标签、移除视图时先停止旧视图的更新与输入，令旧显示确认失效。Rust 串行核对 unmount 的 current，暂停新资源并取消在途任务。预留期间按上表直接销毁。已下发 load 时进入卸载态，只保留父页收尾信道。取位上限沿用父页 200 ms，外层卸载上限 1 秒。主窗口不要先停止轮询或先关闭会话。
- **卸载与重载竞态。** 对齐 Android `de73ea7`。发 unload 时另存待收尾的 unloadLoad，活动 load 保持不变。若父页已收到 unload，之后 iframe load 可直接产生 unloaded。若已收到首次 loading，随后在卸载中收到同 bind、同 doc 且 load 紧邻 unloadLoad 的 loading，仅推进 unloadLoad 和已接收序号。忽略跳号和旧回执。此后旧、新 load 的 position 和显示通知均弃用，只接受匹配最新 unloadLoad 的一次 unloaded 或 failed。绝不换绑资源、确认新文档、恢复交互或重新显示。仅首载且首次 iframe load 前的 failed / unloaded 允许省略 load。超时强制销毁。未发起卸载就已换代时，旧请求不得撤销新视图，主窗口以当前身份收尾。
- 仅原加载当前端口的合法 position 且收齐对应 `unloaded(captured)` 才随结果返回 PageLocator。v1 没有位置请求编号，captured 仅说明限时内收到了位置。主窗口按发起时的标签、会话、页和查询复核后补 book。无请求或无可取位置为 none，超时为 timeout，撤销或被重载打断为 aborted。其余结果都保留旧快照。
- 正常结束或超时均先在注册表注销、取消票据、禁止领取，再移除监听与端口、销毁原生视图。unmount 成功值必须等待真实移除确认，外层超时失败后仍继续收尾。释放和取消幂等。销毁未确认时禁止挂载下一份。窗口重载、close_session、进程退出或失去后端时强制撤销优先，不等待取位。注销后的回调不能再交付。窗口重载还清空会话并推进窗口代次。
- 恢复先核对书籍身份，按需用 `open_book(expectedBook, locator)` 重新开书，位置失败仍保留 expectedBook，再解析原始查询并用新绑定定位。禁止恢复原生 WebView 历史。地址、凭证、端口、句柄和握手信息不进入快照或日志。

## 验收与启用缺口

WP4.1p 的下列命令只验证契约和现有回归。TS 验证正反类型，Node 将同一批向量交给主窗口现有的 `parsePageLocator` 和 `parseContentMessage`，Rust 在取位、定位、选区、位置和标题中复用校验。两侧直接测试 JSON 不能表示的非有限进度。Rust 另用 A 层合成书校验双端目标，断言预留期间注销、发送失败和已发送但未 ready 时的收尾动作。测试没有驱动原生生命周期、队列或 UI。

```sh
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
pnpm --filter @chimera/bridge exec tsc --strict --noEmit --target ES2022 --module ESNext --moduleResolution Bundler ../ipc/contract.test.ts ../ipc/mobile-reader.test.ts
node --test app/ipc/commands.test.mjs app/ipc/mobile-reader.test.mjs
cargo test -j 2 -p chimera-app --lib protocol::mobile::contract::
cargo fmt --check
cargo clippy --workspace -j 2 -- -D warnings
cargo test --workspace -j 2
```

本包合入 `cd48e17` 后通过严格类型检查、格式检查和 Clippy。新增回归在修复前分别复现负进度、零级标题和 `wheel:false` 被接受的问题。修复后 Node 契约测试 7 项通过（其中移动阅读 3 项），Rust 定向测试 13 项通过。工作区含定向测试共 464 项通过、0 项失败、5 项忽略。调试构建使用既有 UI 占位页。

正式启用前需逐端独立安全评审和最低版本、当前版本实测。不得翻转移动主窗口的 `CONTENT_ENABLED`。后续分别接入已就绪的阅读后端、主窗口授权、原生打包和生命周期，任一缺失均保持关闭。

| 验收项 | 后续须提供的证据 |
| --- | --- |
| 信道与资源 | 主窗口仍拒绝内容，固定父页与书页均无 IPC，独立离线规则生效。核对实际 C / JNI 任务的撤销、分段、Range、流中断、重建及内存预算。两端原型的收包上限不同，Android 为 65,536 个 UTF-16 单元，iOS 最多 4 Mi。须验证长标题列表、整批预算与超限关闭。 |
| 状态与并发 | 同书双开、跨书、旧回执、同 doc 重载、卸载遇重载、渲染进程退出、窗口重载、失联和轮询取消。含缺失 / null / 空 / 转义查询、定位降级和恢复。 |
| 界面与设备 | 书库和搜索页无视图时的返回和保存，切书中提交返回，预测手势取消，遮挡无穿透，读屏与键盘，旋转、分屏、折叠和后台恢复。按 PRD §8 实测冷启动、常驻和连续切书峰值。 |
