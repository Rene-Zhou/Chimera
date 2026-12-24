//! 先取得全库版本，确定内容身份后核对相关的 ID 和规范路径。
//! 旧连接写入或无法核实旧路径的离开操作会使全库在途请求失效。
//! 版本只在提交登记的写事务内推进，哈希、解析和文件系统访问均在事务之外。

mod repair;

use std::path::{Path, PathBuf};

use rusqlite::{Connection, Transaction, params};
use sha2::{Digest, Sha256};

use super::{
    Book, BookId, BookLocation, BookRegistration, Result, Store, StoreError, database_error,
    decode_path, encode_path, format_error,
};

/// 在当前书库排队或读取文件之前取得的版本，只能用于同一数据库。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

/// 全量 upsert 覆盖时间，正常登记保留历史，兼容打开还允许同位置的其他标签提交。
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Update {
    Upsert,
    Register,
    SharedOpen,
}

fn path_hash(path: &Path) -> [u8; 32] {
    Sha256::digest(encode_path(path)).into()
}

fn latest_revision(connection: &Connection) -> Result<i64> {
    connection
        .query_row(
            "SELECT COALESCE(MAX(revision), 0) FROM library_changes",
            [],
            |row| row.get(0),
        )
        .map_err(database_error)
}

impl LibraryRevision {
    pub(super) fn current(self, connection: &Connection, book: &Book) -> Result<bool> {
        self.current_at(connection, &book.id, &book.path)
    }

    pub(super) fn current_at(
        self,
        connection: &Connection,
        id: &BookId,
        path: &Path,
    ) -> Result<bool> {
        connection
            .query_row(
                "SELECT NOT EXISTS (
                    SELECT 1 FROM library_changes
                    WHERE revision > ?1 AND (book_id = ?2 OR path_hash = ?3 OR book_id = '')
                      AND NOT (shared_open = 1 AND book_id = ?2 AND path_hash = ?3)
                 )",
                params![self.0, id.as_str(), path_hash(path)],
                |row| row.get(0),
            )
            .map_err(database_error)
    }
}

fn record_change(tx: &Transaction<'_>, id: &BookId, path: &Path, shared_open: bool) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO library_changes (book_id, path_hash, shared_open)
         VALUES (?1, ?2, ?3)",
        params![id.as_str(), path_hash(path), shared_open],
    )
    .map_err(database_error)?;
    Ok(())
}

// ID 已经失去原址，不能使原址合法所有者的并行打开失效。空摘要与任何路径都不匹配。
pub(super) fn record_id_change(tx: &Transaction<'_>, id: &BookId) -> Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO library_changes (book_id, path_hash, shared_open)
         VALUES (?1, X'', 0)",
        [id.as_str()],
    )
    .map_err(database_error)?;
    Ok(())
}

