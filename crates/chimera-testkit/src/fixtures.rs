use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// CHM_COMPAT §1.3 的样本预期结果。
#[derive(Debug, Deserialize)]
pub struct Expected {
    /// 容器至少应有的条目数。
    pub entries_min: usize,
    /// 预期的书籍元数据。
    pub system: ExpectedSystem,
    /// 预期的目录树。
    pub toc: Vec<ExpectedToc>,
    /// 输入路径到容器路径的映射。
    pub resolve: BTreeMap<String, String>,
    /// 内容页中的导航链接及其目标。
    pub links: Vec<ExpectedLink>,
    /// 指定锚点是否存在。
    pub anchors: Vec<ExpectedAnchor>,
    /// 给定查询应召回的页面。
    pub search: Vec<ExpectedSearch>,
    /// 容器路径到样本工程内源文件相对路径的映射，用于逐字节比对。
    #[serde(default)]
    pub files: BTreeMap<String, PathBuf>,
}

impl Expected {
    /// 从指定的 JSON 文件加载预期结果。
    pub fn load(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let file = File::open(path)?;
        serde_json::from_reader(BufReader::new(file)).map_err(|error| {
            io::Error::new(
                error.io_error_kind().unwrap_or(io::ErrorKind::InvalidData),
                format!("{}: {error}", path.display()),
            )
        })
    }
}

/// 预期的书籍元数据。
#[derive(Debug, Deserialize)]
pub struct ExpectedSystem {
    /// 书名。
    pub title: String,
    /// 默认页的容器路径。
    pub default_topic: String,
    /// 书的语言 ID。
    pub lcid: u32,
}

/// 目录树中的节点。
#[derive(Debug, Deserialize)]
pub struct ExpectedToc {
    /// 节点标题。
    pub title: String,
    /// 可选的页面路径，可带锚点。
    pub local: Option<String>,
    /// 子节点。
    pub children: Vec<Self>,
}

/// 内容页中的链接。
#[derive(Debug, Deserialize)]
pub struct ExpectedLink {
    /// 链接所在页面的容器路径。
    pub from: String,
    /// HTML 中的原始链接地址。
    pub href: String,
    /// 解析后的目标。
    pub to: ExpectedTarget,
}

/// 链接解析后的目标。
#[derive(Debug, Deserialize)]
pub struct ExpectedTarget {
    /// 跨书链接的目标样本 ID。同书链接可省略此字段。
    pub book: Option<String>,
    /// 目标页面的容器路径。
    pub path: String,
    /// 目标锚点，不包括前导 `#`。
    pub fragment: Option<String>,
}

/// 锚点存在性预期。
#[derive(Debug, Deserialize)]
pub struct ExpectedAnchor {
    /// 目标页面的容器路径。
    pub path: String,
    /// 锚点，不包括前导 `#`。
    pub fragment: String,
    /// 页面应包含此锚点。
    pub exists: bool,
}

/// 搜索预期。
#[derive(Debug, Deserialize)]
pub struct ExpectedSearch {
    /// 搜索词。
    pub q: String,
    /// 应召回的页面路径。
    pub expect_paths: Vec<String>,
}

/// 一个编译产物及其样本工程。
#[derive(Debug)]
pub struct Fixture {
    case: String,
    chm_path: PathBuf,
    source_dir: PathBuf,
}

impl Fixture {
    /// 样本 ID，来自 CHM 文件名主体。
    pub fn case(&self) -> &str {
        &self.case
    }

    /// 已编译 CHM 的路径。
    pub fn chm_path(&self) -> &Path {
        &self.chm_path
    }

    /// 源文件与 `expected.json` 所在的目录。
    pub fn source_dir(&self) -> &Path {
        &self.source_dir
    }

    /// 加载样本的 `expected.json`。
    pub fn expected(&self) -> io::Result<Expected> {
        Expected::load(self.source_dir.join("expected.json"))
    }
}

/// 返回当前工作树中的 `fixtures/` 路径。
pub fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// 枚举 `fixtures/chm-built/<compiler>/` 中的 CHM，按样本 ID 排序。
///
/// 编译器目录不存在时返回 `NotFound`。
pub fn built_fixtures(compiler: &str) -> io::Result<Vec<Fixture>> {
    let root = fixtures_dir();
    let mut fixtures = Vec::new();
    for entry in fs::read_dir(root.join("chm-built").join(compiler))? {
        let entry = entry?;
        let chm_path = entry.path();
        if !entry.file_type()?.is_file()
            || !chm_path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("chm"))
        {
            continue;
        }
        let case = chm_path
            .file_stem()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "样本 ID 不是有效的 UTF-8")
            })?;
        let source_dir = root.join("chm-src").join(case);
        fixtures.push(Fixture {
            case: case.to_owned(),
            chm_path,
            source_dir,
        });
    }
    fixtures.sort_unstable_by(|a, b| a.case.cmp(&b.case));
    Ok(fixtures)
}
