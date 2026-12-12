use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::thread;

use chimera_locator::{BookId, Locator};
use chimera_store::{Book, Store, StoreError};
use rusqlite::Connection;
use serde_json::json;
use tempfile::tempdir;

fn book(name: &str, last_opened_at: Option<i64>) -> Book {
    Book {
        id: BookId::from_content(name.as_bytes()),
        path: PathBuf::from(format!("{name}.chm")),
        title: name.into(),
        size: u64::MAX,
        mtime: 15,
        added_at: 16,
        last_opened_at,
    }
}

#[test]
fn crud_and_reopening() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let store = Store::open(&db).unwrap();
    let sql = Connection::open(&db).unwrap();
    let version: u32 = sql
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert!(version > 0);
    let mode: String = sql
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");

    let pending = book("pending", None);
    let mut opened = book("opened", Some(20));
    store.upsert_book(&pending).unwrap();
    store.upsert_book(&opened).unwrap();
    let original_path = opened.path.clone();
    opened.path = "moved.chm".into();
    store.upsert_book(&opened).unwrap();
    assert_eq!(
        store
            .cached_book_id(&original_path, opened.size, opened.mtime)
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .cached_book_id(&opened.path, opened.size - 1, opened.mtime)
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .cached_book_id(&opened.path, opened.size, opened.mtime)
            .unwrap(),
        Some(opened.id.clone())
    );
    let page = Locator::page(opened.id.clone(), "/first.htm");
    let locator = Locator {
        progress: Some(0.5),
        ..page.clone()
    };
    let first = store.add_bookmark(&page, "first").unwrap();
    let second = store.add_bookmark(&locator, "second").unwrap();
    let ids: Vec<_> = store
        .bookmarks(&opened.id)
        .unwrap()
        .iter()
        .map(|b| b.id)
        .collect();
    assert_eq!(ids, [first, second]);
    store.remove_bookmark(first).unwrap();
    store.set_position(&page).unwrap();
    store.set_position(&locator).unwrap();
    store.set_toc_expansion(&opened.id, &[0, 5]).unwrap();
    store.set_toc_expansion(&opened.id, &[9, 1]).unwrap();

    store
        .merge_settings(&json!({"unknown": [1, null], "appearance": {"mode": "dark", "extra": 1}}))
        .unwrap();
    store
        .merge_settings(&json!({"appearance": {"mode": "light"}}))
        .unwrap();
    assert!(matches!(
        store.merge_settings(&json!([])),
        Err(StoreError::Format(_))
    ));
    let invalid = Locator::page(opened.id.clone(), "bad.htm");
    assert!(matches!(
        store.set_position(&invalid),
        Err(StoreError::Format(_))
    ));
    assert!(matches!(
        store.add_bookmark(&invalid, ""),
        Err(StoreError::Format(_))
    ));
    assert!(matches!(
        store.set_position(&Locator::page(BookId::from_content(b"missing"), "/a.htm")),
        Err(StoreError::Database(_))
    ));
    drop(store);

    for _ in 0..2 {
        let store = Store::open(&db).unwrap();
        assert_eq!(store.books().unwrap(), [opened.clone(), pending.clone()]);
        let bookmarks = store.bookmarks(&opened.id).unwrap();
        assert_eq!(bookmarks.len(), 1);
        assert_eq!(bookmarks[0].id, second);
        assert_eq!(bookmarks[0].locator, locator);
        assert_eq!(store.position(&opened.id).unwrap(), Some(locator.clone()));
        assert_eq!(store.toc_expansion(&opened.id).unwrap(), [9, 1]);
        assert_eq!(
            store.settings().unwrap(),
            json!({"unknown": [1, null], "appearance": {"mode": "light"}})
        );
        let actual: u32 = sql
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(actual, version);
    }
}

