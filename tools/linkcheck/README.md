# CHM 链接检查基线

```sh
cargo run -p chimera-linkcheck -- --corpus all --strict-a --json /tmp/compat-report.json --md /tmp/compat-report.md
cargo run -p chimera-linkcheck -- path/to/book.chm path/to/directory --json out.json --md out.md
```

目录递归扫描，CHM 扩展名忽略大小写。A 层读取 `fixtures/chm-built/`。B、C 层分别读取
`CHIMERA_CORPUS_B`、`CHIMERA_CORPUS_C`，默认使用当前仓库的 `fixtures/corpus-b/`、
`fixtures/corpus-c/`。工作树可通过这两个环境变量指向已有语料。指定的 B 或 C 语料目录
缺失时，报告记录跳过的层级。`--strict-a` 按已选 A 层样本的 `expected.json` 检查
`links` 和 `anchors`，预期不满足时退出非零。

## 口径

- 打开记录容器和 `#SYSTEM` 读取结果。`#SYSTEM` 缺失时按默认元数据处理。
- 目录和索引分别检查各自文件中的 `Local` 引用，成功要求指向实际文件条目。HTML
  链接统计 `href`、`src` 及 OBJECT 中疑似路径的参数。HTML 的 HTTP(S)、FTP、
  mailto、javascript 单独计数。路径按原拼写精确匹配后才尝试大小写回退。
- HTML 跨书链接计入总体链接率，同时报告目标书存在、可打开和目标页存在的次数。
  目标书以文件名在来源书所在的目录中查找。只写了书名的引用按书是否可打开计入总体链接率，
  并单独计数。
- 锚点统计 HTML 引用和 sitemap 的本地或跨书非空 fragment，路径缺失及目标页查无
  `id` 或 `<a name>` 都计为失败。失败类型另计次数。乱码页阈值为解码后 U+FFFD
  字符数严格超过 Unicode 字符数的 1%。GB2312 扩展页统计声明 GB2312 且检测为 GBK 或
  GB18030、字节超出 GB2312 常用区间的页面。
- C 层以匿名编号报告。显式输入通过真实路径识别已配置的语料，未归入已知语料目录的文件
  也匿名。A、B 层每本最多列 20 条失败示例。

读取器集中在 `measure::open_container`，统计通过 `ContainerRead` 使用它。临时路径、
sitemap 和元数据适配集中在 `baseline/`，供 WP1.7 切换到正式实现。
