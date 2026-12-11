//! 链接解析与路径索引。对应 `docs/CHM_COMPAT.md` 的 C2（跨书链接）与 C3（路径容错）。
//!
//! **实现归属：WP1.3**。

use chimera_chm::ContainerRead;
use chimera_chm::encoding::Encoding;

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
    ///
    /// 目标书内的路径以**字节**保存（`%xx` 已解码、反斜杠已转换、`.`/`..` 已消解），
    /// 因为它的编码取决于目标书；目标书打开后，用目标书的路径编码调用 [`decode_path_bytes`] 得到路径。
    OtherBook {
        /// 链接中写的 CHM 文件名或路径（按当前书的路径编码解码；可能是相对路径或绝对 Windows 路径）。
        file: String,
        /// 目标书内的规范化路径字节（以 `/` 开头）。
        path_bytes: Vec<u8>,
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
/// `path_encoding` 是本书**内部路径**使用的编码：`%xx` 解码出的字节先按 UTF-8 解释，
/// 不合法时按它解码（通常为 `chimera_chm::encoding::encoding_for_lcid(container.header_lcid())`）。
///
/// 需要处理：相对路径、`./`、`../`（不得越过根）、反斜杠、`%xx`、仅有 `#frag` 的页内链接、
/// `ms-its:file.chm::/p.htm#x`、`mk:@MSITStore:C:\a\b.chm::/p.htm`、`its:`，以及 scheme 的大小写变体。
pub fn resolve_link(base_path: &str, href: &str, path_encoding: &'static Encoding) -> LinkTarget {
    let _ = (base_path, href, path_encoding);
    todo!("WP1.3")
}

/// 把规范化路径字节解码为路径：先按 UTF-8，不合法时按 `path_encoding`。
pub fn decode_path_bytes(bytes: &[u8], path_encoding: &'static Encoding) -> String {
    let _ = (bytes, path_encoding);
    todo!("WP1.3")
}

/// 大小写不敏感、容错的路径索引。由书的全部条目构建一次，之后只读。
#[derive(Debug, Default)]
pub struct PathIndex {
    // WP1.3：规范化键 → 条目下标。
}

impl PathIndex {
    /// 由容器的全部条目构建（下标即 [`ContainerRead::entries`] 中的位置）。
    /// 多个条目的大小写不敏感键冲突时，保留下标最小者（大小写不敏感查找只返回它）。
    pub fn build(container: &dyn ContainerRead) -> Self {
        let _ = container;
        todo!("WP1.3")
    }

    /// 查找 [`LinkTarget::Internal`] 的 `path` 对应的条目下标。先精确匹配，再做大小写不敏感匹配
    /// （Unicode 简单大小写折叠）。
    pub fn lookup(&self, path: &str) -> Option<usize> {
        let _ = path;
        todo!("WP1.3")
    }
}
