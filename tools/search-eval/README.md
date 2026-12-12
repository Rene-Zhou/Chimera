# 全文检索评测

从仓库根目录执行 `cargo run --release -p chimera-search-eval`。默认从
`fixtures/corpus-c/gold/*.gold.json` 读取金标，在 worktree 中将
`CHIMERA_CORPUS_C` 设为主仓库的 C 层绝对路径。金标格式见 CHM_COMPAT §5。
缺书时跳过，书的 SHA-256 不符、金标无效或目录范围不唯一时返回错误。
索引放在临时目录，输出只保留统计量、查询 ID 和类别。

- 按查询等权汇总。Top-k 表示前 k 条中至少有一个 grade ≥ 1 的页面，grade2@3 只认 grade 2。
  路径忽略大小写。nDCG@10 用增益 `2^grade − 1`，除以 `log2(排名 + 1)`，再按金标理想排序归一。
- `phrase` 要求连续短语，`scoped` 使用目录子树，其他类别使用相关性检索。
  `question` 单列，不进入验收指标。未命中清单以 Top-3 为准。
- 计时从打开 CHM 开始，包含目录解析、按物理偏移读页、解码、抽取、索引构建及发布，
  不含文件哈希校验。每条查询执行一次，取前 10 条，延迟包含摘要和定位。分位数按最近秩计算。
- `cargo test --release -p chimera-search-eval` 在完整五本书可用时检查非 question Top-3 ≥ 90%。
  A 层测试独立运行，不需要 C 层。

临时读取层使用开发依赖里的 chmlib。WP1.1～1.3 合入后换为纯 Rust 容器、
`Chm::toc()` 和统一路径解析器。
