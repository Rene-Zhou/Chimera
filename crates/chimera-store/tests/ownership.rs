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
use tempfile::tempdir;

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

fn paths(root: &Path) -> (PathBuf, PathBuf) {
    fs::create_dir(root.join("sub")).unwrap();
    (root.join("book.chm"), root.join("sub/../book.chm"))
}

fn hash(path: &Path) -> std::io::Result<BookId> {
    Ok(BookId::from_content(&fs::read(path)?))
}

#[test]
fn import_replaces_all_legacy_spellings_and_invalidates_departed_ids() {
    for version in [6, 7] {
        let tmp = tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (p, alias) = paths(&root);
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
        let root = tmp.path().canonicalize().unwrap();
        let db = root.join("library.db");
        let (p, alias) = paths(&root);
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
    let root = tmp.path().canonicalize().unwrap();
    let db = root.join("library.db");
    let (p, alias) = paths(&root);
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
    assert_eq!(store.books().unwrap(), [a.clone()]);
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
    let root = tmp.path().canonicalize().unwrap();
    let db = root.join("library.db");
    let (p, alias) = paths(&root);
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
    let root = tmp.path().canonicalize().unwrap();
    let (p, alias) = paths(&root);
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
    let root = tmp.path().canonicalize().unwrap();
    let db = root.join("library.db");
    let (p, alias) = paths(&root);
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
        DROP TABLE library_canonical;",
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
    let root = tmp.path().canonicalize().unwrap();
    let db = root.join("library.db");
    let (p, alias) = paths(&root);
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
    let root = tmp.path().canonicalize().unwrap();
    let db = root.join("library.db");
    let (p, alias) = paths(&root);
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
            let root = tmp.path().canonicalize().unwrap();
            let db = root.join("library.db");
            let (p, old_path) = paths(&root);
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
