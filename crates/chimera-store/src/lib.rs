//! 本地状态存储（SQLite）：书库、书签、阅读位置、目录展开状态、设置、最近打开；v1 数据导入。
//! 见 `docs/ARCHITECTURE.md` §5。
//!
//! **实现归属：WP1.5**（书库扩展在 WP3.1，会话在 WP5.x）。实现使用 rusqlite（bundled），
//! 迁移脚本按版本号顺序执行且可重复执行。CLI 以只读方式打开（[`Store::open_read_only`]），避免与 App 冲突。

pub mod agent;
mod registration;
mod v1;

pub use registration::{LibraryRevision, RegistrationKind};
use registration::{Update, record_departure, resolve_path};

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt::Display;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use chimera_locator::{BookId, Locator};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Params, Row, Transaction, TransactionBehavior, params,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("migrations/001_initial.sql")),
    (2, include_str!("migrations/002_v1_import.sql")),
    (3, include_str!("migrations/003_library_visibility.sql")),
    (4, include_str!("migrations/004_visible_recents.sql")),
    (5, include_str!("migrations/005_bookmark_notes.sql")),
    (6, include_str!("migrations/006_bookmark_query.sql")),
    (7, include_str!("migrations/007_index_cleanup.sql")),
    (8, include_str!("migrations/008_library_changes.sql")),
    (9, include_str!("migrations/009_agent.sql")),
    (10, include_str!("migrations/010_agent_models.sql")),
];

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

/// 一次书库登记的提交结果。
#[derive(Debug, Clone, PartialEq)]
pub struct BookRegistration {
    /// 实际保存的书，含保留的原加入和最近打开时间。
    pub book: Book,
    /// 此次因同路径替换而隐藏的全部书。
    pub replaced: BTreeSet<BookId>,
}

/// 按内容 ID 查询到的书库状态，与索引清理进度无关。
#[derive(Debug, Default, PartialEq, Eq)]
pub enum BookLocation {
    /// 从未登记过，可以首次按 ID 打开。
    #[default]
    Unregistered,
    /// 已移出或被同路径的新书替代，需要用户主动重新添加。
    Hidden,
    /// 仍在书库中，路径可能是旧版导入时保存的非规范路径。
    Visible(PathBuf),
}

/// 书签。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    /// 书签 ID（自增）。
    pub id: i64,
    /// 位置。
    pub locator: Locator,
    /// 文档查询串（不含问号），与条目路径分开保存。空串表示显式的空查询。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// 标题。
    pub title: String,
    /// 用户添加的备注。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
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
    connection: Option<Arc<Mutex<Connection>>>,
    history_cleanup: Arc<agent::HistoryCleanup>,
    read_only: bool,
}

const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Store>();
};

impl Store {
    /// 以读写方式打开（不存在则创建），执行迁移并核验旧登记中的重复归属。
    pub fn open(db_path: &Path) -> Result<Self> {
        let mut connection = Connection::open(db_path).map_err(database_error)?;
        // 先拒绝更新版本的数据库，再改动日志模式等持久化设置。
        check_supported_version(&connection)?;
        connection
            .pragma_update(None, "foreign_keys", true)
            .map_err(database_error)?;
        let mode: String = connection
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(database_error)?;
        if mode != "wal" && mode != "memory" {
            return Err(StoreError::Database(format!("无法开启 WAL：{mode}")));
        }
        migrate(&mut connection)?;
        let store = Self {
            connection: Some(Mutex::new(connection).into()),
            history_cleanup: Default::default(),
            read_only: false,
        };
        store.read_library(|_| Ok(()))?;
        Ok(store)
    }

