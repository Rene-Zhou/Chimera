//! 书库与 CLI 共用的磁盘缓存。只用临时目录和合成正文。
use std::fs;
use std::path::{Path, PathBuf};

use chimera_index::{BookIndex, PageInput};
use chimera_locator::BookId;
use tempfile::tempdir;

fn directory(root: &Path, id: &BookId) -> PathBuf {
    root.join("indexes").join(id.as_str())
}

fn publish(dir: &Path, id: &BookId) -> PathBuf {
    BookIndex::create(dir, id.clone(), [Ok(page())], 1, &|_, _| {}).unwrap();
    let pointer: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("CURRENT")).unwrap()).unwrap();
    dir.join(pointer["generation"].as_str().unwrap())
}

fn page() -> PageInput {
    PageInput {
        path: "/index.htm".into(),
        text: "sample".into(),
        ..Default::default()
    }
}

#[test]
fn cleanup_only_unlinks_owned_generations_and_is_idempotent() {
    let root = tempdir().unwrap();
    let root = root.path();
    let a = BookId::from_content(b"a");
    let b = BookId::from_content(b"b");
    let dir = directory(root, &a);
    BookIndex::remove_cached(root, &a).unwrap();
    assert!(!dir.exists());
    let other = publish(&directory(root, &b), &b);
    let previous = publish(&dir, &a);
    let latest = publish(&dir, &a);
    let foreign = dir.join("gen-0123456789abcdef");
    fs::create_dir(&foreign).unwrap();
    let saved = [
        dir.join("book.chm"),
        foreign.join("notes"),
        latest.join("data/book.chm"),
        latest.join("data/0123456789abcdef0123456789abcdef.idx"),
    ];
    for path in &saved {
        fs::write(path, "keep").unwrap();
    }
    // 清单本身也不可信。即使写入 CHM 与越界路径，也不能按这些路径删除。
    let manifest = latest.join("data/.managed.json");
    let mut managed: Vec<String> = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    managed.extend(["book.chm".to_owned(), "../../book.chm".to_owned()]);
    fs::write(manifest, serde_json::to_vec(&managed).unwrap()).unwrap();
    for _ in 0..2 {
        BookIndex::remove_cached(root, &a).unwrap();
    }
    assert!(BookIndex::open(&dir).unwrap().is_none());
    assert!(!previous.exists());
    assert!(!latest.join("COMPLETE").exists());
    assert!(!latest.join("data/meta.json").exists());
    for path in &saved {
        assert_eq!(fs::read(path).unwrap(), b"keep");
    }
    assert!(other.exists());
    assert_eq!(
        BookIndex::open(&directory(root, &b))
            .unwrap()
            .unwrap()
            .book(),
        &b
    );
    publish(&dir, &a);
    assert!(saved.iter().all(|path| path.exists()));
}

#[test]
fn cleanup_refuses_foreign_or_traversing_metadata_without_deleting_data() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"owned");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    let current = dir.join("CURRENT");
    let marker = generation.join("COMPLETE");
    for file in [current.clone(), marker] {
        let bytes = fs::read(&file).unwrap();
        for (field, value) in [
            ("book", BookId::from_content(b"other").to_string()),
            ("generation", "../../outside".into()),
        ] {
            let mut meta: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            meta[field] = value.into();
            fs::write(&file, serde_json::to_vec(&meta).unwrap()).unwrap();
            assert!(BookIndex::remove_cached(root, &id).is_err());
            assert!(generation.join("data/meta.json").is_file() && current.exists());
        }
        fs::write(&file, bytes).unwrap();
    }
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!generation.exists());
}

#[cfg(unix)]
#[test]
fn cleanup_refuses_links_at_every_controlled_level() {
    use std::os::unix::fs::symlink;
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"sample");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    let outside = root.join("outside");
    for path in [
        root.join("indexes"),
        dir.clone(),
        dir.join("LOCK"),
        dir.join("USERS"),
        dir.join("CURRENT"),
        generation.clone(),
        generation.join("COMPLETE"),
        generation.join("data"),
        generation.join("data/.managed.json"),
        generation.join("data/meta.json"),
    ] {
        fs::rename(&path, &outside).unwrap();
        symlink(&outside, &path).unwrap();
        assert!(BookIndex::remove_cached(root, &id).is_err(), "{path:?}");
        assert!(outside.exists() && path.is_symlink());
        fs::remove_file(path.clone()).unwrap();
        fs::rename(&outside, &path).unwrap();
        assert!(generation.join("data/meta.json").is_file() && dir.join("CURRENT").is_file());
    }
    BookIndex::remove_cached(root, &id).unwrap();
}

#[test]
fn publication_build_and_live_readers_defer_cleanup_without_blocking_other_books() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"shared");
    let other = BookId::from_content(b"other");
    let dir = directory(root, &id);
    publish(&dir, &id);
    publish(&directory(root, &other), &other);
    let held = fs::File::open(dir.join("LOCK")).unwrap();
    held.lock_shared().unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    BookIndex::remove_cached(root, &other).unwrap();
    drop(held);
    let reader = BookIndex::open(&dir).unwrap().unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    drop(reader);
    let built = BookIndex::create(&dir, id.clone(), [Ok(page())], 1, &|_, _| {
        assert!(BookIndex::remove_cached(root, &id).is_err());
        assert!(dir.join("CURRENT").is_file());
    })
    .unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    drop(built);
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(BookIndex::open(&dir).unwrap().is_none());
}

#[test]
fn late_shared_cache_builder_reuses_the_winning_publication() {
    use std::sync::Barrier;
    let tmp = tempdir().unwrap();
    let id = BookId::from_content(b"shared");
    let dir = directory(tmp.path(), &id);
    let barrier = Barrier::new(2);
    std::thread::scope(|scope| {
        let older = scope.spawn(|| {
            BookIndex::create(&dir, id.clone(), [Ok(page())], 1, &|_, _| {
                barrier.wait();
                barrier.wait();
            })
            .unwrap()
        });
        barrier.wait();
        let newer = publish(&dir, &id);
        let current = fs::read(dir.join("CURRENT")).unwrap();
        barrier.wait();
        drop(older.join().unwrap());
        assert!(newer.exists());
        assert_eq!(fs::read(dir.join("CURRENT")).unwrap(), current);
    });
}

#[test]
fn interrupted_cleanup_without_pointer_finishes_from_markers() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"interrupted");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    fs::remove_file(dir.join("CURRENT")).unwrap();
    fs::remove_file(generation.join("data/meta.json")).unwrap();
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!generation.exists());
}

#[test]
fn legacy_cache_without_users_file_can_be_opened_and_cleaned() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"legacy");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    fs::remove_file(dir.join("USERS")).unwrap();
    let reader = BookIndex::open(&dir).unwrap().unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    drop(reader);
    fs::remove_file(dir.join("USERS")).unwrap();
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!generation.exists());
}

#[test]
fn missing_lock_does_not_discard_retry_for_unpublished_owned_data() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"lost-lock");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    fs::remove_file(dir.join("CURRENT")).unwrap();
    fs::remove_file(dir.join("LOCK")).unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    assert!(generation.exists());
    fs::File::create(dir.join("LOCK")).unwrap();
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!generation.exists());
}
