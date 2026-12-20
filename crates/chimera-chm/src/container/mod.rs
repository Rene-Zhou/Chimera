//! CHM 容器：ITSF 头、ITSP 目录（PMGL/PMGI）、第 0 节（未压缩）与第 1 节（MSCompressed/LZX）。
//!
//! **实现归属：WP1.1**（`docs/DEV_PLAN.md`）。本文件中的公开类型与签名是契约，修改前须经编排者同意；
//! 内部实现（私有字段、子模块）由 WP1.1 自由组织在 `container/` 目录下。

mod binary;
mod compressed;
mod directory;

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::Result;
use crate::source::RandomAccess;

/// 条目所在的内容节。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    /// 第 0 节：未压缩，`offset` 相对于内容区起点。
    Uncompressed,
    /// 第 1 节：MSCompressed（LZX），`offset` 是**解压后**流中的偏移。
    Compressed,
    /// 其他节编号（标准 CHM 只有 0 和 1）。条目照常枚举；读取时返回 [`crate::ChmError::Unsupported`]。
    Other(u64),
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

/// LZX 窗口大小的格式上限（2MB，即窗口位数 21）。超出视为损坏，不可调整。
pub const MAX_LZX_WINDOW: u32 = 1 << 21;

/// 目录块大小的格式上限。规范中常见为 4KB/8KB，超出视为损坏，不可调整。
pub const MAX_DIRECTORY_CHUNK_SIZE: u32 = 64 * 1024;

/// 调用方可调的资源预算（防御恶意文件）。超出时返回 [`crate::ChmError::LimitExceeded`]。
///
/// 格式固定上限见 [`MAX_LZX_WINDOW`]、[`MAX_DIRECTORY_CHUNK_SIZE`]。所有基于文件中声明值的分配，
/// 都必须先用受检运算（`checked_*`）对照这些上限，再分配内存。
///
/// 外部代码请用 `Limits::default()` 再修改字段，不要用结构体字面量（`#[non_exhaustive]`）。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Limits {
    /// PMGL 条目数上限（含 index_head 的前驱块）。
    pub max_entries: u64,
    /// 全部 PMGL 路径的原始字节与解码后 UTF-8 字节之和（含补入的 / 和前驱块）。
    pub max_total_path_bytes: u64,
    /// 单个条目长度上限（字节）。
    pub max_entry_length: u64,
    /// 目录块（PMGL/PMGI）数量上限。
    pub max_directory_chunks: u64,
    /// LZX reset table 的项数上限。
    pub max_reset_table_entries: u64,
    /// 第 1 节声明的解压后总长度上限（字节）。
    pub max_uncompressed_length: u64,
    /// 每个 LZX reset 区间的最大帧数，每帧 32 KiB。
    pub max_reset_frames: u64,
    /// 单次读取允许在请求长度之外解压的字节数，包含回放、帧填充、末字复核和预取。
    pub max_extra_decode_bytes: u64,
    /// 同一容器正在读取的输出缓冲区总字节上限，覆盖两个内容节，返回后释放额度。
    pub max_concurrent_read_bytes: u64,
    /// 并行预取的线程数，None 自动检测，最多 8 个。0 或 1 关闭预取。
    pub prefetch_workers: Option<usize>,
    /// LZX 解压块 LRU 缓存的块数。默认移动端 32 块，桌面端 128 块。
    pub cache_blocks: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 1_000_000,
            max_total_path_bytes: 256 * 1024 * 1024,
            max_entry_length: 512 * 1024 * 1024,
            max_directory_chunks: 1_000_000,
            max_reset_table_entries: 4_000_000,
            max_uncompressed_length: 4 * 1024 * 1024 * 1024,
            max_reset_frames: 64,
            max_extra_decode_bytes: 4 * 1024 * 1024,
            max_concurrent_read_bytes: 512 * 1024 * 1024,
            prefetch_workers: None,
            cache_blocks: if cfg!(any(target_os = "android", target_os = "ios")) {
                32
            } else {
                128
            },
        }
    }
}

/// 只读的 CHM 容器访问接口。
///
/// 由纯 Rust 的 [`Container`] 实现，也由 `chimera-testkit` 中的 chmlib 参考读取器实现，
/// 两者必须对同一文件给出逐字节相同的结果（差分测试）。实现必须线程安全。
pub trait ContainerRead: Send + Sync {
    /// 释放可重建的解压缓存，保留打开的容器和条目。没有此类缓存的实现无需处理。
    fn clear_cache(&self) {}

