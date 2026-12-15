use super::*;
use crate::tests::sample;

fn restart(root: &Path) -> AppState {
    state_at(&root.join("library.db"), root.join("cache"))
}

fn preview(state: &AppState, book: &Book, locator: Option<Locator>) -> ApiResult<OpenedBook> {
    let request = state
        .library
        .begin(open_intent(Some(book.id.clone()), Some(false))?)?;
    open_requested_file(
        state,
        &book.file,
        request,
        locator,
        state.sessions.generation()?,
    )
}

#[test]
fn preview_close_and_restart_preserves_unread_and_previous_reading() {
    let book = sample("basic-utf8.chm");
    for opened in [None, Some(12)] {
        let dir = tempfile::tempdir().unwrap();
        let state = restart(dir.path());
        let saved = chimera_store::Book {
            last_opened_at: opened,
            ..book.saved(false).unwrap()
        };
        state.store.register_book(&saved).unwrap();
        let position = opened.map(|_| Locator::page(book.id.clone(), "/beacon.htm"));
        if let Some(position) = &position {
            state.store.set_position(position).unwrap();
        }
        let home = preview(&state, &book, position.clone()).unwrap();
        let active = state.sessions.get(&home.session).unwrap();
        assert_eq!(active.book.id, book.id);
        assert!(!active.book.toc().unwrap().nodes.is_empty());
        drop(active);
        state.sessions.close(&home.session).unwrap();
        drop(state);
        let restarted = restart(dir.path());
        assert_eq!(restarted.store.books().unwrap(), [saved]);
        assert_eq!(restarted.store.position(&book.id).unwrap(), position);
    }
}

fn save(state: &AppState, pos: &Locator, session: Option<&str>) -> ApiResult<()> {
    position_write(state, pos.clone(), session.map(str::to_owned))?()
}

#[test]
fn first_read_is_tracked_through_exit_and_persisted_without_scrolling() {
    let book = sample("basic-utf8.chm");
    for opened in [None, Some(12)] {
        let dir = tempfile::tempdir().unwrap();
        let state = restart(dir.path());
        let saved = chimera_store::Book {
            last_opened_at: opened,
            ..book.saved(false).unwrap()
        };
        state.store.register_book(&saved).unwrap();
        let home = preview(&state, &book, None).unwrap();
        let page = Locator::page(book.id.clone(), "/beacon.htm");
        let write = position_write(&state, page.clone(), Some(home.session)).unwrap();
        let pending = state.session_writes.clone();
        assert!(!pending.drain(Duration::ZERO));
        let worker = std::thread::spawn(write);
        assert!(pending.drain(Duration::from_secs(1)));
        drop(state);
        let restarted = restart(dir.path());
        worker.join().unwrap().unwrap();
        let current = &restarted.store.books().unwrap()[0];
        assert!(current.last_opened_at.unwrap() > 12);
        assert_eq!(current.added_at, saved.added_at);
        assert_eq!(restarted.store.position(&book.id).unwrap(), Some(page));
    }
}

#[test]
fn preview_needs_visible_identity_and_keeps_it_on_default_retry() {
    let dir = tempfile::tempdir().unwrap();
    let state = restart(dir.path());
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    assert!(matches!(
        open_intent(None, Some(false)),
        Err(ApiError::InvalidInput)
    ));
    assert!(matches!(preview(&state, &a, None), Err(ApiError::NotFound)));
    assert!(state.store.books().unwrap().is_empty());
    add_file(&state, &a.file, None).unwrap();
    let before = state.store.books().unwrap();
    let wrong = Locator::page(b.id.clone(), "/index.htm");
    assert!(matches!(
        preview(&state, &a, Some(wrong)),
        Err(ApiError::InvalidInput)
    ));
    let missing = Locator::page(a.id.clone(), "/missing.htm");
    assert!(matches!(
        preview(&state, &a, Some(missing)),
        Err(ApiError::NotFound)
    ));
    let request = state
        .library
        .begin(open_intent(Some(a.id.clone()), Some(false)).unwrap())
        .unwrap();
    assert!(matches!(
        open_requested_file(&state, &b.file, request, None, 0),
        Err(ApiError::InvalidInput)
    ));
    assert!(state.sessions.book(&a.id).unwrap().is_none());
    assert!(state.sessions.book(&b.id).unwrap().is_none());
    preview(&state, &a, None).unwrap();
    assert_eq!(state.store.books().unwrap(), before);
    state.library.remove(&a.id).unwrap();
    assert!(matches!(preview(&state, &a, None), Err(ApiError::NotFound)));
    assert!(state.store.books().unwrap().is_empty());
}

