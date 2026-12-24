//! 使用发行前的真实迁移和跨升级存活的 SQLite 连接，不依赖现有用户书库。
mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Barrier;

use chimera_locator::{BookId, Locator};
use chimera_store::{Book, BookLocation, RegistrationKind, Store};
use common::{bytes, insert_legacy_book};
use rusqlite::{Connection, params};
use serde_json::json;
use tempfile::{TempDir, tempdir};

fn legacy(db: &Path, version: u32) -> Connection {
    let connection = Connection::open(db).unwrap();
    connection
        .execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")
        .unwrap();
    for migration in [
        include_str!("../src/migrations/001_initial.sql"),
        include_str!("../src/migrations/002_v1_import.sql"),
        include_str!("../src/migrations/003_library_visibility.sql"),
        include_str!("../src/migrations/004_visible_recents.sql"),
        include_str!("../src/migrations/005_bookmark_notes.sql"),
        include_str!("../src/migrations/006_bookmark_query.sql"),
        include_str!("../src/migrations/007_index_cleanup.sql"),
    ]
    .iter()
    .take(version as usize)
    {
        connection.execute_batch(migration).unwrap();
    }
    connection
        .pragma_update(None, "user_version", version)
        .unwrap();
    connection
}

fn book(name: &str, path: &Path) -> Book {
    Book {
        id: BookId::from_content(name.as_bytes()),
        path: path.to_owned(),
        title: name.to_owned(),
        size: name.len() as u64,
        mtime: 1,
        added_at: 2,
        last_opened_at: Some(3),
    }
}

fn paths(tmp: &TempDir) -> (PathBuf, PathBuf, PathBuf) {
    // Windows 在 canonicalize 返回的 verbatim 路径上 join 会消去 “sub/..”。
    // 从原始临时目录拼旧版别名，另用规范路径模拟新版打开的文件。
    let root = tmp.path().canonicalize().unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    let p = root.join("book.chm");
    let alias = tmp.path().join("sub/../book.chm");
    assert_ne!(bytes(&alias), bytes(&p));
    assert_eq!(alias.parent().unwrap().canonicalize().unwrap(), root);
    (root, p, alias)
}

fn hash(path: &Path) -> std::io::Result<BookId> {
    Ok(BookId::from_content(&fs::read(path)?))
}

#[test]
fn import_replaces_all_legacy_spellings_and_invalidates_departed_ids() {
    for version in [6, 7] {
        let tmp = tempdir().unwrap();
        let (root, p, alias) = paths(&tmp);
        let db = root.join("library.db");
        let old = legacy(&db, version);
        let a = book("A", &alias);
        let c = book("C", &p);
        insert_legacy_book(&old, &a);
        insert_legacy_book(&old, &c);
        fs::write(&p, "B").unwrap();
        let reader = Store::open_read_only(&db).unwrap();
        assert_eq!(reader.books().unwrap().len(), 2);
        let store = Store::open(&db).unwrap();
        let pos = Locator::page(a.id.clone(), "/kept.htm");
        store.set_position(&pos).unwrap();
        let start = store.library_revision().unwrap();
        fs::write(
            root.join("ReadingState.json"),
            json!({"recents":[alias]}).to_string(),
        )
        .unwrap();
        let writer = Store::open(&db).unwrap();
        let report = writer.import_v1(&root, &hash).unwrap();
        assert_eq!((report.books, report.skipped.len()), (1, 0));
        let visible = reader.books().unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, hash(&p).unwrap());
        assert_eq!(visible[0].path, p);
        assert_eq!(
            store.pending_index_cleanup().unwrap(),
            [a.id.clone(), c.id.clone()].into()
        );
        assert_eq!(store.position(&a.id).unwrap(), Some(pos));
        for item in [&a, &c] {
            let moved = Book {
                path: root.join("q.chm"),
                ..item.clone()
            };
            assert!(
                store
                    .register_book_since(start, &moved, RegistrationKind::Add, None)
                    .unwrap()
                    .is_none()
            );
        }
        assert_eq!(Store::open(&db).unwrap().books().unwrap(), visible);
    }
}

