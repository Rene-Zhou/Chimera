//! 书库与 CLI 共用的磁盘缓存。只用临时目录和合成正文。
use std::fs;
use std::path::{Path, PathBuf};

use chimera_index::{BookIndex, CacheEntry, PageInput};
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
        assert!(BookIndex::open(&dir).is_err(), "{path:?}");
        assert!(
            BookIndex::lookup_cached(&dir, id.clone()).is_err(),
            "{path:?}"
        );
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

#[cfg(unix)]
#[test]
fn cache_pins_the_configured_root_but_refuses_redirects_below_it() {
    use std::os::unix::fs::symlink;

    let tmp = tempdir().unwrap();
    let root = tmp.path().join("configured");
    let real = tmp.path().join("cache");
    let other = tmp.path().join("other");
    fs::create_dir(&real).unwrap();
    fs::create_dir(&other).unwrap();
    symlink(&real, &root).unwrap();
    let id = BookId::from_content(b"root");
    let dir = directory(&root, &id);
    let built = BookIndex::create(&dir, id.clone(), [Ok(page())], 1, &|_, _| {
        fs::remove_file(&root).unwrap();
        symlink(&other, &root).unwrap();
    })
    .unwrap();
    assert!(directory(&real, &id).join("CURRENT").exists());
    assert!(!other.join("indexes").exists());
    fs::remove_file(&root).unwrap();
    symlink(&real, &root).unwrap();
    assert!(BookIndex::remove_cached(&root, &id).is_err());
    drop(built);
    assert_eq!(BookIndex::open(&dir).unwrap().unwrap().book(), &id);
    let saved = dir.join("source.chm");
    fs::write(&saved, "keep").unwrap();
    for path in [root.join("indexes"), dir.clone()] {
        let target = real.join("redirect");
        fs::rename(&path, &target).unwrap();
        symlink(&target, &path).unwrap();
        assert!(BookIndex::open(&dir).is_err());
        assert!(BookIndex::remove_cached(&root, &id).is_err());
        assert!(BookIndex::create(&dir, id.clone(), [], 0, &|_, _| {}).is_err());
        fs::remove_file(&path).unwrap();
        fs::rename(target, &path).unwrap();
    }
    BookIndex::remove_cached(&root, &id).unwrap();
    assert!(!dir.join("CURRENT").exists());
    assert_eq!(fs::read(saved).unwrap(), b"keep");
    fs::remove_file(&root).unwrap();
    symlink(tmp.path().join("unavailable"), &root).unwrap();
    assert!(BookIndex::remove_cached(&root, &id).is_err());
    assert!(BookIndex::open(&dir).is_err());
}

#[cfg(unix)]
#[test]
fn miss_rechecks_controlled_directories_before_build_and_publication() {
    use std::os::unix::fs::symlink;

    for before_build in [true, false] {
        let tmp = tempdir().unwrap();
        let root = tmp.path().join("cache");
        let outside = tmp.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let id = BookId::from_content(b"switch");
        let dir = directory(&root, &id);
        let CacheEntry::Miss(miss) = BookIndex::lookup_cached(&dir, id.clone()).unwrap() else {
            panic!("预期未命中");
        };
        let switch = || {
            fs::rename(&dir, root.join("moved")).unwrap();
            symlink(&outside, &dir).unwrap();
        };
        if before_build {
            switch();
        }
        let result = miss.create([Ok(page())], 1, &|_, _| {
            assert!(!before_build);
            switch();
        });
        assert!(result.is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }
}

#[test]
fn miss_rejects_changed_or_unusable_publications_and_releases_usage() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"invalid");
    let dir = directory(root, &id);
    let current = dir.join("CURRENT");
    let CacheEntry::Miss(miss) = BookIndex::lookup_cached(&dir, id.clone()).unwrap() else {
        panic!("预期未命中");
    };
    let winner = publish(&dir, &id);
    let before = fs::read(&current).unwrap();
    fs::remove_file(winner.join("data/meta.json")).unwrap();
    assert!(
        miss.create([Ok(page())], 1, &|_, _| panic!("不应重建"))
            .is_err()
    );
    assert_eq!(fs::read(&current).unwrap(), before);
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!winner.exists());
}

