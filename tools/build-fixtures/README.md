# A 层 CHM 样本

八组工程位于 `fixtures/chm-src/`。其中跨书组编译为两本 CHM，共九个产物。所有页面、图片和项目文件均为合成内容。遗留编码页面使用 GBK 或 Big5 字节，每种编码另有一个带 UTF-8 BOM 的冲突样本。

在仓库根目录运行以下命令，使用 Free Pascal 3.2.2 重新编译样本。其他平台可通过 `CHMCMD` 指定本机的 `chmcmd`。

```sh
CHMCMD=/opt/homebrew/bin/chmcmd cargo run --locked -p build-fixtures
```

默认产物目录是 `fixtures/chm-built/chmcmd/`，也可用 `--out-dir <目录>` 写到其他位置。修改 GBK 或 Big5 页面时，编辑 `generate_legacy_html.py` 后运行 `python3 tools/build-fixtures/generate_legacy_html.py`。

`chmcmd` 写入编译时间，生成的 CHM 哈希会变化。CI 对比目录中每个原始路径和节编号，并比较各逻辑条目的解压字节。比对时归零 `#SYSTEM` 的编译时间、关键词索引 `Map` 的两字节保留区以及 LZX reset table 中与压缩布局相关的字段。LZX 压缩流的字节由解压后的各条目覆盖。相关实现见 [Free Pascal 3.2.2 源码](https://github.com/fpc/FPCSource/blob/release_3_2_2/packages/chm/src/chmwriter.pas)。

Windows workflow 使用 HTML Help Workshop 编译同一批工程，并上传 `fixtures-hhc` artifact。

## 预期结果

`expected.json` 在 CHM_COMPAT §1.3 的字段之外增加了可选的 `files` 对象。键是 CHM 内部路径，值是相对于该样本 `expected.json` 所在目录的源文件路径。例如 `{"/Guide/Mixed Case.htm": "Guide/Mixed Case.htm"}`。

当前测试通过 `ChmlibReader` 校验 `entries_min` 及 `files` 对应的条目和原始字节。`no-hhc` 工程开启全文索引，使 `chmcmd` 在没有 sitemap 时仍生成 `#TOPICS`。其余行为预期由后续工作包使用。

本地 C 层冒烟统计每本书的条目数、成功读取的 HTML 页数和耗时（毫秒）。日志中的书号从 1 开始，按文件路径排序。

```sh
CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c cargo test -p chimera-testkit --test reference c_layer_smoke -- --nocapture
```
