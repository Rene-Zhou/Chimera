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

    /// 目录（首次调用时解析并缓存）。
    ///
    /// 来源顺序（`docs/CHM_COMPAT.md` C6）：`#SYSTEM` 指定的 `.hhc` → `#WINDOWS` 中的 `.hhc`
    /// → 容器中唯一的 `.hhc` → `#TOCIDX` 二进制目录 → 由 `#TOPICS` 生成的扁平目录。全部缺失时为空。
    pub fn toc(&self) -> Result<&Sitemap> {
        todo!("WP1.2")
    }

    /// 索引（`.hhk`），来源顺序与 [`Chm::toc`] 类似（无二进制回退时为空）。
    pub fn index(&self) -> Result<&Sitemap> {
        todo!("WP1.2")
    }
}
