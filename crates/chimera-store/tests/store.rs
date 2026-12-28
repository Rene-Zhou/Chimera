mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::thread;

use chimera_locator::{BookId, Locator};
use chimera_store::{Book, BookLocation, RegistrationKind, Store, StoreError};
use common::insert_legacy_book;
use rusqlite::Connection;
use serde_json::json;
use tempfile::tempdir;

fn remove_v8(sql: &Connection) {
    sql.execute_batch(
        "DROP TRIGGER library_legacy_insert;
         DROP TRIGGER library_legacy_update;
         DROP TABLE library_canonical;
         DROP TABLE library_changes;",
    )
    .unwrap();
}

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
    assert_eq!(version, 10);
}

#[test]
fn v5_bookmarks_keep_notes_and_distinguish_empty_and_absent_queries() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let saved = book("variants", None);
    let locator = Locator::page(saved.id.clone(), "/links.htm");
    {
        let store = Store::open(&db).unwrap();
        store.upsert_book(&saved).unwrap();
        store
            .add_bookmark_with_note(&locator, "旧书签", Some("旧备注"))
            .unwrap();
    }
    let sql = Connection::open(&db).unwrap();
    remove_v8(&sql);
    sql.execute_batch("ALTER TABLE books DROP COLUMN cleanup_pending; ALTER TABLE bookmarks DROP COLUMN document_query; PRAGMA user_version = 5;")
        .unwrap();
    let before = Store::open_read_only(&db)
        .unwrap()
        .bookmarks(&saved.id)
        .unwrap();
    assert_eq!(before[0].query, None);
    assert_eq!(before[0].note.as_deref(), Some("旧备注"));
    {
        let store = Store::open(&db).unwrap();
        assert_eq!(store.bookmarks(&saved.id).unwrap(), before);
        store
            .add_bookmark_target(&locator, "空查询", None, Some(""))
            .unwrap();
        let id = store
            .add_bookmark_target(&locator, "查询", None, Some("view=2&v=a%23b&v=c+d"))
            .unwrap();
        store.update_bookmark(id, None, Some(Some("备注"))).unwrap();
    }
    let list = Store::open_read_only(&db)
        .unwrap()
        .bookmarks(&saved.id)
        .unwrap();
    assert_eq!(list.len(), 3);
    assert_eq!(list[0], before[0]);
    assert_eq!(list[1].query.as_deref(), Some(""));
    assert_eq!(list[2].query.as_deref(), Some("view=2&v=a%23b&v=c+d"));
    assert_eq!(list[2].note.as_deref(), Some("备注"));
    assert!(list.iter().all(|b| b.locator == locator));
}

#[test]
fn v4_bookmark_notes_upgrade_and_partial_updates() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let saved = book("old", None);
    let locator = Locator::page(saved.id.clone(), "/index.htm");
    let id = {
        let store = Store::open(&db).unwrap();
        store.upsert_book(&saved).unwrap();
        store.add_bookmark(&locator, "旧标题").unwrap()
    };
    let sql = Connection::open(&db).unwrap();
    remove_v8(&sql);
    sql.execute_batch("ALTER TABLE books DROP COLUMN cleanup_pending; ALTER TABLE bookmarks DROP COLUMN document_query; ALTER TABLE bookmarks DROP COLUMN note; PRAGMA user_version = 4;")
        .unwrap();
    let before = Store::open_read_only(&db)
        .unwrap()
        .bookmarks(&saved.id)
        .unwrap();
    assert_eq!(before[0].note, None);
    let store = Store::open(&db).unwrap();
    assert_eq!(store.bookmarks(&saved.id).unwrap(), before);
    assert!(store.update_bookmark(id, None, Some(Some("注释"))).unwrap());
    assert!(store.update_bookmark(id, Some("新标题"), None).unwrap());
    let edited = &store.bookmarks(&saved.id).unwrap()[0];
    assert_eq!((edited.id, edited.created_at), (id, before[0].created_at));
    assert_eq!(edited.locator, locator);
    assert_eq!(edited.title, "新标题");
    assert_eq!(edited.note.as_deref(), Some("注释"));
    assert!(store.update_bookmark(id, None, Some(None)).unwrap());
    assert_eq!(store.bookmarks(&saved.id).unwrap()[0].note, None);
    assert!(
        !store
            .update_bookmark(id + 1, Some("missing"), None)
            .unwrap()
    );
}