#[test]
fn missing_legacy_file_still_invalidates_requests_at_the_original_location() {
    for remove in [true, false] {
        let tmp = tempdir().unwrap();
        let (root, p, alias) = paths(&tmp);
        let db = root.join("library.db");
        let old = legacy(&db, 7);
        let b = book("B", &alias);
        insert_legacy_book(&old, &b);
        let store = Store::open(&db).unwrap();
        let writer = Store::open(&db).unwrap();
        let revision = store.library_revision().unwrap();
        if remove {
            writer.remove_from_library(&b.id).unwrap();
        } else {
            writer.upsert_book(&book("B", &root.join("q.chm"))).unwrap();
        }
        assert!(
            !store
                .registration_current(revision, &book("A", &p))
                .unwrap()
        );
        assert_eq!(
            store.pending_index_cleanup().unwrap().contains(&b.id),
            remove
        );
    }
}

#[test]
fn visible_legacy_alias_blocks_an_identity_claim_and_allows_same_book_tabs() {
    let tmp = tempdir().unwrap();
    let (root, p, alias) = paths(&tmp);
    let db = root.join("library.db");
    fs::write(&p, "A").unwrap();
    let old = legacy(&db, 7);
    insert_legacy_book(&old, &book("A", &alias));
    let store = Store::open(&db).unwrap();
    let writer = Store::open(&db).unwrap();
    let start = store.library_revision().unwrap();
    let a = book("A", &p);
    assert!(
        store
            .register_book_if_current(&book("B", &p), None)
            .unwrap()
            .is_none()
    );
    for (connection, kind) in [
        (&writer, RegistrationKind::Open(Some(&alias))),
        (&store, RegistrationKind::Follow(Some(&alias))),
    ] {
        assert!(
            connection
                .register_book_since(start, &a, kind, None)
                .unwrap()
                .is_some()
        );
    }
    assert_eq!(store.books().unwrap(), std::slice::from_ref(&a));
    writer.remove_from_library(&a.id).unwrap();
    writer.upsert_book(&book("A", &alias)).unwrap();
    writer
        .register_book_if_current(&a, Some(&p))
        .unwrap()
        .unwrap();
    assert!(
        store
            .register_book_since(start, &a, RegistrationKind::Open(None), None)
            .unwrap()
            .is_none()
    );
    assert!(store.pending_index_cleanup().unwrap().is_empty());
}

#[test]
fn concurrent_upserts_have_one_canonical_owner_and_queue_every_loser() {
    let tmp = tempdir().unwrap();
    let (root, p, alias) = paths(&tmp);
    let db = root.join("library.db");
    fs::write(&p, "A").unwrap();
    let store = Store::open(&db).unwrap();
    let start = store.library_revision().unwrap();
    let ready = Barrier::new(4);
    let candidates = [
        book("A", &alias),
        book("B", &p),
        book("C", &alias),
        book("D", &p),
    ];
    std::thread::scope(|scope| {
        for item in &candidates {
            let ready = &ready;
            let writer = Store::open(&db).unwrap();
            scope.spawn(move || {
                ready.wait();
                writer.upsert_book(item).unwrap();
            });
        }
    });
    let visible = store.books().unwrap();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].path, p);
    let mut pending = store.pending_index_cleanup().unwrap();
    assert_eq!(pending.len(), 3);
    assert!(pending.insert(visible[0].id.clone()));
    assert_eq!(
        pending,
        candidates.iter().map(|book| book.id.clone()).collect()
    );
    assert!(
        !store
            .registration_current(start, &book("unknown", &p))
            .unwrap()
    );
}

