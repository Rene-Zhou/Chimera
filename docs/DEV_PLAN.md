# Chimera v2 多 Agent 开发计划

> 配套：[PRD](PRD.md) · [架构](ARCHITECTURE.md) · [CHM 兼容性](CHM_COMPAT.md)
> 本计划沿用 v1 `docs/v1/PERF_REVIEW.md` 中验证过的做法：**先合入契约，再按文件独占划分工作流，各工作流在独立 worktree 中并行开发，最后统一验收。**

## 1. 角色与模型分工

| 角色 | 模型 | 适合的任务 | 默认推理强度 |
|---|---|---|---|
| **编排者 / 架构师** | Claude Opus 5.5（主线程） | 规划、契约设计、集成、阶段验收、与首要用户沟通 | high |
| **前端与设计** | Claude Opus 5.5（子任务） | 设计体系、UI/UX、React 组件、交互、响应式与移动端布局、文案 | high；设计体系阶段用 xhigh |
| **复杂后端** | GPT 6.3 Astra（2026-12-12 起替代 6.2 Astra） | CHM 解析与 LZX、内容管线与路径解析、Locator 解析算法、检索与分词、agent 循环、安全评审 | high；解析器与检索用 xhigh |
| **通用工程** | GPT 6.2 Sol | 脚手架、CI、CLI/MCP、存储与迁移、测试集工程与工具、Tauri 外壳、打包发布、移动端构建配置 | medium；Tauri 安全相关用 high |

**交叉评审规则**：每个工作包合入阶段分支之前，由另一个模型评审，评审作为新的委派任务发起。

- Sol 写的后端代码 → Astra 评审（medium）
- Astra 写的后端代码 → Sol 评审正确性与测试覆盖（medium）；涉及解析器或安全时，再加一轮 Astra 评审（high，用新的上下文）
- Opus 写的前端代码 → Sol 评审工程质量（medium）；视觉与交互由首要用户在阶段关卡验收
- 工作包合入阶段分支前，由编排者做集成检查；阶段 PR 另有 Codex 自动审查和三平台 CI

## 2. 协作约定

1. **契约先行**：每个阶段开始前，由编排者把跨工作包的接口（Rust trait/类型、JSON Schema、postMessage 协议、IPC commands）合入集成分支 `v2`，工作包只能实现契约，不得擅自修改。需要改契约时，先回报编排者。
2. **文件独占**：每个工作包列出自己独占的目录或文件，不得修改范围之外的文件。根目录 `Cargo.toml` 由编排者统一修改（已预先登记 lzxd、lol_html、tantivy、zhconv、rusqlite、cc）。工作包需要新依赖时，可以直接在**自己 crate 的** `Cargo.toml` 中添加（固定精确版本），并在交付报告中说明；`Cargo.lock` 的合并冲突由编排者重新生成解决。
3. **隔离与分支**（2026-12-12 起，第 1 阶段开始执行）：**任何开发都不直接提交到 `main`**。
   - **每个阶段一个分支**，通常从集成分支 `v2` 拉出 `phase-N`，不再为每个工作包开 PR。第 3 阶段按首要用户指定改用 `v3`，集成目标仍为 `v2`。[v2 CI](../.github/workflows/ci-v2.yml) 对 `v3` 的 push 和阶段 PR 均按原有路径过滤。
   - 需要并行时，用 **worktree 隔离开发环境**：每个 worktree 使用一个本地临时分支（如 `wp/1.1-container`，不能用 `v2/` 前缀），只提交、不推送、不开 PR；交叉评审通过后，由编排者在本地合并进阶段分支并推送，然后删除临时分支。串行或互不冲突的小改动可以直接在阶段分支上提交。
   - 阶段结束时，阶段分支以**一个 PR** 合入 `v2`（三平台 CI 加 Codex 自动审查），经首要用户在关卡确认后合并。`v2` 在阶段关卡（最迟 G2 桌面版达到对等时）经首要用户确认后，再以 PR 合入 `main`。
   - `main` 只接收纯文档 PR 和 v1 的维护修复（同样走 PR）。v2 代码都在新目录中，不影响 v1 的构建和发布流水线。
