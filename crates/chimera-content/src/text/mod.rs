//! HTML → 纯文本提取，供检索（`chimera-index`）与 AI 工具使用。
//!
//! **实现归属：WP1.4**（本目录归 WP1.4 独占，`chimera-content` 的其余部分归 WP1.3）。
//! 移植 v1 的 `CHMTextExtractor`（`Sources/ChimeraCore/CHMSearchIndex.swift` 中的 `title`、
//! `headings`、`plainText`，含单趟 script/style 剥离与实体解码）及其测试。

/// 一个页面提取出的文本。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageText {
    /// `<title>` 的文本（去空白；缺失为 `None`）。
    pub title: Option<String>,
    /// `<h1>`～`<h6>` 的文本，按出现顺序。
    pub headings: Vec<String>,
    /// 正文纯文本：去掉标签、script/style、注释，实体已解码，连续空白折叠为一个空格。
    /// 块级元素边界处保证有空白（避免相邻段落粘连成一个词）。
    pub text: String,
}

/// 从已解码为 UTF-8 的 HTML 中提取文本。对任意输入都不得 panic。
pub fn extract_text(html: &str) -> PageText {
    let _ = html;
    todo!("WP1.4")
}
