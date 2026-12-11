//! 链接解析与路径索引。对应 `docs/CHM_COMPAT.md` 的 C2（跨书链接）与 C3（路径容错）。
//!
//! **实现归属：WP1.3**。

use chimera_chm::Entry;

/// 一个 `href`/`src` 解析后的目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// 本书内的页面或资源。`path` 已规范化（以 `/` 开头、正斜杠、`%xx` 已解码、`.`/`..` 已消解），
    /// 但**未**做大小写归一（实际条目由 [`PathIndex::lookup`] 查找）。
    Internal {
        /// 规范化路径。
        path: String,
        /// 锚点（不含 `#`）。
        fragment: Option<String>,
    },
    /// 其他 CHM 中的页面：来自 `ms-its:`、`mk:@MSITStore:`、`its:`。
    OtherBook {
        /// 链接中写的 CHM 文件名或路径（原样，可能是相对路径或绝对 Windows 路径）。
        file: String,
        /// 目标书内的规范化路径。
        path: String,
        /// 锚点。
        fragment: Option<String>,
    },
    /// 外部链接（`http:`、`https:`、`ftp:`）。由主界面确认后用系统浏览器打开。
    External(String),
    /// `mailto:` 链接。
    Mailto(String),
    /// `javascript:` 链接（交给页面自身处理，不导航）。
    Script,
    /// 无法识别的 scheme 或格式错误，保留原文。
    Unsupported(String),
}

/// 解析页面 `base_path`（本书内规范化路径）中出现的 `href`。
///
/// 需要处理：相对路径、`./`、`../`（不得越过根）、反斜杠、`%xx`（UTF-8 解码失败时按书的默认编码）、
/// 仅有 `#frag` 的页内链接、`ms-its:file.chm::/p.htm#x`、`mk:@MSITStore:C:\a\b.chm::/p.htm`、
/// `its:`，以及 scheme 的大小写变体。
pub fn resolve_link(base_path: &str, href: &str) -> LinkTarget {
    let _ = (base_path, href);
    todo!("WP1.3")
}

/// 大小写不敏感、容错的路径索引。由书的全部条目构建一次，之后只读。
#[derive(Debug, Default)]
pub struct PathIndex {
    // WP1.3：规范化键 → 条目下标。
}

impl PathIndex {
    /// 由条目构建。多个条目的规范化键冲突时，优先精确大小写匹配，其次保留字节序最小者。
    pub fn build<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> Self {
        let _ = entries.into_iter();
        todo!("WP1.3")
    }

    /// 查找 [`LinkTarget::Internal`] 的 `path` 对应的条目下标（即 [`chimera_chm::ContainerRead::entries`]
    /// 中的位置）。先精确匹配，再做大小写不敏感匹配。
    pub fn lookup(&self, path: &str) -> Option<usize> {
        let _ = path;
        todo!("WP1.3")
    }
}