// 移出和重定位时文件通常已经不在原处。仍可核实父目录，包含其符号链接和
// “..”。目录也不可访问时保留原路径，不能让一本离线的书阻塞其他登记。
pub(super) fn resolve_path(path: &Path) -> (PathBuf, bool) {
    if let Ok(canonical) = path.canonicalize() {
        return (canonical, true);
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(parent) = parent.canonicalize()
    {
        return (parent.join(name), false);
    }
    (path.to_owned(), false)
}

// 原生路径字节也参与复核，不能用 Path 的组件相等替代 SQLite 的 BLOB 比较。
fn unresolved(connection: &Connection) -> Result<Vec<(String, Vec<u8>)>> {
    connection
        .prepare(
            "SELECT id, path FROM books WHERE in_library = 1 AND NOT EXISTS
             (SELECT 1 FROM library_canonical WHERE book_id = books.id) ORDER BY id",
        )
        .map_err(database_error)?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(database_error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(database_error)
}

fn mark_canonical(tx: &Transaction<'_>, id: &str) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO library_canonical (book_id) VALUES (?1)",
        [id],
    )
    .map_err(database_error)?;
    Ok(())
}

impl Store {
    pub(super) fn forget_canonical(tx: &Transaction<'_>, id: &BookId) -> Result<bool> {
        let removed = tx
            .execute(
                "DELETE FROM library_canonical WHERE book_id = ?1",
                [id.as_str()],
            )
            .map_err(database_error)?;
        Ok(removed != 0)
    }

    pub(super) fn write_library<T>(
        &self,
        write: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        self.try_write_library(|tx| write(tx).map(Some))?
            .ok_or_else(|| format_error("书库写入未返回结果"))
    }

    // 哈希和文件系统解析不占 SQLite 写锁或连接锁。仅旧库、旧连接写入、
    // 尚未找到的路径需要解析。取得写锁后重读整个待核实集合，其他写者可在
    // 解析期间增删或更改任意记录。冲突拒绝时连本次路径归一化也一并回滚。
    pub(super) fn try_write_library<T>(
        &self,
        write: impl FnOnce(&Transaction<'_>) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        if self.read_only {
            return Err(StoreError::ReadOnly);
        }
        loop {
            let snapshot = self.read_library(unresolved)?;
            let paths = snapshot
                .iter()
                .map(|(_, raw)| Ok(resolve_path(Path::new(&decode_path(raw.clone())?))))
                .collect::<Result<Vec<_>>>()?;
            let mut connection = self.writer()?;
            let tx = connection
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(database_error)?;
            if repair::pending(&tx)? || unresolved(&tx)? != snapshot {
                continue;
            }
            mark_canonical(&tx, "")?;
            for ((id, raw), (path, resolved)) in snapshot.iter().zip(paths) {
                let canonical = encode_path(&path);
                if canonical != *raw {
                    tx.execute(
                        "UPDATE books SET path = ?1 WHERE id = ?2",
                        params![canonical, id],
                    )
                    .map_err(database_error)?;
                }
                if resolved {
                    mark_canonical(&tx, id)?;
                }
            }
            let Some(result) = write(&tx)? else {
                return Ok(None);
            };
            tx.execute("DELETE FROM library_canonical WHERE book_id = ''", [])
                .map_err(database_error)?;
            tx.commit().map_err(database_error)?;
            return Ok(Some(result));
        }
    }

    /// 捕获写库的当前版本。只读连接不发起登记，也不要求旧库包含版本表。
    pub fn library_revision(&self) -> Result<LibraryRevision> {
        if self.read_only {
            return Err(StoreError::ReadOnly);
        }
        self.read_library(latest_revision).map(LibraryRevision)
    }

    /// 在同一快照读取登记版本和可见 ID。兼容打开不会使旧版本过期，
    /// 因此还需要这份集合来排除签发授权之后才首次打开的书。
    pub fn library_membership(
        &self,
    ) -> Result<(LibraryRevision, std::collections::HashSet<BookId>)> {
        if self.read_only {
            return Err(StoreError::ReadOnly);
        }
        self.read_library(|db| {
            let mut stmt = db
                .prepare("SELECT id FROM books WHERE in_library=1")
                .map_err(database_error)?;
            let mut rows = stmt.query([]).map_err(database_error)?;
            let mut members = std::collections::HashSet::new();
            while let Some(row) = rows.next().map_err(database_error)? {
                let id: String = row.get(0).map_err(database_error)?;
                members.insert(id.parse().map_err(format_error)?);
            }
            Ok((LibraryRevision(latest_revision(db)?), members))
        })
    }

    /// 创建临时会话前按已核实的规范路径快速预检。写入时须调用 `register_book_since` 复核。
    pub fn registration_current(&self, revision: LibraryRevision, book: &Book) -> Result<bool> {
        self.read_library(|connection| revision.current(connection, book))
    }

    /// 使用打开文件时核实的规范路径，在同一写事务内复核归属、登记、排队并保存 v1 目录。
    /// 不重新解析本次打开的路径，避免在哈希后跟随被替换的符号链接。
    /// 过期或与现有身份冲突时返回 None，已有的 v2 目录始终优先。
    pub fn register_book_since(
        &self,
        revision: LibraryRevision,
        book: &Book,
        kind: RegistrationKind<'_>,
        expanded: Option<&[u32]>,
    ) -> Result<Option<BookRegistration>> {
        self.try_write_library(|tx| {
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
        let mut displaced = Default::default();
        if compatible && matches!(&location, BookLocation::Visible(path) if path == &book.path) {
            displaced = Self::confirm_owner(tx, book)?;
        }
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
        let update = if compatible {
            Update::SharedOpen
        } else {
            Update::Register
        };
        let mut registration = Self::register_at(tx, book, &location, update)?;
        registration.replaced.extend(displaced);
        Ok(Some(registration))
    }

    pub(super) fn register_at(
        tx: &Transaction<'_>,
        book: &Book,
        location: &BookLocation,
        update: Update,
    ) -> Result<BookRegistration> {
        let registration = Self::register(tx, book, update == Update::Upsert)?;
        let shared = update == Update::SharedOpen && registration.replaced.is_empty();
        if !shared
            && let BookLocation::Visible(old) = location
            && *old != book.path
        {
            record_departure(tx, &book.id, old)?;
        }
        for replaced in &registration.replaced {
            record_departure(tx, replaced, &book.path)?;
        }
        mark_canonical(tx, book.id.as_str())?;
        record_change(tx, &book.id, &book.path, shared)?;
        Ok(registration)
    }
}

// 即使迁走后旧路径已空，先前在该路径开始、随后才发现另一个 ID 的请求仍已过期。
pub(super) fn record_departure(tx: &Transaction<'_>, id: &BookId, path: &Path) -> Result<()> {
    // 未能核实的旧路径可能经过已经消失的符号链接。原生字节不能证明旧目标，
    // 此时与旧版写入共用全库屏障。已核实过的路径即使文件已被移走也只影响相关请求。
    if !Store::forget_canonical(tx, id)? {
        tx.execute(
            "INSERT OR REPLACE INTO library_changes (book_id, path_hash, shared_open) VALUES ('', X'', 0)",
            [],
        ).map_err(database_error)?;
    }
    record_change(tx, id, path, false)
}
