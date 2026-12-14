use std::fs;

use super::*;
use crate::tests::sample;

fn restart(root: &Path) -> AppState {
    state_at(&root.join("library.db"), root.join("cache"))
}

// 在真实文件已经打开并算出哈希之后，将最后一步登记留给测试控制。
fn pending_open<'a>(
    state: &'a AppState,
    path: &Path,
    expected: Option<&BookId>,
) -> impl FnOnce() -> ApiResult<OpenedBook> + use<'a> {
    let request = state
        .library
        .begin(Intent::Open(expected.cloned()))
        .unwrap();
    let book = checked_book(path, expected).unwrap();
    let page = book.default_page().unwrap();
    move || activate(state, book, page, None, 0, None, request)
}

fn pending_add<'a>(
    state: &'a AppState,
    path: &Path,
    expected: Option<&BookId>,
) -> impl FnOnce() -> ApiResult<chimera_store::Book> + use<'a> {
    let request = state.library.begin(Intent::Add(expected.cloned())).unwrap();
    let book = checked_book(path, expected).unwrap();
    let prepared = state
        .library
        .prepare(request, book.saved(false).unwrap())
        .unwrap();
    move || state.library.commit(prepared)
}

fn pending_cross<'a>(
    state: &'a AppState,
    source: &'a Session,
    name: &str,
) -> impl FnOnce() -> ApiResult<OpenedBook> + use<'a> {
    let request = state.library.begin(Intent::CrossBook).unwrap();
    let book = find_other_book(&source.book, &state.store.books().unwrap(), name).unwrap();
    let page = book.cross_book_page("/", None).unwrap();
    move || activate(state, book, page, None, 0, Some(source), request)
}

fn assert_rejected<T>(state: &AppState, id: &BookId, commit: impl FnOnce() -> ApiResult<T>) {
    let books = state.store.books().unwrap();
    let pending = state.store.pending_index_cleanup().unwrap();
    assert!(matches!(commit(), Err(ApiError::NotFound)));
    assert_eq!(state.store.books().unwrap(), books);
    assert_eq!(state.store.pending_index_cleanup().unwrap(), pending);
    assert!(state.sessions.book(id).unwrap().is_none());
}

#[test]
fn delayed_relocation_cannot_resurrect_a_removed_book() {
    let temp = tempfile::tempdir().unwrap();
    let state = restart(temp.path());
    let a = sample("basic-utf8.chm");
    let moved = temp.path().join("moved.chm");
    fs::copy(&a.file, &moved).unwrap();
    add_file(&state, &a.file, None).unwrap();
    let relocation = pending_add(&state, &moved, Some(&a.id));
    state.library.remove(&a.id).unwrap();
    assert_rejected(&state, &a.id, relocation);
    assert_eq!(add_file(&state, &moved, None).unwrap().book, a.id);
}

#[test]
fn delayed_cross_book_lookup_cannot_undo_relocation() {
    let temp = tempfile::tempdir().unwrap();
    let state = restart(temp.path());
    let a = sample("cross-book-a.chm");
    let moved = temp.path().join("moved.chm");
    fs::copy(&a.file, &moved).unwrap();
    add_file(&state, &a.file, None).unwrap();
    let source = state
        .sessions
        .open(sample("cross-book-b.chm"), 0, None)
        .unwrap();
    let by_id = pending_cross(&state, &source, a.id.as_str());
    let neighbor = pending_cross(&state, &source, "cross-book-a.chm");
    add_file(&state, &moved, Some(&a.id)).unwrap();
    assert_rejected(&state, &a.id, by_id);
    assert_rejected(&state, &a.id, neighbor);
    assert!(state.sessions.get(&source.token).is_ok());
}

fn replace_before_open(bound: bool) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let state = restart(root);
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    let path = root.join("target.chm");
    fs::create_dir(root.join("dir")).unwrap();
    fs::copy(&a.file, &path).unwrap();
    let alias = root.join("dir/../target.chm");
    let open = pending_open(&state, &alias, bound.then_some(&a.id));
    let add = pending_add(&state, &alias, None);
    let replacement = root.join("b.chm");
    fs::copy(&b.file, &replacement).unwrap();
    fs::rename(&replacement, &path).unwrap();
    let active = open_file(&state, &path, None, None, 0).unwrap();
    assert_eq!(active.info.book, b.id);
    assert_rejected(&state, &a.id, open);
    assert_rejected(&state, &a.id, add);
    assert!(state.sessions.get(&active.session).is_ok());
    assert!(state.store.pending_index_cleanup().unwrap().is_empty());
    assert_eq!(state.store.books().unwrap()[0].id, b.id);
}

#[test]
fn delayed_path_open_cannot_replace_a_new_occupant() {
    replace_before_open(false);
}

