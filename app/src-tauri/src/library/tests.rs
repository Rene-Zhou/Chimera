use super::*;
use std::fs;
use std::path::Path;
use std::time::Instant;

use crate::tests::sample;

fn publish(root: &Path, id: &BookId) -> PathBuf {
    let dir = root.join("indexes").join(id.as_str());
    BookIndex::create(&dir, id.clone(), [], 0, &|_, _| {}).unwrap();
    dir
}

fn wait_for(condition: impl Fn() -> bool) {
    let start = Instant::now();
    while !condition() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn restart_retries_busy_cleanup_and_leaves_cli_only_indexes_alone() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("library.db");
    let root = temp.path().join("cache");
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    let dir = publish(&root, &a.id);
    let unrelated = publish(&root, &b.id);
    let cli = BookIndex::open(&dir).unwrap().unwrap();
    {
        let library = Library::new(
            Arc::new(Store::open(&db).unwrap()),
            Default::default(),
            root.clone(),
        );
        library.register(a.saved(true).unwrap()).unwrap();
        library.remove(&a.id).unwrap();
        assert!(library.shared.sweep().unwrap());
        assert!(dir.join("CURRENT").is_file());
    }
    let store = Arc::new(Store::open(&db).unwrap());
    assert_eq!(
        store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
    let library = Library::start(store.clone(), Default::default(), root.clone()).unwrap();
    drop(cli);
    wait_for(|| store.pending_index_cleanup().unwrap().is_empty());
    assert!(!dir.join("CURRENT").exists());
    drop(library);
    publish(&root, &a.id);
    let library = Library::new(
        Arc::new(Store::open(&db).unwrap()),
        Default::default(),
        root,
    );
    library.remove(&a.id).unwrap();
    assert!(!library.shared.sweep().unwrap());
    assert!(dir.join("CURRENT").is_file() && unrelated.join("CURRENT").is_file());
}

#[test]
fn replacement_waits_for_last_session_and_search_then_rechecks_registration() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().to_owned();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let sessions = Arc::new(Sessions::default());
    let library = Library::new(store.clone(), sessions.clone(), root.clone());
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    let first = sessions.open(a.clone(), 0, None).unwrap();
    let second = sessions.open(a.clone(), 0, None).unwrap();
    let saved = a.saved(true).unwrap();
    library.register(saved.clone()).unwrap();
    let dir = publish(&root, &a.id);
    let (snapshot, search) = library.snapshot().unwrap();
    let warmup = library.warming(&a.id).unwrap().unwrap();
    library
        .register(Book {
            path: saved.path.clone(),
            ..b.saved(false).unwrap()
        })
        .unwrap();
    assert_eq!(snapshot, std::slice::from_ref(&saved));
    assert!(library.warming(&a.id).unwrap().is_none());
    sessions.close(&first.token).unwrap();
    assert!(library.shared.sweep().unwrap());
    sessions.close(&second.token).unwrap();
    assert!(library.shared.sweep().unwrap());
    drop(warmup);
    assert!(library.shared.sweep().unwrap());
    assert!(dir.join("CURRENT").exists());
    library.register(saved).unwrap();
    drop(search);
    assert!(!library.shared.sweep().unwrap());
    assert!(dir.join("CURRENT").is_file());
    library.remove(&a.id).unwrap();
    assert!(!library.shared.sweep().unwrap());
    assert!(!dir.join("CURRENT").exists());
    assert!(a.file.is_file());
}

#[test]
fn bad_pointer_is_retried_and_never_rolls_back_library_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let library = Library::new(store.clone(), Default::default(), tmp.path().to_owned());
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    library.register(a.saved(false).unwrap()).unwrap();
    library.register(b.saved(false).unwrap()).unwrap();
    let dir = publish(tmp.path(), &a.id);
    let current = dir.join("CURRENT");
    let bytes = fs::read(&current).unwrap();
    fs::write(&current, b"bad").unwrap();
    library.remove(&a.id).unwrap();
    library.remove(&b.id).unwrap();
    assert!(store.books().unwrap().is_empty());
    assert!(library.shared.sweep().unwrap());
    assert_eq!(
        store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
    fs::write(&current, bytes).unwrap();
    assert!(!library.shared.sweep().unwrap());
    assert!(!current.exists());
}

#[test]
fn registering_during_cleanup_only_waits_for_the_same_book() {
    use std::sync::Barrier;
    let tmp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let library = Library::new(store.clone(), Default::default(), tmp.path().to_owned());
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    library.register(a.saved(false).unwrap()).unwrap();
    let dir = publish(tmp.path(), &a.id);
    library.remove(&a.id).unwrap();
    let paused = Barrier::new(2);
    let (resume, wait) = mpsc::sync_channel(1);
    let wait = Mutex::new(wait);
    std::thread::scope(|scope| {
        let sweep = scope.spawn(|| {
            library
                .shared
                .sweep_with(|root, id| {
                    paused.wait();
                    wait.lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(10))
                        .unwrap();
                    BookIndex::remove_cached(root, id)
                })
                .unwrap()
        });
        paused.wait();
        let same_book = scope.spawn(|| {
            library.register(a.saved(false).unwrap()).unwrap();
            publish(tmp.path(), &a.id);
            library.remove(&a.id).unwrap();
        });
        library.register(b.saved(false).unwrap()).unwrap();
        assert_eq!(store.books().unwrap()[0].id, b.id);
        assert!(!same_book.is_finished());
        resume.send(()).unwrap();
        assert!(!sweep.join().unwrap());
        same_book.join().unwrap();
    });
    assert!(dir.join("CURRENT").is_file());
    assert_eq!(
        store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
    assert!(!library.shared.sweep().unwrap());
    assert!(!dir.join("CURRENT").exists());
}

