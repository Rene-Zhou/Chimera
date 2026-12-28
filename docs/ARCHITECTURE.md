# Chimera v2 架构设计

> 配套：[PRD](PRD.md) · [CHM 兼容性规格](CHM_COMPAT.md) · [开发计划](DEV_PLAN.md)
> 状态：草案。§3 的契约在第 0 阶段落成代码后，以代码为准。

## 1. 总览

```
┌──────────────────────────── Tauri App（每个平台一个进程）────────────────────────────┐
│  主 WebView（应用 origin，可调用 IPC）                                                │
│  ┌──────────┬──────────────────────────────────────────────┬──────────────┐       │
│  │ 左栏      │  标签栏                                      │  Agent 面板   │       │
│  │ 目录/索引 │  ┌────────────────────────────────────────┐  │  (v2.x)      │       │
│  │ 搜索/书签 │  │ <iframe src="chm://book/page.htm">     │  │              │       │
│  │ 书库      │  │  内容 origin（不可调用 IPC）            │  │              │       │
│  │          │  │  + 注入的 bridge.js ⇄ postMessage       │  │              │       │
│  │          │  └────────────────────────────────────────┘  │              │       │
│  └──────────┴──────────────────────────────────────────────┴──────────────┘       │
│        │ invoke / event                     ▲ chm:// 协议响应                       │
├────────▼────────────────────────────────────┴─────────────────────────────────────┤
│  Rust 后端（src-tauri）：commands · 协议处理器 · 状态                                │
│        │                                                                          │
│  ┌─────▼────────┐ ┌───────────────┐ ┌──────────────┐ ┌──────────────┐ ┌──────────┐ │
│  │ chimera-chm  │→│chimera-content│ │chimera-index │ │chimera-store │ │chimera-  │ │
│  │ 容器/LZX/元数据│ │HTML 管线/路径  │ │tantivy/CJK   │ │SQLite/迁移    │ │ai-proxy   │ │
│  └──────────────┘ └───────────────┘ └──────────────┘ └──────────────┘ └──────────┘ │
└──────────────────────────────────────────────────────────────────────────────────┘
          同一组 crate 也被 `chimera` CLI（含 `chimera mcp`）复用
```

## 2. 仓库布局

v1 的 Swift 代码（`Package.swift`、`Sources/`、`Tests/`、`scripts/`）原样保留，继续维护到 v2 桌面版达到对等，之后迁入 `legacy/` 或归档分支。v2 代码只放在下面这些新目录里，与 v1 互不干扰：

```
Cargo.toml                 # workspace 根
crates/
  chimera-chm/             # 纯 Rust CHM 容器解析（#![forbid(unsafe_code)]）
  chimera-content/         # 路径解析、HTML 改写、桥接注入、HTML Help 控件降级
  chimera-locator/         # Locator 类型与序列化（Rust 与 TS 共用的 schema）
  chimera-index/           # 检索：tantivy、CJK 分词、繁简转换、片段与 Locator
  chimera-store/           # SQLite：书库、书签、位置、设置、问答
  chimera-cli/             # 二进制 `chimera`；子命令 `mcp`（rmcp，stdio）
  chimera-testkit/         # 测试集加载、预期结果比对、差分测试（只作开发依赖）
app/
  src-tauri/               # Tauri v2 外壳：commands、协议、capabilities、各平台配置、AI 请求代理（v2.x）
  ui/                      # React + TS + Vite 前端（shell-wide/ 与 shell-phone/ 两套外壳，共用 components/、state/、agent/）
  bridge/                  # 注入到内容页的 bridge.js（TS 编译产物）
fixtures/
  chm-src/<case>/          # 合成样本工程（.hhp/.hhc/.hhk/html）+ expected.json
  chm-built/<compiler>/    # 编译好的 .chm（自制样本可以入库）
  corpus-b.toml            # 公开真实 CHM 的下载清单（URL + SHA256 + 许可）
tools/
  build-fixtures/          # 调用 chmcmd 或 hhc.exe 批量编译样本
  linkcheck/               # 全书链接检查，输出兼容性报告
  search-eval/             # 搜索评测（评测集 → Top-k 命中率）
skills/chimera/SKILL.md    # 随 CLI 分发的 Agent Skill
fuzz/                      # cargo-fuzz 目标
```

