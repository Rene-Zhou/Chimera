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
    let request = state.library.begin(Intent::Open(None)).unwrap();
    let prepared = state
        .library
        .prepare(request, a.saved(true).unwrap())
        .unwrap();
    let provisional = state.sessions.open(a.clone(), 0, None).unwrap();
    // 在预检和创建会话之后插入另一连接的写入。只有提交事务内的复核能发现冲突。
    let writer = chimera_store::Store::open(&temp.path().join("library.db")).unwrap();
    writer
        .register_book(&chimera_store::Book {
            path: a.file.clone(),
            ..b.saved(false).unwrap()
        })
        .unwrap();
    assert_rejected(&state, &a.id, || {
        finish_open(
            &state,
            Opening {
                session: &provisional,
                permit: 0.into(),
                source: None,
            },
            a.info()?,
            a.default_page()?,
            None,
            prepared,
        )
    });
    assert!(matches!(
        state.sessions.get(&provisional.token),
        Err(ApiError::SessionClosed)
    ));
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

#[test]
fn opening_a_previously_imported_book_keeps_settings_and_converts_saved_toc_once() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let book = sample("basic-utf8.chm");
    let settings = serde_json::json!({"fontSize": 20, "reading.defaults": {"lineHeight": 1.75}});
    {
        let state = restart(root);
        add_file(&state, &book.file, None).unwrap();
        state.store.merge_settings(&settings).unwrap();
        rusqlite::Connection::open(root.join("library.db"))
            .unwrap()
            .execute(
                "INSERT INTO v1_toc_expansion(book_id, node_ids) VALUES (?1, ?2)",
                [book.id.as_str(), r#"["0"]"#],
            )
            .unwrap();
    }
    let state = restart(root);
    open_file(&state, &book.file, Some(&book.id), None, 0).unwrap();
    assert_eq!(state.store.settings().unwrap(), settings);
    assert_eq!(state.store.toc_expansion(&book.id).unwrap(), [0]);
    state.store.set_toc_expansion(&book.id, &[]).unwrap();
    open_file(&state, &book.file, Some(&book.id), None, 0).unwrap();
    assert!(state.store.toc_expansion(&book.id).unwrap().is_empty());
}

#[test]
fn replacement_wins_against_already_hashed_open_add_and_relocation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let state = restart(&root);
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    add_file(&state, &a.file, None).unwrap();
    let p = root.join("book.chm");
    fs::copy(&a.file, &p).unwrap();
    let open = pending_open(&state, &p, None);
    let add = pending_add(&state, &p, None);
    let relocate = pending_add(&state, &p, Some(&a.id));
    let replacement = root.join("b.chm");
    fs::copy(&b.file, &replacement).unwrap();
    fs::rename(replacement, &p).unwrap();
    assert_eq!(add_file(&state, &p, None).unwrap().book, b.id);
    assert_eq!(
        state.store.book_location(&b.id).unwrap(),
        chimera_store::BookLocation::Visible(p.clone())
    );
    assert_rejected(&state, &a.id, open);
    assert_rejected(&state, &a.id, add);
    assert_rejected(&state, &a.id, relocate);
    assert!(state.store.pending_index_cleanup().unwrap().is_empty());
    assert_eq!(
        open_file(&state, &p, Some(&b.id), None, 0)
            .unwrap()
            .info
            .book,
        b.id
    );
}

