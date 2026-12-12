# WP2.2 Tauri 外壳

在仓库根目录运行 `cargo run -p chimera-app`。主界面可以用「打开 CHM」选择本地文件，也可以把文件路径作为参数传入。目录链接在书页 iframe 中打开。再次运行时，单实例插件把文件参数和调用者的工作目录转交给当前窗口。macOS 已运行的应用也会接收系统的打开事件。主界面从 `take_open_requests` 读取文件或 Locator，窗口位置和大小由窗口状态插件保存。

默认配置是调试包 `io.github.rene.chimera.debug`。正式打包时，在本目录运行 `cargo tauri build --config tauri.release.conf.json`。该覆盖配置使用 `io.github.rene.chimera`，声明 CHM 文件关联与 `chimera://` 协议。不要给调试构建传正式覆盖配置。WP2.4 完成后，将 [tauri.conf.json](tauri.conf.json) 中的 `frontendDist` 改为 `../ui/dist`。

正式版复用 CLI 所在平台的 `store.sqlite` 与 `indexes/<BookId>`。调试版有独立的默认目录。可用 `CHIMERA_STATE_DIR` 和 `CHIMERA_CACHE_DIR` 指定状态与缓存目录。

## IPC 与交接

[commands.ts](../ipc/commands.ts) 定义主界面的调用入口和数据类型，Rust 对应实现见 [commands.rs](src/commands.rs)。打开书返回元数据、会话和正文 URL。查询目录或关键词索引返回按先序编号的节点。全文搜索支持书内、目录子树和书库范围，用 `search_status` 读取索引进度及结果。书库、书签、阅读位置、设置和 v1 导入沿用 SQLite 实现。书库删除暂时在外壳执行单条 SQLite 删除，利用现有外键级联。建议 WP3.1 提供 `Store::remove_book` 后移除这段 SQL。

跨书解析只接受当前会话发出的 `_chimera/open-book` 地址，目标必须在当前书的同目录或已登记书库中。Rust 用目标书的编码解码内部路径和片段，然后登记新会话。鉴权以 [SECURITY.md](SECURITY.md) 为准。正文显示和目录点选可在占位页验证，完整的 bridge 握手、Locator 段落定位、页内查找和主题交给 WP2.3/2.4。

深链接沿用 CLI 的 `chimera://open?loc=<base64url(JSON)>`，通过书库按 BookId 找书并保留完整 Locator。base64url 每 3 个原始字节约占 4 个字符，中文上下文每个字通常占 3 个原始字节。建议先在常见引用上比较 `prefix` / `suffix` 截到 12–16 个字符前后的重定位成功率，再明确版本并支持更紧凑的键和二进制 BookId。设备内短 ID 可作为额外选项，需要可携带引用时保留独立可解码的链接。另建议 Locator 的 `path` 接受文件名中的字面 `#`，由 URL 生成端编码为 `%23`，变更 JSON Schema 和 bridge 前须统一评审。

## 冒烟测试

在 macOS 和 Linux 上从仓库根目录启动冒烟程序。

```sh
CHIMERA_SMOKE=1 cargo run -p chimera-app
```

有本地基准书时一并指定其路径。

```sh
CHIMERA_CORPUS_C=/abs/path/to/fixtures/corpus-c \
CHIMERA_BENCHMARK_CHM=/abs/path/to/fixtures/corpus-c/DND.26.09.13.chm \
CHIMERA_SMOKE=1 cargo run -p chimera-app
```

在 Windows PowerShell 中设置环境变量并运行。

```powershell
$env:CHIMERA_SMOKE = "1"
cargo run -p chimera-app
```

Windows 需要 MSVC Rust 工具链和 WebView2，Linux 需要 GTK 3 和 WebKitGTK 4.1 开发包及可用的桌面会话。先用 `cargo build -p chimera-app` 构建，再使用同一套冒烟流程。平台依赖见 [Tauri 前置要求](https://v2.tauri.app/start/prerequisites/)。

冒烟程序使用仓库 A 层的两本合成书，在真实 WebView 中验证主界面 IPC 成功，书页缺少 IPC 权限、具有不透明 origin，且以 A 的凭证启动的 B 脚本、iframe 与 fetch 尝试均失败。同书的内嵌 iframe 仍可加载。基准书存在时，检查目录和两个不同页面的 DOM 渲染。基准书缺失时输出 SKIP。测试自动退出，只输出阶段和结果。