**依赖规则**：`crates/*` 不得依赖 Tauri；`chimera-chm` 只依赖 `lzxd`、`encoding_rs` 和极少量工具 crate；UI 代码只能通过 `app/src-tauri` 暴露的 commands 访问 core。

## 3. 核心契约（第 0 阶段落成代码，各工作包基于它并行开发）

### 3.1 chimera-chm

```rust
pub trait RandomAccess: Send + Sync {          // 文件、Android fd、内存字节都可以实现
    fn len(&self) -> u64;
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
}

pub struct Chm { /* Send + Sync；内部有 LZX 块 LRU 缓存 */ }
impl Chm {
    pub fn open(src: Arc<dyn RandomAccess>) -> Result<Self, ChmError>;
    pub fn entries(&self) -> impl Iterator<Item = &Entry>;   // 按内部路径排序
    pub fn entry(&self, path: &str) -> Option<&Entry>;       // 精确匹配
    pub fn read(&self, entry: &Entry) -> Result<Vec<u8>, ChmError>;
    pub fn read_range(&self, entry: &Entry, range: Range<u64>) -> Result<Vec<u8>, ChmError>;
    pub fn system(&self) -> &SystemInfo;   // #SYSTEM：标题、默认页、LCID、目录/索引文件、合并文件
    pub fn windows(&self) -> &[WindowDef]; // #WINDOWS
    pub fn topics(&self) -> Result<Vec<Topic>, ChmError>;    // #TOPICS + #URLTBL + #STRINGS
    pub fn binary_toc(&self) -> Result<Option<Vec<TocNode>>, ChmError>; // #TOCIDX
}
pub fn parse_sitemap(bytes: &[u8], enc: &'static Encoding) -> Sitemap; // .hhc/.hhk，容错解析
pub fn detect_encoding(chm: &Chm, page: Option<&[u8]>) -> &'static Encoding; // LCID → meta → 嗅探
```

**内部结构**：ITSF 头 → ITSP 目录（PMGL 叶块、PMGI 索引块）→ 第 0 节（未压缩）和第 1 节（MSCompressed：ControlData、ResetTable、Content）。LZX 解压使用 `lzxd`，按 reset 区间解压并缓存（LRU，默认 128 块，对应 v1 PERF_REVIEW 的 P0-4）。所有长度和偏移都做溢出检查（chmlib 曾有 CVE-2025-48172）。

### 3.2 chimera-locator

```rust
pub struct Locator {
    pub book: BookId,                 // 书文件内容哈希（与路径无关，书移动后仍有效）
    pub path: String,                 // 规范化后的内部路径
    pub fragment: Option<String>,     // #anchor
    pub css: Option<String>,          // 最近块级元素的结构路径，例如 "body>div:nth-of-type(3)>p:nth-of-type(2)"
    pub quote: Option<TextQuote>,     // { prefix, exact, suffix }，借鉴 W3C Web Annotation 的 TextQuoteSelector
    pub progress: Option<f32>,        // 元素内或页内的偏移比例（0..1），作为最后的兜底
}
```

**解析顺序**：fragment（命中即结束）→ quote（模糊匹配，容忍空白差异）→ css → progress。Rust 侧（CLI 的 `cite`、搜索命中）负责生成 Locator，bridge.js 负责在页面里解析和上报。两侧共用同一份 JSON Schema，并有跨语言测试。

**使用方**：阅读位置、书签、搜索命中（C10）、AI 引用、`chimera://open?loc=...` 深链接。

### 3.3 chimera-content（内容服务管线）

桌面内容地址为 `chm://localhost/<BookId>/<会话凭证>/<path>`，Windows 使用 `http://chm.localhost/<BookId>/<会话凭证>/<path>`。会话凭证不持久化。标签快照和书签将原始查询串与 Locator 分开保存，区分空查询与无查询。

```
请求 → 路径规范化（C3：大小写/反斜杠/%xx/GBK）→ entry 查找（大小写不敏感的索引）
     → 非 HTML：直接输出（嗅探 MIME，支持 Range）
     → HTML：按 detect_encoding 解码 → 转成 UTF-8
            → lol_html 流式改写：
                · 链接：ms-its: / mk:@MSITStore: / its: / 相对路径 → chm://（C2）
                · <OBJECT classid=adb880a6…> → 可点击的 HTML 降级（C5）
                · <meta charset> 改为 utf-8
                · 注入 <script src="<本书 origin>/_chimera/bridge.js"> 和主题 CSS（与书页同源，CSP 的 'self' 即可放行）
            → 响应头：CSP（禁止 http(s)；允许 inline/eval 以兼容老页面）、X-Content-Type-Options
```