    /// 以只读方式打开（CLI 使用）。不执行迁移；数据库不存在时返回空存储。
    pub fn open_read_only(db_path: &Path) -> Result<Self> {
        let connection = match db_path.metadata() {
            Ok(_) => {
                let connection =
                    Connection::open_with_flags(db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                        .map_err(database_error)?;
                // 版本 0 表示从未迁移过（没有业务表），按空存储处理；更新的版本拒绝读取。
                if check_supported_version(&connection)? == 0 {
                    None
                } else {
                    connection
                        .pragma_update(None, "foreign_keys", true)
                        .map_err(database_error)?;
                    Some(Mutex::new(connection).into())
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
            Err(err) => return Err(err.into()),
        };
        Ok(Self {
            connection,
            history_cleanup: Default::default(),
            read_only: true,
        })
    }

    /// 按 ID 更新全部元数据。同一规范路径只保留当前书，其他书隐藏并排队清理。
    pub fn upsert_book(&self, book: &Book) -> Result<()> {
        self.register_direct(book, Update::Upsert).map(|_| ())
    }

    /// 按内容 ID 登记书的规范路径，原子隐藏同路径旧书并排队清理其索引。
    /// 重新加入时恢复历史时间；仅打开书时传入新的最近打开时间。
    /// 若操作包含排队或哈希，请先取 [`Self::library_revision`]，再用 [`Self::register_book_since`]。
    pub fn register_book(&self, book: &Book) -> Result<BookRegistration> {
        self.register_direct(book, Update::Register)
    }

    fn register_direct(&self, book: &Book, update: Update) -> Result<BookRegistration> {
        if self.read_only {
            return Err(StoreError::ReadOnly);
        }
        let (path, resolved) = resolve_path(&book.path);
        let book = Book {
            path,
            ..book.clone()
        };
        self.write_library(|tx| {
            let location = Self::location(tx, &book.id)?;
            let registration = Self::register_at(tx, &book, &location, update)?;
            if !resolved {
                Self::forget_canonical(tx, &book.id)?;
            }
            Ok(registration)
        })
    }

    /// 按内容 ID 区分未登记、隐藏和可见的书。旧版只读库中的书默认可见。
    pub fn book_location(&self, id: &BookId) -> Result<BookLocation> {
        self.read_library(|connection| Self::location(connection, id))
    }

    fn location(connection: &Connection, id: &BookId) -> Result<BookLocation> {
        let sql = if check_supported_version(connection)? >= 3 {
            "SELECT in_library, path FROM books WHERE id = ?1"
        } else {
            "SELECT 1, path FROM books WHERE id = ?1"
        };
        let row: Option<(bool, Vec<u8>)> = connection
            .query_row(sql, [id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
            .map_err(database_error)?;
        Ok(match row {
            None => BookLocation::Unregistered,
            Some((false, _)) => BookLocation::Hidden,
            Some((true, path)) => BookLocation::Visible(decode_path(path)?.into()),
        })
    }

    /// 按身份打开时，在登记事务中复核可见性、当前路径和目标路径归属。
    /// 调用方须先核实文件的内容 ID 和规范路径，以便确认同址重复登记中的真实所有者。
    /// `verified_path` 是调用方已确认与规范路径等价的原库路径，首次打开传 `None`。
    /// 接受并发标签已登记的同一规范路径。冲突返回 `None`，不改变书库和清理队列。
    /// 如需检测两次调用之间的移出再加入，请使用 [`Self::register_book_since`]。
    pub fn register_book_if_current(
        &self,
        book: &Book,
        verified_path: Option<&Path>,
    ) -> Result<Option<BookRegistration>> {
        self.try_write_library(|tx| {
            Self::register_checked(tx, book, RegistrationKind::Follow(verified_path))
        })
    }

    fn register(
        tx: &Transaction<'_>,
        book: &Book,
        overwrite_times: bool,
    ) -> Result<BookRegistration> {
        let replaced = query_ids(
            tx,
            "UPDATE books SET in_library = 0, cleanup_pending = 1
             WHERE path = ?1 AND id <> ?2 AND in_library = 1 RETURNING id",
            params![encode_path(&book.path), book.id.as_str()],
        )?;
        let mut statement = tx
            .prepare(
                "INSERT INTO books (id, path, title, size, mtime, added_at, last_opened_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (id) DO UPDATE SET path = excluded.path, title = excluded.title,
                     size = excluded.size, mtime = excluded.mtime, in_library = 1, cleanup_pending = 0,
                     added_at = CASE WHEN ?8 THEN excluded.added_at ELSE books.added_at END,
                     last_opened_at = CASE WHEN ?8 THEN excluded.last_opened_at
                                          ELSE COALESCE(excluded.last_opened_at, books.last_opened_at) END
                 RETURNING id, path, title, size, mtime, added_at, last_opened_at",
            )
            .map_err(database_error)?;
        let mut rows = statement
            .query(book_params(book, overwrite_times))
            .map_err(database_error)?;
        let row = rows
            .next()
            .map_err(database_error)?
            .ok_or_else(|| format_error("登记未返回书籍"))?;
        Ok(BookRegistration {
            book: read_book(row)?,
            replaced,
        })
    }

    /// 从书库隐藏该书，保留书签、阅读位置和目录展开状态。再次登记即恢复显示。
    pub fn remove_from_library(&self, book: &BookId) -> Result<()> {
        self.write_library(|tx| {
            // 即使刚被自动隐藏，用户的移出意图也优先于后续的旧数据导入。
            if tx.execute("DELETE FROM library_displaced WHERE book_id = ?1", [book.as_str()])
                .map_err(database_error)? != 0 {
                registration::record_id_change(tx, book)?;
            }
            let path: Option<Vec<u8>> = tx.query_row(
                "UPDATE books SET in_library = 0, cleanup_pending = 1 WHERE id = ?1 AND in_library = 1 RETURNING path",
                [book.as_str()],
                |row| row.get(0),
            ).optional().map_err(database_error)?;
            if let Some(path) = path {
                record_departure(tx, book, Path::new(&decode_path(path)?))?;
            }
            Ok(())
        })
    }

    /// 返回仍然隐藏且有未完成索引清理请求的书。旧版只读数据库没有此队列。
    pub fn pending_index_cleanup(&self) -> Result<BTreeSet<BookId>> {
        self.read_library(|connection| {
            if check_supported_version(connection)? < 7 {
                return Ok(BTreeSet::new());
            }
            query_ids(
                connection,
                "SELECT id FROM books WHERE in_library = 0 AND cleanup_pending = 1",
                [],
            )
        })
    }

    /// 确认已清理某本隐藏书的索引。调用方须将复核、清理和确认与该书的重新登记串行化。
    pub fn finish_index_cleanup(&self, book: &BookId) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE books SET cleanup_pending = 0 WHERE id = ?1 AND in_library = 0",
                [book.as_str()],
            )
            .map_err(database_error)?;
            Ok(())
        })
    }

    /// 按 `(路径, 大小, 修改时间)` 查找候选 BookId。等长替换可保留时间，身份校验须读取内容。
    pub fn cached_book_id(&self, path: &Path, size: u64, mtime: i64) -> Result<Option<BookId>> {
        self.read(|connection| {
            // 同一 (路径, 大小, 修改时间) 对应多个不同 BookId 时（例如同路径的文件被等大小的
            // 另一本书替换且修改时间相同），缓存有歧义，返回 None 让调用方重新哈希。
            let mut statement = connection
                .prepare(
                    "SELECT DISTINCT id FROM books WHERE path = ?1 AND size = ?2 AND mtime = ?3
                 LIMIT 2",
                )
                .map_err(database_error)?;
            let ids = statement
                .query_map(
                    params![encode_path(path), size.to_be_bytes(), mtime],
                    |row| row.get::<_, String>(0),
                )
                .map_err(database_error)?
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(database_error)?;
            match ids.as_slice() {
                [id] => id.parse().map(Some).map_err(format_error),
                _ => Ok(None),
            }
        })
    }

    /// 书库中可见的书，按最近打开时间倒序。
    pub fn books(&self) -> Result<Vec<Book>> {
        self.read_library(|connection| {
            let visible = if check_supported_version(connection)? >= 3 {
                "WHERE in_library = 1"
            } else {
                ""
            };
            let mut statement = connection
                .prepare(&format!(
                    "SELECT id, path, title, size, mtime, added_at, last_opened_at FROM books
                     {visible} ORDER BY last_opened_at DESC, added_at DESC, id",
                ))
                .map_err(database_error)?;
            let mut rows = statement.query([]).map_err(database_error)?;
            let mut books = Vec::new();
            while let Some(row) = rows.next().map_err(database_error)? {
                books.push(read_book(row)?);
            }
            Ok(books)
        })
    }

    /// 某本书的书签，按创建时间排序。
    pub fn bookmarks(&self, book: &BookId) -> Result<Vec<Bookmark>> {
        self.read(|connection| {
            let version = check_supported_version(connection)?;
            let note = if version >= 5 { "note" } else { "NULL" };
            let query = if version >= 6 {
                "document_query"
            } else {
                "NULL"
            };
            let mut statement = connection
                .prepare(&format!(
                    "SELECT id, locator, title, created_at, {note}, {query} FROM bookmarks
                 WHERE book_id = ?1 ORDER BY created_at, id"
                ))
                .map_err(database_error)?;
            let mut rows = statement.query([book.as_str()]).map_err(database_error)?;
            let mut bookmarks = Vec::new();
            while let Some(row) = rows.next().map_err(database_error)? {
                let locator: String = row.get(1).map_err(database_error)?;
                bookmarks.push(Bookmark {
                    id: row.get(0).map_err(database_error)?,
                    locator: decode_locator(&locator, book)?,
                    title: row.get(2).map_err(database_error)?,
                    created_at: row.get(3).map_err(database_error)?,
                    note: row.get(4).map_err(database_error)?,
                    query: row.get(5).map_err(database_error)?,
                });
            }
            Ok(bookmarks)
        })
    }

    /// 添加书签，返回 ID。
    pub fn add_bookmark(&self, locator: &Locator, title: &str) -> Result<i64> {
        self.add_bookmark_with_note(locator, title, None)
    }

    /// 添加带有可选备注的书签，返回 ID。
    pub fn add_bookmark_with_note(
        &self,
        locator: &Locator,
        title: &str,
        note: Option<&str>,
    ) -> Result<i64> {
        self.add_bookmark_target(locator, title, note, None)
    }

    /// 在同一事务中保存书签、可选备注和不含会话地址的文档查询串。
    pub fn add_bookmark_target(
        &self,
        locator: &Locator,
        title: &str,
        note: Option<&str>,
        query: Option<&str>,
    ) -> Result<i64> {
        self.write(|tx| {
            let json = encode_locator(locator)?;
            insert_bookmark(
                tx,
                &locator.book,
                &json,
                title,
                note,
                query,
                unix_seconds(SystemTime::now()),
            )
        })
    }

    /// 原子更新标题和备注。省略字段时保留原值，`Some(None)` 清空备注。返回书签是否存在。
    pub fn update_bookmark(
        &self,
        id: i64,
        title: Option<&str>,
        note: Option<Option<&str>>,
    ) -> Result<bool> {
        self.write(|tx| {
            let changed = tx
                .execute(
                    "UPDATE bookmarks SET title = COALESCE(?2, title),
                 note = CASE WHEN ?3 THEN ?4 ELSE note END WHERE id = ?1",
                    params![id, title, note.is_some(), note.flatten()],
                )
                .map_err(database_error)?;
            Ok(changed != 0)
        })
    }

    /// 删除书签。
    pub fn remove_bookmark(&self, id: i64) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM bookmarks WHERE id = ?1", [id])
                .map_err(database_error)?;
            Ok(())
        })
    }

    /// 读取一本书的阅读位置。
    pub fn position(&self, book: &BookId) -> Result<Option<Locator>> {
        self.read(|connection| {
            let json: Option<String> = read_json_text(
                connection,
                "SELECT locator FROM positions WHERE book_id = ?1",
                [book.as_str()],
            )?;
            json.map(|json| decode_locator(&json, book)).transpose()
        })
    }

    /// 保存一本书的阅读位置（调用方负责节流）。
    pub fn set_position(&self, locator: &Locator) -> Result<()> {
        self.write(|tx| Self::write_position(tx, locator))
    }

    /// 预载会话首次阅读时，在同一写事务内保存位置并更新最近打开时间。
    /// 使用预载前取得的版本和已核实的规范路径。归属已变化或不可见时返回 false，
    /// 不重新登记书籍。调用方负责校验会话，并在提交成功后消费首次阅读标记。
    pub fn set_first_read_position(
        &self,
        revision: LibraryRevision,
        path: &Path,
        locator: &Locator,
    ) -> Result<bool> {
        self.write(|tx| {
            if !revision.current_at(tx, &locator.book, path)? {
                return Ok(false);
            }
            let changed = tx.execute(
                "UPDATE books SET last_opened_at = ?1 WHERE id = ?2 AND path = ?3 AND in_library = 1",
                params![unix_seconds(SystemTime::now()), locator.book.as_str(), encode_path(path)],
            ).map_err(database_error)?;
            if changed == 0 {
                return Ok(false);
            }
            Self::write_position(tx, locator)?;
            Ok(true)
        })
    }

    fn write_position(tx: &Transaction<'_>, locator: &Locator) -> Result<()> {
        let json = encode_locator(locator)?;
        tx.execute(
            "INSERT INTO positions (book_id, locator) VALUES (?1, ?2)
             ON CONFLICT (book_id) DO UPDATE SET locator = excluded.locator",
            params![locator.book.as_str(), json],
        )
        .map_err(database_error)?;
        Ok(())
    }

    /// 一本书的目录展开状态：已展开节点的序号（目录按先序遍历展开后的位置）。
    /// 同一 BookId 的目录内容固定，因此序号稳定。
    pub fn toc_expansion(&self, book: &BookId) -> Result<Vec<u32>> {
        self.read(|connection| {
            Ok(read_json(
                connection,
                "SELECT expanded FROM toc_expansion WHERE book_id = ?1",
                [book.as_str()],
            )?
            .unwrap_or_default())
        })
    }

    /// 首次打开导入的书时，将 v1 目录索引路径换算为先序序号。
    /// 仅在缺少 v2 状态时调用转换函数，期间不持有数据库锁。返回 None 表示稍后重试。
    pub fn migrate_v1_toc(
        &self,
        book: &BookId,
        convert: impl FnOnce(&[String]) -> Option<Vec<u32>>,
    ) -> Result<()> {
        if let Some(expanded) = self.prepare_v1_toc(book, convert)? {
            self.write(|tx| Self::insert_v1_toc(tx, book, &expanded))?;
        }
        Ok(())
    }

    /// 独立于写事务加载和换算旧节点，交给 `register_book_since` 随登记一起保存。
    pub fn prepare_v1_toc(
        &self,
        book: &BookId,
        convert: impl FnOnce(&[String]) -> Option<Vec<u32>>,
    ) -> Result<Option<Vec<u32>>> {
        let paths: Option<Vec<String>> = self.read(|connection| {
            read_json(
                connection,
                "SELECT node_ids FROM v1_toc_expansion WHERE book_id = ?1
                 AND NOT EXISTS (SELECT 1 FROM toc_expansion WHERE book_id = ?1)",
                [book.as_str()],
            )
        })?;
        Ok(paths.as_deref().and_then(convert))
    }

    fn insert_v1_toc(tx: &Transaction<'_>, book: &BookId, expanded: &[u32]) -> Result<()> {
        // 转换期间，其他标签可能已经保存了用户的新选择。
        tx.execute(
            "INSERT INTO toc_expansion (book_id, expanded) VALUES (?1, ?2)
             ON CONFLICT (book_id) DO NOTHING",
            params![
                book.as_str(),
                serde_json::to_string(expanded).map_err(format_error)?
            ],
        )
        .map_err(database_error)?;
        Ok(())
    }

    /// 保存目录展开状态（整体替换）。
    pub fn set_toc_expansion(&self, book: &BookId, expanded: &[u32]) -> Result<()> {
        let json = serde_json::to_string(expanded).map_err(format_error)?;
        self.write(|tx| {
            tx.execute(
                "INSERT INTO toc_expansion (book_id, expanded) VALUES (?1, ?2)
                 ON CONFLICT (book_id) DO UPDATE SET expanded = excluded.expanded",
                params![book.as_str(), json],
            )
            .map_err(database_error)?;
            Ok(())
        })
    }

    /// 读取设置（JSON 对象；未设置时为空对象）。未知键必须原样保留。
    pub fn settings(&self) -> Result<serde_json::Value> {
        Ok(Value::Object(self.read(read_settings)?))
    }

    /// 合并写入设置（浅合并顶层键）。
    pub fn merge_settings(&self, patch: &serde_json::Value) -> Result<()> {
        self.write(|tx| {
            let patch = patch
                .as_object()
                .ok_or_else(|| format_error("设置必须是 JSON 对象"))?;
            let mut settings = read_settings(tx)?;
            settings.extend(
                patch
                    .iter()
                    .map(|(key, value)| (key.clone(), value.clone())),
            );
            write_settings(tx, &settings)
        })
    }

    /// 从 v1 状态目录（通常为 `~/Library/Application Support/Chimera/`）导入。可重复执行，不会产生重复数据。
    /// `hash_book` 用于计算书文件的 BookId（由调用方提供流式哈希实现）。
    pub fn import_v1(
        &self,
        v1_dir: &Path,
        hash_book: &dyn Fn(&Path) -> std::io::Result<BookId>,
    ) -> Result<V1ImportReport> {
        self.import_v1_since(self.library_revision()?, v1_dir, hash_book)
    }

    /// 在宿主排队前捕获版本。读取文件与哈希不持锁，提交时逐书跳过已变更的归属。
    pub fn import_v1_since(
        &self,
        revision: LibraryRevision,
        v1_dir: &Path,
        hash_book: &dyn Fn(&Path) -> std::io::Result<BookId>,
    ) -> Result<V1ImportReport> {
        self.import_v1_with_revocations(revision, v1_dir, hash_book)
            .map(|(report, _)| report)
    }

    /// 按捕获的版本导入，同时返回此事务中被隐藏或迁址的书，以便宿主撤销活动请求。
    pub fn import_v1_with_revocations(
        &self,
        revision: LibraryRevision,
        v1_dir: &Path,
        hash_book: &dyn Fn(&Path) -> std::io::Result<BookId>,
    ) -> Result<(V1ImportReport, BTreeSet<BookId>)> {
        if self.read_only {
            return Err(StoreError::ReadOnly);
        }
        let import = v1::Import::load(v1_dir, hash_book);
        self.write_library(|tx| import.save(tx, revision))
    }

    fn lock(connection: &Mutex<Connection>) -> Result<MutexGuard<'_, Connection>> {
        connection
            .lock()
            .map_err(|_| StoreError::Database("数据库连接锁已失效".into()))
    }

    fn read<T: Default>(&self, query: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        match &self.connection {
            Some(connection) => query(&*Self::lock(connection)?),
            None => Ok(T::default()),
        }
    }

    fn writer(&self) -> Result<MutexGuard<'_, Connection>> {
        let connection = self
            .connection
            .as_ref()
            .filter(|_| !self.read_only)
            .ok_or(StoreError::ReadOnly)?;
        Self::lock(connection)
    }

    fn write<T>(&self, write: impl FnOnce(&Transaction<'_>) -> Result<T>) -> Result<T> {
        let mut connection = self.writer()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(database_error)?;
        let result = write(&tx)?;
        tx.commit().map_err(database_error)?;
        Ok(result)
    }
}

