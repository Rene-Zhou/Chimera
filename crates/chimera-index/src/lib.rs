//! 检索：tantivy 倒排索引、CJK 分词、繁简归一、目录子树范围、摘要与 [`Locator`] 生成。
//! 见 `docs/ARCHITECTURE.md` §4。
//!
//! **实现归属：WP1.4**（跨书检索的扩展在 WP3.2）。
//!
//! 本 crate 不依赖 `chimera-chm`：调用方（App、CLI）负责把书的页面转成 [`PageInput`]
//! （用 `chimera_content::text::extract_text` 提取文本，用目录计算 `toc_ancestors`），
//! 这样检索可以独立测试与评测（`tools/search-eval`）。

use std::path::Path;

use chimera_locator::{BookId, Locator};
use serde::{Deserialize, Serialize};

/// 索引 schema 版本。磁盘上的索引版本不一致时 [`BookIndex::open`] 返回 `None`，由调用方重建。
pub const INDEX_SCHEMA_VERSION: u32 = 1;

/// 目录节点在"按先序遍历展开的目录"中的序号。
pub type TocNodeId = u32;

/// 一个待索引页面。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageInput {
    /// 规范化内部路径。
    pub path: String,
    /// 页面标题（目录标题优先，其次 `<title>`，再次文件名）。
    pub title: String,
    /// 小标题。
    pub headings: Vec<String>,
    /// 正文纯文本。
    pub text: String,
    /// 指向本页的目录节点**及其全部祖先**（用于子树范围限定）；不在目录中时为空。
    pub toc_ancestors: Vec<TocNodeId>,
    /// 本页所在章节的目录标题路径（例如 `["玩家手册", "法术"]`），用于结果分组展示。
    pub section_path: Vec<String>,
}

/// 匹配模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MatchMode {
    /// 相关性检索（BM25 + 标题/小标题加权）。
    #[default]
    Relevance,
    /// 精确短语：原文中必须连续出现整个查询（忽略大小写与繁简差异）。
    ExactPhrase,
}

/// 检索范围（单本书的索引内）。跨书检索由调用方对多个 [`BookIndex`] 分别查询后合并（WP3.2 细化）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "node")]
pub enum Scope {
    /// 整本书。
    #[default]
    Book,
    /// 某个目录节点的子树。
    TocSubtree(TocNodeId),
}

/// 检索请求。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchQuery {
    /// 用户输入。
    pub text: String,
    /// 匹配模式。
    #[serde(default)]
    pub mode: MatchMode,
    /// 范围。
    #[serde(default)]
    pub scope: Scope,
    /// 最多返回的命中数。
    pub limit: usize,
}

/// 摘要：围绕命中的一段原文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    /// 摘要文本（原文，未做繁简转换）。
    pub text: String,
    /// 需要高亮的区间（`text` 中的字节偏移，位于字符边界上）。
    pub highlights: Vec<(usize, usize)>,
}

/// 一条命中（一个页面，可能包含多处匹配，以最相关的一处作为摘要和定位点）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    /// 书。
    pub book: BookId,
    /// 页面路径。
    pub path: String,
    /// 页面标题。
    pub title: String,
    /// 章节路径（来自 [`PageInput::section_path`]）。
    pub section_path: Vec<String>,
    /// 摘要。
    pub snippet: Snippet,
    /// 定位到**这一处**命中（`docs/PRD.md` C10）：至少包含 `quote`（前后各约 32 字符的上下文）与 `progress`。
    pub locator: Locator,
    /// 本页的匹配次数。
    pub match_count: u32,
    /// 相关性分数（仅用于同一次检索内的排序，不同检索之间不可比较）。
    pub score: f32,
}

/// 检索结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResults {
    /// 匹配的页面总数（可能大于 `hits.len()`）。
    pub total_pages: usize,
    /// 按相关性排序的命中。
    pub hits: Vec<SearchHit>,
}

/// 检索相关错误。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum IndexError {
    /// I/O 错误。
    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),
    /// 索引损坏（调用方应删除后重建）。
    #[error("索引损坏: {0}")]
    Corrupt(String),
    /// 查询为空或无法解析。
    #[error("无效查询: {0}")]
    InvalidQuery(String),
    /// 页面来源报告的错误（读取或解码某一页失败）；构建因此中止，原有索引保持不变。
    #[error(transparent)]
    PageSource(#[from] PageSourceError),
}

/// 页面来源（调用方）在产出 [`PageInput`] 时遇到的错误。
#[derive(Debug, thiserror::Error)]
#[error("读取页面 {path} 失败: {message}")]
pub struct PageSourceError {
    /// 出错的页面路径。
    pub path: String,
    /// 错误描述。
    pub message: String,
}

/// 建索引的进度回调参数：`(已处理页数, 总页数)`。
pub type Progress<'a> = &'a (dyn Fn(usize, usize) + Sync);

/// 一本书的索引（磁盘目录）。线程安全，可并发检索。
#[derive(Debug)]
pub struct BookIndex {
    // WP1.4：tantivy Index、Reader、原文存储等。
}

impl BookIndex {
    /// 为一本书建索引，结果位于 `dir`。
    ///
    /// 先在 `dir` 的同级临时目录中构建，全部成功后再原子地替换 `dir`；任何失败（包括 `pages`
    /// 产出的第一个 `Err`，构建会立即中止）都不会破坏 `dir` 中原有的可用索引。
    /// 跳过个别坏页的策略由调用方决定：调用方可以自己记录并跳过，而不是产出 `Err`。
    pub fn create(
        dir: &Path,
        book: BookId,
        pages: impl IntoIterator<Item = Result<PageInput, PageSourceError>>,
        total_pages: usize,
        progress: Progress<'_>,
    ) -> Result<Self, IndexError> {
        let _ = (dir, book, pages.into_iter(), total_pages, progress);
        todo!("WP1.4")
    }

    /// 打开已有索引。目录不存在或 schema 版本不一致时返回 `Ok(None)`。
    pub fn open(dir: &Path) -> Result<Option<Self>, IndexError> {
        let _ = dir;
        todo!("WP1.4")
    }

    /// 索引所属的书。
    pub fn book(&self) -> &BookId {
        todo!("WP1.4")
    }

    /// 检索。
    pub fn search(&self, query: &SearchQuery) -> Result<SearchResults, IndexError> {
        let _ = query;
        todo!("WP1.4")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_json_shape_is_stable() {
        let q: SearchQuery = serde_json::from_str(
            r#"{"text":"法术","mode":"exact-phrase","scope":{"kind":"toc-subtree","node":12},"limit":20}"#,
        )
        .unwrap();
        assert_eq!(q.mode, MatchMode::ExactPhrase);
        assert_eq!(q.scope, Scope::TocSubtree(12));
        let q: SearchQuery = serde_json::from_str(r#"{"text":"AC","limit":5}"#).unwrap();
        assert_eq!((q.mode, q.scope), (MatchMode::Relevance, Scope::Book));
    }
}
