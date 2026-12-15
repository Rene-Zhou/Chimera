use super::*;
use crate::tests::sample;

fn mobile_state() -> AppState {
    let state = library_state();
    let sessions = Sessions::mobile_test_window();
    AppState {
        library: crate::library::Library::new(
            state.store.clone(),
            sessions.clone(),
            PathBuf::new(),
        ),
        sessions,
        ..state
    }
}

fn open(state: &AppState, book: &Book, record: bool) -> ApiResult<OpenedBook> {
    let (permit, request) = begin_open(state, &book.file, Some(book.id.clone()), Some(record))?;
    open_requested_file(state, &book.file, request, None, permit)
}

#[test]
fn no_open_or_registration_until_ready_and_no_late_open_after_replacement() {
    let state = mobile_state();
    let a = sample("basic-utf8.chm");
    assert!(matches!(
        begin_open(&state, &a.file, None, Some(false)),
        Err(ApiError::ContentUnavailable)
    ));
    assert!(matches!(
        open(&state, &a, true),
        Err(ApiError::ContentUnavailable)
    ));
    let disconnect = state.sessions.connect_test_reader();
    let (permit, request) = begin_open(&state, &a.file, None, None).unwrap();
    disconnect();
    let stop = state.sessions.connect_test_reader();
    assert!(matches!(
        open_requested_file(&state, &a.file, request, None, permit),
        Err(ApiError::ContentUnavailable)
    ));
    assert!(state.store.books().unwrap().is_empty());
    assert!(state.sessions.book(&a.id).unwrap().is_none());
    let opened = open(&state, &a, true).unwrap();
    assert!(state.sessions.get(&opened.session).is_ok());
    stop();
    assert!(matches!(
        state.sessions.get(&opened.session),
        Err(ApiError::SessionClosed)
    ));
}

#[test]
fn preview_first_read_remains_per_session_and_cannot_survive_disconnect() {
    let state = mobile_state();
    let a = sample("basic-utf8.chm");
    let disconnect = state.sessions.connect_test_reader();
    assert!(matches!(open(&state, &a, false), Err(ApiError::NotFound)));
    add_file(&state, &a.file, None).unwrap();
    let home = open(&state, &a, false).unwrap();
    let pending = open(&state, &a, false).unwrap();
    let source = state.sessions.get(&home.session).unwrap();
    let fork = fork_book(
        &state.sessions,
        &source,
        state.sessions.open_permit().unwrap(),
    )
    .unwrap();
    assert_ne!(home.content_base, fork.content_base);
    assert!(state.store.books().unwrap()[0].last_opened_at.is_none());
    let page = Locator::page(a.id.clone(), "/index.htm");
    let save =
        |session: &str| position_write(&state, page.clone(), Some(session.into())).unwrap()();
    assert_eq!(save(&fork.session), Err(ApiError::InvalidInput));
    state.sessions.close(&fork.session).unwrap();
    assert_eq!(save(&home.session), Ok(()));
    assert_eq!(save(&home.session), Err(ApiError::InvalidInput));
    let saved = state.store.books().unwrap();
    assert!(saved[0].last_opened_at.is_some());
    let write = position_write(
        &state,
        Locator::page(a.id.clone(), "/log.htm"),
        Some(pending.session),
    )
    .unwrap();
    disconnect();
    let stop = state.sessions.connect_test_reader();
    assert_eq!(write(), Err(ApiError::SessionClosed));
    assert_eq!(state.store.books().unwrap(), saved);
    assert_eq!(state.store.position(&a.id).unwrap(), Some(page));
    stop();
}

#[test]
fn cross_book_activation_rechecks_source_and_closes_only_failed_registration() {
    let state = mobile_state();
    let stop = state.sessions.connect_test_reader();
    let a = sample("cross-book-a.chm");
    let b = sample("cross-book-b.chm");
    let start = |source: &Session, close| {
        let permit = state.sessions.open_permit()?;
        let request = state.library.begin(Intent::CrossBook)?;
        let href = format!(
            "{}_chimera/open-book?file=cross-book-b.chm&path=%2F",
            source.base
        );
        let link = parse_cross_link(source, &href)?;
        let book = find_other_book(&source.book, &state.store.books()?, &link.file)?;
        let page = book.cross_book_page(&link.path, link.fragment.as_deref())?;
        if close {
            state.sessions.close(&source.token)?;
        }
        activate(&state, book, page, None, permit, Some(source), request)
    };
    let first = open(&state, &a, true).unwrap();
    let source = state.sessions.get(&first.session).unwrap();
    assert!(matches!(start(&source, true), Err(ApiError::SessionClosed)));
    assert_eq!(state.store.books().unwrap().len(), 1);
    assert!(state.sessions.book(&b.id).unwrap().is_none());

    let second = open(&state, &a, true).unwrap();
    let source = state.sessions.get(&second.session).unwrap();
    let request = state.library.begin(Intent::CrossBook).unwrap();
    let prepared = state
        .library
        .prepare(request, b.saved(true).unwrap())
        .unwrap();
    let provisional = state
        .sessions
        .open(
            b.clone(),
            state.sessions.open_permit().unwrap(),
            Some(&source),
        )
        .unwrap();
    // 预检后书库变更，提交冲突不应撤销来源、不应保留临时目标。
    state
        .library
        .register(chimera_store::Book {
            path: b.file.clone(),
            ..sample("anchors.chm").saved(false).unwrap()
        })
        .unwrap();
    assert!(matches!(
        finish_open(
            &state,
            &provisional,
            b.info().unwrap(),
            b.default_page().unwrap(),
            None,
            prepared
        ),
        Err(ApiError::NotFound)
    ));
    assert!(state.sessions.book(&b.id).unwrap().is_none());
    assert!(state.sessions.get(&second.session).is_ok());
    // 明确地把目标路径重新登记给 B，跨书链接不能自动覆盖冲突归属。
    assert!(matches!(start(&source, false), Err(ApiError::NotFound)));
    add_file(&state, &b.file, Some(&b.id)).unwrap();
    let opened = start(&source, false).unwrap();
    assert_eq!(opened.info.book, b.id);
    state.sessions.close(&source.token).unwrap();
    assert!(state.sessions.get(&opened.session).is_ok());
    stop();
}