4. **完成定义**：`cargo fmt --check`、`cargo clippy -D warnings`、`cargo test` 全部通过（前端为 lint、typecheck、Vitest）；验收标准中列出的证据写进交付报告和合并提交说明（阶段 PR 汇总引用）；新增的公共 API 有文档注释。
5. **测试驱动**：解析与检索类工作包先写测试（A 层样本 + `expected.json`），再写实现。
6. **基准书门控**：基准书和 C 层的书都位于 `fixtures/corpus-c/`（不入库）。依赖它们的测试在文件不存在时跳过（沿用 v1 的做法）；在 worktree 中需要设置 `CHIMERA_CORPUS_C` 为主仓库该目录的绝对路径。
7. **阶段关卡**：每个阶段结束时，由首要用户确认后才进入下一阶段（标记 👤 的项需要首要用户参与）。

## 3. 阶段与工作包

依赖关系一览（→ 表示依赖）：

```
P0 基础 ─┬─ WP0.1 脚手架+CI ─┐
         ├─ WP0.2 核心契约 ───┼─→ P1 core ─┬─ WP1.1 容器/LZX ──┬─→ WP1.6 CLI/Skill/MCP ─→ G1
         ├─ WP0.3 A 层样本 ───┘            ├─ WP1.2 元数据/目录 ─┤
         └─ WP0.4 B 层/linkcheck           ├─ WP1.3 内容管线 ───┤
                                          ├─ WP1.4 检索 ───────┤
                                          ├─ WP1.5 存储/迁移 ───┘
                                          └─ WP2.1 设计体系（提前启动，与 P1 并行）
P2 桌面 ── WP2.2 Tauri 外壳 ─┬─ WP2.3 bridge.js ─┬─ WP2.4 界面外壳 ─ WP2.5 阅读功能 ─ WP2.6 打包 → G2
P3 书库/检索 ── WP3.1 ~ WP3.3 → G3
P4 移动端 ── WP4.1 构建 ─ WP4.2 移动 UX ─ WP4.3 性能 → G4
P5 AI（v2.x）── WP5.1 ~ WP5.5 → G5
```

### 第 0 阶段：基础与契约

| WP | 内容 | 模型 / 强度 | 独占范围 | 验收 |
|---|---|---|---|---|
| 0.1 | Cargo workspace、各 crate 空骨架、rustfmt/clippy 配置、`ci-v2.yml`（macOS/Windows/Ubuntu 三平台矩阵）；`.gitignore` 补充 `target/`、`node_modules/` | Sol / medium | `Cargo.toml`、`crates/*/Cargo.toml`、`.github/workflows/ci-v2.yml`、`rust-toolchain.toml` | 三平台 CI 全绿；v1 的 `ci.yml` 不受影响 |
| 0.2 | 按 ARCHITECTURE §3 写出契约代码：`RandomAccess`、`Chm` 的公开 API（方法体先写 `todo!()`）、`Entry`、`ChmError`、`Locator` 及其 JSON Schema、内容管线 trait、检索 API、postMessage 协议的 TS 类型 | **Opus（编排者）/ high**；Astra / high 评审 | `crates/*/src/lib.rs` 中的公开类型、`app/bridge/protocol.ts` | 能编译；Astra 评审通过；文档注释完整 |
| 0.3 | 测试集工具：`tools/build-fixtures`（调用 chmcmd；Windows CI job 调用 hhc.exe）、`chimera-testkit` 中的 `expected.json` 加载与比对；先完成 CHM_COMPAT §1.2 中的 8 个样本（basic、enc-gbk、enc-big5、path-tolerance、anchors、cross-book、activex、no-hhc）；**chmlib 参考读取器**（`chimera-testkit` 中用 `cc` 编译 vendored chmlib，实现 `chimera_chm::ContainerRead`），供 WP0.4 与 WP1.2～1.4 在 WP1.1 完成前使用 | Sol / high | `fixtures/`、`tools/build-fixtures/`、`crates/chimera-testkit/` | 两种编译器的产物都已入库；CI 重新编译后哈希一致 |
| 0.4 | `fixtures/corpus-b.toml` 加下载脚本（含 SHA256 校验）；`tools/linkcheck` 骨架（先基于 chmlib 参考读取器跑通，后续切换到 chimera-chm） | Sol / medium | `fixtures/corpus-b.toml`、`tools/linkcheck/`、`tools/corpus/` | 能在 B 层上输出 `compat-report.json`，作为**基线** |

