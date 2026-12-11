//! CHM 容器：ITSF 头、ITSP 目录（PMGL/PMGI）、第 0 节（未压缩）与第 1 节（MSCompressed/LZX）。
//!
//! **实现归属：WP1.1**（`docs/DEV_PLAN.md`）。本文件中的公开类型与签名是契约，修改前须经编排者同意；
//! 内部实现（私有字段、子模块）由 WP1.1 自由组织在 `container/` 目录下。

use std::ops::Range;
use std::sync::Arc;

use crate::error::Result;
use crate::source::RandomAccess;

/// 条目所在的内容节。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    /// 第 0 节：未压缩，`offset` 相对于内容区起点。
    Uncompressed,
    /// 第 1 节：MSCompressed（LZX），`offset` 是**解压后**流中的偏移。
    Compressed,
}

/// 目录中的一个条目（文件或目录）。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Entry {
    /// 规范化后的内部路径：以 `/` 开头，保留原始大小写；目录以 `/` 结尾。
    ///
    /// 由原始字节解码得到：先按 UTF-8；不合法时按 ITSF 头中的 LCID 对应编码
    /// （见 [`crate::encoding::encoding_for_lcid`]）解码；仍失败则有损替换。
    pub path: String,
    /// 目录中存储的原始路径字节（用于与 chmlib 做差分测试，以及排查编码问题）。
    pub raw_path: Box<[u8]>,
    /// 所在内容节。
    pub section: Section,
    /// 节内偏移（见 [`Section`]）。
    pub offset: u64,
    /// 条目长度（解压后的字节数）。
    pub length: u64,
}

impl Entry {
    /// 是否为目录（路径以 `/` 结尾）。
    pub fn is_dir(&self) -> bool {
        self.path.ends_with('/')
    }

    /// 是否为 CHM 内部的系统文件（`#` 或 `$` 开头，如 `/#SYSTEM`、`/$FIftiMain`）。
    pub fn is_system(&self) -> bool {
        matches!(self.path.as_bytes().get(1), Some(b'#' | b'$'))
    }
}

/// 防御恶意文件的上限。超限时返回 [`crate::ChmError::LimitExceeded`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// 目录条目数上限。
    pub max_entries: u64,
    /// 单个条目长度上限（字节）。
    pub max_entry_length: u64,
    /// 目录块（PMGL/PMGI）数量上限。
    pub max_directory_chunks: u64,
    /// LZX 解压块 LRU 缓存的块数（性能参数，不是安全上限）。
    pub cache_blocks: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 1_000_000,
            max_entry_length: 512 * 1024 * 1024,
            max_directory_chunks: 1_000_000,
            cache_blocks: 128,
        }
    }
}

/// 只读的 CHM 容器访问接口。
///
/// 由纯 Rust 的 [`Container`] 实现，也由 `chimera-testkit` 中的 chmlib 参考读取器实现，
/// 两者必须对同一文件给出逐字节相同的结果（差分测试）。实现必须线程安全。
pub trait ContainerRead: Send + Sync {
    /// 全部条目，按 [`Entry::path`] 的字节序排序。
    fn entries(&self) -> &[Entry];

    /// 按路径**精确**查找（区分大小写，不做任何规范化）。
    /// 大小写不敏感、反斜杠、`%xx` 等容错由 `chimera-content` 的路径索引负责。
    fn entry(&self, path: &str) -> Option<&Entry>;

    /// ITSF 头中的语言 ID（LCID），例如 `0x0804`（zh-CN）。
    fn header_lcid(&self) -> u32;

    /// 读取条目的完整内容。
    fn read(&self, entry: &Entry) -> Result<Vec<u8>>;

    /// 读取条目内 `range` 范围的字节（`range` 相对于条目起点；越界时截断到条目末尾）。
    fn read_range(&self, entry: &Entry, range: Range<u64>) -> Result<Vec<u8>>;

    /// 按路径读取完整内容；不存在时返回 [`crate::ChmError::NotFound`]。
    fn read_path(&self, path: &str) -> Result<Vec<u8>> {
        let entry = self
            .entry(path)
            .ok_or_else(|| crate::ChmError::NotFound(path.to_owned()))?;
        self.read(entry)
    }
}

/// 纯 Rust 的 CHM 容器。`Send + Sync`，内部持有 LZX 块的 LRU 缓存。
pub struct Container {
    _src: Arc<dyn RandomAccess>,
    // WP1.1：目录、节信息、reset table、块缓存等私有字段。
}

impl std::fmt::Debug for Container {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Container").finish_non_exhaustive()
    }
}

impl Container {
    /// 打开容器：校验 ITSF 头、解析 ITSP 目录、读取第 1 节的 ControlData 与 ResetTable。
    /// 不解压任何内容（内容按需解压）。
    pub fn open(src: Arc<dyn RandomAccess>, limits: Limits) -> Result<Self> {
        let _ = (src, limits);
        todo!("WP1.1")
    }
}

impl ContainerRead for Container {
    fn entries(&self) -> &[Entry] {
        todo!("WP1.1")
    }

    fn entry(&self, path: &str) -> Option<&Entry> {
        let _ = path;
        todo!("WP1.1")
    }

    fn header_lcid(&self) -> u32 {
        todo!("WP1.1")
    }

    fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        let _ = entry;
        todo!("WP1.1")
    }

    fn read_range(&self, entry: &Entry, range: Range<u64>) -> Result<Vec<u8>> {
        let _ = (entry, range);
        todo!("WP1.1")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Entry {
        Entry {
            path: path.into(),
            raw_path: path.as_bytes().into(),
            section: Section::Uncompressed,
            offset: 0,
            length: 0,
        }
    }

    #[test]
    fn entry_kind_helpers() {
        assert!(entry("/html/").is_dir());
        assert!(!entry("/index.htm").is_dir());
        assert!(entry("/#SYSTEM").is_system());
        assert!(entry("/$FIftiMain").is_system());
        assert!(!entry("/index.htm").is_system());
    }
}
