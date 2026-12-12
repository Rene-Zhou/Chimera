# 全文检索评测

## 私有验收

在仓库根目录运行以下命令。worktree 必须将 `CHIMERA_CORPUS_C` 指向主仓库的 C 层绝对路径。

```sh
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
cargo test --release -p chimera-search-eval release_gold_top_three -- --nocapture
cargo run --release -p chimera-search-eval
```

第一条 Cargo 命令只运行私有门控。确认输出有 `running 1 test`、五本书的统计和
`1 passed`。缺书时会输出 `SKIPPED（缺少 …）`，该次运行不能作为验收证据。
五本书齐备时，门控按 CHM_COMPAT §1.4 核对书名、金标文件和逐书查询数
（基准书 30 条，其余各 12 条）。共 71 条非 question 查询，Top-3 须 ≥ 90%。
另有 7 条 question 单列。debug 测试只运行公开样本和合成回归测试。

第二条 Cargo 命令打印完整报告。默认只读 `$CHIMERA_CORPUS_C/gold/*.gold.json`，
不递归扫描。金标格式见 CHM_COMPAT §5，文件名为 `<书文件名>.gold.json`。
书的 SHA-256 不符、金标无效或目录范围不唯一时返回错误。
索引放在临时目录，结果只输出统计量、查询 ID 和类别。

## 独立留出集

沿用上面的环境变量和金标格式，单独运行以下命令。

```sh
cargo run --release -p chimera-search-eval -- --gold-dir "$CHIMERA_CORPUS_C/gold/holdout"
```

指定目录只替换本次报告使用的金标，书仍从 `CHIMERA_CORPUS_C` 读取。
留出集独立报告，不合并到默认结果，不参与门控。排序权重已冻结在
`crates/chimera-index/src/ranking.rs`，修改后须重新评测留出集。

## 指标

- 按查询等权汇总。Top-k 表示前 k 条中至少有一个 grade ≥ 1 的页面，grade2@3 只认 grade 2。
  路径忽略大小写。nDCG@10 用增益 `2^grade − 1`，除以 `log2(排名 + 1)`，再按金标理想排序归一。
- `phrase` 要求连续短语，`scoped` 使用目录子树，其他类别使用相关性检索。
  未命中清单以 Top-3 为准。
- 计时从打开 CHM 开始，包含目录解析、按物理偏移读页、解码、抽取、索引构建及发布，
  不含文件哈希校验。每条查询执行一次，取前 10 条，延迟包含摘要和定位。分位数按最近秩计算。

临时读取层使用开发依赖里的 chmlib。WP1.1～1.3 合入后换为纯 Rust 容器、
`Chm::toc()` 和统一路径解析器。