👤 **G0** ✅（2026-12-12 通过）：PRD 评审通过；C 层 5 本书已放入 `fixtures/corpus-c/`；搜索金标 78 条由子代理构建（Sol / high，格式见 CHM_COMPAT §5），首要用户抽查通过。

### 第 1 阶段：Rust core + CLI/MCP

分支 `phase-1`。WP1.1～1.5 与 WP2.1 可以完全并行；WP1.2～1.4 在 WP1.1 完成之前，先基于 `chimera-testkit` 提供的 chmlib 参考读取器（实现了同一个 trait）开发。

| WP | 内容 | 模型 / 强度 | 独占范围 | 验收 |
|---|---|---|---|---|
| 1.1 | 纯 Rust 容器：ITSF/ITSP/PMGL/PMGI、第 0/1 节、LZX（`lzxd`）及 reset table、块 LRU 缓存、`read_range`；`forbid(unsafe_code)`；fuzz 目标 | **Astra / xhigh** | `crates/chimera-chm/src/container/`（契约在 `container/mod.rs` 中，签名不可改）、`fuzz/`（已从 workspace 排除，自成 cargo-fuzz 工程） | A 层全部通过；与 chmlib 在 A、B、基准书上逐 entry 字节一致；模糊测试 1 小时无 panic；基准书顺序读取全部页面 ≤ v1 用时 |
| 1.2 | 元数据：#SYSTEM、#WINDOWS、#TOPICS、#URLTBL、#STRINGS、#TOCIDX；sitemap（.hhc/.hhk）容错解析（**移植 v1 的 `CHMSitemapParser`、`CHMSystemInfo`、`CHMTextDecoder` 及其测试**，包括 .hhk 双 Name 的处理）；编码检测 | Sol / high | `crates/chimera-chm/src/meta/`、`src/sitemap/`、`src/encoding/`、`src/chm.rs` | v1 的对应测试全部移植并通过；基准书目录 8514 项、索引 21 条与 v1 一致；`no-hhc`、`binary-toc` 样本通过 |
| 1.3 | 内容管线：路径规范化与大小写不敏感索引、lol_html 改写（链接、OBJECT 降级、charset、注入）、CSP；HTML 快照测试 | **Astra / high** | `crates/chimera-content/src/path/`、`src/serve/` | `path-tolerance`、`cross-book`、`activex`、`anchors` 样本通过；linkcheck 的 B 层链接可解析率 ≥ 基线 |
| 1.4 | 检索：tantivy schema、CJK 二元组与单字字段、繁简转换、子树 facet、原文校验、摘要、Locator 生成；`tools/search-eval` | **Astra / xhigh** | `crates/chimera-index/`、`crates/chimera-content/src/text/`、`tools/search-eval/`（骨架已由编排者登记进 workspace） | 评测集 Top-3 命中率 ≥ 90% 且 ≥ v1 基线；基准书建索引 ≤ 5s、搜索 p95 < 100ms（M 系列芯片） |
| 1.5 | SQLite 存储与迁移；v1 数据导入（ARCHITECTURE §5） | Sol / medium | `crates/chimera-store/` | 用 v1 状态目录的样例完成导入测试；迁移可重复执行 |
| 1.6 | CLI（全部子命令及 `--json` schema）、`skills/chimera/SKILL.md`、`chimera mcp`（rmcp） | Sol / high | `crates/chimera-cli/`、`skills/` | 在真实的 Claude Code 和 pi 中，用 Skill 完成 5 个查书任务并给出正确引用；MCP 通过 inspector 验证 |
| 1.7 | linkcheck 切换到 chimera-chm 和内容管线；生成 A、B、C 三层兼容性报告 | Sol / medium | `tools/linkcheck/` | A 层 100%；B 层 ≥ 99% |

👤 **G1** ✅（2026-12-13 通过）：首要用户在本机用 CLI 查基准书；审阅兼容性报告和搜索评测结果；确认 WP2.1 设计原型（决定见 DESIGN §10，含改用 Nord 默认配色、配色方案可自定义、手机正文末尾上一篇/目录/下一篇导航）。PR #9 已合入 `v2`。

**第 1 阶段交付状态（2026-12-12，分支 `phase-1`）**：WP1.1～1.7 与 WP2.1 均已合入，每个工作包都经过交叉评审。