#[test]
fn v3_upgrades_directly_and_v5_failure_rolls_back_the_whole_migration() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let saved = book("old", Some(20));
    let locator = Locator::page(saved.id.clone(), "/index.htm");
    {
        let store = Store::open(&db).unwrap();
        store.upsert_book(&saved).unwrap();
        store.add_bookmark(&locator, "旧书签").unwrap();
    }
    let sql = Connection::open(&db).unwrap();
    sql.execute_batch(
        "DROP VIEW recents;
         CREATE VIEW recents AS SELECT id AS book_id, last_opened_at FROM books
             WHERE last_opened_at IS NOT NULL;
         UPDATE books SET in_library = 0;
         UPDATE bookmarks SET note = '保留';
         PRAGMA user_version = 3;",
    )
    .unwrap();
    assert!(matches!(Store::open(&db), Err(StoreError::Database(_))));
    let version = || {
        sql.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))
            .unwrap()
    };
    let recents = || {
        sql.query_row("SELECT count(*) FROM recents", [], |row| {
            row.get::<_, u32>(0)
        })
        .unwrap()
    };
    assert_eq!((version(), recents()), (3, 1));
    let original: (String, String) = sql
        .query_row("SELECT title, note FROM bookmarks", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(original, ("旧书签".into(), "保留".into()));

    remove_v8(&sql);
    sql.execute_batch(
        "ALTER TABLE books DROP COLUMN cleanup_pending; ALTER TABLE bookmarks DROP COLUMN document_query; ALTER TABLE bookmarks DROP COLUMN note",
    )
    .unwrap();
    let store = Store::open(&db).unwrap();
    assert_eq!((version(), recents()), (10, 0));
    let bookmarks = store.bookmarks(&saved.id).unwrap();
    assert_eq!(bookmarks.len(), 1);
    assert_eq!(bookmarks[0].title, "旧书签");
    assert_eq!(bookmarks[0].locator, locator);
    assert_eq!(bookmarks[0].note, None);
}