#[cfg(unix)]
#[test]
fn cleanup_rejects_hard_links_and_retries_after_unlink() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"hard-link");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    let source = root.join("source.chm");
    fs::write(&source, "keep").unwrap();
    let linked = generation.join("data/meta.json");
    fs::remove_file(&linked).unwrap();
    fs::hard_link(&source, &linked).unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    assert!(dir.join("CURRENT").exists() && linked.exists());
    fs::remove_file(linked).unwrap();
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!generation.exists());
    assert_eq!(fs::read(source).unwrap(), b"keep");
}

#[test]
fn interrupted_after_manifest_unlink_finishes_without_touching_other_files() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"partial");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    fs::remove_file(dir.join("CURRENT")).unwrap();
    let data = generation.join("data");
    for entry in fs::read_dir(&data).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let saved = data.join("book.chm");
    fs::write(&saved, "keep").unwrap();
    for _ in 0..2 {
        BookIndex::remove_cached(root, &id).unwrap();
        assert!(!generation.join("COMPLETE").exists());
        assert_eq!(fs::read(&saved).unwrap(), b"keep");
    }
}

#[test]
fn missing_or_broken_manifest_never_authorizes_deleting_possible_index_data() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"unknown");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    let data = generation.join("data");
    let manifest = data.join(".managed.json");
    let original = fs::read(&manifest).unwrap();
    let saved = data.join("book.chm");
    fs::write(&saved, "keep").unwrap();
    for active in [true, false] {
        if !active {
            fs::remove_file(dir.join("CURRENT")).unwrap();
        }
        for broken in [b"{".as_slice(), b"[]"] {
            fs::write(&manifest, broken).unwrap();
            assert!(BookIndex::remove_cached(root, &id).is_err());
            assert!(data.join("meta.json").exists() && generation.join("COMPLETE").exists());
            assert_eq!(dir.join("CURRENT").exists(), active);
        }
        fs::remove_file(&manifest).unwrap();
        assert!(BookIndex::remove_cached(root, &id).is_err());
        assert!(data.join("meta.json").exists() && generation.join("COMPLETE").exists());
    }
    fs::write(manifest, original).unwrap();
    BookIndex::remove_cached(root, &id).unwrap();
    assert_eq!(fs::read(saved).unwrap(), b"keep");
    assert!(!generation.join("COMPLETE").exists());
}

#[test]
fn cleanup_resumes_on_either_side_of_the_last_manifest_unlink() {
    for manifest_present in [true, false] {
        let tmp = tempdir().unwrap();
        let root = tmp.path();
        let id = BookId::from_content(b"retired");
        let dir = directory(root, &id);
        let generation = publish(&dir, &id);
        let data = generation.join("data");
        fs::remove_file(dir.join("CURRENT")).unwrap();
        for entry in fs::read_dir(&data).unwrap() {
            let path = entry.unwrap().path();
            if !path.ends_with(".managed.json") {
                fs::remove_file(path).unwrap();
            }
        }
        let saved = data.join("0123456789abcdef0123456789abcdef.idx");
        fs::write(&saved, "keep").unwrap();
        let cleaned = generation.join("CLEANED");
        fs::rename(generation.join("COMPLETE"), &cleaned).unwrap();
        let manifest = data.join(".managed.json");
        if !manifest_present {
            fs::remove_file(&manifest).unwrap();
        }
        BookIndex::remove_cached(root, &id).unwrap();
        assert!(!cleaned.exists() && !manifest.exists());
        assert_eq!(fs::read(&saved).unwrap(), b"keep");
    }
}

