//! CHM 内部元数据：`#SYSTEM`、`#WINDOWS`、`#TOPICS`/`#URLTBL`/`#STRINGS`、`#TOCIDX`。
//!
//! **实现归属：WP1.2**。所有函数只依赖 [`ContainerRead`]，因此可以在 WP1.1 完成前
//! 基于 chmlib 参考读取器开发。移植 v1 的 `CHMSystemInfo` 及其测试。

use crate::container::ContainerRead;
use crate::error::Result;

/// `#SYSTEM` 中的信息。缺失的字段为 `None`。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SystemInfo {
    /// `#SYSTEM` 版本号。
    pub version: u32,
    /// 书名。
    pub title: Option<String>,
    /// 默认页（内部路径，带前导 `/`）。
    pub default_topic: Option<String>,
    /// 目录文件（如 `/xxx.hhc`）。
    pub toc_file: Option<String>,
    /// 索引文件（如 `/xxx.hhk`）。
    pub index_file: Option<String>,
    /// 语言 ID。
    pub lcid: Option<u32>,
    /// 默认窗口名。
    pub default_window: Option<String>,
    /// 默认字体（`face,size,charset`）。
    pub default_font: Option<String>,
    /// 编译器版本字符串。
    pub compiler: Option<String>,
    /// 是否包含二进制目录（`#TOCIDX`）。
    pub has_binary_toc: bool,
    /// 是否包含二进制索引。
    pub has_binary_index: bool,
    /// 是否包含全文检索（`$FIftiMain`）。
    pub has_full_text_search: bool,
    /// 合并声明中引用的其他 CHM 文件名（分卷书）。
    pub merged_files: Vec<String>,
}

/// `#WINDOWS` 中的一个窗口定义（只保留阅读器关心的字段）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowDef {
    /// 窗口名。
    pub name: String,
    /// 窗口标题。
    pub caption: Option<String>,
    /// 目录文件。
    pub toc_file: Option<String>,
    /// 索引文件。
    pub index_file: Option<String>,
    /// 默认页。
    pub default_file: Option<String>,
    /// 主页。
    pub home_file: Option<String>,
}

/// `#TOPICS` 中的一个主题（与 `#URLTBL`、`#STRINGS` 联合解析）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic {
    /// 主题序号（在 `#TOPICS` 中的位置）。
    pub index: u32,
    /// 标题（可能缺失）。
    pub title: Option<String>,
    /// 内部路径或 URL。
    pub local: String,
}

/// 二进制目录（`#TOCIDX`）的节点。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocNode {
    /// 标题。
    pub title: String,
    /// 目标路径（可能带 fragment）。
    pub local: Option<String>,
    /// 子节点。
    pub children: Vec<TocNode>,
}

/// 读取 `#SYSTEM`。条目不存在时返回默认值（全部为 `None`）。
pub fn read_system(c: &dyn ContainerRead) -> Result<SystemInfo> {
    let _ = c;
    todo!("WP1.2")
}

/// 读取 `#WINDOWS`。条目不存在时返回空列表。
pub fn read_windows(c: &dyn ContainerRead) -> Result<Vec<WindowDef>> {
    let _ = c;
    todo!("WP1.2")
}

/// 读取全部主题。条目不存在时返回空列表。
///
/// `#TOPICS` 每项给出标题在 `#STRINGS` 中的偏移和 `#URLTBL` 中的偏移；`#URLTBL` 项再给出
/// 路径字符串在 **`#URLSTR`** 中的偏移（不要把 `#URLTBL` 的偏移当作字符串）。所有偏移都要做越界检查。
pub fn read_topics(c: &dyn ContainerRead) -> Result<Vec<Topic>> {
    let _ = c;
    todo!("WP1.2")
}

/// 读取二进制目录。条目不存在时返回 `None`。
pub fn read_binary_toc(c: &dyn ContainerRead) -> Result<Option<Vec<TocNode>>> {
    let _ = c;
    todo!("WP1.2")
}
