//! 本地状态存储（SQLite）：书库、书签、阅读位置、目录展开状态、设置、最近打开；v1 数据导入。
//! 见 `docs/ARCHITECTURE.md` §5。
//!
//! **实现归属：WP1.5**（书库扩展在 WP3.1，会话在 WP5.x）。实现使用 rusqlite（bundled），
//! 迁移脚本按版本号顺序执行且可重复执行。CLI 以只读方式打开（[`Store::open_read_only`]），避免与 App 冲突。

use std::path::{Path, PathBuf};

use chimera_locator::{BookId, Locator};
use serde::{Deserialize, Serialize};

/// 书库中的一本书。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Book {
    /// 内容哈希。
    pub id: BookId,
    /// 最近一次已知的文件路径。
    pub path: PathBuf,
    /// 书名（`#SYSTEM` 标题，缺失时为文件名）。
    pub title: String,
    /// 文件大小（字节），与 `mtime` 一起作为 BookId 缓存的校验键。
    pub size: u64,
    /// 文件修改时间（Unix 秒）。
    pub mtime: i64,
    /// 加入书库的时间（Unix 秒）。
    pub added_at: i64,
    /// 最近打开时间（Unix 秒）；从未打开为 `None`。
    pub last_opened_at: Option<i64>,
}

/// 书签。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    /// 书签 ID（自增）。
    pub id: i64,
    /// 位置。
    pub locator: Locator,
    /// 标题。
    pub title: String,
    /// 创建时间（Unix 秒）。
    pub created_at: i64,
}

/// v1 数据导入的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct V1ImportReport {
    /// 导入的书（能定位到文件的）。
    pub books: usize,
    /// 导入的书签。
    pub bookmarks: usize,
    /// 导入的阅读位置（页级）。
    pub positions: usize,
    /// 是否导入了设置。
    pub settings: bool,
    /// 无法导入的项及原因（例如书文件已不存在）。
    pub skipped: Vec<String>,
}

/// 存储相关错误。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// I/O 错误。
    #[error("I/O 错误: {0}")]
    Io(#[from] std::io::Error),
    /// 数据库错误（实现中由 rusqlite 错误转换而来，这里以字符串承载以免契约依赖 rusqlite）。
    #[error("数据库错误: {0}")]
    Database(String),
    /// 数据格式错误（JSON 等）。
    #[error("数据格式错误: {0}")]
    Format(String),
    /// 只读模式下尝试写入。
    #[error("存储以只读方式打开")]
    ReadOnly,
}

/// 存储结果类型。
pub type Result<T> = std::result::Result<T, StoreError>;

/// 本地状态存储。
///
/// 必须是 `Send + Sync`（Tauri 会在多个命令间共享同一个实例）：实现中用 `Mutex<rusqlite::Connection>`，
/// 每个写方法在持锁期间完成一个事务。
#[derive(Debug)]
pub struct Store {
    // WP1.5：Mutex<rusqlite::Connection> 等。
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Store>();
};

impl Store {
    /// 以读写方式打开（不存在则创建），并执行迁移。
    pub fn open(db_path: &Path) -> Result<Self> {
        let _ = db_path;
        todo!("WP1.5")
    }

    /// 以只读方式打开（CLI 使用）。不执行迁移；数据库不存在时返回空存储。
    pub fn open_read_only(db_path: &Path) -> Result<Self> {
        let _ = db_path;
        todo!("WP1.5")
    }

    /// 新增或更新书（按 `id` 去重；路径变化时更新路径）。
    pub fn upsert_book(&self, book: &Book) -> Result<()> {
        let _ = book;
        todo!("WP1.5")
    }

    /// 按 `(路径, 大小, 修改时间)` 查找已缓存的 BookId，避免重复哈希。
    pub fn cached_book_id(&self, path: &Path, size: u64, mtime: i64) -> Result<Option<BookId>> {
        let _ = (path, size, mtime);
        todo!("WP1.5")
    }

    /// 全部书，按最近打开时间倒序。
    pub fn books(&self) -> Result<Vec<Book>> {
        todo!("WP1.5")
    }

    /// 某本书的书签，按创建时间排序。
    pub fn bookmarks(&self, book: &BookId) -> Result<Vec<Bookmark>> {
        let _ = book;
        todo!("WP1.5")
    }

    /// 添加书签，返回 ID。
    pub fn add_bookmark(&self, locator: &Locator, title: &str) -> Result<i64> {
        let _ = (locator, title);
        todo!("WP1.5")
    }

    /// 删除书签。
    pub fn remove_bookmark(&self, id: i64) -> Result<()> {
        let _ = id;
        todo!("WP1.5")
    }

    /// 读取一本书的阅读位置。
    pub fn position(&self, book: &BookId) -> Result<Option<Locator>> {
        let _ = book;
        todo!("WP1.5")
    }

    /// 保存一本书的阅读位置（调用方负责节流）。
    pub fn set_position(&self, locator: &Locator) -> Result<()> {
        let _ = locator;
        todo!("WP1.5")
    }

    /// 一本书的目录展开状态：已展开节点的序号（目录按先序遍历展开后的位置）。
    /// 同一 BookId 的目录内容固定，因此序号稳定。
    pub fn toc_expansion(&self, book: &BookId) -> Result<Vec<u32>> {
        let _ = book;
        todo!("WP1.5")
    }

    /// 保存目录展开状态（整体替换）。
    pub fn set_toc_expansion(&self, book: &BookId, expanded: &[u32]) -> Result<()> {
        let _ = (book, expanded);
        todo!("WP1.5")
    }

    /// 读取设置（JSON 对象；未设置时为空对象）。未知键必须原样保留。
    pub fn settings(&self) -> Result<serde_json::Value> {
        todo!("WP1.5")
    }

    /// 合并写入设置（浅合并顶层键）。
    pub fn merge_settings(&self, patch: &serde_json::Value) -> Result<()> {
        let _ = patch;
        todo!("WP1.5")
    }

    /// 从 v1 状态目录（通常为 `~/Library/Application Support/Chimera/`）导入。可重复执行，不会产生重复数据。
    /// `hash_book` 用于计算书文件的 BookId（由调用方提供流式哈希实现）。
    pub fn import_v1(
        &self,
        v1_dir: &Path,
        hash_book: &dyn Fn(&Path) -> std::io::Result<BookId>,
    ) -> Result<V1ImportReport> {
        let _ = (v1_dir, hash_book);
        todo!("WP1.5")
    }
}