#[test]
fn independent_writer_invalidates_unknown_ids_and_cross_book_even_after_readdition() {
    let a = sample("cross-book-a.chm");
    let b = sample("cross-book-b.chm");
    for change in ["remove", "relocate", "readd", "replace", "move_back"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let state = restart(root);
        let writer = chimera_store::Store::open(&root.join("library.db")).unwrap();
        let copy = root.join("copy.chm");
        let moved = root.join("moved.chm");
        fs::copy(&a.file, &copy).unwrap();
        fs::copy(&a.file, &moved).unwrap();
        let original = a.saved(false).unwrap();
        writer.register_book(&original).unwrap();
        let source = state.sessions.open(b.clone(), 0, None).unwrap();
        let cross = pending_cross(&state, &source, "cross-book-a.chm");
        let open = pending_open(&state, &copy, None);
        let add = pending_add(&state, &copy, None);
        let relocate = pending_add(&state, &copy, Some(&a.id));
        match change {
            "remove" | "readd" => {
                writer.remove_from_library(&a.id).unwrap();
                if change == "readd" {
                    writer.register_book(&original).unwrap();
                }
            }
            "replace" => {
                writer
                    .register_book(&chimera_store::Book {
                        path: a.file.clone(),
                        ..b.saved(false).unwrap()
                    })
                    .unwrap();
            }
            _ => {
                writer
                    .upsert_book(&chimera_store::Book {
                        path: moved.canonicalize().unwrap(),
                        ..original.clone()
                    })
                    .unwrap();
                if change == "move_back" {
                    writer.upsert_book(&original).unwrap();
                }
            }
        }
        assert_rejected(&state, &a.id, cross);
        assert_rejected(&state, &a.id, open);
        assert_rejected(&state, &a.id, add);
        assert_rejected(&state, &a.id, relocate);
        assert!(state.sessions.get(&source.token).is_ok());
        assert_eq!(add_file(&state, &copy, None).unwrap().book, a.id);
    }
}

#[test]
fn independent_path_claim_survives_vacating_the_path_before_the_hash_is_known() {
    let temp = tempfile::tempdir().unwrap();
    let state = restart(temp.path());
    let writer = chimera_store::Store::open(&temp.path().join("library.db")).unwrap();
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    let request = state.library.begin(Intent::Open(None)).unwrap();
    let stale = pending_add(&state, &a.file, None);
    writer
        .register_book(&chimera_store::Book {
            path: a.file.clone(),
            ..b.saved(false).unwrap()
        })
        .unwrap();
    writer.register_book(&b.saved(false).unwrap()).unwrap();
    assert_rejected(&state, &a.id, || {
        open_requested_file(&state, &a.file, request, None, 0)
    });
    assert_rejected(&state, &a.id, stale);
    assert_eq!(add_file(&state, &a.file, None).unwrap().book, a.id);
}

#[test]
fn parallel_tabs_accept_every_mix_of_path_and_id_for_the_same_registration() {
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    for (left, right) in [(true, true), (false, false), (false, true), (true, false)] {
        let temp = tempfile::tempdir().unwrap();
        let state = restart(temp.path());
        add_file(&state, &a.file, None).unwrap();
        let one = pending_open(&state, &a.file, left.then_some(&a.id));
        let two = pending_open(&state, &a.file, right.then_some(&a.id));
        let other = pending_open(&state, &b.file, None);
        let barrier = std::sync::Barrier::new(3);
        let (first, second, third) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                barrier.wait();
                one()
            });
            let second = scope.spawn(|| {
                barrier.wait();
                two()
            });
            let third = scope.spawn(|| {
                barrier.wait();
                other()
            });
            (
                first.join().unwrap().unwrap(),
                second.join().unwrap().unwrap(),
                third.join().unwrap().unwrap(),
            )
        });
        assert_ne!(first.session, second.session);
        assert_eq!(state.sessions.get(&first.session).unwrap().book.id, a.id);
        assert_eq!(state.sessions.get(&second.session).unwrap().book.id, a.id);
        assert_eq!(state.sessions.get(&third.session).unwrap().book.id, b.id);
        assert_eq!(state.store.books().unwrap().len(), 2);
        assert!(state.store.pending_index_cleanup().unwrap().is_empty());
    }
}