**为什么纯 Rust 解析器方便"自定义渲染"**：渲染最终仍由 WebView 完成。真正决定能否自定义的是上面这条**服务管线**，而这条管线需要：①大小写不敏感的完整路径索引，②#TOPICS、#URLTBL、#TOCIDX、#SYSTEM 等内部结构（chmlib 不解析这些），③按块的随机读取和缓存控制。纯 Rust 实现能把这些直接作为 API 暴露出来；它同时也解决了 LGPL 在 iOS 上的问题和内存安全问题。

### 3.4 bridge.js ⇄ 主界面协议

内容 iframe 与主界面跨源。每次 iframe 加载时，主界面通过 `postMessage` 把一个 `MessageChannel` 端口交给 bridge.js（握手），之后双方只经这个端口通信。书页脚本不可信，主界面把每条内容消息都当作不可信请求处理（授权规则见 `app/bridge/protocol.ts` 文件头，那里是本协议的权威定义；下表为概览）。

| 方向 | 消息 | 用途 |
|---|---|---|
| 内容 → 主 | `ready{path,query?,title,headings}` | 页面加载完成，同步标签标题和目录高亮（C8） |
| 内容 → 主 | `navigate{href,newTab}` | 拦截链接点击（含 ⌘/Ctrl+点击）；外部链接经原生对话框确认后用系统浏览器打开 |
| 内容 → 主 | `position{locator}` | 节流上报阅读位置（C9）；内容侧的 Locator 不含 book，由主界面按会话补全 |
| 内容 → 主 | `selection{text,locator}` | 选中文字，供书签、引用、发给 agent 使用 |
| 主 → 内容 | `reveal{requestId,locator,highlight}` | 定位并高亮（C1、C10、AI 引用回跳） |
| 主 ⇄ 内容 | `find` / `findResult` | 按请求编号匹配页内查找结果（F6） |
| 主 ⇄ 内容 | `theme` / `themeApplied` | 下发样式和颜色映射，按请求编号确认首轮配色完成（U3） |

### 3.5 安全模型

- 本地主窗口和 macOS 设置窗口分别授权。设置窗口只开放窗口操作与偏好读写。书页 iframe 使用 `sandbox="allow-scripts"`，没有 IPC 权限。站外子资源受 CSP 和内容管线限制，打开外链须经原生对话框确认。
- 每个标签持有独立的内容会话。协议层在读取和交付时校验窗口、BookId 与会话凭证。关闭会话或重载主界面会撤销授权。跨书导航由 Rust 解析目标并登记新会话。移动端内容协议暂时禁用，待 WP4.1 安全评审。各平台差异和冒烟用例见[桌面安全设计](../app/src-tauri/SECURITY.md)。
- 页面内的跨书锚点（`ms-its:b.chm::/p.htm#frag`）的 `#frag` 按**目标书**的编码解码（与跨书路径相同）。
- CHM 是不可信输入：解析器 `forbid(unsafe_code)`，加模糊测试，所有长度做上限检查。
- AI 工具只读；书的内容进入提示词时做隔离标注（PRD §7）。

## 4. 检索（chimera-index）

- **引擎**：tantivy，每本书一个索引目录（位于应用缓存目录，键为书的哈希），schema 带版本号，版本变化时重建。
- **字段**：`book`、`path`、`title`、`headings`、`body`、`toc_ancestors`（facet，用于目录子树范围 S-4）、`section_title`。
- **分词**：CJK 按字二元组（bigram）建索引，另存单字字段以支持单字查询；拉丁文做小写化和 ASCII 折叠；**不使用 SQLite FTS5 的 trigram**（它要求查询至少 3 个字符，二字词查不了）。
- **繁简**：索引和查询都统一转成简体（`zhconv` 或 OpenCC 数据），原文保留，用于摘要和高亮。
- **命中**：tantivy 召回 → 在原文上做子串校验和定位（保证"精确短语"模式的语义，也保证高亮准确）→ 生成摘要和 Locator。
- **评测**：`tools/search-eval` 读取评测集（查询 → 预期页面集合），输出 Top-1/3/10 命中率，并与 v1 基线对比；接入 CI 作为回归门槛。
- **v2.x 混合检索**：向量索引（如 EmbeddingGemma 级别的模型，通过 ONNX/ort 或 candle 运行）与 BM25 用 RRF 融合；模型可选下载，是否默认开启由评测结果决定。