#[test]
fn first_expected_open_cannot_replace_a_new_occupant() {
    replace_before_open(true);
}

#[test]
fn delayed_path_requests_cannot_undo_changes_to_the_discovered_id_after_restart() {
    let temp = tempfile::tempdir().unwrap();
    let a = sample("basic-utf8.chm");
    let q = temp.path().join("q.chm");
    let r = temp.path().join("r.chm");
    fs::copy(&a.file, &q).unwrap();
    fs::copy(&a.file, &r).unwrap();
    for change in ["remove", "relocate", "readd"] {
        let root = temp.path().join(change);
        fs::create_dir(&root).unwrap();
        let state = restart(&root);
        add_file(&state, &a.file, None).unwrap();
        // Q 从未登记，发起时无法由路径推断 ID。只在 P 对应的 A 上执行后续操作。
        let open = pending_open(&state, &q, None);
        let add = pending_add(&state, &q, None);
        if change == "relocate" {
            add_file(&state, &r, Some(&a.id)).unwrap();
        } else {
            state.library.remove(&a.id).unwrap();
            state.library.remove(&a.id).unwrap();
            if change == "readd" {
                add_file(&state, &a.file, None).unwrap();
            }
        }
        let books = state.store.books().unwrap();
        let pending = state.store.pending_index_cleanup().unwrap();
        match change {
            "remove" => {
                assert!(books.is_empty());
                assert_eq!(pending, [a.id.clone()].into());
            }
            "relocate" => assert_eq!(books[0].path, r.canonicalize().unwrap()),
            _ => assert_eq!(books[0].path, a.file),
        }
        std::thread::scope(|scope| {
            let first = scope.spawn(open);
            let second = scope.spawn(add);
            assert!(matches!(first.join().unwrap(), Err(ApiError::NotFound)));
            assert!(matches!(second.join().unwrap(), Err(ApiError::NotFound)));
        });
        assert!(state.sessions.book(&a.id).unwrap().is_none());
        assert_eq!(state.store.books().unwrap(), books);
        assert_eq!(state.store.pending_index_cleanup().unwrap(), pending);
        drop(state);
        let restarted = restart(&root);
        assert_eq!(restarted.store.books().unwrap(), books);
        assert_eq!(restarted.store.pending_index_cleanup().unwrap(), pending);
        assert_rejected(&restarted, &a.id, || {
            open_file(&restarted, &q, Some(&a.id), None, 0)
        });
        let fresh = open_file(&restarted, &q, None, None, 0).unwrap();
        assert_eq!(fresh.info.book, a.id);
        assert!(restarted.store.pending_index_cleanup().unwrap().is_empty());
    }
}

#[test]
fn restart_keeps_removed_books_hidden_before_and_after_cleanup() {
    let a = sample("cross-book-a.chm");
    let locator = Locator::page(a.id.clone(), "/index.htm");
    for cleaned in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let bookmark;
        {
            let state = restart(temp.path());
            let active = open_file(&state, &a.file, None, None, 0).unwrap();
            state.store.set_position(&locator).unwrap();
            bookmark = state.store.add_bookmark(&locator, "test").unwrap();
            state.store.set_toc_expansion(&a.id, &[1, 3]).unwrap();
            state.library.remove(&a.id).unwrap();
            assert!(state.sessions.get(&active.session).is_ok());
            state.sessions.close(&active.session).unwrap();
            if cleaned {
                state.store.finish_index_cleanup(&a.id).unwrap();
            }
            state.library.remove(&a.id).unwrap();
        }
        let state = restart(temp.path());
        assert_eq!(
            state.store.pending_index_cleanup().unwrap().is_empty(),
            cleaned
        );
        for position in [Some(locator.clone()), None] {
            assert_rejected(&state, &a.id, || {
                open_file(&state, &a.file, Some(&a.id), position, 0)
            });
        }
        let source = state
            .sessions
            .open(sample("cross-book-b.chm"), 0, None)
            .unwrap();
        assert_rejected(
            &state,
            &a.id,
            pending_cross(&state, &source, "cross-book-a.chm"),
        );
        let reopened = open_file(&state, &a.file, None, Some(locator.clone()), 0).unwrap();
        assert_eq!(reopened.info.book, a.id);
        assert!(state.store.pending_index_cleanup().unwrap().is_empty());
        assert_eq!(
            state.store.position(&a.id).unwrap().as_ref(),
            Some(&locator)
        );
        assert_eq!(state.store.bookmarks(&a.id).unwrap()[0].id, bookmark);
        assert_eq!(state.store.toc_expansion(&a.id).unwrap(), [1, 3]);
    }
}