#[test]
fn live_v7_writer_invalidates_in_flight_requests_across_upgrade() {
    let tmp = tempdir().unwrap();
    let (root, p, alias) = paths(&tmp);
    fs::write(&p, "B").unwrap();
    let db = root.join("library.db");
    let old = legacy(&db, 7);
    let store = Store::open(&db).unwrap();
    let start = store.library_revision().unwrap();
    let b = book("B", &alias);
    insert_legacy_book(&old, &b);
    let a = book("A", &p);
    assert!(
        store
            .register_book_since(start, &a, RegistrationKind::Open(None), None)
            .unwrap()
            .is_none()
    );
    assert!(store.pending_index_cleanup().unwrap().is_empty());
    assert!(store.register_book_if_current(&a, None).unwrap().is_none());
    let start = store.library_revision().unwrap();
    old.execute(
        "UPDATE books SET in_library=0, cleanup_pending=1 WHERE id=?1",
        [b.id.as_str()],
    )
    .unwrap();
    old.execute(
        "UPDATE books SET in_library=1, cleanup_pending=0 WHERE id=?1",
        [b.id.as_str()],
    )
    .unwrap();
    let fresh = store.library_revision().unwrap();
    assert!(
        store
            .register_book_since(fresh, &book("B", &p), RegistrationKind::Open(None), None)
            .unwrap()
            .is_some()
    );
    assert!(!store.registration_current(start, &book("B", &p)).unwrap());
    let start = store.library_revision().unwrap();
    old.execute(
        "UPDATE books SET path=?1 WHERE id=?2",
        params![bytes(&root.join("q.chm")), b.id.as_str()],
    )
    .unwrap();
    assert!(!store.registration_current(start, &a).unwrap());
}

#[test]
fn external_conflict_on_a_second_copy_is_not_bypassed_by_a_batch_insert() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let db = root.join("library.db");
    let p = root.join("one.chm");
    let q = root.join("two.chm");
    fs::write(&p, "A").unwrap();
    fs::write(&q, "A").unwrap();
    fs::write(
        root.join("ReadingState.json"),
        json!({
            "recents": [p,q], "books": {(q.to_str().unwrap()): {"lastPath":"/stale.htm"}}
        })
        .to_string(),
    )
    .unwrap();
    let store = Store::open(&db).unwrap();
    let writer = Store::open(&db).unwrap();
    let start = store.library_revision().unwrap();
    writer.register_book(&book("B", &q)).unwrap();
    let report = store.import_v1_since(start, &root, &hash).unwrap();
    assert_eq!(
        (report.books, report.positions, report.skipped.len()),
        (1, 0, 1)
    );
    assert_eq!(
        store.book_location(&hash(&p).unwrap()).unwrap(),
        BookLocation::Visible(p)
    );
    assert_eq!(
        store.book_location(&book("B", &q).id).unwrap(),
        BookLocation::Visible(q)
    );
}

#[test]
fn early_v8_reopens_without_losing_revisions_and_late_old_writes_roll_back() {
    let tmp = tempdir().unwrap();
    let (root, p, alias) = paths(&tmp);
    let db = root.join("library.db");
    let mut old = legacy(&db, 7);
    fs::write(&p, "A").unwrap();
    let a = book("A", &p);
    let store = Store::open(&db).unwrap();
    let start = store.library_revision().unwrap();
    store.register_book(&a).unwrap();
    drop(store);
    // 最早的 008 仅有变更表及其索引。
    old.execute_batch(
        "DROP TRIGGER library_legacy_insert;
        DROP TRIGGER library_legacy_update;
        DROP TABLE library_canonical;
        PRAGMA user_version = 8;",
    )
    .unwrap();
    old.execute("UPDATE books SET path=?1", [bytes(&alias)])
        .unwrap();
    let store = Store::open(&db).unwrap();
    let again = Store::open(&db).unwrap();
    assert!(!store.registration_current(start, &a).unwrap());
    let current = again.library_revision().unwrap();
    let tx = old.transaction().unwrap();
    insert_legacy_book(&tx, &book("B", &p));
    tx.rollback().unwrap();
    old.execute("UPDATE books SET last_opened_at = 7", [])
        .unwrap();
    assert!(store.registration_current(current, &a).unwrap());
    assert!(
        store
            .register_book_if_current(&book("B", &p), None)
            .unwrap()
            .is_none()
    );
    assert_eq!(store.books().unwrap()[0].path, alias);
    let saved = again
        .register_book_since(current, &a, RegistrationKind::Open(None), None)
        .unwrap()
        .unwrap()
        .book;
    assert_eq!(saved.path, p);
    assert!(store.registration_current(current, &a).unwrap());
    old.execute("UPDATE books SET in_library=0", []).unwrap();
    assert!(!store.registration_current(current, &a).unwrap());
}

