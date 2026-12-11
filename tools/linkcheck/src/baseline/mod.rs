//! 临时实现，WP1.7 将替换为 `chimera_content::path` 与 `chimera_chm::sitemap`。
//! 基线专用的路径、文本目录和容器元数据适配层。

mod path;
mod sitemap;
mod system;

pub(crate) use path::{
    LinkTarget, PathIndex, decode_other_book_path, decode_path_bytes, resolve_link,
};
pub(crate) use sitemap::locals;
pub(crate) use system::{System, read_system};
