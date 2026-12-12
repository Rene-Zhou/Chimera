# Chimera 命令行

从仓库根目录执行 `cargo install --path crates/chimera-cli`。用 `chimera --help` 查看命令，`chimera <命令> --help` 查看参数。可将 [Agent Skill](../../skills/chimera/SKILL.md) 安装到客户端的技能目录。

## 查书与引用

`BOOK` 接受本地 CHM 文件路径、书库中的完整 BookId 或完全相同的书名。存在的本地路径优先。同名书请按 BookId 选择。Windows UNC、扩展 UNC 和设备路径会返回用法错误。

| 命令 | 用法 |
| --- | --- |
| `info` | `chimera info BOOK` 显示书名、BookId、文件路径和默认页。 |
| `toc` | `chimera toc BOOK` 显示目录。节点 ID 从 0 开始，按先序遍历编号。JSON 中的 `parent_id` 表示父节点。 |
| `search` | `chimera search BOOK QUERY [--scope NODE] [--exact] [--limit N]`。范围可填节点 ID、唯一标题或 `/父节点/子节点`。默认最多返回 20 页，`--limit 0` 只统计命中页数。 |
| `read` | `chimera read BOOK PATH[#FRAGMENT] [--offset N] [--max-chars N]`，或 `chimera read [BOOK] --locator LOCATOR`。Locator 可传 JSON 或深链接，省略书时从书库按 BookId 查找。 |
| `resolve` | `chimera resolve BOOK HREF [--base PATH]`。返回入口实际大小写的规范路径与锚点。相对链接默认基于书根目录，只有锚点的链接默认基于书的默认页。跨书、外部、邮件和脚本链接返回分类。 |
| `cite` | `chimera cite BOOK PATH --quote TEXT` 或 `chimera cite BOOK PATH --range START:END`。输出含前后文的 Locator 与回跳深链接。原文重复时，`--quote` 选择第一次出现，`--range` 可精确选择位置。 |
| `library` | `chimera library` 以只读方式列出 App 书库。数据库不存在时返回空书库。 |
| `mcp` | `chimera mcp` 在标准输入输出上运行 MCP 服务。 |

`read` 输出页面标题、目录章节路径和提取后的正文片段。纯文本会折叠空白。页内锚点保留在 Locator 中，单独使用锚点时正文从页首返回。带引文或进度的 Locator 默认从相应正文位置开始，显式 `--offset` 优先。默认每段 4000 个 Unicode 字符。JSON 输出的 `offset`、`next_offset`、`total_chars` 与引用范围都按 Unicode 字符计，起点从 0 开始，终点不包含。大页面提取的 HTML 输入最多 16 MiB。

以下命令使用 A 层样本。

```sh
book=fixtures/chm-built/chmcmd/basic-utf8.chm
chimera info "$book"
chimera toc "$book"
chimera search "$book" 'brass shutter' --exact --scope 1 --json
chimera read "$book" /beacon.htm --json
chimera cite "$book" /beacon.htm --quote 'brass shutter' --json
```

在 Chimera 中打开 `deep_link` 时，App 通过 BookId 找书。先在 App 打开该书即可让书库登记它。精确引文的 Locator 通过原文和上下文定位，省略页内锚点。

## 参数上限

除查询词按 UTF-8 字节计，其余字符串长度均按 Unicode 字符计。调用超限时退出码为 2。

| 参数或字段 | 上限 |
| --- | --- |
| `search --limit` | 0–100，默认 20 |
| `read --max-chars` | 1–20000，默认 4000 |
| `read --offset`、`cite --range` 的位置 | 0–16777216，且不得超过正文长度 |
| 书名或路径、内部页路径（含锚点）、目录范围、`resolve` 的 href 与 base | 各 4096 字符 |
| 查询词 | 4096 UTF-8 字节 |
| 输入的 Locator JSON 或深链接、`cite` 生成的深链接 | 各 40000 字符 |
| 输入 Locator 中的 path、fragment、CSS 和 TextQuote 各字段 | 各 4096 字符 |
| `cite --quote` 或 `--range` 选中的引文 | 1–500 字符 |
| `cite --range` 字符串 | 32 字符 |
| `cite` 生成的 TextQuote 前后文 | 各 32 字符 |

## JSON 与退出码

`--json` 可放在子命令前后，成功时标准输出为一个带 `schema_version: 1` 的 JSON 对象。每个子命令都有一份 [JSON Schema](schema/)。其中的 Locator 引用 [核心 Locator schema](../chimera-locator/schema/locator.schema.json)，可将该文件按其 `$id` 注册到本地校验器。搜索摘要的 `highlights` 是摘要内的 UTF-8 字节范围。

`mcp --json` 返回服务描述和工具名。运行服务时用 `chimera mcp`，其标准输出由 MCP JSON-RPC 协议使用。索引进度与错误写入标准错误。

| 退出码 | 含义 |
| --- | --- |
| 0 | 成功，包括无匹配的搜索。 |
| 1 | 其他错误，例如状态目录不可定位、书库数据库或输出失败。 |
| 2 | 命令或参数用法错误。 |
| 3 | 文件无法打开、解析或读取。 |
| 4 | 书籍、目录节点、页面或引文未找到。 |
| 5 | 无法打开、构建或查询索引。 |

## App 共用目录

| 平台 | 状态根目录 | 缓存根目录 |
| --- | --- | --- |
| macOS | `~/Library/Application Support/io.github.rene.chimera/` | `~/Library/Caches/io.github.rene.chimera/` |
| Windows | `%APPDATA%\io.github.rene.chimera\` | `%LOCALAPPDATA%\io.github.rene.chimera\` |
| Linux | `${XDG_DATA_HOME:-$HOME/.local/share}/io.github.rene.chimera/` | `${XDG_CACHE_HOME:-$HOME/.cache}/io.github.rene.chimera/` |

`CHIMERA_STATE_DIR` 覆盖状态根目录，书库文件为其中的 `store.sqlite`。`CHIMERA_CACHE_DIR` 可覆盖缓存根目录。索引位于规范化缓存根目录下的 `indexes/<BookId>/`，由 `chimera-index` 管理和原子发布。CLI 拒绝符号链接形式的 `indexes/` 与 `<BookId>/`。索引缺失或 schema 版本不合时，首次搜索会构建索引。书库和 CHM 文件只读，索引更新仅写入缓存。

## MCP

在支持本地 stdio MCP 的客户端中使用以下配置。

```json
{
  "mcpServers": {
    "chimera": {
      "command": "/absolute/path/to/chimera",
      "args": ["mcp"]
    }
  }
}
```

工具包括 `library`、`info`、`toc`、`search`、`read`、`resolve` 和 `cite`。成功时 `structuredContent` 与相应 CLI JSON 一致。工具结果的文本内容将 JSON 包在独占一行的 `<untrusted-data>` 与 `</untrusted-data>` 标记内。错误带 `isError: true`，并在 `structuredContent` 返回 `schema_version`、`exit_code` 和固定的 `error` 分类。分类包括 `invalid_argument`、`book_open_error`、`book_not_found`、`not_found`、`index_error` 和 `internal_error`。服务访问本地 CHM、书库和索引缓存。