#[test]
fn batch_does_not_override_a_concurrent_move_or_relocate_unrelated_existing_copies() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let db = root.join("library.db");
    let p = root.join("book.chm");
    let q = root.join("q.chm");
    let r = root.join("r.chm");
    let other = root.join("other.chm");
    let copy = root.join("copy.chm");
    let store = Store::open(&db).unwrap();
    let writer = Store::open(&db).unwrap();
    let a = book("A", &p);
    let c = book("C", &other);
    store.register_book(&a).unwrap();
    store.register_book(&c).unwrap();
    fs::write(&p, "B").unwrap();
    fs::write(&q, "A").unwrap();
    fs::write(&r, "A").unwrap();
    fs::write(&other, "C").unwrap();
    fs::write(&copy, "C").unwrap();
    fs::write(
        root.join("ReadingState.json"),
        json!({
            "recents": [p, q, copy],
            "books": {
                (p.to_str().unwrap()): {"lastPath":"/b.htm"},
                (q.to_str().unwrap()): {"lastPath":"/a.htm"},
                (copy.to_str().unwrap()): {"lastPath":"/c.htm"}
            }
        })
        .to_string(),
    )
    .unwrap();
    let start = store.library_revision().unwrap();
    writer.upsert_book(&book("A", &r)).unwrap();
    let report = store.import_v1_since(start, &root, &hash).unwrap();
    assert_eq!(
        (report.books, report.positions, report.skipped.len()),
        (0, 1, 2)
    );
    assert_eq!(
        store.book_location(&a.id).unwrap(),
        BookLocation::Visible(r)
    );
    assert_eq!(
        store.book_location(&c.id).unwrap(),
        BookLocation::Visible(other)
    );
    assert_eq!(store.position(&a.id).unwrap(), None);
    assert_eq!(
        store.position(&c.id).unwrap(),
        Some(Locator::page(c.id, "/c.htm"))
    );
    assert!(store.pending_index_cleanup().unwrap().is_empty());
}

#[test]
fn unavailable_legacy_alias_cannot_lose_a_departure_when_the_parent_disappears() {
    let tmp = tempdir().unwrap();
    let (root, p, alias) = paths(&tmp);
    let db = root.join("library.db");
    let old = legacy(&db, 7);
    let a = book("A", &alias);
    insert_legacy_book(&old, &a);
    fs::write(&p, "B").unwrap();
    let store = Store::open(&db).unwrap();
    let start = store.library_revision().unwrap();
    fs::remove_dir(root.join("sub")).unwrap();
    store.remove_from_library(&a.id).unwrap();
    assert!(!store.registration_current(start, &book("B", &p)).unwrap());
}

#[cfg(unix)]
#[test]
fn dangling_legacy_link_does_not_let_an_old_open_claim_its_target() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let db = root.join("library.db");
    let p = root.join("book.chm");
    let link = root.join("link.chm");
    std::os::unix::fs::symlink("book.chm", &link).unwrap();
    let old = legacy(&db, 7);
    let a = book("A", &link);
    insert_legacy_book(&old, &a);
    fs::write(&p, "B").unwrap();
    let store = Store::open(&db).unwrap();
    let start = store.library_revision().unwrap();
    fs::rename(&p, root.join("moved.chm")).unwrap();
    store.remove_from_library(&a.id).unwrap();
    assert!(!store.registration_current(start, &book("B", &p)).unwrap());
}

#[test]
fn direct_registration_uses_the_same_owner_and_change_key_as_upsert() {
    let tmp = tempdir().unwrap();
    let (root, p, alias) = paths(&tmp);
    let db = root.join("library.db");
    fs::write(&p, "A").unwrap();
    let store = Store::open(&db).unwrap();
    let writer = Store::open(&db).unwrap();
    let a = book("A", &p);
    store.upsert_book(&a).unwrap();
    let start = store.library_revision().unwrap();
    fs::write(&p, "B").unwrap();
    let change = writer.register_book(&book("B", &alias)).unwrap();
    assert_eq!(change.replaced, [a.id].into());
    assert_eq!(change.book.path, p);
    assert_eq!(store.pending_index_cleanup().unwrap(), change.replaced);
    assert!(!store.registration_current(start, &book("C", &p)).unwrap());
    assert_eq!(store.books().unwrap(), [change.book]);
}