#[test]
fn v2_read_only_and_upgrade_preserve_books_and_hide_removed_recents() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let sql = Connection::open(&db).unwrap();
    sql.execute_batch(include_str!("../src/migrations/001_initial.sql"))
        .unwrap();
    sql.execute_batch(include_str!("../src/migrations/002_v1_import.sql"))
        .unwrap();
    sql.pragma_update(None, "user_version", 2).unwrap();

    let opened = book("opened", Some(20));
    let retained = book("retained", Some(19));
    let unread = book("unread", None);
    for entry in [&opened, &retained, &unread] {
        insert_legacy_book(&sql, entry);
    }
    let positions = Locator::page(opened.id.clone(), "/index.htm");
    sql.execute(
        "INSERT INTO positions VALUES (?1, ?2)",
        [
            opened.id.as_str(),
            &serde_json::to_string(&positions).unwrap(),
        ],
    )
    .unwrap();

    let recent_ids = || {
        sql.prepare("SELECT book_id FROM recents ORDER BY last_opened_at DESC")
            .unwrap()
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    let version = || -> u32 {
        sql.pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    };
    let reader = Store::open_read_only(&db).unwrap();
    let expected = [opened.clone(), retained.clone(), unread.clone()];
    assert_eq!(reader.books().unwrap(), expected);
    assert_eq!(
        reader.book_location(&opened.id).unwrap(),
        BookLocation::Visible(opened.path.clone())
    );
    assert_eq!(
        reader.position(&opened.id).unwrap(),
        Some(positions.clone())
    );
    assert_eq!(version(), 2);
    assert_eq!(recent_ids(), [opened.id.as_str(), retained.id.as_str()]);
    drop(reader);

    let writer = Store::open(&db).unwrap();
    assert_eq!(version(), 10);
    assert_eq!(writer.books().unwrap(), expected);
    writer.remove_from_library(&opened.id).unwrap();
    assert_eq!(writer.books().unwrap(), [retained.clone(), unread]);
    assert_eq!(writer.position(&opened.id).unwrap(), Some(positions));
    assert_eq!(recent_ids(), [retained.id.as_str()]);
    writer.upsert_book(&opened).unwrap();
    assert_eq!(recent_ids(), [opened.id.as_str(), retained.id.as_str()]);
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
        !report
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
    // 目录暂不可用时保留待转换数据，首次成功后即使用户收起全部也不能被重导入覆盖。
    store.migrate_v1_toc(&id, |_| None).unwrap();
    store
        .migrate_v1_toc(&id, |nodes| {
            assert_eq!(nodes, ["0", "0.1", "2"]);
            Some(vec![0, 2, 5])
        })
        .unwrap();
    assert_eq!(store.toc_expansion(&id).unwrap(), [0, 2, 5]);
    store.set_toc_expansion(&id, &[]).unwrap();

    let retry = store.import_v1(&v1, &hash).unwrap();
    store
        .migrate_v1_toc(&id, |_| panic!("已有 v2 状态不应再加载目录"))
        .unwrap();
    assert!(store.toc_expansion(&id).unwrap().is_empty());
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

#[test]
fn ambiguous_cache_key_requires_rehash() {
    let dir = tempdir().unwrap();
    let store = Store::open(&dir.path().join("store.sqlite")).unwrap();
    // 同一路径的书被等大小、同修改时间的另一本书替换：两条记录的三元组相同。
    let old = book("old", Some(30));
    let new = Book {
        id: BookId::from_content(b"new"),
        last_opened_at: Some(10),
        ..old.clone()
    };
    store.upsert_book(&old).unwrap();
    assert_eq!(
        store
            .cached_book_id(&old.path, old.size, old.mtime)
            .unwrap(),
        Some(old.id.clone())
    );
    store.upsert_book(&new).unwrap();
    assert_eq!(
        store
            .cached_book_id(&old.path, old.size, old.mtime)
            .unwrap(),
        None
    );
}

#[test]
fn locator_must_belong_to_requested_book() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let store = Store::open(&db).unwrap();
    let a = book("a", None);
    let b = book("b", None);
    store.upsert_book(&a).unwrap();
    store.upsert_book(&b).unwrap();
    store
        .set_position(&Locator::page(a.id.clone(), "/a.htm"))
        .unwrap();
    store
        .add_bookmark(&Locator::page(a.id.clone(), "/a.htm"), "a")
        .unwrap();
    // 直接篡改记录：把 A 的位置和书签挂到 B 下。
    let sql = Connection::open(&db).unwrap();
    sql.execute("UPDATE positions SET book_id = ?1", [b.id.as_str()])
        .unwrap();
    sql.execute("UPDATE bookmarks SET book_id = ?1", [b.id.as_str()])
        .unwrap();
    assert!(matches!(store.position(&b.id), Err(StoreError::Format(_))));
    assert!(matches!(store.bookmarks(&b.id), Err(StoreError::Format(_))));
}

#[test]
fn unsupported_and_unmigrated_versions() {
    let dir = tempdir().unwrap();
    // 版本 0（从未迁移、没有业务表）只读打开时视为空存储。
    let empty = dir.path().join("empty.sqlite");
    Connection::open(&empty)
        .unwrap()
        .execute_batch("CREATE TABLE unrelated (x)")
        .unwrap();
    let store = Store::open_read_only(&empty).unwrap();
    assert!(store.books().unwrap().is_empty());
    assert!(store.settings().unwrap().as_object().unwrap().is_empty());

    // 来自更新版本的数据库：两种打开方式都拒绝，且读写打开不改动日志模式。
    let future = dir.path().join("future.sqlite");
    let sql = Connection::open(&future).unwrap();
    sql.pragma_update(None, "user_version", 999).unwrap();
    drop(sql);
    assert!(matches!(
        Store::open_read_only(&future),
        Err(StoreError::Database(_))
    ));
    assert!(matches!(Store::open(&future), Err(StoreError::Database(_))));
    let mode: String = Connection::open(&future)
        .unwrap()
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    assert_ne!(mode, "wal");
}