fn database_error(error: rusqlite::Error) -> StoreError {
    StoreError::Database(error.to_string())
}

/// 读取 `user_version`，高于本版本支持的最新迁移时返回错误。
fn check_supported_version(connection: &Connection) -> Result<u32> {
    let version: u32 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(database_error)?;
    if MIGRATIONS
        .last()
        .is_some_and(|&(latest, _)| version > latest)
    {
        return Err(StoreError::Database(format!(
            "不支持的数据库版本：{version}"
        )));
    }
    Ok(version)
}

fn migrate(connection: &mut Connection) -> Result<()> {
    // 在取得写锁后读取版本，以便多个进程同时打开时只迁移一次。
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(database_error)?;
    let version: u32 = tx
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(database_error)?;
    if MIGRATIONS
        .last()
        .is_some_and(|&(latest, _)| version > latest)
    {
        return Err(StoreError::Database(format!(
            "不支持的数据库版本：{version}"
        )));
    }
    for &(next, sql) in MIGRATIONS.iter().filter(|&&(next, _)| next > version) {
        tx.execute_batch(sql).map_err(database_error)?;
        tx.pragma_update(None, "user_version", next)
            .map_err(database_error)?;
    }
    // 008 尚未发布。为已试用过早期 008 的库补齐兼容旧连接的触发器，保留原有版本记录。
    if version == 8 {
        tx.execute_batch(include_str!("migrations/008_library_changes.sql"))
            .map_err(database_error)?;
    } else if version >= 9 {
        // 008 的初始化同时安排启动时的路径复核。即使不再重建旧触发器，
        // 也必须发现上次退出以后才可解析、指向同一文件的别名。
        tx.execute("INSERT OR IGNORE INTO library_recheck VALUES (1)", [])
            .map_err(database_error)?;
    }
    tx.commit().map_err(database_error)?;
    Ok(())
}

