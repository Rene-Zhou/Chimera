# CHM 兼容性规格与测试集

> 目的：把"更完整地支持复杂 CHM"变成**可度量、可回归**的指标。PRD 中的 C 系列需求，以本文件的测试集通过率作为验收依据。

## 1. 测试集的三层结构

| 层 | 来源 | 是否入库 | 用途 |
|---|---|---|---|
| **A 合成样本** | 自己编写的最小 HTML Help 工程，每个特性一个，用多种编译器编译 | ✅ 工程源文件、编译产物、`expected.json` 全部入库 | 主力回归测试，CI 必跑，目标 100% 通过 |
| **B 公开真实文件** | 许可允许再分发或下载使用的真实 CHM | ❌ 只入库 `fixtures/corpus-b.toml`（URL + SHA256 + 许可说明），由脚本下载到本地缓存 | 真实世界的覆盖面；CI 每周跑一次（有缓存） |
| **C 本地私有文件** | 首要用户的 TTRPG 书、各类产品说明书等 | ❌ 默认位于 `fixtures/corpus-c/`（已加入 .gitignore），可用环境变量 `CHIMERA_CORPUS_C=<目录>` 覆盖；测试按文件是否存在门控 | 本地验收；报告只输出汇总统计，不输出书的内容 |

### 1.1 A 层：编译器

同一份工程要用**至少两种编译器**编译，因为它们生成的内部结构不同（例如是否生成 #TOCIDX、$FIftiMain、#URLTBL）：

| 编译器 | 运行环境 | 备注 |
|---|---|---|
| Microsoft HTML Help Workshop `hhc.exe` | GitHub Actions 的 Windows runner（通过 chocolatey 安装，**需验证该包是否仍可用**），或 Wine | 事实上的标准；绝大多数真实 CHM 由它生成 |
| Free Pascal `chmcmd` | macOS/Linux（`brew install fpc`，**需验证是否附带 chmcmd**） | 跨平台，本地即可编译 |
| 自研畸形文件生成器（`tools/build-fixtures --malformed`） | 任意 | 用于健壮性测试：截断、错误长度、伪造的 reset table、循环目录；同时作为模糊测试的种子 |

编译产物入库到 `fixtures/chm-built/<compiler>/<case>.chm`。由于是自制内容，不存在版权问题，体积也很小。CI 中会重新编译并比对哈希，确保产物与源文件一致。

### 1.2 A 层：样本清单（初版，后续持续补充）

| 样本 ID | 覆盖需求 | 内容要点 |
|---|---|---|
| `basic-utf8` | F1、F3 | 最小工程：3 页、.hhc、.hhk、默认页 |
| `enc-gbk` / `enc-big5` / `enc-1252` / `enc-sjis` | F2、C7 | LCID 与 meta charset 各种组合；缺少声明；声明错误；BOM |
| `path-gbk-names` | C3、C7 | 文件名使用 GBK 编码的中文 |
| `path-tolerance` | C3 | 大小写不一致、反斜杠、`%20`、`./`、`../` 混用的链接 |
| `anchors` | C1 | 页内锚点、跨页锚点、目录条目带锚点、`name=` 与 `id=` 两种写法、目标位于后加载的图片之后 |
| `cross-book-a` + `cross-book-b` | C2 | 两本书互相用 `ms-its:`、`mk:@MSITStore:`、`its:` 链接，含锚点 |
| `merged-master` + 子书 | C2、C6 | `#SYSTEM` 合并声明（分卷书） |
| `frameset` | C4 | frameset 加 target、iframe、`_top`/`_parent` |
| `activex` | C5 | HHCtrl 的 Related Topics、ALink、KLink、Close、Splash、WinHelp 等 OBJECT |
| `no-hhc` | C6 | 没有 .hhc，只有 #TOPICS |
| `binary-toc` | C6 | 编译时开启 Binary TOC（只有 hhc.exe 支持） |
| `deep-toc` | F3、性能 | 1 万个以上目录节点、10 层以上嵌套 |
| `large-lzx` | 解析 | 内容跨越多个 LZX reset 区间（大于 2MB），随机读取 |
| `scripts-ie` | F1 | IE 时代的脚本：`document.all`、`window.external`、`showModalDialog` 等。要求不崩溃，能降级的尽量降级 |
| `search-cjk` | S-2、S-3 | 简繁混排、二字词、单字、中英混排 |
| `malformed-*` | 稳定性 | 由畸形文件生成器产出，要求不 panic，并返回 `ChmError` |

### 1.3 `expected.json`

每个样本自带预期结果，由 `chimera-testkit` 比对：

```json
{
  "entries_min": 5,
  "system": { "title": "Anchors", "default_topic": "/index.htm", "lcid": 2052 },
  "toc": [{ "title": "第一章", "local": "/ch1.htm#sec2", "children": [] }],
  "resolve": { "/CH1.HTM": "/ch1.htm", "sub\\page.htm": "/sub/page.htm" },
  "links": [{ "from": "/index.htm", "href": "ms-its:cross-book-b.chm::/p.htm#x", "to": { "book": "cross-book-b", "path": "/p.htm", "fragment": "x" } }],
  "anchors": [{ "path": "/ch1.htm", "fragment": "sec2", "exists": true }],
  "search": [{ "q": "法术", "expect_paths": ["/spells.htm"] }]
}
```

### 1.4 C 层现有书目（2026-12-12）