#[test]
fn v1_import_tolerates_partially_invalid_json() {
    let dir = tempdir().unwrap();
    let v1 = dir.path().join("legacy");
    fs::create_dir_all(v1.join("Bookmarks")).unwrap();
    let good = dir.path().join("good.chm");
    let odd = dir.path().join("odd.chm");
    fs::write(&good, b"good").unwrap();
    fs::write(&odd, b"odd").unwrap();
    let (good_s, odd_s) = (good.to_str().unwrap(), odd.to_str().unwrap());
    let reading = json!({
        "recents": [good_s, 42, odd_s],
        "books": {
            good_s: { "lastPath": "/p.htm" },
            odd_s: { "lastPath": 7 }
        }
    });
    fs::write(
        v1.join("ReadingState.json"),
        serde_json::to_vec(&reading).unwrap(),
    )
    .unwrap();
    let digest = BookId::from_content(format!("{good_s}|4").as_bytes());
    let bookmarks = json!([
        { "id": "A", "path": "/p.htm", "title": "ok", "addedAt": 0.0 },
        { "id": "B", "path": "/q.htm", "title": "missing date" }
    ]);
    fs::write(
        v1.join("Bookmarks")
            .join(format!("{}.json", &digest.as_str()[..24])),
        serde_json::to_vec(&bookmarks).unwrap(),
    )
    .unwrap();
    fs::write(v1.join("Settings.json"), b"{ not json").unwrap();

    let store = Store::open(&dir.path().join("store.sqlite")).unwrap();
    let hash = |path: &Path| fs::read(path).map(|bytes| BookId::from_content(&bytes));
    let report = store.import_v1(&v1, &hash).unwrap();
    assert_eq!(
        (
            report.books,
            report.bookmarks,
            report.positions,
            report.settings
        ),
        (2, 1, 1, false)
    );
    // 最近列表中的非字符串、类型错误的阅读状态、缺字段的书签、损坏的设置各记一条。
    assert!(report.skipped.len() >= 4, "{:?}", report.skipped);

    // 哈希回调失败的书被跳过，不影响其他书。
    let failing = |path: &Path| {
        if path.ends_with("odd.chm") {
            Err(std::io::Error::other("boom"))
        } else {
            hash(path)
        }
    };
    let store = Store::open(&dir.path().join("second.sqlite")).unwrap();
    let report = store.import_v1(&v1, &failing).unwrap();
    assert_eq!(report.books, 1);
    assert!(report.skipped.iter().any(|s| s.contains("boom")));
}

#[cfg(unix)]
#[test]
fn v1_import_matches_sidecars_for_symlinked_books() {
    let dir = tempdir().unwrap();
    let v1 = dir.path().join("legacy");
    fs::create_dir_all(v1.join("Bookmarks")).unwrap();
    let target = dir.path().join("target.chm");
    fs::write(&target, b"a longer book body").unwrap();
    let link = dir.path().join("link.chm");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let link_s = link.to_str().unwrap();
    fs::write(
        v1.join("ReadingState.json"),
        serde_json::to_vec(&json!({ "recents": [link_s], "books": {} })).unwrap(),
    )
    .unwrap();
    // v1 按链接自身的大小（不跟随链接）计算摘要。
    let link_size = link.symlink_metadata().unwrap().len();
    assert_ne!(link_size, fs::metadata(&target).unwrap().len());
    let digest = BookId::from_content(format!("{link_s}|{link_size}").as_bytes());
    fs::write(
        v1.join("Bookmarks")
            .join(format!("{}.json", &digest.as_str()[..24])),
        serde_json::to_vec(&json!([
            { "id": "A", "path": "/p.htm", "title": "t", "addedAt": 0.0 }
        ]))
        .unwrap(),
    )
    .unwrap();
    let store = Store::open(&dir.path().join("store.sqlite")).unwrap();
    let hash = |path: &Path| fs::read(path).map(|bytes| BookId::from_content(&bytes));
    let report = store.import_v1(&v1, &hash).unwrap();
    assert_eq!(
        (report.books, report.bookmarks),
        (1, 1),
        "{:?}",
        report.skipped
    );
}

#[test]
fn library_removal_preserves_reading_state_across_reopen_and_add() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let entry = book("removed", Some(20));
    let locator = Locator::page(entry.id.clone(), "/a.htm");
    let store = Store::open(&db).unwrap();
    store.upsert_book(&entry).unwrap();
    let bookmark = store.add_bookmark(&locator, "saved").unwrap();
    store.set_position(&locator).unwrap();
    store.set_toc_expansion(&entry.id, &[2, 3]).unwrap();
    store.remove_from_library(&entry.id).unwrap();
    store.remove_from_library(&entry.id).unwrap();
    assert!(store.books().unwrap().is_empty());
    drop(store);
    assert!(
        Store::open_read_only(&db)
            .unwrap()
            .books()
            .unwrap()
            .is_empty()
    );

    let store = Store::open(&db).unwrap();
    store.upsert_book(&entry).unwrap();
    assert_eq!(store.books().unwrap(), std::slice::from_ref(&entry));
    assert_eq!(store.bookmarks(&entry.id).unwrap()[0].id, bookmark);
    assert_eq!(store.position(&entry.id).unwrap(), Some(locator));
    assert_eq!(store.toc_expansion(&entry.id).unwrap(), [2, 3]);
}

