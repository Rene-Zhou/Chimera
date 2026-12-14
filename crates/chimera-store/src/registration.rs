//! 先取得全库版本，确定内容身份后只核对相关的 ID 和规范路径。
//! 版本只在提交登记的写事务内推进，哈希、解析和文件系统访问均在事务之外。

use std::path::Path;

use rusqlite::{Connection, Transaction, params};
use sha2::{Digest, Sha256};

use super::{
    Book, BookId, BookLocation, BookRegistration, Result, Store, StoreError, database_error,
    encode_path,
};

/// 在当前书库排队或读取文件之前取得的版本，只能用于同一数据库。
#[derive(Clone, Copy, Debug, Default)]
pub struct LibraryRevision(i64);

/// 登记来源。只有主动添加和主动按路径打开能重新加入隐藏书或替换路径所有者。
#[derive(Clone, Copy)]
pub enum RegistrationKind<'a> {
    /// 主动添加或重定位。
    Add,
    /// 主动按路径打开。参数为已核实与本次规范路径等价的原路径（若有）。
    Open(Option<&'a Path>),
    /// 按 ID 或跨书打开。参数为已在事务外确认等价的原路径，首次打开传 None。
    Follow(Option<&'a Path>),
}

fn path_hash(path: &Path) -> [u8; 32] {
    Sha256::digest(encode_path(path)).into()
}

impl LibraryRevision {
    pub(super) fn current(self, connection: &Connection, book: &Book) -> Result<bool> {
        connection
            .query_row(
                "SELECT NOT EXISTS (
                    SELECT 1 FROM library_changes
                    WHERE revision > ?1 AND (book_id = ?2 OR path_hash = ?3)
                      AND NOT (shared_open = 1 AND book_id = ?2 AND path_hash = ?3)
                 )",
                params![self.0, book.id.as_str(), path_hash(&book.path)],
                |row| row.get(0),
            )
            .map_err(database_error)
    }
}

pub(super) fn record_change(
    tx: &Transaction<'_>,
    id: &BookId,
    path: &Path,
    shared_open: bool,
) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO library_changes (book_id, path_hash, shared_open)
         VALUES (?1, ?2, ?3)",
        params![id.as_str(), path_hash(path), shared_open],
    )
    .map_err(database_error)?;
    Ok(())
}

impl Store {
    /// 捕获写库的当前版本。只读连接不发起登记，也不要求旧库包含版本表。
    pub fn library_revision(&self) -> Result<LibraryRevision> {
        if self.read_only {
            return Err(StoreError::ReadOnly);
        }
        self.read(|connection| {
            connection
                .query_row(
                    "SELECT COALESCE(MAX(revision), 0) FROM library_changes",
                    [],
                    |row| Ok(LibraryRevision(row.get(0)?)),
                )
                .map_err(database_error)
        })
    }

    /// 创建临时会话前的快速预检。写入时仍须调用 `register_book_since` 复核。
    pub fn registration_current(&self, revision: LibraryRevision, book: &Book) -> Result<bool> {
        self.read(|connection| revision.current(connection, book))
    }

    /// 在同一写事务内复核归属、登记、排队并保存预先换算的 v1 目录（若有）。
    /// 过期或与现有身份冲突时返回 None，已有的 v2 目录始终优先。
    pub fn register_book_since(
        &self,
        revision: LibraryRevision,
        book: &Book,
        kind: RegistrationKind<'_>,
        expanded: Option<&[u32]>,
    ) -> Result<Option<BookRegistration>> {
        self.write(|tx| {
            if !revision.current(tx, book)? {
                return Ok(None);
            }
            let Some(registration) = Self::register_checked(tx, book, kind)? else {
                return Ok(None);
            };
            if let Some(expanded) = expanded {
                Self::insert_v1_toc(tx, &book.id, expanded)?;
            }
            Ok(Some(registration))
        })
    }

    pub(super) fn register_checked(
        tx: &Transaction<'_>,
        book: &Book,
        kind: RegistrationKind<'_>,
    ) -> Result<Option<BookRegistration>> {
        let location = Self::location(tx, &book.id)?;
        // 已核实的旧别名收敛到规范路径，也属于同书同路径的并行打开。
        let compatible = match kind {
            RegistrationKind::Add => false,
            RegistrationKind::Follow(verified) | RegistrationKind::Open(verified) => {
                match &location {
                    BookLocation::Unregistered => verified.is_none(),
                    BookLocation::Hidden => false,
                    BookLocation::Visible(path) => {
                        *path == book.path || Some(path.as_path()) == verified
                    }
                }
            }
        };
        if matches!(kind, RegistrationKind::Follow(_)) {
            let occupied: bool = tx
                .query_row(
                    "SELECT EXISTS (
                        SELECT 1 FROM books WHERE path = ?1 AND id <> ?2 AND in_library = 1
                    )",
                    params![encode_path(&book.path), book.id.as_str()],
                    |row| row.get(0),
                )
                .map_err(database_error)?;
            if !compatible || occupied {
                return Ok(None);
            }
        }
        Self::register_at(tx, book, &location, compatible).map(Some)
    }

    pub(super) fn register_at(
        tx: &Transaction<'_>,
        book: &Book,
        location: &BookLocation,
        compatible: bool,
    ) -> Result<BookRegistration> {
        let registration = Self::register(tx, book)?;
        let shared = compatible && registration.replaced.is_empty();
        if !shared {
            record_departure(tx, location, book)?;
        }
        for replaced in &registration.replaced {
            record_change(tx, replaced, &book.path, false)?;
        }
        record_change(tx, &book.id, &book.path, shared)?;
        Ok(registration)
    }
}

// 即使迁走后旧路径已空，先前在该路径开始、随后才发现另一个 ID 的请求仍已过期。
pub(super) fn record_departure(
    tx: &Transaction<'_>,
    location: &BookLocation,
    book: &Book,
) -> Result<()> {
    if let BookLocation::Visible(old) = location
        && *old != book.path
    {
        record_change(tx, &book.id, old, false)?;
    }
    Ok(())
}