| 指标 | 结果 | 门槛 |
|---|---|---|
| 纯 Rust 容器与 chmlib 逐条差分（A/B/C 23 本、31,143 条目、806 MB） | 0 差异 | 一致 |
| 基准书顺序读取 7,028 页 | 74.6 ms（v1 等效 chmlib 115.5 ms） | ≤ v1 |
| 基准书目录 / 索引 | 8,514 项 / 21 条 | 与 v1 一致 |
| 兼容性：A 层 | 全部 100% | 100% |
| 兼容性：B 层链接 / 锚点 | 99.78% / 93.80% | 链接 ≥ 99% |
| 兼容性：C 层链接 / 锚点 / 目录 | 98.02% / 99.18% / 91.39% | 只报告 |
| 检索：盲测集非 question Top-3（权重冻结后只运行一次） | 85.0%（34/40） | ≥ 85% |
| 检索：开发集非 question Top-3（118 条） | 95.50% | ≥ 90% |
| 基准书建索引 / 搜索 p95 | 约 1.3 s / 约 31 ms | ≤ 5 s / < 100 ms |

**遗留事项**：
- A 层 `binary-toc` 样本需 hhc.exe 编译，尚未入库（已用 B 层 3 本书的 #TOCIDX 与 .hhc 逐节点比对替代验收）。
- 检索弱项：英文缩写与单字查询（盲测各 2/5），纳入 WP3.2。
- `lzxd` 0.2.7 无法报告中间压缩块的结束状态，只能校验首尾。
- Windows 上索引发布的断电安全依赖"保留上一代 + 完成标记"，需 Windows 实机验证。
- v1 目录展开状态的节点 ID → v2 先序序号换算已在第 2 阶段接入，首次打开导入书时执行，已有 v2 展开状态优先。
- `chimera-content` 宜公开链接用途分类与 HHCtrl 目标接口，供 linkcheck 去掉临时适配；`Chm::toc()` 宜暴露实际采用的目录文件路径。
- Locator 的 `path` 仍禁止字面 `#`，建索引时跳过这类页面。放宽限制需要统一评审契约。
- G1 Skill 实测（全新 Claude Code 实例只凭 Skill 与 CLI 回答基准书 5 个规则问题）：27 条引用全部通过原文校验，5 题都命中金标 grade 2 页面。深链接仍携带完整 Locator，长度优化待评估；`cite` 的路径在 `locator.path`。

### 第 2 阶段：桌面应用（目标为 v1 对等）

**2026-12-14 · `phase-2` 收尾，G2 待验收。** 以下为分支内已实现的范围。工作包表中的验收项仍按目标列出。

- [桌面外壳](../app/src-tauri/README.md)接入文件打开、单实例、`chimera://open` 和[按标签隔离的内容会话](../app/src-tauri/SECURITY.md)。[书页桥接](../app/bridge/README.md)支持语义定位、逐处高亮、页内查找和配色重映射。
- [桌面阅读器](../app/ui/README.md)接入多标签、目录与关键词、书签备注、横滑历史、阅读位置恢复和 macOS v1 导入。目录、历史、标签快照与书签区分同一路径的不同查询串。已修复 WebKit 切页后首次滚动和滚动条轨道配色。
- 已有三平台打包配置、发布工作流和 Homebrew 模板。updater 尚未接入。嵌套框架沿用原生导航，ALink 仅解析本书直接主题，须在 C4、C5 验收时核对。

**本机回归（macOS，代码 `7987903`）**：`cargo test --workspace` 通过 269 项、忽略 4 项；`pnpm test` 通过 Vitest 241 项、Playwright 170 项（Chromium、WebKit）。IPC 与冒烟外壳的 Node 测试通过 4 项。[WebView 冒烟](../app/src-tauri/README.md)通过基准书目录和两页渲染、正文 IPC 拒绝、同书加载、跨书请求拒绝、站外导航拦截、重载撤销检查。