#[test]
fn open_rechecks_revision_at_commit_even_after_a_successful_preflight() {
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let library = Library::new(store.clone(), Default::default(), temp.path().to_owned());
    let a = sample("basic-utf8.chm");
    let original = library.register(a.saved(false).unwrap()).unwrap();
    let request = library.begin(Intent::Open(Some(a.id.clone()))).unwrap();
    let opened = a.saved(true).unwrap();
    let prepared = library.prepare(request, opened).unwrap();
    library.remove(&a.id).unwrap();
    library.register(original.clone()).unwrap();
    assert!(matches!(library.commit(prepared), Err(ApiError::NotFound)));
    assert_eq!(store.books().unwrap(), [original]);
    assert!(store.pending_index_cleanup().unwrap().is_empty());
}

#[test]
fn concurrent_first_registrations_recheck_path_after_preflight() {
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&temp.path().join("library.db")).unwrap());
    let library = Library::new(store.clone(), Default::default(), temp.path().join("cache"));
    let a = sample("basic-utf8.chm").saved(false).unwrap();
    let b = Book {
        path: a.path.clone(),
        ..sample("anchors.chm").saved(false).unwrap()
    };
    let prepare = |book| {
        library
            .prepare(library.begin(Intent::Add(None)).unwrap(), book)
            .unwrap()
    };
    let first = prepare(a.clone());
    let second = prepare(b.clone());
    let barrier = std::sync::Barrier::new(2);
    let commit = |prepared| {
        barrier.wait();
        library.commit(prepared)
    };
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| commit(first));
        let right = scope.spawn(|| commit(second));
        (left.join().unwrap(), right.join().unwrap())
    });
    let (winner, other) = match (left, right) {
        (Ok(saved), Err(ApiError::NotFound)) => (saved, b),
        (Err(ApiError::NotFound), Ok(saved)) => (saved, a),
        results => panic!("并发登记结果不符合预期：{results:?}"),
    };
    assert_eq!(store.books().unwrap(), std::slice::from_ref(&winner));
    assert!(store.pending_index_cleanup().unwrap().is_empty());
    // 冲突结束后发起的新操作仍可明确替换该路径。
    library.register(other.clone()).unwrap();
    assert_eq!(store.books().unwrap(), [other]);
    assert_eq!(store.pending_index_cleanup().unwrap(), [winner.id].into());
}

#[test]
fn parallel_first_open_does_not_erase_an_intervening_path_conflict() {
    let temp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(&temp.path().join("library.db")).unwrap());
    let library = Library::new(store.clone(), Default::default(), temp.path().join("cache"));
    let a = sample("basic-utf8.chm").saved(true).unwrap();
    let b = Book {
        path: a.path.clone(),
        ..sample("anchors.chm").saved(false).unwrap()
    };
    let prepare = || {
        let request = library.begin(Intent::Open(Some(a.id.clone()))).unwrap();
        library.prepare(request, a.clone()).unwrap()
    };
    let stale = prepare();
    library.register(b.clone()).unwrap();
    library.remove(&b.id).unwrap();
    let fresh = prepare();
    let parallel = prepare();
    library.commit(fresh).unwrap();
    library.commit(parallel).unwrap();
    assert!(matches!(library.commit(stale), Err(ApiError::NotFound)));
    assert_eq!(store.books().unwrap(), [a]);
    assert_eq!(store.pending_index_cleanup().unwrap(), [b.id].into());
}

#[test]
fn search_snapshot_reserves_only_books_visible_at_start() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let library = Library::new(store.clone(), Default::default(), tmp.path().to_owned());
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    library.register(a.saved(false).unwrap()).unwrap();
    let (_, reservation) = library.snapshot().unwrap();
    library.remove(&a.id).unwrap();
    library.register(b.saved(false).unwrap()).unwrap();
    library.remove(&b.id).unwrap();
    assert!(
        library
            .shared
            .sweep_with(|_, id| {
                assert_eq!(id, &b.id);
                Ok(())
            })
            .unwrap()
    );
    assert_eq!(
        store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
    library.register(a.saved(false).unwrap()).unwrap();
    drop(reservation);
    assert!(
        !library
            .shared
            .sweep_with(|_, _| panic!("不能清理已恢复的可见书"))
            .unwrap()
    );
}