#[test]
fn migration_upgrades_existing_schema_and_rolls_back_on_failure() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let sql = Connection::open(&db).unwrap();
    sql.execute_batch(include_str!("../src/migrations/001_initial.sql"))
        .unwrap();
    sql.execute_batch(
        "PRAGMA user_version = 1;
         CREATE TABLE v1_toc_expansion (sentinel INTEGER);",
    )
    .unwrap();
    sql.execute(
        "INSERT INTO settings (id, data) VALUES (1, ?1)",
        [r#"{"preserved":true}"#],
    )
    .unwrap();

    let reader = Store::open_read_only(&db).unwrap();
    assert_eq!(reader.settings().unwrap(), json!({"preserved": true}));
    drop(reader);
    assert!(matches!(Store::open(&db), Err(StoreError::Database(_))));
    let version: u32 = sql
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 1);
    let partial_tables: i64 = sql
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name = 'v1_bookmark_imports'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(partial_tables, 0);

    sql.execute_batch("DROP TABLE v1_toc_expansion").unwrap();
    let store = Store::open(&db).unwrap();
    assert_eq!(store.settings().unwrap(), json!({"preserved": true}));
    let version: u32 = sql
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 2);
}

#[test]
fn read_only_existing_and_missing() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let entry = book("opened", Some(20));
    let locator = Locator::page(entry.id.clone(), "/a.htm");
    let store = Store::open_read_only(&db).unwrap();
    assert!(store.books().unwrap().is_empty());
    assert!(store.bookmarks(&entry.id).unwrap().is_empty());
    assert!(store.toc_expansion(&entry.id).unwrap().is_empty());
    assert_eq!(store.position(&entry.id).unwrap(), None);
    assert_eq!(
        store
            .cached_book_id(&entry.path, entry.size, entry.mtime)
            .unwrap(),
        None
    );
    assert_eq!(store.settings().unwrap(), json!({}));
    assert!(!db.exists());

    let writer = Store::open(&db).unwrap();
    writer.upsert_book(&entry).unwrap();
    writer.set_position(&locator).unwrap();
    let reader = Store::open_read_only(&db).unwrap();
    assert_eq!(
        reader.books().unwrap().as_slice(),
        std::slice::from_ref(&entry)
    );
    assert_eq!(reader.position(&entry.id).unwrap(), Some(locator.clone()));
    for reader in [store, reader] {
        let results = [
            reader.upsert_book(&entry),
            reader.set_position(&locator),
            reader.set_toc_expansion(&entry.id, &[1]),
            reader.add_bookmark(&locator, "test").map(drop),
            reader.remove_bookmark(1),
            reader.merge_settings(&json!([])),
            reader
                .import_v1(dir.path(), &|_| panic!("只读时不应调用哈希"))
                .map(drop),
        ];
        assert!(
            results
                .iter()
                .all(|result| matches!(result, Err(StoreError::ReadOnly)))
        );
    }

    let unmigrated = dir.path().join("unmigrated.sqlite");
    let sql = Connection::open(&unmigrated).unwrap();
    sql.execute_batch("CREATE TABLE sentinel (value INTEGER);")
        .unwrap();
    let _ = Store::open_read_only(&unmigrated).unwrap();
    let version: u32 = sql
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 0);
}

#[test]
fn shared_store_serializes_concurrent_transactions() {
    let dir = tempdir().unwrap();
    let store = Arc::new(Store::open(&dir.path().join("store.sqlite")).unwrap());
    let entry = book("shared", None);
    store.upsert_book(&entry).unwrap();
    let barrier = Barrier::new(8);
    thread::scope(|scope| {
        for index in 0..8 {
            let store = Arc::clone(&store);
            let id = entry.id.clone();
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                let locator = Locator::page(id.clone(), format!("/{index}.htm"));
                store.add_bookmark(&locator, "shared").unwrap();
                store
                    .merge_settings(&json!({format!("worker{index}"): index}))
                    .unwrap();
                assert!(
                    store
                        .bookmarks(&id)
                        .unwrap()
                        .iter()
                        .any(|b| b.locator == locator)
                );
            });
        }
    });
    assert_eq!(store.bookmarks(&entry.id).unwrap().len(), 8);
    assert_eq!(store.settings().unwrap().as_object().unwrap().len(), 8);
}