#[test]
fn old_departures_reject_all_three_intents_but_leave_unrelated_opens_valid() {
    for alias in [false, true] {
        for remove in [false, true] {
            let tmp = tempdir().unwrap();
            let (root, p, old_path) = paths(&tmp);
            let db = root.join("library.db");
            let old = legacy(&db, 7);
            let b = book("B", if alias { &old_path } else { &p });
            insert_legacy_book(&old, &b);
            let q = root.join("moved.chm");
            let r = root.join("copy.chm");
            fs::write(&p, "A").unwrap();
            fs::write(&q, "B").unwrap();
            fs::write(&r, "A").unwrap();
            insert_legacy_book(&old, &book("A", &r));
            let store = Store::open(&db).unwrap();
            let writer = Store::open(&db).unwrap();
            let start = store.library_revision().unwrap();
            if remove {
                writer.remove_from_library(&b.id).unwrap();
            } else {
                writer.register_book(&book("B", &q)).unwrap();
            }
            let before = store.books().unwrap();
            let pending = store.pending_index_cleanup().unwrap();
            for (name, kind) in [
                ("C", RegistrationKind::Open(None)),
                ("C", RegistrationKind::Add),
                ("A", RegistrationKind::Add),
            ] {
                assert!(
                    store
                        .register_book_since(start, &book(name, &p), kind, None)
                        .unwrap()
                        .is_none()
                );
            }
            assert_eq!(store.books().unwrap(), before);
            assert_eq!(store.pending_index_cleanup().unwrap(), pending);
            assert!(
                store
                    .register_book_since(
                        start,
                        &book("A", &r),
                        RegistrationKind::Follow(Some(&r)),
                        None
                    )
                    .unwrap()
                    .is_some()
            );
        }
    }
}

// 2deab553 的 008 只有变更表。保留这个连接，升级后仍按原生路径字节替换，
// 并照旧记录自己的版本。两个 ID 均首次登记，走旧 upsert 的 INSERT 分支。
fn early_v8(db: &Path) -> Connection {
    let connection = legacy(db, 7);
    connection
        .execute_batch(
            "CREATE TABLE library_changes (
            revision INTEGER PRIMARY KEY AUTOINCREMENT,
            book_id TEXT NOT NULL, path_hash BLOB NOT NULL,
            shared_open INTEGER NOT NULL CHECK (shared_open IN (0, 1)),
            UNIQUE (book_id, path_hash, shared_open)
         ) STRICT;
         CREATE INDEX library_changes_path ON library_changes (path_hash, revision);
         PRAGMA user_version = 8;",
        )
        .unwrap();
    connection
}