#[cfg(windows)]
#[test]
fn busy_manifest_defers_final_removal_until_windows_handle_closes() {
    use std::os::windows::fs::OpenOptionsExt;

    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"busy");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    let manifest = generation.join("data/.managed.json");
    let saved = generation.join("data/source.chm");
    fs::write(&saved, "keep").unwrap();
    let held = fs::File::options()
        .read(true)
        .share_mode(1) // FILE_SHARE_READ，不允许删除
        .open(&manifest)
        .unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    assert!(manifest.exists() && generation.join("CLEANED").exists());
    drop(held);
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!manifest.exists() && !generation.join("CLEANED").exists());
    assert_eq!(fs::read(saved).unwrap(), b"keep");
}

#[test]
fn incomplete_manifest_preserves_all_generations_until_repaired() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"manifest");
    let dir = directory(root, &id);
    let older = publish(&dir, &id);
    let newer = publish(&dir, &id);
    let pointer = fs::read(dir.join("CURRENT")).unwrap();
    for generation in [&older, &newer] {
        let data = generation.join("data");
        let manifest = data.join(".managed.json");
        let original = fs::read(&manifest).unwrap();
        let names: Vec<String> = serde_json::from_slice(&original).unwrap();
        let segment = names.iter().find(|name| name.ends_with(".idx")).unwrap();
        let missing_one: Vec<_> = names.iter().filter(|n| *n != segment).cloned().collect();
        for incomplete in [missing_one, vec!["meta.json".to_string()]] {
            fs::write(&manifest, serde_json::to_vec(&incomplete).unwrap()).unwrap();
            for _ in 0..2 {
                assert!(BookIndex::remove_cached(root, &id).is_err());
                assert_eq!(fs::read(dir.join("CURRENT")).unwrap(), pointer);
                assert!(older.join("COMPLETE").is_file() && newer.join("COMPLETE").is_file());
                assert!(names.iter().all(|name| data.join(name).is_file()));
            }
        }
        fs::write(manifest, original).unwrap();
    }
    for _ in 0..2 {
        BookIndex::remove_cached(root, &id).unwrap();
    }
    assert!(!older.exists() && !newer.exists());
}

#[test]
fn empty_published_index_has_a_complete_manifest() {
    let tmp = tempdir().unwrap();
    let id = BookId::from_content(b"empty");
    let dir = directory(tmp.path(), &id);
    BookIndex::create(&dir, id.clone(), [], 0, &|_, _| {}).unwrap();
    assert!(BookIndex::open(&dir).unwrap().is_some());
    BookIndex::remove_cached(tmp.path(), &id).unwrap();
    assert!(BookIndex::open(&dir).unwrap().is_none());
}

#[test]
fn incomplete_manifest_without_pointer_keeps_retry_evidence() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"retry");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    let data = generation.join("data");
    let manifest = data.join(".managed.json");
    let bytes = fs::read(&manifest).unwrap();
    let saved = data.join("notes.txt");
    fs::write(&saved, b"keep").unwrap();
    fs::remove_file(dir.join("CURRENT")).unwrap();
    fs::write(&manifest, br#"["meta.json"]"#).unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    assert!(generation.join("COMPLETE").is_file() && data.join("meta.json").is_file());
    fs::write(manifest, bytes).unwrap();
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!generation.join("COMPLETE").exists());
    assert_eq!(fs::read(saved).unwrap(), b"keep");
}

#[test]
fn legacy_marker_uses_segment_metadata_to_check_the_manifest() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"legacy-segments");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    for path in [dir.join("CURRENT"), generation.join("COMPLETE")] {
        let mut marker: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        marker.as_object_mut().unwrap().remove("segments");
        fs::write(path, serde_json::to_vec(&marker).unwrap()).unwrap();
    }
    let data = generation.join("data");
    let manifest = data.join(".managed.json");
    let bytes = fs::read(&manifest).unwrap();
    fs::write(&manifest, br#"["meta.json"]"#).unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    assert!(dir.join("CURRENT").is_file() && generation.join("COMPLETE").is_file());
    fs::write(manifest, bytes).unwrap();
    assert!(BookIndex::open(&dir).unwrap().is_some());
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!generation.exists());
}