## 5. 存储（chimera-store）

SQLite（rusqlite）加迁移脚本。表：`books`（哈希、路径、标题、最后打开时间）、`bookmarks`、`positions`（Locator）、`toc_expansion`、`settings`（JSON）、`recents`、`conversations`（v2.x）。

应用只使用 v2 状态目录，不再读取 v1 文件或提供导入命令。保留 SQLite 既有迁移和已写入 v2 的旧版偏好、目录展开状态等数据。

## 6. 前端（app/ui）

- React + TypeScript + Vite；Tailwind CSS；Radix UI 基础组件；TanStack Virtual（目录可能超过 8000 项，必须虚拟化）；cmdk（命令面板）；Zustand（状态）；i18next（中英文）。
- **两套外壳，共用底层**：
  - `shell-wide`（宽屏和中屏，PRD U2）：`ActivityBar | LeftPanel | Tabs+ContentFrame | AgentPanel`；在 600–840dp 时左右栏改为浮层。
  - `shell-phone`（<600dp，PRD U2b）：导航栈式路由，依次为书库首页 → 书籍主页（搜本书、目录、索引、书签）→ 沉浸式阅读页 → 全屏会话；"最近页面"栈代替标签栏。
  - 两套外壳共用 `state/`（Zustand：书库、标签或最近页面、阅读位置、设置）、`components/`（目录列表、搜索结果、书签项、引用卡片等）和 `agent/`；外壳只负责页面结构和导航。
  - 外壳由 `shellFor(width, height)`（`app/ui/src/design/tokens.ts`）按宽和高共同选择：宽度 < 600dp，或宽度 ≥ 600dp 但高度 < 480dp（手机横屏）时用 `shell-phone`。切换外壳（折叠屏展开或折叠、分屏）前先把当前状态序列化，保证"同一本书、同一位置"继续阅读；宽屏标签与手机"最近页面"之间的状态映射见 DESIGN §5.1。
  - **配色方案**：界面令牌与书页颜色来自同一个配色方案（默认 Nord，预置与用户自定义见 DESIGN §3）。界面侧以 CSS 变量切换；书页侧由主界面生成 `theme{css, remap}` 消息交给 bridge（`app/bridge/protocol.ts`）。
  - 内容 iframe 与 bridge 协议在两套外壳中完全相同。
- 设计体系：在第 2 阶段 WP2.1 中先产出设计令牌（颜色、字体、间距、圆角、动效）和组件规格，再写页面。

## 7. Agent 接口