#[test]
fn v1_import_uses_swift_formats_and_can_be_repeated() {
    let dir = tempdir().unwrap();
    let v1 = dir.path().join("legacy");
    fs::create_dir_all(v1.join("Bookmarks")).unwrap();
    fs::create_dir_all(v1.join("TOCExpansion")).unwrap();
    let example = dir.path().join("example.chm");
    fs::write(&example, b"fake").unwrap();
    fs::write(dir.path().join("other.chm"), b"other").unwrap();
    fs::write(dir.path().join("archived.chm"), b"archive").unwrap();

    // 夹具中的绝对路径替换为本次测试的临时目录，摘要文件同步重命名。
    let mut reading: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/v1/ReadingState.json")).unwrap();
    let absolutize = |path: &str| {
        dir.path()
            .join(Path::new(path).file_name().unwrap())
            .into_os_string()
            .into_string()
            .unwrap()
    };
    for path in reading["recents"].as_array_mut().unwrap() {
        *path = json!(absolutize(path.as_str().unwrap()));
    }
    let books = reading["books"].as_object_mut().unwrap();
    *books = std::mem::take(books)
        .into_iter()
        .map(|(path, state)| (absolutize(&path), state))
        .collect();
    fs::write(
        v1.join("ReadingState.json"),
        serde_json::to_vec(&reading).unwrap(),
    )
    .unwrap();
    fs::write(
        v1.join("Settings.json"),
        include_bytes!("fixtures/v1/Settings.json"),
    )
    .unwrap();
    let legacy_digest = BookId::from_content(format!("{}|4", example.display()).as_bytes());
    let file = format!("{}.json", &legacy_digest.as_str()[..24]);
    fs::write(
        v1.join("Bookmarks").join(&file),
        include_bytes!("fixtures/v1/Bookmarks/d8dc4e15094e129ae0a03927.json"),
    )
    .unwrap();
    fs::write(
        v1.join("TOCExpansion").join(&file),
        include_bytes!("fixtures/v1/TOCExpansion/d8dc4e15094e129ae0a03927.json"),
    )
    .unwrap();

    let db = dir.path().join("store.sqlite");
    let store = Store::open(&db).unwrap();
    store.merge_settings(&json!({"fontSize": 20})).unwrap();
    let hash = |path: &Path| fs::read(path).map(|bytes| BookId::from_content(&bytes));
    let report = store.import_v1(&v1, &hash).unwrap();
    assert_eq!(
        (
            report.books,
            report.bookmarks,
            report.positions,
            report.settings
        ),
        (3, 1, 2, true)
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|item| item.contains("missing.chm"))
    );
    assert!(
        report
            .skipped
            .iter()
            .any(|item| item.contains("TOCExpansion"))
    );
    let imported = store.books().unwrap();
    assert_eq!(
        imported
            .iter()
            .map(|entry| entry.title.as_str())
            .collect::<Vec<_>>(),
        ["example.chm", "other.chm", "archived.chm"]
    );
    let id = hash(&example).unwrap();
    let page = Locator::page(id.clone(), "/chapter.htm");
    assert_eq!(store.position(&id).unwrap(), Some(page.clone()));
    let bookmarks = store.bookmarks(&id).unwrap();
    assert_eq!(bookmarks[0].locator, page);
    assert_eq!(bookmarks[0].title, "示例章节");
    assert_eq!(bookmarks[0].created_at, 978_307_323);
    assert_eq!(
        store.settings().unwrap(),
        json!({"fontSize": 20, "appearance": "dark", "language": "en", "futureSetting": {"nested": [1, null, true]}})
    );
    let sql = Connection::open(&db).unwrap();
    let legacy_nodes: String = sql
        .query_row(
            "SELECT node_ids FROM v1_toc_expansion WHERE book_id = ?1",
            [id.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<String>>(&legacy_nodes).unwrap(),
        ["0", "0.1", "2"]
    );

    let retry = store.import_v1(&v1, &hash).unwrap();
    assert_eq!(
        (
            retry.books,
            retry.bookmarks,
            retry.positions,
            retry.settings
        ),
        (0, 0, 0, false)
    );
    assert_eq!(store.books().unwrap(), imported);
    assert_eq!(store.bookmarks(&id).unwrap(), bookmarks);

    let newer = Locator::page(id.clone(), "/newer.htm");
    store.set_position(&newer).unwrap();
    store.remove_bookmark(bookmarks[0].id).unwrap();
    store.import_v1(&v1, &hash).unwrap();
    assert_eq!(store.position(&id).unwrap(), Some(newer));
    assert!(store.bookmarks(&id).unwrap().is_empty());
}
