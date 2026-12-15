//! 在临时数据库中按旧版格式直接写入原生路径，避免新版登记逻辑改写夹具。
use std::path::Path;

use chimera_store::Book;
use rusqlite::{Connection, params};

#[cfg(unix)]
pub(super) fn bytes(path: &Path) -> Vec<u8> {
    path.as_os_str().as_encoded_bytes().to_vec()
}

#[cfg(windows)]
pub(super) fn bytes(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

pub(super) fn insert_legacy_book(connection: &Connection, item: &Book) {
    connection
        .execute(
            "INSERT INTO books (id, path, title, size, mtime, added_at, last_opened_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                item.id.as_str(),
                bytes(&item.path),
                item.title,
                item.size.to_be_bytes(),
                item.mtime,
                item.added_at,
                item.last_opened_at
            ],
        )
        .unwrap();
}