fn query_ids(connection: &Connection, sql: &str, params: impl Params) -> Result<BTreeSet<BookId>> {
    let mut statement = connection.prepare(sql).map_err(database_error)?;
    let mut rows = statement.query(params).map_err(database_error)?;
    let mut ids = BTreeSet::new();
    while let Some(row) = rows.next().map_err(database_error)? {
        let id: String = row.get(0).map_err(database_error)?;
        ids.insert(id.parse().map_err(format_error)?);
    }
    Ok(ids)
}

fn book_params(book: &Book, overwrite_times: bool) -> impl Params + '_ {
    (
        book.id.as_str(),
        encode_path(&book.path),
        &book.title,
        book.size.to_be_bytes(),
        book.mtime,
        book.added_at,
        book.last_opened_at,
        overwrite_times,
    )
}

fn read_book(row: &Row<'_>) -> Result<Book> {
    let id: String = row.get(0).map_err(database_error)?;
    Ok(Book {
        id: id.parse().map_err(format_error)?,
        path: decode_path(row.get(1).map_err(database_error)?)?.into(),
        title: row.get(2).map_err(database_error)?,
        size: u64::from_be_bytes(row.get(3).map_err(database_error)?),
        mtime: row.get(4).map_err(database_error)?,
        added_at: row.get(5).map_err(database_error)?,
        last_opened_at: row.get(6).map_err(database_error)?,
    })
}