| 文件 | 大小 | 备注 |
|---|---|---|
| `DND.26.09.13.chm` | 38.5MB | **验收基准书**（v1 起沿用），GBK，7028 页 |
| `Pathfinder.v3.1.0.SC.chm` | 69.2MB | 最大的一本 |
| `PF2 不全书 V1.4（修复版）.chm` | 21.8MB | 文件名含全角括号与空格 |
| `3R手册-玩家手册.chm` | 26.9MB | 3R 版本 |
| `3r三宝书.CHM` | 9.6MB | 扩展名为大写 |

搜索金标存放在 `fixtures/corpus-c/gold/`（随书一起被 gitignore），格式见 §5。2026-12-12 已构建 78 条（基准书 30 条，其余每本 12 条），校验脚本为 `gold/validate_gold.py`，抽查清单为 `gold/REVIEW.md`。

构建金标时发现的兼容性问题（应纳入 linkcheck 报告和 A 层样本设计）：

- `PF2 不全书`：目录中有 47 条链接指向 34 个不存在的 `$$unsavedpage*.htm` 占位页（书本身的坏链，应在界面上友好提示，而不是显示空白）。
- 五本书都有声明为 `GB2312`、但实际含 GBK/GB18030 字符的页面（依次 466、720、357、82、47 页）。必须按 GB18030 解码：encoding_rs 的 `GB2312`/`GBK` 标签映射到 GBK 编码，其解码器与 gb18030 相同，满足要求；WP1.2 需要为此补充测试。
- `3R手册-玩家手册`：含 `.hhk` 文件，但关键词条目数为 0（索引应回退为空，而不是报错）。

> **worktree 注意**：被 gitignore 的目录不会出现在新建的 worktree 中。在 worktree 里工作的 agent 必须设置 `CHIMERA_CORPUS_C=/Users/rene/Dev/Chimera/fixtures/corpus-c`（指向主仓库的绝对路径）。

## 2. B 层：候选清单（每一项都需在入清单前核实许可）

| 候选 | 预期价值 | 许可（待核实） |
|---|---|---|
| Python 旧版 Windows 文档 `python3xx.chm` | Sphinx 生成，规模大，索引多 | PSF |
| PHP 手册 CHM | 超大规模，多语言版本 | CC-BY 3.0 |
| PuTTY `putty.chm` | Halibut 生成，结构经典 | MIT |
| 7-Zip 帮助 | 小型，hhc.exe 生成 | LGPL |
| AutoHotkey 帮助 | 脚本较多，搜索页面 | GPL |
| Free Pascal 文档 CHM | 由 chmcmd 生成，体积大 | GPL/LGPL |
| NSIS、Inno Setup 帮助 | 典型的软件帮助文件 | zlib 等 |

厂商的产品说明书通常不允许再分发，放入 C 层。

## 3. 度量方法（tools/linkcheck）

对每本书：

1. **打开**：`Chm::open` 成功，`#SYSTEM` 解析成功。
2. **目录可解析率**：目录和索引中能解析到实际 entry 的条目数 ÷ 总条目数。
3. **链接可解析率**：遍历全部 HTML 页面中的 `href`、`src`、`OBJECT` 参数，经内容管线规范化后，能解析到 entry 的比例（站外 http(s) 链接单独统计，不计入分母）。
4. **锚点有效率**：带 fragment 的链接中，目标页面确实存在该 `id` 或 `name` 的比例。
5. **编码**：解码后疑似乱码（替换字符 U+FFFD 的占比、常见乱码模式）的页面数。

输出 `compat-report.json` 与 Markdown 摘要。门槛：A 层全部达到 100%；B 层链接可解析率 ≥ 99%（去掉书本身就有的坏链之后，坏链判定以 hh.exe 的行为为准，有争议的条目人工标注）；C 层只做报告。

## 4. 与 v1 的差分

第 1 阶段期间，`chimera-testkit` 用 vendored 的 chmlib 实现了一个参考读取器（仅作开发依赖），对 A、B、C 三层的每个 entry 比对字节是否一致；有差异时输出到报告。v1 的 Swift 实现保留到 v2 达到对等，必要时也可作为行为参照，例如 v1 的 .hhk 双 Name 处理。

## 5. 搜索金标格式（`fixtures/corpus-c/gold/<书文件名>.gold.json`）

```json
{
  "schema_version": 1,
  "book": "DND.26.09.13.chm",
  "book_sha256": "…",
  "queries": [
    {
      "id": "dnd-001",
      "q": "专长",
      "kind": "term-cjk2",
      "scope": null,
      "intent": "查找专长规则的总述页",
      "relevant": [
        { "path": "/玩家手册/专长/专长.htm", "grade": 2 },
        { "path": "/玩家手册/专长/警觉.htm", "grade": 1 }
      ]
    }
  ]
}
```

- `kind` 的取值：`term-cjk2`（二字词）、`term-cjk1`（单字）、`term-long`（长词或专名）、`phrase`（精确短语）、`latin`（英文或缩写）、`mixed`（中英混排）、`variant`（繁简或异体字）、`question`（自然语言提问，为 AI-2 混合检索预留）、`scoped`（限定在目录子树内，需填 `scope`）。
- `grade`：2 表示最应该排在前面的权威页面，1 表示相关页面。没有列出的页面一律视为不相关。
- 金标按"人想要找到哪些页面"来标注，**不参照任何现有搜索实现的输出**。
