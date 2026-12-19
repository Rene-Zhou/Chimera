//! [`Chm`] 门面：容器 + 惰性加载的元数据与目录。
//!
//! **实现归属：WP1.2**（依赖 WP1.1 的 [`Container`]）。

use std::path::Path;
use std::sync::{Arc, OnceLock};

use once_cell::sync::OnceCell;

use crate::container::{Container, ContainerRead, Entry, Limits};
use crate::encoding::{Encoding, encoding_for_lcid};
use crate::error::Result;
use crate::meta::{
    SystemInfo, TocNode, Topic, WindowDef, read_alink_topics, read_binary_toc, read_system,
    read_toc_topics, read_windows, root_path,
};
use crate::sitemap::{MAX_SITEMAP_BYTES, Sitemap, SitemapItem, parse_sitemap};
use crate::source::{FileSource, RandomAccess};

/// 一本打开的 CHM 书。`Send + Sync`，可在线程间共享（`Arc<Chm>`）。
pub struct Chm {
    container: Arc<dyn ContainerRead>,
    system: OnceCell<SystemInfo>,
    toc: OnceLock<Sitemap>,
    index: OnceLock<Sitemap>,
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
        Self {
            container,
            system: OnceCell::new(),
            toc: OnceLock::new(),
            index: OnceLock::new(),
        }
    }

    /// 底层容器。
    pub fn container(&self) -> &Arc<dyn ContainerRead> {
        &self.container
    }

    /// 在内存压力下释放底层容器的解压缓存。已加载的元数据和目录仍可用。
    pub fn clear_cache(&self) {
        self.container.clear_cache();
    }

    /// `#SYSTEM` 信息（首次调用时解析并缓存）。
    pub fn system(&self) -> Result<&SystemInfo> {
        self.system
            .get_or_try_init(|| read_system(self.container.as_ref()))
    }

    /// 书的默认编码：`#SYSTEM` 的 LCID → ITSF 头的 LCID → windows-1252。
    pub fn default_encoding(&self) -> Result<&'static Encoding> {
        let lcid = self
            .system()?
            .lcid
            .unwrap_or_else(|| self.container.header_lcid());
        Ok(encoding_for_lcid(lcid))
    }

    /// 目录（首次调用时解析并缓存）。来源依次尝试（`docs/CHM_COMPAT.md` C6）：
    ///
    /// 1. `#SYSTEM` 指定的 `.hhc`；2. 默认窗口（`#WINDOWS`）指定的 `.hhc`；3. 容器中按路径排序的第一个尚未尝试的 `.hhc`；
    /// 4. `#TOCIDX` 二进制目录（转换为 [`Sitemap`]）；5. 由 `#TOPICS` 生成的扁平目录（按主题序号保留前 10 万个有目标的条目）。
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
        let system = self.system()?;
        let encoding = self.default_encoding()?;
        Ok(self.toc.get_or_init(|| {
            if let Some(toc) = self.text_sitemap(
                system,
                encoding,
                system.toc_file.as_deref(),
                |window| window.toc_file.as_deref(),
                "hhc",
            ) {
                return toc;
            }

            let container = self.container.as_ref();
            match read_binary_toc(container) {
                Ok(Some(nodes)) if !nodes.is_empty() => {
                    return Sitemap {
                        items: nodes.into_iter().map(binary_item).collect(),
                        ..Sitemap::default()
                    };
                }
                Err(_) => log::debug!("Could not parse the binary CHM TOC"),
                _ => {}
            }

            let items = match read_toc_topics(container) {
                Ok(topics) => topics
                    .into_iter()
                    .map(|topic| {
                        let name = topic.title.unwrap_or_else(|| topic.local.clone());
                        named_item(name, Some(topic.local))
                    })
                    .collect(),
                Err(_) => {
                    log::debug!("Could not parse the CHM topic tables");
                    Vec::new()
                }
            };
            Sitemap {
                items,
                ..Sitemap::default()
            }
        }))
    }

    /// 索引：`#SYSTEM` 指定的 `.hhk` → 默认窗口指定的 `.hhk` → 容器中第一个尚未尝试的 `.hhk`，
    /// 处理规则同 [`Chm::toc`]。v2.0 不解析二进制关键词索引（`$WWKeywordLinks` 等），全部缺失时为空。
    pub fn index(&self) -> Result<&Sitemap> {
        let system = self.system()?;
        let encoding = self.default_encoding()?;
        Ok(self.index.get_or_init(|| {
            let mut index = self
                .text_sitemap(
                    system,
                    encoding,
                    system.index_file.as_deref(),
                    |window| window.index_file.as_deref(),
                    "hhk",
                )
                .unwrap_or_default();
            let items = std::mem::take(&mut index.items);
            flatten_index(items, &mut index.items);
            index
        }))
    }

    /// 对关联链接名称做区分大小写的精确匹配，只返回本书的主题。
    /// 缺少受支持的关联链接索引时返回 `None`。
    pub fn alink_topics(&self, keywords: &[&str], limit: usize) -> Result<Option<Vec<Topic>>> {
        read_alink_topics(self.container.as_ref(), keywords, limit)
    }

    fn text_sitemap(
        &self,
        system: &SystemInfo,
        encoding: &'static Encoding,
        configured: Option<&str>,
        window_path: impl FnOnce(&WindowDef) -> Option<&str>,
        suffix: &str,
    ) -> Option<Sitemap> {
        let configured = configured.and_then(|path| self.sitemap_entry(path));
        if let Some(sitemap) = configured.and_then(|entry| self.read_sitemap(entry, encoding)) {
            return Some(sitemap);
        }

        let windows = match read_windows(self.container.as_ref()) {
            Ok(windows) => windows,
            Err(_) => {
                log::debug!("Could not parse the CHM window definitions");
                Vec::new()
            }
        };
        let window = match &system.default_window {
            Some(name) => windows
                .iter()
                .find(|window| window.name.eq_ignore_ascii_case(name)),
            None => windows.first(),
        };
        let from_window = window
            .and_then(window_path)
            .and_then(|path| self.sitemap_entry(path))
            .filter(|entry| Some(*entry) != configured);
        if let Some(sitemap) = from_window.and_then(|entry| self.read_sitemap(entry, encoding)) {
            return Some(sitemap);
        }

        self.container
            .entries()
            .iter()
            .filter(|entry| Some(*entry) != configured && Some(*entry) != from_window)
            .find(|entry| {
                entry
                    .path
                    .rsplit_once('.')
                    .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case(suffix))
            })
            .and_then(|entry| self.read_sitemap(entry, encoding))
    }

    fn sitemap_entry(&self, path: &str) -> Option<&Entry> {
        let path = root_path(path.to_owned());
        self.container.entry(&path).or_else(|| {
            self.container
                .entries()
                .iter()
                .find(|entry| entry.path.eq_ignore_ascii_case(&path))
        })
    }

    fn read_sitemap(&self, entry: &Entry, encoding: &'static Encoding) -> Option<Sitemap> {
        if entry.length > MAX_SITEMAP_BYTES as u64 {
            log::debug!("CHM text sitemap exceeds the byte limit");
            return None;
        }
        match self.container.read(entry) {
            Ok(bytes) if bytes.len() as u64 == entry.length => {
                let mut sitemap = parse_sitemap(&bytes, encoding);
                sitemap.source = Some(entry.path.clone());
                (!sitemap.items.is_empty()).then_some(sitemap)
            }
            _ => {
                log::debug!("Could not read a CHM text sitemap");
                None
            }
        }
    }
}

fn named_item(name: String, local: Option<String>) -> SitemapItem {
    SitemapItem {
        name,
        local,
        ..SitemapItem::default()
    }
}

fn binary_item(node: TocNode) -> SitemapItem {
    let mut item = named_item(node.title, node.local);
    item.children = node.children.into_iter().map(binary_item).collect();
    item
}

fn flatten_index(items: Vec<SitemapItem>, flat: &mut Vec<SitemapItem>) {
    for mut item in items {
        let children = std::mem::take(&mut item.children);
        flat.push(item);
        flatten_index(children, flat);
    }
}
