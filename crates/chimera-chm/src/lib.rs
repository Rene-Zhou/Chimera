#![forbid(unsafe_code)]

//! 纯 Rust 的 CHM（ITSF）容器解析、LZX 解压与内部元数据读取。见 `docs/ARCHITECTURE.md` §3.1。
//!
//! # 分层（与工作包对应，见 `docs/DEV_PLAN.md`）
//!
//! | 模块 | 内容 | 工作包 |
//! |---|---|---|
//! | [`source`] | [`RandomAccess`]：随机读取的数据源（文件、内存、Android fd） | WP0.2（已实现） |
//! | [`container`] | [`Container`]：ITSF/ITSP 目录、第 0/1 节、LZX 解压与块缓存；实现 [`ContainerRead`] | WP1.1 |
//! | [`meta`] | `#SYSTEM`、`#WINDOWS`、`#TOPICS`/`#URLTBL`/`#STRINGS`、`#TOCIDX` | WP1.2 |
//! | [`sitemap`] | `.hhc`/`.hhk` 容错解析 | WP1.2 |
//! | [`encoding`] | LCID → 编码映射、页面编码检测 | WP1.2 |
//! | [`Chm`] | 门面：容器 + 惰性加载的元数据 | WP1.2 |
//!
//! [`ContainerRead`] 是 WP1.1 与 WP1.2～1.4 之间的**解耦点**：在纯 Rust 容器完成之前，
//! 下游可以基于 `chimera-testkit` 中的 chmlib 参考读取器（实现同一 trait）开发与测试。
//!
//! # 安全
//!
//! CHM 是不可信输入：所有长度、偏移、计数都必须做溢出与上限检查（见 [`Limits`]），
//! 畸形输入只能返回 [`ChmError`]，不得 panic。

pub mod container;
pub mod encoding;
pub mod error;
pub mod meta;
pub mod sitemap;
pub mod source;

mod chm;

pub use chm::Chm;
pub use container::{Container, ContainerRead, Entry, Limits, Section};
pub use error::{ChmError, Result};
pub use source::{BytesSource, FileSource, RandomAccess};
