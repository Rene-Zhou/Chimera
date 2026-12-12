# CHM 链接兼容性检查

在仓库根目录运行：

```sh
CHIMERA_CORPUS_B=/Users/rene/Dev/Chimera/fixtures/corpus-b \
CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c \
cargo run -p chimera-linkcheck -- --corpus all --strict-a

cargo run -p chimera-linkcheck -- --corpus a --reader chmlib \
  --json /tmp/compat-report-chmlib.json --md /tmp/compat-report-chmlib.md
```

默认使用纯 Rust 容器，输出 `target/compat-report.json` 和 `target/compat-report.md`。
可通过 `--json` 和 `--md` 指定其他输出路径。`--reader chmlib` 仅替换容器读取器，
目录、索引和链接指标仍使用同一口径。

目录递归扫描，CHM 扩展名忽略大小写。A 层读取 `fixtures/chm-built/`。B、C 层分别读取
`CHIMERA_CORPUS_B`、`CHIMERA_CORPUS_C`，默认使用当前仓库的 `fixtures/corpus-b/`、
`fixtures/corpus-c/`。对应目录缺失或没有 CHM 文件时报告 `SKIPPED`。也可以直接传入
CHM 文件或目录。B 层清单不全时仍统计现有文件，跳过门槛判断。A、B 层可输出路径级明细，C 层及未分类输入只输出层级汇总。

## 统计口径

- 分别检查容器能否打开与 `#SYSTEM` 是否存在且可解析。目录和索引采用
  `Chm::toc()` 与 `Chm::index()` 的结果，包括生产回退。每个条目优先取 `Local`，
  其次取 `URL`，按书根解析。无直接目标的分组、合并声明和「参见」条目单列。
- HTML 来源包括 `href`、`src` 和 HHCtrl 降级选择的直接地址（Splash 每个参数计一次）。
  站外地址、脚本、内嵌数据、管线删除的引用和无直接地址的 HHCtrl 参数单列。
  内部路径使用生产解析器和 `PathIndex`，区分精确匹配与大小写回退。
  跨书链接以文件名在来源书同目录查找，目标页路径和锚点按目标书路径编码解码。
- 锚点统计保留的本地或跨书非空 fragment，包括目录、索引和未找到路径的引用。
  验证目标 HTML 中的 `id` 或 `a[name]`。乱码页指生产解码后 U+FFFD 占 Unicode
  字符数超过 1% 的页面。声明 GB2312 且含扩展字节的页面另计。
- A 层要求适用比率 100%、无 HTML 读取/解析错误及疑似乱码，并核对样本
  `expected.json` 的链接与锚点。使用 `--strict-a` 时报告写完后以退出状态体现 A 层门槛。
  B 层链接门槛为 99%。C 层只报告。报告包含 WP0.4b 基线和口径差异。

`chimera-content` 的属性解码、URL 用途与策略分类、HHCtrl 遍历和目标选择目前为私有接口。
`policy.rs` 和 `objects.rs` 临时复现 WP1.3 语料验收使用的逻辑，固定使用该验收的模拟
origin。生产接口公开后可直接替换这些适配代码。