#[test]
fn registration_replaces_every_visible_conflict_and_restores_hidden_history() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let store = Store::open(&db).unwrap();
    let first = book("first", Some(123));
    let second = Book {
        path: first.path.clone(),
        ..book("second", None)
    };
    let prior = Book {
        path: first.path.clone(),
        ..book("prior", None)
    };
    // 旧版允许同路径多个可见 ID，另有已隐藏且已完成清理的历史记录。
    let sql = Connection::open(&db).unwrap();
    for saved in [&first, &second, &prior] {
        insert_legacy_book(&sql, saved);
    }
    store.remove_from_library(&prior.id).unwrap();
    store.finish_index_cleanup(&prior.id).unwrap();
    let position = Locator::page(first.id.clone(), "/p.htm");
    store.set_position(&position).unwrap();
    store.set_toc_expansion(&first.id, &[0, 4]).unwrap();
    store
        .add_bookmark_target(&position, "书签", Some("备注"), Some("a"))
        .unwrap();
    let bookmarks = store.bookmarks(&first.id).unwrap();
    let replacement = Book {
        path: first.path.clone(),
        ..book("replacement", None)
    };
    let change = store.register_book(&replacement).unwrap();
    assert_eq!(change.book, replacement);
    assert_eq!(
        change.replaced,
        [first.id.clone(), second.id.clone()].into()
    );
    assert_eq!(store.pending_index_cleanup().unwrap(), change.replaced);
    assert_eq!(store.books().unwrap(), std::slice::from_ref(&replacement));
    assert!(
        store
            .register_book(&replacement)
            .unwrap()
            .replaced
            .is_empty()
    );
    assert!(store.position(&replacement.id).unwrap().is_none());
    assert!(store.bookmarks(&replacement.id).unwrap().is_empty());
    drop(store);

    let store = Store::open(&db).unwrap();
    assert_eq!(store.pending_index_cleanup().unwrap(), change.replaced);
    let mut moved = Book {
        path: "moved.chm".into(),
        size: 11,
        mtime: 45,
        title: "新名".into(),
        added_at: 456,
        last_opened_at: None,
        ..first.clone()
    };
    let restored = store.register_book(&moved).unwrap();
    assert!(restored.replaced.is_empty());
    moved.added_at = first.added_at;
    moved.last_opened_at = first.last_opened_at;
    assert_eq!(restored.book, moved);
    assert_eq!(store.books().unwrap(), [moved.clone(), replacement]);
    assert_eq!(store.position(&first.id).unwrap(), Some(position));
    assert_eq!(store.toc_expansion(&first.id).unwrap(), [0, 4]);
    assert_eq!(store.bookmarks(&first.id).unwrap(), bookmarks);
    assert_eq!(store.pending_index_cleanup().unwrap(), [second.id].into());
    moved.last_opened_at = Some(555);
    assert_eq!(store.register_book(&moved).unwrap().book, moved);
}

#[test]
fn failed_registration_rolls_back_both_visibility_and_cleanup() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let store = Store::open(&db).unwrap();
    let old = book("old", None);
    let new = Book {
        path: old.path.clone(),
        ..book("new", None)
    };
    store.register_book(&old).unwrap();
    Connection::open(&db).unwrap().execute_batch(
        "CREATE TRIGGER reject_book BEFORE INSERT ON books BEGIN SELECT RAISE(ABORT, 'stop'); END;"
    ).unwrap();
    assert!(store.register_book(&new).is_err());
    assert_eq!(store.books().unwrap(), [old]);
    assert!(store.pending_index_cleanup().unwrap().is_empty());
    let reader = Store::open_read_only(&db).unwrap();
    assert!(matches!(
        reader.register_book(&new),
        Err(StoreError::ReadOnly)
    ));
    assert!(matches!(
        reader.finish_index_cleanup(&new.id),
        Err(StoreError::ReadOnly)
    ));
}

