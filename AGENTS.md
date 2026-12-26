# AGENTS.md — Chimera 仓库协作约定

## 仓库现状

- **v1（Swift，macOS）**：`Package.swift`、`Sources/`、`Tests/`、`scripts/`，已发布，处于维护状态。除非任务明确要求，**不要修改 v1 代码**。
- **v2（Rust + Tauri v2，跨平台）**：位于 `crates/`、`app/`、`fixtures/`、`tools/`、`skills/`、`fuzz/`，正在开发中。
- 必读文档：[`docs/PRD.md`](docs/PRD.md)、[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)、[`docs/CHM_COMPAT.md`](docs/CHM_COMPAT.md)、[`docs/DEV_PLAN.md`](docs/DEV_PLAN.md)、[`docs/DEV_ENV.md`](docs/DEV_ENV.md)。

## 协作与验收规则

1. **分工与交付**
   - 主代理先确定共享契约和依赖顺序，派工时一次列明实现、配套测试、独占文件和已确定的接口变更。有先后依赖的工作包按交付顺序衔接，不要求子代理中途发送提交号。
   - 子代理只修改独占范围内的文件，自行完成实现、测试和修正。可直接做向后兼容的增量扩展，如新增公开方法、带默认实现的 trait 方法或可选字段。
   - **每个子任务只在完成时交付一次**。在最终结果里合并说明改动、提交号、检查结果和遗留问题。不要另发开工、进度、阶段提交、测试通过或完成消息。主代理统一向用户汇报。
   - 只有无法在授权范围内继续时才中途联系主代理，例如必须破坏既有跨模块签名、线格式或 IPC/FFI/JNI 契约，或必须改动独占范围外的文件。一次说清阻塞点和所需决定，其余工作继续。
2. **分支与隔离**：**不得直接在 `main` 上提交**。阶段开发在阶段分支（如 `phase-4`）上进行，阶段结束以 PR 合入 `v2`；`v2` 经首要用户确认后合入 `main`。并行子任务在隔离 worktree / 临时分支上提交，不推送、不开 PR，由主代理集成到阶段分支。手动创建的临时 worktree 合入后及时用 `git worktree remove` 清理。
3. **增量自测与全量验收**：
   - 改动涉及 Rust 时通过：`cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。
   - 改动涉及前端时通过：`pnpm lint`、`pnpm typecheck`、`pnpm test`。
   - 改动涉及移动端原生工程时运行对应平台构建或单测（见 [`docs/DEV_ENV.md`](docs/DEV_ENV.md)）。
   - 阶段集成收尾前执行全量检查。交付报告须给出命令和实际通过计数，不能只看退出码（防“假绿”）。
4. **测试集规则**：解析与检索类代码先写测试（A 层样本 + `expected.json`）。依赖基准书或 C 层私有书的测试在文件不存在时必须跳过，不能失败。

## 硬性约束

- **离线优先**：产品代码不得发起任何默认开启的网络请求，不得加入遥测。
- **CHM 是不可信输入**：`chimera-chm` 使用 `#![forbid(unsafe_code)]`；所有长度和偏移须做溢出和上限检查；畸形输入返回错误，不得 panic。
- **内容隔离**：书页运行在独立隔离上下文（桌面 `chm://` sandbox iframe；移动端独立原生 WebView，主窗口 `CONTENT_ENABLED = false`），不得获得任何 IPC 权限；修改 capabilities 时须经过安全评审。
- **chmlib** 仅允许作为 `chimera-testkit` 的开发依赖，不得进入任何产品分发 crate。
- **AI 工具只读**；API Key 仅存于系统钥匙串，不得进入配置文件或日志。只允许录入时经过主界面或设置窗口的密码框，提交后立即清空，不提供任何读回途径。
- **LaunchServices / 调试包卫生**。调试包使用独立标识 `io.github.rene.chimera.debug`，不声明 `.chm` 文档类型。macOS 交付验收使用 `pnpm build:macos:debug`，在同一台 Mac 上复用本机签名身份，避免每次重建后重新授权钥匙串。见[打包和升级验收](docs/RELEASE_V2.md#macos-本机打包和启动)。
- **私有语料不入库**：不得把基准书或 C 层真实书的内容写入仓库、测试快照或日志。C 层书统一放在 `fixtures/corpus-c/`（已 gitignore）；在 worktree 中将 `CHIMERA_CORPUS_C` 指向主仓库的 `fixtures/corpus-c`（本机默认为 `/Users/rene/Dev/Chimera/fixtures/corpus-c`）。

## 风格

- 文档与提交信息用中文，代码标识符与公开 API 用英文。
- 提交标题用中文简述，推荐使用 `<type>: <简述>`（如 `feat: ...`、`fix: ...`、`docs: ...`、`test: ...`、`perf: ...`）。
- 公开 API 须有文档注释；库层错误使用 `thiserror`，应用层使用 `anyhow`。

## 界面与文案（交付前逐项检查）

依据 [LLM UI Smells](https://gist.github.com/birep/bb865b2799d3f86d55fde62d7911afbb)。桌面、手机、独立设置窗口和中英文版都适用。

- 逐项检查标题、文字、图标、边框、颜色和动效。它帮助读者辨认位置、理解变化或决定下一步吗？删掉它不影响使用，就删掉。
- 用具体名词和动词。按钮、开关和字段名已表达清楚的事，不再用副标题、说明、占位符或提示复述。禁用时保留动作名。空状态只给必要的下一步，错误只说问题和能采取的行动。保留读屏所需的名称。
- 不写口号、欢迎辞和自夸。开发要求、架构、安全实现、调试信息和常态统计不进入界面。问答不展示请求次数、发送清单、原文字数或模型提示词中的隔离标记。
- 只突出异常或正在变化的重要状态。不要常驻正常状态徽章、装饰性编号、等宽小标题、闪烁指示灯。动画须对应实际操作、进度或定位。
- 正文优先，用留白、字重和必要的分隔线组织层级。避免层层套卡片、等宽卡片墙、装饰标签和多余阴影。沿用阅读器配色和对比度，强调色有明确用途，不套用流行模板、光晕、渐变或玻璃效果。
- 标题和控件不用 emoji。图标沿用同一套线条风格和粗细，只在有助于识别操作时使用。