#[test]
fn first_read_rejects_wrong_book_revocation_and_non_preview_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let state = restart(dir.path());
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    add_file(&state, &a.file, None).unwrap();
    add_file(&state, &b.file, None).unwrap();
    let page = Locator::page(a.id.clone(), "/index.htm");
    let wrong = Locator::page(b.id.clone(), "/index.htm");
    for reload in [false, true] {
        let home = preview(&state, &a, None).unwrap();
        assert_eq!(
            save(&state, &wrong, Some(&home.session)),
            Err(ApiError::InvalidInput)
        );
        let write = position_write(&state, page.clone(), Some(home.session.clone())).unwrap();
        if reload {
            state.reset_window();
        } else {
            state.sessions.close(&home.session).unwrap();
        }
        assert_eq!(write(), Err(ApiError::SessionClosed));
    }
    assert!(
        state
            .store
            .books()
            .unwrap()
            .iter()
            .all(|b| b.last_opened_at.is_none())
    );
    assert_eq!(state.store.position(&a.id).unwrap(), None);
    assert_eq!(state.store.position(&b.id).unwrap(), None);
    for flag in [None, Some(true)] {
        let request = state
            .library
            .begin(open_intent(None, flag).unwrap())
            .unwrap();
        let opened = open_requested_file(
            &state,
            &a.file,
            request,
            None,
            state.sessions.generation().unwrap(),
        )
        .unwrap();
        assert_eq!(
            save(&state, &page, Some(&opened.session)),
            Err(ApiError::InvalidInput)
        );
        assert!(state.store.books().unwrap()[0].last_opened_at.is_some());
    }
}

#[test]
fn queued_first_read_cannot_undo_changes_from_another_connection() {
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    for change in ["remove", "replace", "relocate", "readd", "move_back"] {
        let dir = tempfile::tempdir().unwrap();
        let state = restart(dir.path());
        let writer = restart(dir.path());
        let moved = dir.path().join("moved.chm");
        std::fs::copy(&a.file, &moved).unwrap();
        add_file(&state, &a.file, None).unwrap();
        let old = Locator::page(a.id.clone(), "/log.htm");
        save(&state, &old, None).unwrap();
        let home = preview(&state, &a, None).unwrap();
        let write = position_write(
            &state,
            Locator::page(a.id.clone(), "/index.htm"),
            Some(home.session),
        )
        .unwrap();
        match change {
            "remove" | "readd" => {
                writer.library.remove(&a.id).unwrap();
                if change == "readd" {
                    add_file(&writer, &a.file, None).unwrap();
                }
            }
            "replace" => {
                writer
                    .library
                    .register(chimera_store::Book {
                        path: a.file.clone(),
                        ..b.saved(false).unwrap()
                    })
                    .unwrap();
            }
            _ => {
                add_file(&writer, &moved, Some(&a.id)).unwrap();
                if change == "move_back" {
                    add_file(&writer, &a.file, Some(&a.id)).unwrap();
                }
            }
        }
        let before = writer.store.books().unwrap();
        let cleanup = writer.store.pending_index_cleanup().unwrap();
        assert_eq!(write(), Err(ApiError::NotFound), "{change}");
        assert_eq!(state.store.books().unwrap(), before);
        assert_eq!(state.store.position(&a.id).unwrap(), Some(old));
        assert_eq!(state.store.pending_index_cleanup().unwrap(), cleanup);
    }
}