| WP | 内容 | 模型 / 强度 | 独占范围 | 验收 |
|---|---|---|---|---|
| 2.1 | **设计体系**（第 1 阶段期间就启动）：设计令牌（浅色和深色）、字体、图标风格、组件规格；**两套信息架构**：宽屏三栏（含中屏浮层）与手机导航栈（PRD U2b），各自的线框图；关键页面的高保真原型（桌面阅读页、手机书籍主页和阅读页，发布为可交互的 Artifact 供评审）。手机交互必须在这一步就定稿，避免第 4 阶段返工 | **Opus / xhigh** | `app/ui/src/design/`、`docs/DESIGN.md` | 👤 首要用户确认原型 |
| 2.1b | **设计修订（G1 反馈）**：默认配色改为 Nord（界面浅色/深色、强调色、命中色、书脊色）；配色方案模型（界面令牌 + 书页颜色为一套方案）、预置方案（Nord、GitHub、Solarized 等，外加白纸、米黄、豆沙绿、墨黑等阅读向方案）与用户自定义（从少数基色推导其余令牌、对比度检查）；手机阅读页正文末尾“上一篇 · 目录 · 下一篇”；同步更新令牌代码与两个原型 | **Opus / high** | `app/ui/src/design/`、`docs/DESIGN.md`、`docs/design/` | 所有预置方案通过 DESIGN §3 的对比度要求（有测试）；原型可切换方案并演示自定义 |
| 2.2 | Tauri 外壳：协议处理器（接入 chimera-content，异步 + Range）、capabilities 隔离、commands（按契约）、文件打开与关联、单实例、窗口状态、深链接 `chimera://open` | Sol / high；**Astra / high 做安全评审** | `app/src-tauri/` | 内容 origin 无法调用 IPC（有测试证明）；共享 origin 平台上书与书之间隔离（ARCHITECTURE §3.5，有测试证明）；三平台都能打开基准书 |
| 2.3 | bridge.js：链接拦截、Locator 上报与解析（C9）、reveal 与高亮（C1、C10）、页内查找（F6）、主题注入、选区上报；Playwright 测试 | **Astra / high** | `app/bridge/` | `anchors` 样本和 Locator 跨字号、跨宽度测试通过；页内查找与 v1 冒烟场景等价 |
| 2.4 | 界面外壳：ActivityBar、左栏各面板（虚拟化目录树、索引、搜索、书签）、标签页、右栏占位与引导、设置、命令面板、专注模式、i18n | **Opus / high** | `app/ui/src/`（`design/` 除外） | F3、F4、F5、F7、F9、F10 达到对等 |
| 2.5 | 阅读功能：历史与滑动翻页、缩放、内容主题、目录同步（C8）、阅读位置恢复（F11）、v1 数据导入的引导界面 | **Opus / high** | `app/ui/src/reader/` | F6、F8、F11、C8 验收通过 |
| 2.6 | 打包发布：三平台安装包、`release-v2.yml`、Homebrew Cask 升级路径、updater（默认关闭） | Sol / medium | `.github/workflows/release-v2.yml`、`Casks/`、`app/src-tauri/tauri.conf.json` 中的 bundle 段 | 三平台安装包都能安装运行；从 v1 用 cask 升级后，数据导入成功 |

👤 **G2 待办**：首要用户日常使用桌面版一周，按 [v1 验收清单](v1/acceptance.md)和 [PRD §6.2](PRD.md) 核对 F1–F12、C1–C10。三平台真机安装、基准书打开、系统关联、升级导入及签名决策见[发布清单](RELEASE_V2.md)。验收确认后再发布 v2.0 beta。

### 第 3 阶段：书库与检索升级

**2026-12-14 · `v3` 已在本地集成 WP3.1～3.3。** 书库支持按内容校验重定位、同路径替换和旧索引清理，移出书籍后保留阅读数据。搜索面板支持本书、当前章和书库范围，精确短语、按书及章节分组和逐处回跳。远端三平台 CI、G3 实机验收和独立盲测均待完成。

**开发回归**：既有真实书逐书评测共 118 条，Top-3 命中非问句 106/111、问句 0/7。公开跨书合成样本覆盖 4 本书、7 题，命中 11/11 个目标对。两组结果均不计入独立盲测或 G3 验收。

**版本兼容**：切换前建议退出所有旧客户端，备份书库数据库，并同步升级桌面端和 CLI。新版首次以读写方式打开书库时执行迁移 008，此后旧二进制会拒绝打开该库。若旧连接仍在，新版自动隐藏书籍 A 后，旧版再对 A 调用 `remove_from_library` 不会改变数据库，新版无法识别这次移出意图。旧版 CLI 只读，不负责修复书库。升级不会自动全量重建旧索引缓存。