fn old_register(old: &mut Connection, item: &Book) {
    use sha2::{Digest, Sha256};
    let tx = old
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .unwrap();
    let path = bytes(&item.path);
    let mut replaced = tx
        .prepare(
            "UPDATE books SET in_library = 0, cleanup_pending = 1
         WHERE path = ?1 AND id <> ?2 AND in_library = 1 RETURNING id",
        )
        .unwrap()
        .query_map(params![path, item.id.as_str()], |row| {
            row.get::<_, String>(0)
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    insert_legacy_book(&tx, item);
    replaced.push(item.id.to_string());
    for id in replaced {
        tx.execute(
            "INSERT OR REPLACE INTO library_changes (book_id, path_hash, shared_open)
             VALUES (?1, ?2, 0)",
            params![id, Sha256::digest(&path).as_slice()],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

// 新版首次读取会修复冲突，先在旧连接确认同一文件有几条可见登记、几种路径字节。
fn assert_old_claims(old: &Connection, a: &Book, b: &Book, alias: bool) {
    assert_eq!(a.path.canonicalize().unwrap(), b.path);
    let claims: (u32, u32, bool) = old
        .query_row(
            "SELECT COUNT(*), COUNT(DISTINCT path), EXISTS (SELECT 1 FROM library_recheck)
             FROM books WHERE in_library = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(claims, if alias { (2, 2, true) } else { (1, 1, true) });
}

fn cross_version(tmp: &TempDir, alias: bool) -> (Store, Book, Book) {
    let (root, p, spelling) = paths(tmp);
    let db = root.join("library.db");
    let q = root.join("moved.chm");
    let mut old = early_v8(&db);
    fs::write(
        &p,
        include_bytes!("../../../fixtures/chm-built/chmcmd/basic-utf8.chm"),
    )
    .unwrap();
    let mut a = book("A", if alias { &spelling } else { &p });
    a.id = hash(&a.path).unwrap();
    a.size = fs::metadata(&p).unwrap().len();
    old_register(&mut old, &a);
    let store = Store::open(&db).unwrap();
    let position = Locator::page(a.id.clone(), "/kept.htm");
    store.set_position(&position).unwrap();
    store
        .add_bookmark_with_note(&position, "书签", Some("保留"))
        .unwrap();
    let stale = store.library_revision().unwrap();
    fs::rename(&p, &q).unwrap();
    fs::write(
        &p,
        include_bytes!("../../../fixtures/chm-built/chmcmd/anchors.chm"),
    )
    .unwrap();
    let mut b = book("B", &p);
    b.id = hash(&p).unwrap();
    b.size = fs::metadata(&p).unwrap().len();
    old_register(&mut old, &b);
    assert_old_claims(&old, &a, &b, alias);
    assert!(
        store
            .register_book_since(
                stale,
                &Book {
                    path: p,
                    ..a.clone()
                },
                RegistrationKind::Open(None),
                None
            )
            .unwrap()
            .is_none()
    );
    a.path = q;
    (store, a, b)
}

#[test]
fn cross_version_canonical_control() {
    let tmp = tempdir().unwrap();
    let (store, a, b) = cross_version(&tmp, false);
    assert_eq!(store.books().unwrap(), [b]);
    assert_eq!(store.pending_index_cleanup().unwrap(), [a.id].into());
}

#[test]
fn cross_version_live_alias_has_one_owner_and_allows_identity_opens() {
    let tmp = tempdir().unwrap();
    let (store, a, b) = cross_version(&tmp, true);
    assert_eq!(store.books().unwrap(), std::slice::from_ref(&b));
    assert_eq!(store.pending_index_cleanup().unwrap(), [a.id].into());
    let start = store.library_revision().unwrap();
    for _ in 0..2 {
        store
            .register_book_since(start, &b, RegistrationKind::Follow(Some(&b.path)), None)
            .unwrap()
            .unwrap();
    }
}

#[test]
fn cross_version_reopen_repairs_existing_aliases() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (store, a, b) = cross_version(&tmp, true);
    drop(store);
    let writer = Store::open(&root.join("library.db")).unwrap();
    assert_eq!(writer.pending_index_cleanup().unwrap(), [a.id].into());
    assert_eq!(writer.books().unwrap(), [b]);
}

fn import_pair(root: &Path, store: &Store, a: &Book, b: &Book, reverse: bool) {
    let paths = if reverse {
        [&b.path, &a.path]
    } else {
        [&a.path, &b.path]
    };
    fs::write(
        root.join("ReadingState.json"),
        json!({"recents":paths}).to_string(),
    )
    .unwrap();
    let report = store.import_v1(root, &hash).unwrap();
    assert_eq!(report, chimera_store::V1ImportReport::default());
}

#[test]
fn cross_version_import_recovers_both_existing_ids_in_either_order() {
    for reverse in [false, true] {
        for restart in [false, true] {
            let tmp = tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let (mut store, a, b) = cross_version(&tmp, true);
            let marks = store.bookmarks(&a.id).unwrap();
            if restart {
                store = Store::open(&root.join("library.db")).unwrap();
                store.finish_index_cleanup(&a.id).unwrap();
            }
            import_pair(&root, &store, &a, &b, reverse);
            assert_eq!(
                store.book_location(&a.id).unwrap(),
                BookLocation::Visible(a.path.clone())
            );
            assert_eq!(
                store.book_location(&b.id).unwrap(),
                BookLocation::Visible(b.path.clone())
            );
            assert!(store.pending_index_cleanup().unwrap().is_empty());
            assert_eq!(
                store.position(&a.id).unwrap(),
                Some(Locator::page(a.id.clone(), "/kept.htm"))
            );
            assert_eq!(store.bookmarks(&a.id).unwrap(), marks);
            let saved = store
                .books()
                .unwrap()
                .into_iter()
                .find(|item| item.id == a.id)
                .unwrap();
            assert_eq!(
                (saved.added_at, saved.last_opened_at),
                (a.added_at, a.last_opened_at)
            );
            store
                .register_book_if_current(&b, Some(&b.path))
                .unwrap()
                .unwrap();
            import_pair(&root, &store, &a, &b, !reverse);
            assert_eq!(store.books().unwrap().len(), 2);
        }
    }
}

#[test]
fn duplicate_owners_preexisting_at_upgrade_require_content_evidence() {
    for version in [6, 7, 8] {
        for marked in [false, true] {
            let tmp = tempdir().unwrap();
            let (root, p, alias) = paths(&tmp);
            let db = root.join("library.db");
            let old = if version == 8 {
                early_v8(&db)
            } else {
                legacy(&db, version)
            };
            let mut a = book("A", if marked { &p } else { &alias });
            let b = book("B", &p);
            // A 的时间更新，大小和 mtime 与 B 相同。
            a.last_opened_at = Some(999);
            insert_legacy_book(&old, &a);
            insert_legacy_book(&old, &b);
            if version == 8 && marked {
                old.execute_batch(
                    "CREATE TABLE library_canonical (book_id TEXT PRIMARY KEY NOT NULL) STRICT;
                     INSERT INTO library_canonical SELECT id FROM books;",
                )
                .unwrap();
            }
            fs::write(&p, "B").unwrap();
            let reader = Store::open_read_only(&db).unwrap();
            assert_eq!(reader.books().unwrap().len(), 2);
            assert!(reader.pending_index_cleanup().unwrap().is_empty());
            let writer = Store::open(&db).unwrap();
            assert_eq!(reader.books().unwrap(), std::slice::from_ref(&b));
            assert_eq!(
                reader.pending_index_cleanup().unwrap(),
                [a.id.clone()].into()
            );
            writer
                .register_book_if_current(&b, Some(&p))
                .unwrap()
                .unwrap();
            assert_eq!(hash(&p).unwrap(), b.id);
        }
    }
}

#[test]
fn unverified_conflict_defers_until_an_import_can_prove_both_paths() {
    for missing in [true, false] {
        let tmp = tempdir().unwrap();
        let (root, p, alias) = paths(&tmp);
        let db = root.join("library.db");
        let old = early_v8(&db);
        let mut a = book("A", &alias);
        let b = book("B", &p);
        insert_legacy_book(&old, &a);
        insert_legacy_book(&old, &b);
        if !missing {
            fs::write(&p, "C").unwrap();
        }
        let store = Store::open(&db).unwrap();
        assert_eq!(store.books().unwrap().len(), 2);
        assert!(store.pending_index_cleanup().unwrap().is_empty());
        a.path = root.join("moved.chm");
        fs::write(&a.path, "A").unwrap();
        fs::write(&p, "B").unwrap();
        import_pair(&root, &store, &a, &b, false);
        assert_eq!(
            store.book_location(&a.id).unwrap(),
            BookLocation::Visible(a.path)
        );
        assert_eq!(
            store.book_location(&b.id).unwrap(),
            BookLocation::Visible(p)
        );
        assert!(store.pending_index_cleanup().unwrap().is_empty());
    }
}

#[test]
fn repair_rolls_back_with_cleanup_and_retries_on_the_next_read() {
    let tmp = tempdir().unwrap();
    let (root, p, alias) = paths(&tmp);
    let db = root.join("library.db");
    let mut old = early_v8(&db);
    let a = book("A", &alias);
    let b = book("B", &p);
    fs::write(&p, "A").unwrap();
    old_register(&mut old, &a);
    let store = Store::open(&db).unwrap();
    let reader = Store::open_read_only(&db).unwrap();
    fs::write(&p, "B").unwrap();
    old_register(&mut old, &b);
    assert_old_claims(&old, &a, &b, true);
    old.execute_batch(
        "CREATE TRIGGER reject_repair BEFORE INSERT ON library_displaced
         BEGIN SELECT RAISE(ABORT, 'stop'); END;",
    )
    .unwrap();
    assert!(store.books().is_err());
    assert_eq!(reader.books().unwrap().len(), 2);
    assert!(reader.pending_index_cleanup().unwrap().is_empty());
    old.execute_batch("DROP TRIGGER reject_repair").unwrap();
    assert_eq!(store.book_location(&a.id).unwrap(), BookLocation::Hidden);
    assert_eq!(reader.books().unwrap(), [b]);
    assert_eq!(reader.pending_index_cleanup().unwrap(), [a.id].into());
}

#[test]
fn cross_version_recovery_respects_user_removal_and_newer_registrations() {
    for action in ["remove", "relocate", "occupied", "reopen", "partial"] {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (store, a, b) = cross_version(&tmp, true);
        let r = root.join("newer.chm");
        match action {
            "remove" => store.remove_from_library(&a.id).unwrap(),
            "relocate" => {
                fs::copy(&a.path, &r).unwrap();
                store
                    .register_book(&Book {
                        path: r,
                        ..a.clone()
                    })
                    .unwrap();
            }
            "occupied" => {
                store.register_book(&book("C", &a.path)).unwrap();
            }
            "reopen" => {
                store.remove_from_library(&b.id).unwrap();
                store.register_book(&b).unwrap();
            }
            "partial" => {
                fs::write(
                    root.join("ReadingState.json"),
                    json!({"recents":[a.path]}).to_string(),
                )
                .unwrap();
                store.import_v1(&root, &hash).unwrap();
                assert_eq!(store.book_location(&a.id).unwrap(), BookLocation::Hidden);
                continue;
            }
            _ => unreachable!(),
        }
        let newer = store.books().unwrap();
        let pending = store.pending_index_cleanup().unwrap();
        let reopened = Store::open(&root.join("library.db")).unwrap();
        import_pair(&root, &reopened, &a, &b, true);
        assert_eq!(reopened.books().unwrap(), newer, "{action}");
        assert_eq!(reopened.pending_index_cleanup().unwrap(), pending);
    }
}

#[test]
fn identity_open_after_reconnection_can_only_confirm_an_existing_owner() {
    let tmp = tempdir().unwrap();
    let (root, p, alias) = paths(&tmp);
    let db = root.join("library.db");
    let old = early_v8(&db);
    let mut a = book("A", &alias);
    let b = book("B", &p);
    insert_legacy_book(&old, &a);
    insert_legacy_book(&old, &b);
    let store = Store::open(&db).unwrap();
    fs::write(&p, "C").unwrap();
    assert!(
        store
            .register_book_if_current(&book("C", &p), None)
            .unwrap()
            .is_none()
    );
    fs::write(&p, "B").unwrap();
    let start = store.library_revision().unwrap();
    for _ in 0..2 {
        assert_eq!(hash(&p).unwrap(), b.id);
        store
            .register_book_since(start, &b, RegistrationKind::Follow(Some(&p)), None)
            .unwrap()
            .unwrap();
    }
    assert_eq!(store.books().unwrap(), std::slice::from_ref(&b));
    assert_eq!(
        store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
    a.path = root.join("moved.chm");
    fs::write(&a.path, "A").unwrap();
    import_pair(&root, &store, &a, &b, true);
    assert_eq!(
        store.book_location(&a.id).unwrap(),
        BookLocation::Visible(a.path)
    );
    assert!(store.pending_index_cleanup().unwrap().is_empty());
}

#[test]
fn explicit_removal_during_automatic_displacement_rejects_delayed_readdition() {
    let tmp = tempdir().unwrap();
    let (store, a, b) = cross_version(&tmp, true);
    let start = store.library_revision().unwrap();
    store.remove_from_library(&a.id).unwrap();
    assert!(
        store
            .register_book_since(start, &a, RegistrationKind::Add, None)
            .unwrap()
            .is_none()
    );
    assert!(store.registration_current(start, &b).unwrap());
    assert_eq!(store.books().unwrap(), [b]);
}