#[test]
fn simultaneous_registrations_are_serialized_across_connections() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let store = Store::open(&db).unwrap();
    let ready = Arc::new(Barrier::new(4));
    let threads: Vec<_> = (0..4)
        .map(|i| {
            let conn = Store::open(&db).unwrap();
            let ready = ready.clone();
            thread::spawn(move || {
                let candidate = Book {
                    path: "one.chm".into(),
                    ..book(&i.to_string(), None)
                };
                ready.wait();
                conn.register_book(&candidate).unwrap()
            })
        })
        .collect();
    let changes: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    let pending = store.pending_index_cleanup().unwrap();
    assert_eq!(pending.len(), 3);
    assert_eq!(
        pending,
        changes.into_iter().flat_map(|c| c.replaced).collect()
    );
    let books = store.books().unwrap();
    assert_eq!(books.len(), 1);
    assert!(!pending.contains(&books[0].id));
}

#[test]
fn v6_upgrade_preserves_old_hidden_records_and_queues_only_new_transitions() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let old = book("old", Some(55));
    let store = Store::open(&db).unwrap();
    store.upsert_book(&old).unwrap();
    store.remove_from_library(&old.id).unwrap();
    drop(store);
    let sql = Connection::open(&db).unwrap();
    remove_v8(&sql);
    sql.execute_batch("ALTER TABLE books DROP COLUMN cleanup_pending; PRAGMA user_version = 6;")
        .unwrap();
    let reader = Store::open_read_only(&db).unwrap();
    assert!(reader.pending_index_cleanup().unwrap().is_empty());
    assert!(reader.books().unwrap().is_empty());
    assert_eq!(reader.book_location(&old.id).unwrap(), BookLocation::Hidden);
    assert_eq!(
        sql.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap(),
        6
    );
    let store = Store::open(&db).unwrap();
    let remove = || store.remove_from_library(&old.id).unwrap();
    assert!(
        store
            .register_book_if_current(&old, None)
            .unwrap()
            .is_none()
    );
    remove();
    assert!(store.pending_index_cleanup().unwrap().is_empty());
    store.register_book(&old).unwrap();
    remove();
    remove();
    assert_eq!(
        reader.pending_index_cleanup().unwrap(),
        [old.id.clone()].into()
    );
    store.finish_index_cleanup(&old.id).unwrap();
    remove();
    assert!(store.pending_index_cleanup().unwrap().is_empty());
    store.register_book(&old).unwrap();
    remove();
    assert_eq!(
        store.pending_index_cleanup().unwrap(),
        [old.id.clone()].into()
    );
    store.upsert_book(&old).unwrap();
    assert!(store.pending_index_cleanup().unwrap().is_empty());
}

#[test]
fn conditional_open_rechecks_visibility_path_and_owner_in_the_write_transaction() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("library.db");
    let reader = Store::open(&db).unwrap();
    let writer = Store::open(&db).unwrap();
    let a = book("a", Some(12));
    let b = Book {
        path: a.path.clone(),
        ..book("b", None)
    };
    assert_eq!(
        reader.book_location(&a.id).unwrap(),
        BookLocation::Unregistered
    );
    assert_eq!(
        reader
            .register_book_if_current(&a, None)
            .unwrap()
            .unwrap()
            .book,
        a
    );
    let location = reader.book_location(&a.id).unwrap();
    assert_eq!(location, BookLocation::Visible(a.path.clone()));

    let moved = Book {
        path: "moved.chm".into(),
        ..a.clone()
    };
    writer.register_book(&moved).unwrap();
    assert!(
        reader
            .register_book_if_current(&a, Some(&a.path))
            .unwrap()
            .is_none()
    );
    assert_eq!(reader.books().unwrap(), std::slice::from_ref(&moved));
    writer.remove_from_library(&a.id).unwrap();
    for _ in 0..2 {
        assert_eq!(reader.book_location(&a.id).unwrap(), BookLocation::Hidden);
        let pending = reader.pending_index_cleanup().unwrap();
        assert!(
            reader
                .register_book_if_current(&moved, Some(&moved.path))
                .unwrap()
                .is_none()
        );
        assert_eq!(reader.pending_index_cleanup().unwrap(), pending);
        writer.finish_index_cleanup(&a.id).unwrap();
    }
    writer.register_book(&a).unwrap();
    assert!(reader.register_book_if_current(&b, None).unwrap().is_none());
    assert_eq!(reader.books().unwrap(), std::slice::from_ref(&a));
    assert!(reader.pending_index_cleanup().unwrap().is_empty());
    let canonical = Book {
        path: "canonical.chm".into(),
        ..a.clone()
    };
    assert_eq!(
        reader
            .register_book_if_current(&canonical, Some(&a.path))
            .unwrap()
            .unwrap()
            .book,
        canonical
    );
    let readonly = Store::open_read_only(&db).unwrap();
    assert_eq!(
        readonly.book_location(&a.id).unwrap(),
        BookLocation::Visible(canonical.path)
    );
    assert!(matches!(
        readonly.register_book_if_current(&a, None),
        Err(StoreError::ReadOnly)
    ));
}