    /// 全部条目，按 `(path 的字节序, raw_path 的字节序)` 排序（两个原始名有损解码成同一 `path` 时，
    /// 以 `raw_path` 决胜）。在打开时排序一次，之后**下标稳定**，可作为条目的标识
    /// （`chimera_content::path::PathIndex` 返回的就是这个下标）。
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
    src: Arc<dyn RandomAccess>,
    directory: directory::Directory,
    compressed: Option<compressed::Compressed>,
    output_limit: u64,
    in_flight: AtomicU64,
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
        let directory = directory::Directory::parse(src.as_ref(), &limits)?;
        let compressed = compressed::Compressed::parse(src.as_ref(), &directory, &limits)?;
        Ok(Self {
            src,
            directory,
            compressed,
            output_limit: limits.max_concurrent_read_bytes,
            in_flight: AtomicU64::new(0),
        })
    }

    /// 释放已缓存的 LZX 块和顺序解码状态。条目仍然有效，读取时按需重新解压。
    pub fn clear_cache(&self) {
        if let Some(compressed) = &self.compressed {
            compressed.clear_cache();
        }
    }

    fn read_entry(&self, entry: &Entry, range: Range<u64>, full: bool) -> Result<Vec<u8>> {
        // Entry 的字段公开，先验证它确实来自本目录（包括同名条目）。
        if !self.directory.contains(entry) {
            return Err(crate::ChmError::NotFound(entry.path.clone()));
        }
        if let Section::Other(n) = entry.section {
            return Err(crate::ChmError::Unsupported(format!("CHM section {n}")));
        }
        let len = range.end.min(entry.length).saturating_sub(range.start);
        if len == 0 {
            return Ok(Vec::new());
        }
        let start = binary::end(entry.offset, range.start, u64::MAX, "entry range")?;
        // 分配前占用额度。超限立即返回，避免调用方持有其他资源时互相等待。
        self.in_flight
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                used.checked_add(len).filter(|&n| n <= self.output_limit)
            })
            .map_err(|_| crate::ChmError::LimitExceeded {
                what: "concurrent read bytes",
                limit: self.output_limit,
            })?;
        let _reservation = Reservation(&self.in_flight, len);
        let mut out = binary::bytes(len)?;
        if entry.section == Section::Uncompressed {
            let at = binary::end(self.directory.data, start, self.src.len(), "section 0")?;
            binary::read(self.src.as_ref(), at, &mut out)?;
        } else {
            self.compressed
                .as_ref()
                .ok_or_else(|| binary::corrupt("section 1", start))?
                .read_into(self.src.as_ref(), start, &mut out, full)?;
        }
        Ok(out)
    }

    fn lower_bound(&self, path: &str) -> usize {
        self.entries().partition_point(|e| e.path.as_str() < path)
    }
}

struct Reservation<'a>(&'a AtomicU64, u64);

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::Relaxed);
    }
}

impl ContainerRead for Container {
    fn clear_cache(&self) {
        Container::clear_cache(self);
    }

    fn entries(&self) -> &[Entry] {
        &self.directory.entries
    }

    fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries()
            .get(self.lower_bound(path))
            .filter(|e| e.path == path)
    }

    fn header_lcid(&self) -> u32 {
        self.directory.lcid
    }

    fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        self.read_entry(entry, 0..entry.length, true)
    }

    fn read_range(&self, entry: &Entry, range: Range<u64>) -> Result<Vec<u8>> {
        self.read_entry(entry, range, false)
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
    fn clearing_lzx_cache_preserves_the_default_page() {
        let fixture = chimera_testkit::built_fixtures("chmcmd")
            .unwrap()
            .into_iter()
            .find(|fixture| fixture.case() == "basic-utf8")
            .unwrap();
        let expected = fixture.expected().unwrap();
        let path = &expected.system.default_topic;
        let book = crate::Chm::open_path(fixture.chm_path()).unwrap();
        let entry = book.container().entry(path).unwrap();
        assert_eq!(entry.section, Section::Compressed);
        let page = book.container().read(entry).unwrap();
        assert_eq!(
            page,
            std::fs::read(fixture.source_dir().join(&expected.files[path])).unwrap()
        );
        book.clear_cache();
        assert_eq!(book.container().read(entry).unwrap(), page);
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
