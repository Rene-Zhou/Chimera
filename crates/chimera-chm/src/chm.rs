//! [`Chm`] 门面：容器 + 惰性加载的元数据与目录。
//!
//! **实现归属：WP1.2**（依赖 WP1.1 的 [`Container`]）。

use std::path::Path;
use std::sync::Arc;

use crate::container::{Container, ContainerRead, Limits};
use crate::encoding::Encoding;
use crate::error::Result;
use crate::meta::SystemInfo;
use crate::sitemap::Sitemap;
use crate::source::{FileSource, RandomAccess};

/// 一本打开的 CHM 书。`Send + Sync`，可在线程间共享（`Arc<Chm>`）。
pub struct Chm {
    container: Arc<dyn ContainerRead>,
    // WP1.2：OnceLock 缓存的 SystemInfo、默认编码、目录、索引等。
}

impl std::fmt::Debug for Chm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chm").finish_non_exhaustive()
    }
}

impl Chm {
    /// 用纯 Rust 容器打开数据源。
    pub fn open(src: Arc<dyn RandomAccess>) -> Result<Self> {
        let container = Container::open(src, Limits::default())?;
        Ok(Self::from_container(Arc::new(container)))
    }

    /// 打开文件。
    pub fn open_path(path: impl AsRef<Path>) -> Result<Self> {
        Self::open(Arc::new(FileSource::open(path)?))
    }

    /// 基于任意 [`ContainerRead`] 实现构造（测试中可传入 chmlib 参考读取器）。
    pub fn from_container(container: Arc<dyn ContainerRead>) -> Self {
        Self { container }
    }

    /// 底层容器。
    pub fn container(&self) -> &Arc<dyn ContainerRead> {
        &self.container
    }

    /// `#SYSTEM` 信息（首次调用时解析并缓存）。
    pub fn system(&self) -> Result<&SystemInfo> {
        todo!("WP1.2")
    }

    /// 书的默认编码：`#SYSTEM` 的 LCID → ITSF 头的 LCID → windows-1252。
    pub fn default_encoding(&self) -> Result<&'static Encoding> {
        todo!("WP1.2")
    }

    /// 目录（首次调用时解析并缓存）。来源依次尝试（`docs/CHM_COMPAT.md` C6）：
    ///
    /// 1. `#SYSTEM` 指定的 `.hhc`；2. 默认窗口（`#WINDOWS`）指定的 `.hhc`；3. 容器中按路径排序的第一个 `.hhc`；
    /// 4. `#TOCIDX` 二进制目录（转换为 [`Sitemap`]）；5. 由 `#TOPICS` 生成的扁平目录（按主题序号）。
    ///
    /// | 当前来源的情况 | 处理 |
    /// |---|---|
    /// | 条目不存在 | 尝试下一个来源 |
    /// | 存在但读取失败（解压错误等） | 记录后尝试下一个来源 |
    /// | 解析后没有任何条目（空文件或严重损坏） | 尝试下一个来源 |
    /// | 解析出至少一个条目（即使部分损坏） | 采用 |
    ///
    /// 全部来源都失败时返回空的 [`Sitemap`]（不是错误）。只有 [`Chm::system`] 本身失败时才返回 `Err`。
    pub fn toc(&self) -> Result<&Sitemap> {
        todo!("WP1.2")
    }

    /// 索引：`#SYSTEM` 指定的 `.hhk` → 默认窗口指定的 `.hhk` → 容器中第一个 `.hhk`，
    /// 处理规则同 [`Chm::toc`]。v2.0 不解析二进制关键词索引（`$WWKeywordLinks` 等），全部缺失时为空。
    pub fn index(&self) -> Result<&Sitemap> {
        todo!("WP1.2")
    }
}