#[test]
fn unrelated_segment_name_in_manifest_is_not_proof_of_ownership() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"notes");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    let data = generation.join("data");
    let saved = "0123456789abcdef0123456789abcdef.idx";
    let manifest = data.join(".managed.json");
    let mut names: Vec<String> = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    fs::write(data.join(saved), b"keep").unwrap();
    names.push(saved.into());
    fs::write(manifest, serde_json::to_vec(&names).unwrap()).unwrap();
    BookIndex::remove_cached(root, &id).unwrap();
    assert_eq!(fs::read(data.join(saved)).unwrap(), b"keep");
    assert!(!generation.join("COMPLETE").exists());
}

#[test]
fn shared_cache_round_trip_preserves_other_books_and_unrelated_files() {
    let tmp = tempdir().unwrap();
    let root = tmp.path().join("cache");
    let book = BookId::from_content(b"round-trip");
    let other = BookId::from_content(b"other");
    let dir = directory(&root, &book);
    let other_dir = directory(&root, &other);
    publish(&other_dir, &other);
    let other_pointer = fs::read(other_dir.join("CURRENT")).unwrap();
    let CacheEntry::Miss(miss) = BookIndex::lookup_cached(&dir, book.clone()).unwrap() else {
        panic!("首次查找应未命中");
    };
    let index = miss.create([Ok(page())], 1, &|_, _| {}).unwrap();
    let pointer: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("CURRENT")).unwrap()).unwrap();
    let data = dir
        .join(pointer["generation"].as_str().unwrap())
        .join("data");
    let saved = [
        dir.join("book.chm"),
        data.join("notes"),
        data.join("0123456789abcdef0123456789abcdef.idx"),
    ];
    for path in &saved {
        fs::write(path, b"keep").unwrap();
    }
    let reader = BookIndex::open(&dir).unwrap().unwrap();
    assert_eq!(reader.book(), &book);
    drop(index);
    assert!(BookIndex::remove_cached(&root, &book).is_err());
    drop(reader);
    for _ in 0..2 {
        BookIndex::remove_cached(&root, &book).unwrap();
        assert!(BookIndex::open(&dir).unwrap().is_none());
        assert!(!data.join("meta.json").exists());
        assert_eq!(fs::read(other_dir.join("CURRENT")).unwrap(), other_pointer);
        assert_eq!(BookIndex::open(&other_dir).unwrap().unwrap().book(), &other);
        for path in &saved {
            assert_eq!(fs::read(path).unwrap(), b"keep");
        }
    }
}

#[test]
fn missing_generation_keeps_pointer_for_retry() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"missing");
    let dir = directory(root, &id);
    let generation = publish(&dir, &id);
    let pointer = fs::read(dir.join("CURRENT")).unwrap();
    let paused = dir.join("paused");
    fs::rename(&generation, &paused).unwrap();
    assert!(BookIndex::remove_cached(root, &id).is_err());
    assert_eq!(fs::read(dir.join("CURRENT")).unwrap(), pointer);
    fs::rename(paused, generation).unwrap();
    BookIndex::remove_cached(root, &id).unwrap();
    assert!(!dir.join("CURRENT").exists());
}

#[test]
fn publication_retains_unverified_old_generation_until_manifest_is_restored() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let id = BookId::from_content(b"old-generation");
    let dir = directory(root, &id);
    let old = publish(&dir, &id);
    let manifest = old.join("data/.managed.json");
    let original = fs::read(&manifest).unwrap();
    fs::write(&manifest, br#"["meta.json"]"#).unwrap();
    publish(&dir, &id);
    publish(&dir, &id);
    assert!(old.join("COMPLETE").exists() && old.join("data/meta.json").exists());
    assert!(BookIndex::remove_cached(root, &id).is_err());
    assert!(BookIndex::open(&dir).unwrap().is_some());
    fs::write(manifest, original).unwrap();
    publish(&dir, &id);
    assert!(!old.exists());
    BookIndex::remove_cached(root, &id).unwrap();
}
