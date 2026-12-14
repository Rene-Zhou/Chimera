# 全文检索评测

## WP3.2 数据隔离与排序冻结

G1 已使用的 `gold/test/` 退役。默认评测仅扫描下文两个开发目录的直属文件。
本工作包不读取、复制或改写旧盲测，也不据此调整排序。调权前由编排者完成以下步骤。

1. 在私有目录将旧集归档为开发数据，核对书哈希、去重、更新开发清单与门控分母，保留原 118 条作为可比子集。
2. 由未参与调优的标注者在独立目录重建盲测，按意图隔离开发集，覆盖单字、缩写、跨书同路径和多目标书。先定范围、分母、阈值和书版本，再依据原文标注，避免参考检索输出。
3. 由编排者保管新集。完成以上步骤并评审后方可在开发集调权。验收前冻结代码、参数和清单，独立运行一次，仅发布汇总结果。再次调优须更换已使用的盲测。

## 开发集门控

在仓库根目录运行以下命令。worktree 必须将 `CHIMERA_CORPUS_C` 指向主仓库的 C 层绝对路径。

```sh
export CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c
cargo test --release -p chimera-search-eval release_gold_top_three -- --nocapture
cargo run --release -p chimera-search-eval
```

第一条 Cargo 命令只运行私有门控。确认输出有 `running 1 test`、五本书的统计和
`1 passed`。缺书或缺开发集目录会输出 `SKIPPED`，该次运行不能作为验收证据。
debug 测试只运行公开样本和合成回归。

默认合并以下两个目录，各自仅读取直属的 `*.gold.json`，同一本书只建一次索引。

- 目录 1 为 `gold/`，共 78 条，基准书 30 条，其余各 12 条。
- 目录 2 为 `gold/holdout/`，共 40 条，每书 8 条。该组自 WP1.4b 起参与调优。

门控按书核对两组清单和查询数。111 条非 question 查询的 Top-3 须 ≥ 90%，
各类别须 ≥ 75%，目录 1 的 71 条非 question 查询须 ≥ 90%。另有 7 条 question 单列。
开发集的 variant 查询与其简体形式须有相同的前十页面和顺序。

第二条 Cargo 命令打印完整报告。金标格式见 CHM_COMPAT §5，文件名为
`<书文件名>.gold.json`。合并后每书内 ID 必须唯一，同一范围的查询文本去掉首尾空白后
不可重复。全书与目录子树是不同的检索范围。书的 SHA-256 不符、金标无效或目录范围
不唯一时返回错误。索引放在临时目录，结果只输出统计量、查询 ID 和类别。

## 指定金标目录

```sh
cargo run --release -p chimera-search-eval -- --gold-dir "$CHIMERA_CORPUS_C/gold/holdout"
cargo run --release -p chimera-search-eval -- --gold-dir "$CHIMERA_CORPUS_C/gold" --gold-dir "$CHIMERA_CORPUS_C/gold/holdout"
```

指定一个或多个 `--gold-dir` 后只评测这些目录，书仍从 `CHIMERA_CORPUS_C` 读取。
目录编号按指定顺序分配。排序参数冻结在 `crates/chimera-index/src/ranking.rs`。
不得通过自选目录把已用盲测或新盲测纳入开发运行。

## 指标

- 按查询等权汇总。Top-k 表示前 k 条中至少有一个 grade ≥ 1 的页面，grade2@3 只认 grade 2。
  路径忽略大小写。nDCG@10 用增益 `2^grade − 1`，除以 `log2(排名 + 1)`，再按金标理想排序归一。
- `phrase` 要求连续短语，`scoped` 使用目录子树，其他类别使用相关性检索。
  未命中清单以 Top-3 为准。
- 计时从打开 CHM 开始，包含目录解析、按物理偏移读页、解码、抽取、索引构建及发布，
  不含文件哈希校验。每条查询计时一次，取前 10 条，延迟包含摘要和定位。分位数按最近秩计算。
  繁简自检额外发起的查询不计入耗时和命中率。

临时读取层使用开发依赖里的 chmlib。WP1.1～1.3 合入后换为纯 Rust 容器、
`Chm::toc()` 和统一路径解析器。