| WP | 内容 | 模型 / 强度 | 验收 |
|---|---|---|---|
| 3.1 | 书籍重定位、跨书索引管理和缓存清理（L1、L3） | Sol / medium | 移动后能重新定位，删除或替换后清理旧索引 |
| 3.2 | 验证跨书查询、目录子树、章节分组和精确短语（S-4、S-5）。改进英文缩写与单字查询（盲测各 2/5）。改动排序前将已用的 `gold/test` 并入开发集，重建盲测集 | Astra / high | 评测集的跨书查询达标 |
| 3.3 | 完善书库界面和搜索面板 | Opus / high | 👤 首要用户验收 |

#### WP3.0 共享契约

**书库与打开（WP3.3 接入）**。以 [IPC 类型](../app/ipc/commands.ts) 和[跨语言样例](../app/ipc/wire-samples.json)为准。宿主已接入两个可选参数，省略时保留旧调用行为。

- 重新定位由主界面调用 `pick_book`。取消即结束，选定后调用 `library_add({ path, expectedBook })`，传入原书 BookId。成功后刷新书库，不打开标签、不创建会话、不更新最近打开时间。主动添加新书可只传路径。
- 书库按 ID 打开、恢复标签及跨书搜索结果回跳均用目标书的 `open_book({ path, expectedBook, locator? })`。保存的位置失效时，回退默认页只去掉 `locator`，保留同一 `expectedBook`。不可降级为只传路径。主界面主动按路径打开新文件仍可不绑定 ID。
- 宿主按本次打开文件的内容哈希校验。文件或所传 `locator.book` 与 `expectedBook` 不同，均在写库和创建会话前返回 `invalid_input`。不得把书页消息转成上述命令。书页发起的跨书链接仍走 `resolve_open_book`。

**生命周期（WP3.1 实现，以下为建议 Rust 签名）**。现有 `books` 加 `upsert_book` 无法在同一事务中返回被替代的书，`BookIndex` 只有打开和构建接口。以下变更限于 Rust 内部，保留已有调用方兼容性。

- `chimera-store` 提供 `Store::register_book(&self, book: &Book) -> Result<BookRegistration>`，返回 `BookRegistration { book: Book, replaced: BTreeSet<BookId> }`。在单个写事务内按 ID 登记规范路径与元数据，保留原加入时间，未打开时保留原最近打开时间。隐藏同一路径下其他可见 ID，返回实际保存的书和本次隐藏的全部 ID。移位不清理本书，同路径多条历史冲突须一次处理，事务失败不产生清理请求。沿用 `remove_from_library` 隐藏被移出的书，保留书签、位置、目录展开状态。
- `chimera-index` 提供 `BookIndex::remove_cached(cache_root: &Path, book: &BookId) -> Result<(), IndexError>`。只清理可信缓存根下 `indexes/<BookId>` 的自有索引文件，在既有发布锁下协调读写，核对归属，拒绝链接和越界路径。目录缺失视为成功，不删除其他书、无关文件或源 CHM。
- 宿主在登记或移出成功后按 ID 调度清理，协调预建、查询、活动会话与重新登记，清理前复核书库状态，避免误删新索引或旧任务重新发布。占用或清理失败时可重试，不回滚已提交的书库变更。UI 不传缓存路径。

**检索（WP3.2 验证、WP3.3 展示）**。沿用 `search_start`、`search_status`、`search_cancel`。范围 `session` 可带从 0 开始的 `toc_node` 限定该节点及其子树；`library` 使用启动时的可见书库快照，可选 `session` 仅绑定来源。逐书核验 ID，不可用书列入 `unavailable_books`。每书独立排序、截断，按 `section_path` 分章，分数不跨书比较。`limit` 为每书 0–200 页，0 只计数，`total_pages` 为截断前匹配页数。IPC 摘要高亮使用 UTF-16 半开区间。每页 `matches` 按正文顺序至多 20 处，逐处回跳用各自的 Locator；`matches_total` 为该页全部命中数，含重叠与截断部分。沿用 `exact`、排序和 CLI JSON。

### 第 4 阶段：移动端（iPad、Android 平板与折叠屏、手机）