#[test]
fn restart_does_not_move_a_book_back_to_a_same_content_copy() {
    let temp = tempfile::tempdir().unwrap();
    let a = sample("cross-book-a.chm");
    let moved = temp.path().join("moved.chm");
    fs::copy(&a.file, &moved).unwrap();
    {
        let state = restart(temp.path());
        add_file(&state, &a.file, None).unwrap();
        add_file(&state, &moved, Some(&a.id)).unwrap();
    }
    let state = restart(temp.path());
    for position in [Some(Locator::page(a.id.clone(), "/index.htm")), None] {
        assert_rejected(&state, &a.id, || {
            open_file(&state, &a.file, Some(&a.id), position, 0)
        });
    }
    let source = state
        .sessions
        .open(sample("cross-book-b.chm"), 0, None)
        .unwrap();
    assert_rejected(
        &state,
        &a.id,
        pending_cross(&state, &source, "cross-book-a.chm"),
    );
    let opened = pending_cross(&state, &source, a.id.as_str())().unwrap();
    assert_eq!(opened.info.file, moved.canonicalize().unwrap());
    assert!(open_file(&state, &moved, Some(&a.id), None, 0).is_ok());
    assert!(open_file(&state, &a.file, None, None, 0).is_ok());
    assert_eq!(state.store.books().unwrap()[0].path, a.file);
}

#[test]
fn queued_add_and_open_cannot_reclaim_a_path_after_an_intervening_first_open() {
    let temp = tempfile::tempdir().unwrap();
    let state = restart(temp.path());
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    let path = temp.path().join("shared.chm");
    // 两个请求仍在排队，尚无哈希或规范路径。B 首次按 ID 登记后又被移出。
    let add = state.library.begin(Intent::Add(None)).unwrap();
    let open = state.library.begin(Intent::Open(None)).unwrap();
    fs::copy(&b.file, &path).unwrap();
    let active = open_file(&state, &path, Some(&b.id), None, 0).unwrap();
    state.library.remove(&b.id).unwrap();
    fs::copy(&a.file, &path).unwrap();
    assert_rejected(&state, &a.id, || add_requested_file(&state, &path, add));
    assert_rejected(&state, &a.id, || {
        open_requested_file(&state, &path, open, None, 0)
    });
    assert!(state.sessions.get(&active.session).is_ok());
    assert_eq!(add_file(&state, &path, None).unwrap().book, a.id);
}

#[test]
fn store_path_conflict_closes_only_the_provisional_session() {
    let temp = tempfile::tempdir().unwrap();
    let state = restart(temp.path());
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    let active = open_file(&state, &b.file, None, None, 0).unwrap();
    let open = pending_open(&state, &a.file, Some(&a.id));
    // 模拟独立连接写入，绕过进程内版本。直到创建会话后的写事务才会发现路径已被占用。
    let writer = chimera_store::Store::open(&temp.path().join("library.db")).unwrap();
    writer
        .register_book(&chimera_store::Book {
            path: a.file.clone(),
            ..b.saved(false).unwrap()
        })
        .unwrap();
    assert_rejected(&state, &a.id, open);
    assert!(state.sessions.get(&active.session).is_ok());
    assert_eq!(
        open_file(&state, &a.file, None, None, 0).unwrap().info.book,
        a.id
    );
    assert_eq!(
        state.store.pending_index_cleanup().unwrap(),
        [b.id.clone()].into()
    );
}

#[test]
fn legacy_paths_allow_parallel_identity_opens_and_converge_on_the_canonical_path() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("dir");
    fs::create_dir(&dir).unwrap();
    let a = sample("basic-utf8.chm");
    let path = temp.path().join("book.chm");
    let alias = dir.join("../book.chm");
    fs::copy(&a.file, &path).unwrap();
    {
        let state = restart(temp.path());
        state
            .store
            .upsert_book(&chimera_store::Book {
                path: alias.clone(),
                added_at: 10,
                ..a.saved(false).unwrap()
            })
            .unwrap();
    }
    let state = restart(temp.path());
    let first = pending_open(&state, &path, Some(&a.id));
    let second = pending_open(&state, &alias, Some(&a.id));
    std::thread::scope(|scope| {
        let one = scope.spawn(first);
        let two = scope.spawn(second);
        let one = one.join().unwrap().unwrap();
        let two = two.join().unwrap().unwrap();
        assert_ne!(one.session, two.session);
        assert!(state.sessions.get(&one.session).is_ok());
        assert!(state.sessions.get(&two.session).is_ok());
    });
    let books = state.store.books().unwrap();
    assert_eq!(books.len(), 1);
    assert_eq!(books[0].path, path.canonicalize().unwrap());
    assert_eq!(books[0].added_at, 10);
}