// 保存原生路径，避免无法表示为 UTF-8 的文件名在缓存中发生碰撞。
#[cfg(unix)]
fn encode_path(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
fn decode_path(bytes: Vec<u8>) -> Result<OsString> {
    use std::os::unix::ffi::OsStringExt;
    Ok(OsString::from_vec(bytes))
}

#[cfg(windows)]
fn encode_path(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
fn decode_path(bytes: Vec<u8>) -> Result<OsString> {
    use std::os::windows::ffi::OsStringExt;
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return Err(format_error("路径含不完整的 UTF-16 单元"));
    }
    let units: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    Ok(OsString::from_wide(&units))
}

fn encode_locator(locator: &Locator) -> Result<String> {
    locator.validate().map_err(format_error)?;
    serde_json::to_string(locator).map_err(format_error)
}

fn insert_bookmark(
    tx: &Transaction<'_>,
    book: &BookId,
    locator: &str,
    title: &str,
    note: Option<&str>,
    query: Option<&str>,
    created_at: i64,
) -> Result<i64> {
    tx.execute(
        "INSERT INTO bookmarks (book_id, locator, title, note, document_query, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![book.as_str(), locator, title, note, query, created_at],
    )
    .map_err(database_error)?;
    Ok(tx.last_insert_rowid())
}

/// 反序列化并校验 Locator，且要求它属于 `book`（防止存储记录与其 JSON 中的书不一致）。
fn decode_locator(json: &str, book: &BookId) -> Result<Locator> {
    let locator: Locator = serde_json::from_str(json).map_err(format_error)?;
    if &locator.book != book {
        return Err(format_error(format!(
            "Locator 属于书 {}，但记录在书 {} 下",
            locator.book.as_str(),
            book.as_str()
        )));
    }
    Ok(locator)
}

fn read_json_text(
    connection: &Connection,
    sql: &str,
    parameters: impl Params,
) -> Result<Option<String>> {
    connection
        .query_row(sql, parameters, |row| row.get(0))
        .optional()
        .map_err(database_error)
}

fn read_json<T: DeserializeOwned>(
    connection: &Connection,
    sql: &str,
    parameters: impl Params,
) -> Result<Option<T>> {
    let json: Option<String> = connection
        .query_row(sql, parameters, |row| row.get(0))
        .optional()
        .map_err(database_error)?;
    json.map(|json| serde_json::from_str(&json).map_err(format_error))
        .transpose()
}

fn read_settings(connection: &Connection) -> Result<Map<String, Value>> {
    Ok(read_json(connection, "SELECT data FROM settings WHERE id = 1", [])?.unwrap_or_default())
}

fn write_settings(tx: &Transaction<'_>, settings: &Map<String, Value>) -> Result<()> {
    let json = serde_json::to_string(settings).map_err(format_error)?;
    tx.execute(
        "INSERT INTO settings (id, data) VALUES (1, ?1) ON CONFLICT (id) DO UPDATE SET data = excluded.data",
        [json],
    ).map_err(database_error)?;
    Ok(())
}

fn unix_seconds(time: SystemTime) -> i64 {
    let seconds = match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i128::from(duration.as_secs()),
        Err(err) => {
            let duration = err.duration();
            -i128::from(duration.as_secs()) - i128::from(duration.subsec_nanos() != 0)
        }
    };
    seconds.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

fn format_error(error: impl Display) -> StoreError {
    StoreError::Format(error.to_string())
}