#[test]
fn concurrent_first_read_consumes_only_its_session_and_replay_cannot_rewind() {
    let dir = tempfile::tempdir().unwrap();
    let state = restart(dir.path());
    let a = sample("basic-utf8.chm");
    add_file(&state, &a.file, None).unwrap();
    let home = preview(&state, &a, None).unwrap();
    let other = preview(&state, &a, None).unwrap();
    let first = Locator::page(a.id.clone(), "/index.htm");
    let next = Locator::page(a.id.clone(), "/beacon.htm");
    let start = std::sync::Barrier::new(2);
    let attempt = |page: &Locator| {
        start.wait();
        save(&state, page, Some(&home.session))
    };
    let (one, two) = std::thread::scope(|s| {
        let worker = s.spawn(|| attempt(&first));
        let two = attempt(&next);
        (worker.join().unwrap(), two)
    });
    let rejected = Err(ApiError::InvalidInput);
    assert!((one == Ok(()) && two == rejected) || (one == rejected && two == Ok(())));
    let winner = if one.is_ok() { &first } else { &next };
    assert_eq!(state.store.position(&a.id).unwrap().as_ref(), Some(winner));
    let later = Locator::page(a.id.clone(), "/log.htm");
    save(&state, &later, None).unwrap();
    assert_eq!(save(&state, &first, Some(&home.session)), rejected);
    assert_eq!(state.store.position(&a.id).unwrap(), Some(later));
    save(&state, &next, Some(&other.session)).unwrap();
    assert_eq!(state.store.position(&a.id).unwrap(), Some(next));
}

#[test]
fn storage_failure_keeps_preview_retryable_and_normal_positions_preserve_time() {
    let dir = tempfile::tempdir().unwrap();
    let state = restart(dir.path());
    let a = sample("basic-utf8.chm");
    let saved = chimera_store::Book {
        last_opened_at: Some(12),
        ..a.saved(false).unwrap()
    };
    state.store.register_book(&saved).unwrap();
    let old = Locator::page(a.id.clone(), "/log.htm");
    save(&state, &old, None).unwrap();
    let home = preview(&state, &a, None).unwrap();
    // 同一宿主会话，首次提交只给只读连接，模拟事务无法开启。
    let readonly = AppState {
        store: Arc::new(
            chimera_store::Store::open_read_only(&dir.path().join("library.db")).unwrap(),
        ),
        ..state.clone()
    };
    let page = Locator::page(a.id.clone(), "/index.htm");
    assert_eq!(
        save(&readonly, &page, Some(&home.session)),
        Err(ApiError::Storage)
    );
    assert!(state.session_writes.drain(Duration::ZERO));
    assert_eq!(state.store.books().unwrap(), [saved]);
    assert_eq!(state.store.position(&a.id).unwrap(), Some(old));
    save(&state, &page, Some(&home.session)).unwrap();
    assert!(state.store.books().unwrap()[0].last_opened_at.unwrap() > 12);
    assert_eq!(state.store.position(&a.id).unwrap(), Some(page));
}

#[test]
fn preview_does_not_change_normal_or_cross_book_open_semantics() {
    let dir = tempfile::tempdir().unwrap();
    let state = restart(dir.path());
    let a = sample("cross-book-a.chm");
    let b = sample("cross-book-b.chm");
    add_file(&state, &a.file, None).unwrap();
    let home = preview(&state, &a, None).unwrap();
    let source = state.sessions.get(&home.session).unwrap();
    let request = state.library.begin(Intent::CrossBook).unwrap();
    let target = checked_book(&b.file, Some(&b.id)).unwrap();
    let page = target.default_page().unwrap();
    let opened = activate(&state, target, page, None, 0, Some(&source), request).unwrap();
    assert_eq!(opened.info.book, b.id);
    let books = state.store.books().unwrap();
    assert_eq!(books[0].id, b.id);
    assert!(books[0].last_opened_at.is_some());
    assert_eq!(books[1].last_opened_at, None);
    let ordinary = open_file(&state, &a.file, Some(&a.id), None, 0).unwrap();
    let pos = Locator::page(a.id.clone(), "/index.htm");
    assert_eq!(
        save(&state, &pos, Some(&ordinary.session)),
        Err(ApiError::InvalidInput)
    );
    assert!(
        state
            .store
            .books()
            .unwrap()
            .iter()
            .all(|b| b.last_opened_at.is_some())
    );
    save(&state, &pos, Some(&home.session)).unwrap();
}