#[test]
fn stalled_import_skips_newly_claimed_path_but_imports_unrelated_books() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("library.db");
    let store = Store::open(&db).unwrap();
    let writer = Store::open(&db).unwrap();
    let path = dir.path().join("a.chm");
    let other = dir.path().join("other.chm");
    fs::write(&path, b"old").unwrap();
    fs::write(&other, b"other").unwrap();
    fs::write(
        dir.path().join("ReadingState.json"),
        serde_json::to_vec(&json!({
            "recents": [path, other]
        }))
        .unwrap(),
    )
    .unwrap();
    let winner = Book {
        path: path.canonicalize().unwrap(),
        ..book("winner", None)
    };
    let report = store
        .import_v1(dir.path(), &|file| {
            let hash = BookId::from_content(&fs::read(file)?);
            if hash == BookId::from_content(b"old") {
                // 回调尚未退出时，另一连接必须可以完成登记，同一连接也能读取。
                writer.register_book(&winner).unwrap();
                assert_eq!(store.books().unwrap(), std::slice::from_ref(&winner));
            }
            Ok(hash)
        })
        .unwrap();
    assert_eq!((report.books, report.skipped.len()), (1, 1));
    assert_eq!(
        store.book_location(&BookId::from_content(b"old")).unwrap(),
        BookLocation::Unregistered
    );
    assert_eq!(store.books().unwrap().len(), 2);
    assert!(store.pending_index_cleanup().unwrap().is_empty());
}

#[test]
fn failed_toc_migration_rolls_back_the_open_and_preserves_both_books() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("library.db");
    let store = Store::open(&db).unwrap();
    let old = book("old", Some(8));
    let new = Book {
        path: old.path.clone(),
        ..book("new", Some(15))
    };
    store.register_book(&new).unwrap();
    let position = Locator::page(new.id.clone(), "/p.htm");
    store.set_position(&position).unwrap();
    store.register_book(&old).unwrap();
    let sql = Connection::open(&db).unwrap();
    sql.execute(
        "INSERT INTO v1_toc_expansion (book_id, node_ids) VALUES (?1, '[\"0\"]')",
        [new.id.as_str()],
    )
    .unwrap();
    sql.execute_batch("CREATE TRIGGER reject_toc BEFORE INSERT ON toc_expansion BEGIN SELECT RAISE(ABORT, 'stop'); END;").unwrap();
    let open = || {
        let revision = store.library_revision()?;
        let expanded = store.prepare_v1_toc(&new.id, |_| Some(vec![0]))?;
        store.register_book_since(
            revision,
            &new,
            RegistrationKind::Open(None),
            expanded.as_deref(),
        )
    };
    let before = store.library_revision().unwrap();
    let result = open();
    assert!(matches!(result, Err(StoreError::Database(_))));
    assert_eq!(store.books().unwrap(), std::slice::from_ref(&old));
    assert_eq!(
        store.pending_index_cleanup().unwrap(),
        [new.id.clone()].into()
    );
    assert_eq!(store.position(&new.id).unwrap(), Some(position));
    assert!(store.registration_current(before, &new).unwrap());
    sql.execute_batch("DROP TRIGGER reject_toc").unwrap();
    assert_eq!(open().unwrap().unwrap().replaced, [old.id].into());
    assert_eq!(store.toc_expansion(&new.id).unwrap(), [0]);
}