- **CLI**（clap）：`chimera <info|toc|search|read|resolve|cite|library|mcp>`，所有命令都支持 `--json`（输出带 `schema_version`）；退出码有统一约定。CLI 与 App 共用书库数据库和索引缓存，以只读方式打开，避免锁冲突。
- **Skill**：`skills/chimera/SKILL.md`，描述查书的流程（先 search，再 read 目标段落，最后用 cite 生成引用）。
- **MCP**：`chimera mcp` 使用 rmcp（官方 Rust SDK），通过 stdio 暴露 search、read、toc、cite 工具，内部复用 CLI 的实现。
- **内置 agent（v2.x）：采用成熟运行时，不自研循环。**
  - **选型**：Vercel AI SDK 7 的 `ToolLoopAgent`（TypeScript），运行在主 WebView 中。备选为 Rust 的 `rig`。
  - **选它的理由**：
    - 提供方覆盖最广：官方提供 OpenAI、Anthropic、DeepSeek 等 provider 和 openai-compatible provider，OpenRouter 有社区 provider；
    - 工具循环、流式输出、重试等能力成熟，并且有面向聊天界面的状态管理，适合直接做 Agent 面板；
    - 运行在 WebView 中，因此桌面和移动端都能用，不依赖 Node。
    - rig 仍处于 0.x 版本，一年内从 0.36 升到 0.47，API 拆分变动频繁，更适合作为备选。
  - **Key 只写不读**：各 provider 都配置自定义 `fetch`（WP5.1 技术验证已确认三类接口可行），由它调用 Tauri commands `ai_fetch_start`、`ai_fetch_poll`、`ai_fetch_cancel`。Rust 侧的代理负责：①从钥匙串取出 Key 并注入请求头；②只允许请求用户已配置的提供方端点；③由前端轮询取回流式响应（应用禁用 Tauri Channel）。前端只持有 provider ID 和一个占位 Key，Key 在设置页的密码框录入，经只写命令 `ai_key_set` 存入钥匙串，保存后无法读回。契约见 [WP5_AGENT.md](WP5_AGENT.md)。
  - **工具**：`search`、`read`、`toc`、`cite`、`open` 都是对 Tauri commands 或界面操作的薄封装，全部只读；运行时在模型输入中标记并隔离书中内容。该标记仅用于模型输入。
  - **发送**。用户提问时固定提供方版本、提问范围和历史代次。工具循环直接继续，Rust 在每次交付正文前复核授权。来源和交付状态供内部校验，不在对话中展示。
  - **提供方与模型**。服务保存地址、接口和一个钥匙串账号。模型按服务分组，分别保存思考档位和收藏。一次事务更新当前服务、模型和所选档位，两个窗口读同一份配置。提问时按实际主机、接口和模型确定可用参数，无法识别时沿用服务默认行为。见 [WP5 §3](WP5_AGENT.md#3-提供方配置与-key)。
  - **获取列表与测试模型**。两项操作由用户在设置中触发。Rust 根据已保存的服务构造请求，只向界面返回候选模型或测试结果。两者都不需要书籍授权，不能携带自定义请求体或调用查书工具。
  - **Key 存储**：桌面用系统钥匙串，移动端用 Keychain 与 Keystore，不可用时报错，不回退到明文。
  - **CLI 不内置 agent**：外部 agent 通过 CLI、Skill 或 MCP 使用 Chimera 即可。

## 8. 平台要点

| 平台 | 要点 |
|---|---|
| macOS | 文件关联（Tauri bundle 的 `fileAssociations`）；触控板滑动翻页需要自己实现；沿用 bundle id `io.github.rene.chimera` |
| Windows | WebView2；自定义协议映射为 `http://chm.localhost` |
| Linux | WebKitGTK 4.1；性能和 bug 最多，列为"尽力支持" |
| iOS | 声明 `.chm` 文档类型；从"文件"App 打开（security-scoped URL）；不能启动子进程（因此不能用 sidecar） |
| Android | SAF `content://` 通过 `ParcelFileDescriptor` 实现 `RandomAccess`，失败时复制到应用沙盒；Activity 重建时恢复 WebView 状态；返回手势对应阅读历史 |

## 9. 测试策略

| 层 | 手段 |
|---|---|
| 解析 | 单元测试；样本测试集 A 的预期结果比对；**与 chmlib 做差分测试**（`chimera-testkit` 用 `cc` 编译仓库中 vendored 的 chmlib，仅作开发依赖，不随产品分发）；`cargo-fuzz` 覆盖 ITSF/ITSP、LZX、sitemap |
| 内容管线 | 输入 HTML 到输出 HTML 的快照测试（insta） |
| 兼容性 | `tools/linkcheck` 在 A、B、C 三层测试集上统计链接可解析率和 C 系列通过率 |
| 检索 | `tools/search-eval` |
| 前端 | Vitest 单元测试；Playwright 测前端（模拟 IPC）；bridge.js 用 Playwright 跑真实页面测试 |
| 端到端 | 桌面三平台使用 `CHIMERA_SMOKE` 验证真实 WebView 中的隔离和导航，基准书渲染按本机文件门控 |
| 性能 | criterion 基准测试（打开、建索引、搜索）；基准书相关测试按文件是否存在门控 |

[v2 CI](../.github/workflows/ci-v2.yml) 在 macOS、Windows、Ubuntu 上运行 Rust 测试、Clippy 和 WebView 冒烟。Ubuntu 另跑格式检查、正式配置测试、IPC 契约检查及前端 lint、类型检查、Vitest 和 Playwright。
