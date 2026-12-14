use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::time::SystemTime;

use rusqlite::{Transaction, params};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::{
    Book, BookId, BookLocation, LibraryRevision, Locator, Result, Store, Update, V1ImportReport,
    database_error, encode_locator, format_error, insert_bookmark, read_settings, unix_seconds,
    write_settings,
};

const COCOA_EPOCH: f64 = 978_307_200.0;

/// v1 `ReadingState.json` 的宽松解读：单个条目类型错误只跳过该条目，不影响其他条目。
#[derive(Default)]
struct ReadingState {
    recents: Vec<String>,
    /// 书路径 → 最后阅读的页面。
    books: BTreeMap<String, Option<String>>,
}

impl ReadingState {
    fn from_value(value: Value, report: &mut V1ImportReport, source: &Path) -> Self {
        let mut state = Self::default();
        let Value::Object(mut root) = value else {
            report
                .skipped
                .push(format!("{}：顶层不是对象", source.display()));
            return state;
        };
        match root.remove("recents") {
            Some(Value::Array(items)) => {
                for item in items {
                    match item {
                        Value::String(path) => state.recents.push(path),
                        other => report.skipped.push(format!(
                            "{}：最近列表中的条目不是字符串：{other}",
                            source.display()
                        )),
                    }
                }
            }
            None | Some(Value::Null) => {}
            Some(_) => report
                .skipped
                .push(format!("{}：recents 不是数组", source.display())),
        }
        match root.remove("books") {
            Some(Value::Object(books)) => {
                for (path, book) in books {
                    match serde_json::from_value::<BookState>(book) {
                        Ok(book) => {
                            state.books.insert(path, book.last_path);
                        }
                        Err(error) => {
                            report.skipped.push(format!(
                                "{} 中 {path} 的阅读状态：{error}",
                                source.display()
                            ));
                            state.books.insert(path, None);
                        }
                    }
                }
            }
            None | Some(Value::Null) => {}
            Some(_) => report
                .skipped
                .push(format!("{}：books 不是对象", source.display())),
        }
        state
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BookState {
    last_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyBookmark {
    id: String,
    path: String,
    title: String,
    added_at: f64,
}

struct ImportedBookmark {
    legacy_id: String,
    locator: String,
    title: String,
    created_at: i64,
}

struct ImportedBook {
    book: Book,
    position: Option<String>,
    bookmarks: Vec<ImportedBookmark>,
    toc_expansion: Option<Vec<String>>,
}

#[derive(Default)]
pub(super) struct Import {
    books: Vec<ImportedBook>,
    settings: Map<String, Value>,
    report: V1ImportReport,
}

impl Import {
    pub(super) fn load(v1_dir: &Path, hash_book: &dyn Fn(&Path) -> io::Result<BookId>) -> Self {
        let mut import = Self::default();
        let reading_path = v1_dir.join("ReadingState.json");
        let reading = match import.read_json::<Value>(&reading_path) {
            Some(value) => ReadingState::from_value(value, &mut import.report, &reading_path),
            None => ReadingState::default(),
        };
        import.settings = import
            .read_json(&v1_dir.join("Settings.json"))
            .unwrap_or_default();
        let now = unix_seconds(SystemTime::now());
        // v1 只有顺序，没有逐书打开时间。以状态文件的修改时间锚定列表。
        let last_opened = reading_path
            .metadata()
            .and_then(|m| m.modified())
            .map_or(now, unix_seconds);
        let mut seen = HashSet::new();
        let mut legacy_keys = BTreeMap::new();
        let recents = reading.recents.iter().enumerate().map(|(index, path)| {
            (
                path,
                Some(last_opened.saturating_sub(i64::try_from(index).unwrap_or(i64::MAX))),
            )
        });
        let archived = reading.books.keys().map(|path| (path, None));
        for (path, last_opened_at) in recents.chain(archived) {
            if !seen.insert(path) {
                continue;
            }
            let book = match load_book(Path::new(path), hash_book, now, last_opened_at) {
                Ok(book) => book,
                Err(error) => {
                    import.report.skipped.push(format!("{path}：{error}"));
                    continue;
                }
            };
            let position = reading
                .books
                .get(path)
                .and_then(|last_path| last_path.as_deref())
                .and_then(|path| import.page(&book, path));
            // v1 用 `attributesOfItem(atPath:)` 取大小，不跟随符号链接；`book.size` 是目标文件
            // 的大小。两者不同时两个键都登记，兼容 v1 用符号链接路径打开过的书。
            legacy_keys.insert(legacy_key(path, book.size), import.books.len());
            if let Ok(link) = Path::new(path).symlink_metadata()
                && link.len() != book.size
            {
                legacy_keys.insert(legacy_key(path, link.len()), import.books.len());
            }
            import.books.push(ImportedBook {
                book,
                position,
                bookmarks: Vec::new(),
                toc_expansion: None,
            });
        }

        for (index, path) in import.sidecars(&v1_dir.join("Bookmarks"), &legacy_keys) {
            let book = import.books[index].book.clone();
            if let Some(items) = import.read_json::<Vec<Value>>(&path) {
                // 逐条解码：单个书签字段缺失或类型错误时只跳过它。
                let mut bookmarks = Vec::new();
                for item in items {
                    match serde_json::from_value::<LegacyBookmark>(item) {
                        Ok(bookmark) => bookmarks.extend(import.bookmark(&book, bookmark)),
                        Err(error) => import
                            .report
                            .skipped
                            .push(format!("{} 中的书签：{error}", path.display())),
                    }
                }
                import.books[index].bookmarks = bookmarks;
            }
        }

        for (index, path) in import.sidecars(&v1_dir.join("TOCExpansion"), &legacy_keys) {
            if let Some(expanded) = import.read_json::<Vec<String>>(&path) {
                import.books[index].toc_expansion = Some(expanded);
            }
        }

        import
    }

    pub(super) fn save(
        mut self,
        tx: &Transaction<'_>,
        revision: LibraryRevision,
    ) -> Result<V1ImportReport> {
        // 对同一份事务快照逐路径检查外部冲突。本批先登记的书不能使后续项
        // “过期”，同一 ID 的另一份副本也不能跳过自己的路径检查。
        let mut accepted = Vec::new();
        let mut seen = HashSet::new();
        let mut claims = Vec::new();
        let mut existing = BTreeMap::new();
        for imported in self.books {
            let book = &imported.book;
            if !revision.current(tx, book)? {
                self.report
                    .skipped
                    .push(format!("{}：导入期间书库归属已变更", book.path.display()));
                continue;
            }
            if seen.insert(book.id.clone()) {
                match Store::location(tx, &book.id)? {
                    BookLocation::Unregistered => {
                        claims.push(accepted.len());
                    }
                    BookLocation::Visible(path) if path != book.path => {
                        existing
                            .entry(path)
                            .or_insert_with(Vec::new)
                            .push(accepted.len());
                    }
                    _ => {}
                }
            }
            accepted.push(imported);
        }
        self.report.books = claims.len();
        // 只有原位置被本批新书占用的可见书才随之迁移。普通重试不挪动
        // v2 已登记的副本，也不会复活已隐藏的 ID。迁移不重复计入新增书数。
        let mut next = 0;
        while next < claims.len() {
            let target = &accepted[claims[next]].book.path;
            if let Some(displaced) = existing.remove(target) {
                claims.extend(displaced);
            }
            next += 1;
        }
        // 从迁移链尾开始腾出位置，中途不会为同批迁移的书排队清理。
        for index in claims.into_iter().rev() {
            let book = &accepted[index].book;
            let location = Store::location(tx, &book.id)?;
            let mut saved = book.clone();
            if location != BookLocation::Unregistered {
                saved.last_opened_at = None;
            }
            Store::register_at(tx, &saved, &location, Update::Register)?;
        }
        // 各旧路径的阅读数据和旁文件仍需合并，已有的 v2 阅读数据优先。
        for imported in accepted {
            let book = &imported.book;
            let id = book.id.as_str();
            if let Some(last_opened_at) = book.last_opened_at {
                tx.execute(
                    "UPDATE books SET last_opened_at = ?2 WHERE id = ?1 AND last_opened_at IS NULL",
                    params![id, last_opened_at],
                )
                .map_err(database_error)?;
            }
            if let Some(position) = imported.position {
                self.report.positions += tx
                    .execute(
                        "INSERT INTO positions (book_id, locator) VALUES (?1, ?2)
                     ON CONFLICT (book_id) DO NOTHING",
                        params![id, position],
                    )
                    .map_err(database_error)?;
            }
            for bookmark in imported.bookmarks {
                let inserted = tx
                    .execute(
                        "INSERT INTO v1_bookmark_imports (book_id, legacy_id) VALUES (?1, ?2)
                     ON CONFLICT (book_id, legacy_id) DO NOTHING",
                        params![id, bookmark.legacy_id],
                    )
                    .map_err(database_error)?;
                if inserted != 0 {
                    insert_bookmark(
                        tx,
                        &book.id,
                        &bookmark.locator,
                        &bookmark.title,
                        None,
                        None,
                        bookmark.created_at,
                    )?;
                    self.report.bookmarks += 1;
                }
            }
            if let Some(expanded) = imported.toc_expansion {
                if expanded.is_empty() {
                    tx.execute(
                        "INSERT INTO toc_expansion (book_id, expanded) VALUES (?1, '[]')
                         ON CONFLICT (book_id) DO NOTHING",
                        [id],
                    )
                    .map_err(database_error)?;
                } else {
                    let node_ids = serde_json::to_string(&expanded).map_err(format_error)?;
                    tx.execute(
                        "INSERT INTO v1_toc_expansion (book_id, node_ids) VALUES (?1, ?2)
                         ON CONFLICT (book_id) DO NOTHING",
                        params![id, node_ids],
                    )
                    .map_err(database_error)?;
                }
            }
        }
        if !self.settings.is_empty() {
            let settings = read_settings(tx)?;
            let previous_len = settings.len();
            self.settings.extend(settings);
            if self.settings.len() > previous_len {
                write_settings(tx, &self.settings)?;
                self.report.settings = true;
            }
        }
        Ok(self.report)
    }

    fn page(&mut self, book: &Book, path: &str) -> Option<String> {
        let locator = Locator::page(book.id.clone(), path);
        match encode_locator(&locator) {
            Ok(json) => Some(json),
            Err(error) => {
                self.report
                    .skipped
                    .push(format!("{} 的页面 {path}：{error}", book.path.display()));
                None
            }
        }
    }

    fn bookmark(&mut self, book: &Book, bookmark: LegacyBookmark) -> Option<ImportedBookmark> {
        let created_at = (COCOA_EPOCH + bookmark.added_at).floor();
        if !(i64::MIN as f64..-(i64::MIN as f64)).contains(&created_at) {
            self.report.skipped.push(format!(
                "{} 的书签 {}：创建时间超出范围",
                book.path.display(),
                bookmark.id
            ));
            return None;
        }
        Some(ImportedBookmark {
            legacy_id: bookmark.id.to_ascii_lowercase(),
            locator: self.page(book, &bookmark.path)?,
            title: bookmark.title,
            created_at: created_at as i64,
        })
    }

    fn read_json<T: DeserializeOwned>(&mut self, path: &Path) -> Option<T> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return None,
            Err(error) => {
                self.report
                    .skipped
                    .push(format!("{}：{error}", path.display()));
                return None;
            }
        };
        match serde_json::from_slice(&bytes) {
            Ok(value) => Some(value),
            Err(error) => {
                self.report
                    .skipped
                    .push(format!("{}：{error}", path.display()));
                None
            }
        }
    }

    fn sidecars(
        &mut self,
        dir: &Path,
        legacy_keys: &BTreeMap<String, usize>,
    ) -> Vec<(usize, std::path::PathBuf)> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Vec::new(),
            Err(error) => {
                self.report
                    .skipped
                    .push(format!("{}：{error}", dir.display()));
                return Vec::new();
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => paths.push(entry.path()),
                Err(error) => self
                    .report
                    .skipped
                    .push(format!("{}：{error}", dir.display())),
            }
        }
        paths.sort_unstable();
        let mut matched = Vec::new();
        for path in paths {
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let book = path
                .file_stem()
                .and_then(|name| name.to_str())
                .and_then(|key| legacy_keys.get(key));
            if let Some(&index) = book {
                matched.push((index, path));
            } else {
                self.report
                    .skipped
                    .push(format!("{}：找不到匹配的书路径和大小", path.display()));
            }
        }
        matched
    }
}

fn load_book(
    path: &Path,
    hash_book: &dyn Fn(&Path) -> io::Result<BookId>,
    now: i64,
    last_opened_at: Option<i64>,
) -> io::Result<Book> {
    // 旁文件仍按 v1 原路径和大小匹配，书库则只登记实际读取的规范路径。
    let canonical = path.canonicalize()?;
    let metadata = canonical.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(ErrorKind::InvalidData, "书路径不是普通文件"));
    }
    // 哈希回调仍接收用户指定的原路径，保留宿主对扩展名和路径类型的校验。
    let id = hash_book(path)?;
    if path.canonicalize()? != canonical {
        return Err(io::Error::other("计算内容哈希期间书路径已变更"));
    }
    Ok(Book {
        id,
        path: canonical,
        title: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        size: metadata.len(),
        mtime: unix_seconds(metadata.modified()?),
        added_at: now,
        last_opened_at,
    })
}

fn legacy_key(path: &str, size: u64) -> String {
    let digest = Sha256::digest(format!("{path}|{size}").as_bytes());
    digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
