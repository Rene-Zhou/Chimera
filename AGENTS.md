# AGENTS.md — Chimera 仓库协作约定（适用于 Claude、Codex 等所有 agent）

## 仓库现状

- **v1（Swift，macOS）**：`Package.swift`、`Sources/`、`Tests/`、`scripts/`，已发布，处于维护状态。除非任务明确要求，**不要修改 v1 代码**。
- **v2（Rust + Tauri v2，跨平台）**：位于 `crates/`、`app/`、`fixtures/`、`tools/`、`skills/`、`fuzz/` 等新目录，正在开发中。
- 必读文档：[`docs/PRD.md`](docs/PRD.md)、[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)、[`docs/CHM_COMPAT.md`](docs/CHM_COMPAT.md)、[`docs/DEV_PLAN.md`](docs/DEV_PLAN.md)、[`docs/DEV_ENV.md`](docs/DEV_ENV.md)。

## 工作包规则（详见 DEV_PLAN §2）

1. 只修改自己工作包声明的**独占范围**内的文件。需要改动契约（公开类型、JSON Schema、postMessage 协议、IPC commands）或共享文件时，停下来回报编排者，不要自行修改。
2. **不得直接在 `main` 上提交**。每个阶段一个分支 `phase-N`（从集成分支 **`v2`** 拉出），阶段结束时以一个 PR 合入 `v2`；`v2` 只在阶段关卡经首要用户确认后才合入 `main`。并行开发时在独立 worktree 的本地临时分支（`wp/X.Y-<slug>`，不能用 `v2/` 前缀）上提交，**不推送、不开 PR**，由编排者评审后合并进 `phase-N`。
3. 完成前必须通过：`cargo fmt --check`、`cargo clippy --workspace -- -D warnings`、`cargo test --workspace`；前端还要通过 `pnpm lint`、`pnpm typecheck`、`pnpm test`。在交付报告中贴出验收证据（命令和关键输出）。
4. 解析和检索类代码先写测试（A 层样本加 `expected.json`）。依赖基准书或 C 层文件的测试，在文件不存在时必须跳过，不能失败。
5. 判断测试是否真的运行过，要看输出中的测试计数，不能只看退出码（v1 曾出现过"假绿"）。
6. **及时清理临时 worktree**。工作包合入且评审、验收结束后，由编排者在本轮收尾时移除该 worktree，不等到阶段结束。仅用于测试或评审的 worktree 在任务结束时清理。
   - 先确认没有任务或进程仍在使用，`HEAD` 已包含在目标分支中，且没有未提交改动、未跟踪文件或需保留的忽略文件。需要交付的报告、截图和安装包先移出临时工作区。
   - 在主工作区执行 `git worktree remove <路径>`，再用 `git worktree list` 确认移除。若无法安全移除，保留并报告原因，禁止强制删除或直接删除目录。

## 硬性约束

- **离线**：产品代码不得发起任何默认开启的网络请求，不得加入遥测。
- **CHM 是不可信输入**：`chimera-chm` 使用 `#![forbid(unsafe_code)]`；所有长度和偏移都要做溢出检查和上限检查；畸形输入返回错误，不得 panic。
- **内容隔离**：书的内容运行在 `chm://` origin，不得获得任何 IPC 权限；修改 capabilities 时必须经过安全评审。
- **chmlib** 只能在 `chimera-testkit`（开发依赖）中使用，不得进入任何会随产品分发的 crate。
- **AI 工具只读**；API Key 只能放在系统钥匙串中，不得进入 WebView 或配置文件。
- 调试包使用独立的 bundle id（如 `io.github.rene.chimera.debug`），且不声明 `.chm` 文档类型（原因见 DEV_ENV 中的 LaunchServices 卫生一节）。
- 不得把真实书的内容（基准书、C 层文件）写入仓库、测试快照或日志。真实书统一放在 `fixtures/corpus-c/`（已 gitignore）；在 worktree 中请设置 `CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c`。

## 风格

- 文档和提交描述用中文，代码标识符和 API 用英文。
- 提交标题统一使用 `<type>: <中文简述>`，类型用小写英文，不加括号或作用域，英文冒号后留一个空格。常用类型有 `feat`、`fix`、`docs`、`refactor`、`test`、`perf`、`build`、`ci`、`chore`。例如 `fix: 修复切换标签后阅读位置丢失的问题`、`docs: 更新开发环境说明`。
- 公开 API 必须有文档注释；错误类型使用 `thiserror`，应用层使用 `anyhow`。
