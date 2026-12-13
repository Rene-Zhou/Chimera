# WP2.2 Tauri 外壳

在仓库根目录运行 `pnpm --filter @chimera/bridge build` 生成桥接脚本，再运行 `cargo run -p chimera-app`。主界面可以用「打开 CHM」选择本地文件，也可以把文件路径作为参数传入。目录链接在书页 iframe 中打开。再次运行时，单实例插件把文件参数和调用者的工作目录转交给当前窗口。macOS 已运行的应用也会接收系统的打开事件。主界面从 `take_open_requests` 读取文件或 Locator，窗口位置和大小由窗口状态插件保存。

默认配置是调试包 `io.github.rene.chimera.debug`。正式打包时，在本目录运行 `cargo tauri build --config tauri.release.conf.json`。该覆盖配置使用 `io.github.rene.chimera`，声明 CHM 文件关联与 `chimera://` 协议。不要给调试构建传正式覆盖配置。使用 Vite 时，先将开发服务器启动在 `http://localhost:5173`，再在本目录运行 `cargo tauri dev`。应用的打包资源路径由 `build.frontendDist` 指定。[tauri.conf.json](tauri.conf.json)

正式版复用 CLI 所在平台的 `store.sqlite` 与 `indexes/<BookId>`。调试版有独立的默认目录。可用 `CHIMERA_STATE_DIR` 和 `CHIMERA_CACHE_DIR` 指定状态与缓存目录。

## IPC 与交接

[commands.ts](../ipc/commands.ts) 定义主界面的调用入口和数据类型，Rust 对应实现见 [commands.rs](src/commands.rs)。打开书返回与 CLI 共用字段的 `info` 元数据、会话和正文 URL。查询目录或关键词表返回按先序编号的节点，保留可选的 `image_number`。成功打开书后，后台线程按队列预建全文索引。同书检索复用构建进度，不同书的前台检索可独立运行。全文搜索支持书内、目录子树和书库范围，用 `search_status` 读取索引进度和按书分组的结果，用 `search_cancel` 取消后台任务。书库、书签、阅读位置、设置和 v1 导入沿用 SQLite 实现。移出书库会隐藏条目，并保留书签、阅读位置和目录展开状态。重新加入同一 BookId 后恢复。

应用搜索每页返回至多 20 处匹配，包含原文摘要、UTF-16 高亮区间及带上下文的 Locator，`matches_total` 记录全页总数。数据库迁移 006 为书签增加可空的 `document_query` 列，保存原始查询并区分空串与无查询。写入前检查地址长度和活动会话凭证。书签备注可随添加写入，也可通过 `bookmark_update` 和标题一起编辑。目录展开状态由 `toc_expansion_get` 与 `toc_expansion_set` 保存。

`alink_lookup` 按名称精确查询本书的 `$WWAssociativeLinks/BTree` X44 叶块。无可用数据时返回 `{ available: false, pages: [] }`，前端可回退到关键词索引。当前范围是本书的直接主题记录。独立 `#ALINKS`、See Also 跳转和合并书索引暂未解析。

跨书解析只接受当前会话发出的 `_chimera/open-book` 地址，目标必须在当前书的同目录或已登记书库中。Rust 用目标书的编码解码内部路径和片段，然后登记新会话。鉴权以 [SECURITY.md](SECURITY.md) 为准。占位页使用 bridge 握手显示正文并处理目录点选和跳转。Locator 段落定位、页内查找和主题界面由 WP2.4/2.5 接入。

深链接沿用 CLI 的 `chimera://open?loc=<base64url(JSON)>`，通过书库按 BookId 找书并保留完整 Locator。base64url 每 3 个原始字节约占 4 个字符，中文上下文每个字通常占 3 个原始字节。建议先在常见引用上比较 `prefix` / `suffix` 截到 12–16 个字符前后的重定位成功率，再明确版本并支持更紧凑的键和二进制 BookId。设备内短 ID 可作为额外选项，需要可携带引用时保留独立可解码的链接。另建议 Locator 的 `path` 接受文件名中的字面 `#`，由 URL 生成端编码为 `%23`，变更 JSON Schema 和 bridge 前须统一评审。

macOS 主窗口和设置窗口均使用原生标题栏覆盖模式。设置窗口只加载本地设置页面，`desktop_window` 处理拖动、缩放、关闭和返回主窗口确认导入。点击红灯或按关闭快捷键时，先完成待写偏好的提交。

## 冒烟测试

在仓库根目录先运行 `pnpm --filter @chimera/bridge build`。在 macOS 和 Linux 上用以下命令启动冒烟程序。

```sh
CHIMERA_SMOKE=1 cargo run -p chimera-app --features smoke
```

有本地基准书时一并指定其路径。

```sh
CHIMERA_CORPUS_C=/abs/path/to/fixtures/corpus-c \
CHIMERA_BENCHMARK_CHM=/abs/path/to/fixtures/corpus-c/DND.26.09.13.chm \
CHIMERA_SMOKE=1 cargo run -p chimera-app --features smoke
```

在 Windows PowerShell 中设置环境变量并运行。

```powershell
$env:CHIMERA_SMOKE = "1"
cargo run -p chimera-app --features smoke
```

Windows 需要 MSVC Rust 工具链和 WebView2，Linux 需要 GTK 3 和 WebKitGTK 4.1 开发包及可用的桌面会话。无桌面会话的 Linux 可使用 `xvfb-run --auto-servernum`。平台依赖见 [Tauri 前置要求](https://v2.tauri.app/start/prerequisites/)。

冒烟默认用 A 层的两本合成书，在真实 WebView 中验证主界面 IPC 正例、正文 IPC 阻断、同书加载、跨书协议拒绝、站外导航阻断和主界面重载后的会话撤销。指定基准书后会额外核验目录和两个页面的 DOM 渲染。程序自动退出，输出阶段、请求判定和计数。