#[test]
fn v7_read_only_and_upgrade_keep_visible_hidden_and_pending_states() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("library.db");
    let visible = book("visible", Some(20));
    let hidden = book("hidden", None);
    let pending = book("pending", None);
    {
        let store = Store::open(&db).unwrap();
        for item in [&visible, &hidden, &pending] {
            store.register_book(item).unwrap();
        }
        store.remove_from_library(&hidden.id).unwrap();
        store.finish_index_cleanup(&hidden.id).unwrap();
        store.remove_from_library(&pending.id).unwrap();
    }
    let sql = Connection::open(&db).unwrap();
    remove_v8(&sql);
    sql.execute_batch("PRAGMA user_version = 7;").unwrap();
    let version = || {
        sql.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap()
    };
    let check = |store: &Store| {
        assert_eq!(store.books().unwrap(), std::slice::from_ref(&visible));
        assert_eq!(
            store.book_location(&hidden.id).unwrap(),
            BookLocation::Hidden
        );
        assert_eq!(
            store.book_location(&pending.id).unwrap(),
            BookLocation::Hidden
        );
        assert_eq!(
            store.pending_index_cleanup().unwrap(),
            [pending.id.clone()].into()
        );
    };
    let reader = Store::open_read_only(&db).unwrap();
    check(&reader);
    assert!(matches!(
        reader.library_revision(),
        Err(StoreError::ReadOnly)
    ));
    assert_eq!(version(), 7);
    let store = Store::open(&db).unwrap();
    assert_eq!(version(), 10);
    check(&store);
    let start = store.library_revision().unwrap();
    let writer = Store::open(&db).unwrap();
    writer.remove_from_library(&visible.id).unwrap();
    writer.register_book(&visible).unwrap();
    writer
        .register_book_if_current(&visible, Some(&visible.path))
        .unwrap()
        .unwrap();
    // 后续正常打开不能覆盖更早的移出、重加记录。
    assert!(
        store
            .register_book_since(start, &visible, RegistrationKind::Open(None), None)
            .unwrap()
            .is_none()
    );
    check(&reader);
}

#[test]
fn converted_toc_never_overrides_a_user_edit_or_commits_for_a_stale_registration() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("library.db");
    let store = Store::open(&db).unwrap();
    let writer = Store::open(&db).unwrap();
    let a = book("a", None);
    store.register_book(&a).unwrap();
    Connection::open(&db)
        .unwrap()
        .execute(
            "INSERT INTO v1_toc_expansion (book_id, node_ids) VALUES (?1, '[\"0\"]')",
            [a.id.as_str()],
        )
        .unwrap();
    let attempt = |concurrent: &dyn Fn()| {
        let start = store.library_revision().unwrap();
        let expanded = store
            .prepare_v1_toc(&a.id, |_| {
                concurrent();
                Some(vec![0])
            })
            .unwrap();
        store
            .register_book_since(start, &a, RegistrationKind::Open(None), expanded.as_deref())
            .unwrap()
    };
    assert!(attempt(&|| writer.remove_from_library(&a.id).unwrap()).is_none());
    assert!(store.toc_expansion(&a.id).unwrap().is_empty());
    assert_eq!(
        store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
    writer.register_book(&a).unwrap();
    assert!(attempt(&|| writer.set_toc_expansion(&a.id, &[3, 4]).unwrap()).is_some());
    assert_eq!(store.toc_expansion(&a.id).unwrap(), [3, 4]);
}

#[test]
fn first_read_rolls_back_time_on_position_error_and_allows_retry() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let store = Store::open(&db).unwrap();
    let saved = store
        .register_book(&book("preview", Some(12)))
        .unwrap()
        .book;
    let revision = store.library_revision().unwrap();
    let old = Locator::page(saved.id.clone(), "/old.htm");
    let new = Locator::page(saved.id.clone(), "/new.htm");
    store.set_position(&old).unwrap();
    let sql = Connection::open(&db).unwrap();
    sql.execute_batch(
        "CREATE TRIGGER reject_position BEFORE UPDATE ON positions
         BEGIN SELECT RAISE(ABORT, 'write failed'); END;",
    )
    .unwrap();
    let commit = || store.set_first_read_position(revision, &saved.path, &new);
    assert!(commit().is_err());
    let reader = Store::open_read_only(&db).unwrap();
    assert_eq!(reader.books().unwrap(), std::slice::from_ref(&saved));
    assert_eq!(reader.position(&saved.id).unwrap(), Some(old));
    sql.execute_batch("DROP TRIGGER reject_position").unwrap();
    assert!(commit().unwrap());
    assert!(reader.books().unwrap()[0].last_opened_at.unwrap() > 12);
    assert_eq!(reader.position(&saved.id).unwrap(), Some(new));
}