> 前置条件 👤：安装完整 Xcode（当前只有 Command Line Tools）、JDK 和 Android SDK/NDK；决定是否申请 Apple 开发者账号。

| WP | 内容 | 模型 / 强度 | 验收 |
|---|---|---|---|
| 4.1 | **先解决移动端内容隔离**（WP2.2 安全评审 B1：Android 不支持 `DOCUMENT_START_SCRIPT` 时 Wry 会把含 IPC 授权值的初始化脚本注入自定义协议响应；Tauri 把 `chm` 协议也认作 `Local`。WP2.2 在移动端禁用了内容协议，本 WP 需给出经 Astra 安全评审的方案后再启用）；iOS 与 Android 构建配置；文档类型与打开方式；Android SAF 的 `RandomAccess` 实现；生命周期与 WebView 状态恢复；CI 移动端构建 | Sol / high | 真机上能打开基准书；折叠屏展开或折叠后状态不丢失 |
| 4.2 | `shell-phone` 实现（PRD U2b）：书库首页、书籍主页、沉浸式阅读页、"最近页面"栈、全屏会话、底部工具栏与手势、返回行为规则；中屏浮层；折叠屏切换外壳时保持状态 | **Opus / high** | 👤 首要用户在 iPad、手机、Android 宽屏上验收 |
| 4.3 | 移动端性能：内存上限、后台建索引、启动优化 | Astra / medium | 满足 PRD §8 的移动端指标 |

### 第 5 阶段：AI（v2.x）

| WP | 内容 | 模型 / 强度 | 验收 |
|---|---|---|---|
| 5.1 | 基于 AI SDK 7 `ToolLoopAgent` 集成 agent：只读工具定义、系统提示词、引用协议（Locator）、不可信内容的标记、对抗性注入测试集；先做技术验证（spike），确认各 provider 的自定义 `fetch`、流式输出和移动端 WebView 都可行，不可行则切换到 rig | **Astra / high** | 评测问答集的引用准确率；注入样本不会触发越权行为 |
| 5.2 | Rust 侧 `ai_fetch` 代理（Key 注入、端点白名单、流式转发、数据去向记录）+ 各平台钥匙串存储 + 提供方配置的存储 | Sol / high；**Astra / high 做安全评审** | API Key 不出现在 WebView、配置文件和日志中；未配置的端点一律被拒绝 |
| 5.3 | Agent 面板：对话、引用卡片与回跳闪烁、把当前页或选中文字加入上下文、会话范围 | **Opus / high** | 👤 首要用户验收 |
| 5.4 | 混合检索：可选下载 embedding 模型、向量索引、RRF 融合，与 BM25 对比评测 | **Astra / xhigh** | 评测集提升显著时才默认开启 |
| 5.5 | 提供方设置界面与预设（OpenAI、Anthropic、OpenRouter、DeepSeek 等）；对两类自定义接口逐个预设做兼容性冒烟测试（需要首要用户提供测试 Key，或在本地使用兼容的模拟服务） | Sol / medium（界面部分由 Opus 负责） | 每个预设都能完成一次带工具调用的问答 |

## 4. 首要用户的待办（👤 汇总）

| 时间点 | 事项 |
|---|---|
| G0 之前 | 评审 PRD；整理搜索评测集（查询加预期页面）；指定 C 层目录 |
| WP2.1 | 评审设计原型 |
| G2 之前 | 决定 Windows 代码签名；确定各平台最低版本；Apple Developer ID 与公证；WebView2 引导方式（当前 `downloadBootstrapper`）；beta 渠道命名（当前 `chimera@beta`）；配置签名与 tap 所需 secrets（见 [`RELEASE_V2.md`](RELEASE_V2.md)）；批准首次三平台打包演练 |
| 第 4 阶段之前 | 安装 Xcode、JDK、Android SDK；决定是否申请 Apple 开发者账号 |
| 每个关卡 | 实际使用并验收 |

## 5. 本地环境现状（2026-12-12）

已有：rustc/cargo 1.98.1、Node 26、pnpm 11、fpc（含 chmcmd、chmls）、7zz。缺少：Xcode（iOS 构建必需）、JDK 和 Android SDK（Android 构建必需）。详见 [`DEV_ENV.md`](DEV_ENV.md)。