#[test]
fn replacing_via_alias_uses_canonical_ownership_and_removal_survives_restart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    let path = root.join("target.chm");
    fs::create_dir(root.join("alias")).unwrap();
    let alias = root.join("alias/../target.chm");
    let state = restart(root);
    fs::copy(&a.file, &path).unwrap();
    add_file(&state, &path, None).unwrap();
    let open = pending_open(&state, &path, None);
    let next = root.join("replacement.chm");
    fs::copy(&b.file, &next).unwrap();
    fs::rename(&next, &path).unwrap();
    assert_eq!(add_file(&state, &alias, None).unwrap().book, b.id);
    assert_rejected(&state, &a.id, open);
    let saved = state.store.books().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, b.id);
    assert_eq!(saved[0].path, path.canonicalize().unwrap());
    assert_eq!(
        state.store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
    state.library.remove(&b.id).unwrap();
    drop(state);
    let state = restart(root);
    assert!(state.store.books().unwrap().is_empty());
    assert_rejected(&state, &b.id, || {
        open_file(&state, &path, Some(&b.id), None, 0)
    });
    assert_eq!(
        state.store.pending_index_cleanup().unwrap(),
        [a.id.clone(), b.id.clone()].into()
    );
    assert_eq!(add_file(&state, &path, None).unwrap().book, b.id);
    assert_eq!(
        state.store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
}

#[test]
fn normalizing_a_legacy_alias_by_path_keeps_a_parallel_identity_open_valid() {
    let temp = tempfile::tempdir().unwrap();
    let state = restart(temp.path());
    let a = sample("basic-utf8.chm");
    let path = temp.path().join("book.chm");
    fs::copy(&a.file, &path).unwrap();
    fs::create_dir(temp.path().join("alias")).unwrap();
    state
        .store
        .upsert_book(&chimera_store::Book {
            path: temp.path().join("alias/../book.chm"),
            ..a.saved(false).unwrap()
        })
        .unwrap();
    let by_path = pending_open(&state, &path, None);
    let by_id = pending_open(&state, &path, Some(&a.id));
    let first = by_path().unwrap();
    let second = by_id().unwrap();
    assert_ne!(first.session, second.session);
    assert_eq!(
        state.store.books().unwrap()[0].path,
        path.canonicalize().unwrap()
    );
}

fn book_alias(temp: &tempfile::TempDir, canonical: &Path) -> PathBuf {
    // 从原始临时目录拼接，避免 Windows 的 verbatim 路径提前消去 “sub/..”。
    fs::create_dir(temp.path().join("sub")).unwrap();
    let alias = temp.path().join("sub/../book.chm");
    assert_ne!(alias.as_os_str(), canonical.as_os_str());
    assert_eq!(alias.canonicalize().unwrap(), canonical);
    alias
}

// 已算出 A@P 的哈希，另一连接随后把原登记的 B 从 P 移出或迁走。
// 即使 P 上再无登记、源文件已消失，也必须记住离开的规范位置。
#[test]
fn departure_invalidates_six_operations_per_path_spelling() {
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    for alias in [true, false] {
        for removed in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            let state = restart(&root);
            let writer = restart(&root);
            let p = root.join("book.chm");
            let q = root.join("moved.chm");
            fs::copy(&b.file, &p).unwrap();
            writer
                .store
                .upsert_book(&chimera_store::Book {
                    path: if alias {
                        book_alias(&temp, &p)
                    } else {
                        p.clone()
                    },
                    ..b.saved(false).unwrap()
                })
                .unwrap();
            fs::rename(&p, &q).unwrap();
            fs::copy(&a.file, &p).unwrap();
            add_file(&state, &a.file, None).unwrap();
            let open = pending_open(&state, &p, None);
            let add = pending_add(&state, &p, None);
            let relocate = pending_add(&state, &p, Some(&a.id));
            fs::remove_file(&p).unwrap();
            if removed {
                writer.library.remove(&b.id).unwrap();
                assert_eq!(
                    writer.store.pending_index_cleanup().unwrap(),
                    [b.id.clone()].into()
                );
            } else {
                add_file(&writer, &q, Some(&b.id)).unwrap();
                assert!(writer.store.pending_index_cleanup().unwrap().is_empty());
            }
            assert_rejected(&state, &a.id, open);
            assert_rejected(&state, &a.id, add);
            assert_rejected(&state, &a.id, relocate);
        }
    }
}

#[test]
fn another_connection_upserting_an_alias_invalidates_the_pending_session() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let state = restart(&root);
    let writer = restart(&root);
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    let file = root.join("book.chm");
    fs::copy(&a.file, &file).unwrap();
    let open = pending_open(&state, &file, None);
    let replacement = root.join("new.chm");
    fs::copy(&b.file, &replacement).unwrap();
    fs::rename(replacement, &file).unwrap();
    writer
        .store
        .upsert_book(&chimera_store::Book {
            path: book_alias(&temp, &file),
            ..b.saved(false).unwrap()
        })
        .unwrap();
    assert_rejected(&state, &a.id, open);
    let saved = state.store.books().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!((&saved[0].id, &saved[0].path), (&b.id, &file));
    assert!(state.store.pending_index_cleanup().unwrap().is_empty());
}

#[test]
fn registering_a_replacement_and_the_displaced_book_preserves_both_positions_in_either_order() {
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    for reverse in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let state = restart(&root);
        let p = root.join("book.chm");
        let q = root.join("moved.chm");
        let other = root.join("other.chm");
        for (book, path, page) in [(&a, &p, "/first.htm"), (&b, &other, "/second.htm")] {
            fs::copy(&book.file, path).unwrap();
            add_file(&state, path, None).unwrap();
            state
                .store
                .set_position(&Locator::page(book.id.clone(), page))
                .unwrap();
        }
        fs::rename(&p, &q).unwrap();
        fs::rename(&other, &p).unwrap();
        let paths = if reverse { [&q, &p] } else { [&p, &q] };
        for path in paths {
            add_file(&state, path, None).unwrap();
        }
        for (id, path, page) in [(&a.id, &q, "/first.htm"), (&b.id, &p, "/second.htm")] {
            assert_eq!(
                state.store.book_location(id).unwrap(),
                chimera_store::BookLocation::Visible(path.clone())
            );
            assert_eq!(
                state.store.position(id).unwrap(),
                Some(Locator::page(id.clone(), page))
            );
        }
        assert!(state.store.pending_index_cleanup().unwrap().is_empty());
    }
}

#[cfg(unix)]
#[test]
fn repaired_alias_allows_identity_open_and_readding_moved_book_after_cleanup() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let p = root.join("book.chm");
    let q = root.join("moved.chm");
    let alias = root.join("alias.chm");
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    fs::copy(&a.file, &q).unwrap();
    fs::copy(&b.file, &p).unwrap();
    {
        let state = restart(&root);
        // 旧址离线时两条记录互不冲突，重启前别名变得可解析。
        state
            .store
            .upsert_book(&chimera_store::Book {
                path: alias.clone(),
                ..a.saved(false).unwrap()
            })
            .unwrap();
        add_file(&state, &p, None).unwrap();
        std::os::unix::fs::symlink(&p, &alias).unwrap();
    }
    let state = restart(&root);
    assert_eq!(
        state.store.pending_index_cleanup().unwrap(),
        [a.id.clone()].into()
    );
    state.store.finish_index_cleanup(&a.id).unwrap();
    let first = open_file(&state, &p, Some(&b.id), None, 0).unwrap();
    assert_eq!(add_file(&state, &q, None).unwrap().book, a.id);
    for (id, path) in [(&a.id, &q), (&b.id, &p)] {
        let opened = open_file(&state, path, Some(id), None, 0).unwrap();
        assert_eq!(&opened.info.book, id);
    }
    assert!(state.sessions.get(&first.session).is_ok());
    assert!(state.store.pending_index_cleanup().unwrap().is_empty());
}
