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
    let (_pending, work) = begin_open(
        state,
        SelectedFile::new(book.file.clone()),
        None,
        Some(book.id.clone()),
        Some(record),
    )?;
    work()
}

#[test]
fn no_open_or_registration_until_ready_and_no_late_open_after_replacement() {
    let state = mobile_state();
    let a = sample("basic-utf8.chm");
    assert!(matches!(
        begin_open(
            &state,
            SelectedFile::new(a.file.clone()),
            None,
            None,
            Some(false)
        ),
        Err(ApiError::ContentUnavailable)
    ));
    assert!(matches!(
        open(&state, &a, true),
        Err(ApiError::ContentUnavailable)
    ));
    let disconnect = state.sessions.connect_test_reader();
    let (_pending, work) =
        begin_open(&state, SelectedFile::new(a.file.clone()), None, None, None).unwrap();
    disconnect();
    let stop = state.sessions.connect_test_reader();
    assert!(matches!(work(), Err(ApiError::ContentUnavailable)));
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
    let permit = state.sessions.open_permit().unwrap();
    let provisional = state
        .sessions
        .open(b.clone(), permit.clone(), Some(&source))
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
            Opening {
                session: &provisional,
                permit,
                source: Some(&source)
            },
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

#[cfg(all(unix, not(target_os = "android")))]
const PICKS: [&str; 8] = [
    "87654321-0000-4000-8000-000000000001",
    "87654321-0000-4000-8000-000000000002",
    "87654321-0000-4000-8000-000000000003",
    "87654321-0000-4000-8000-000000000004",
    "87654321-0000-4000-8000-000000000005",
    "87654321-0000-4000-8000-000000000006",
    "87654321-0000-4000-8000-000000000007",
    "87654321-0000-4000-8000-000000000008",
];

#[cfg(all(unix, not(target_os = "android")))]
#[test]
fn open_input_releases_picks_on_wire_errors_before_begin_open() {
    use crate::android_files::Host;
    use serde_json::json;
    use tauri::ipc::InvokeBody;

    let state = mobile_state();
    let files = Host::test_picker(state.store.clone());
    let select = |path| SelectedFile {
        path,
        files: Some(files.clone()),
    };
    let book = sample("basic-utf8.chm").id.clone();
    for (i, id) in PICKS.into_iter().enumerate() {
        let path = files.test_pick(id).unwrap();
        let input = match i % 3 {
            0 => {
                json!({"path":path,"expectedBook":book,"locator":{"book":book,"path":"relative.htm"}})
            }
            1 => json!({"path":path,"expectedBook":"bad-id"}),
            _ => json!({"path":path,"recordOpen":0}),
        };
        assert!(matches!(
            open_input(&InvokeBody::Json(input), select),
            Err(ApiError::InvalidInput)
        ));
    }
    assert_eq!(files.test_pending(), 0);
    let path = files
        .test_pick("87654321-0000-4000-8000-000000000009")
        .unwrap();
    let body = InvokeBody::Json(json!({"path":path,"expectedBook":book,"recordOpen":false,
        "locator":{"book":book,"path":"/index.htm"}}));
    let (file, options) = open_input(&body, select).unwrap();
    assert_eq!(file.path, path);
    assert_eq!(options.expected_book, Some(book));
    assert_eq!(options.record_open, Some(false));
    assert_eq!(options.locator.unwrap().path, "/index.htm");
    assert_eq!(files.test_pending(), 1);
    drop(file);
    assert_eq!(files.test_pending(), 0);
}

#[cfg(all(unix, not(target_os = "android")))]
#[test]
fn transaction_releases_unclaimed_files_on_errors_and_queue_cancellation() {
    use crate::android_files::Host;
    let state = mobile_state();
    let stop = state.sessions.connect_test_reader();
    let files = Host::test_picker(state.store.clone());
    let state = AppState {
        library: state.library.with_android_files(files.clone()),
        ..state
    };
    let a = sample("basic-utf8.chm");
    let b = sample("anchors.chm");
    for (i, id) in PICKS.into_iter().enumerate() {
        let file = SelectedFile {
            path: files.test_pick(id).unwrap(),
            files: Some(files.clone()),
        };
        if i % 4 == 0 {
            assert!(matches!(
                begin_open(&state, file, None, None, Some(false)),
                Err(ApiError::InvalidInput)
            ));
            continue;
        }
        let locator = match i % 4 {
            1 => Some(Locator::page(b.id.clone(), "/index.htm")),
            2 => Some(Locator::page(a.id.clone(), "relative.htm")),
            _ => None,
        };
        let (pending, work) = begin_open(&state, file, locator, Some(a.id.clone()), None).unwrap();
        if i % 4 == 3 {
            drop(pending);
            assert_eq!(files.test_pending(), 0);
            assert!(matches!(work(), Err(ApiError::Cancelled)));
        } else {
            assert!(matches!(work(), Err(ApiError::InvalidInput)));
        }
    }
    assert_eq!(files.test_pending(), 0);
    assert!(
        files
            .test_pick("87654321-0000-4000-8000-000000000009")
            .is_ok()
    );
    assert!(state.store.books().unwrap().is_empty());
    stop();
}

#[cfg(all(unix, not(target_os = "android")))]
#[test]
fn transaction_abandons_unclaimed_on_read_only_library_and_expired_permit() {
    use crate::android_files::Host;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("library.db");
    let state = mobile_state();
    let stop = state.sessions.connect_test_reader();
    let files = Host::test_picker(state.store.clone());
    let pick = |id| SelectedFile {
        path: files.test_pick(id).unwrap(),
        files: Some(files.clone()),
    };
    drop(chimera_store::Store::open(&db).unwrap());
    let readonly = Arc::new(chimera_store::Store::open_read_only(&db).unwrap());
    let failing = AppState {
        library: crate::library::Library::new(
            readonly.clone(),
            state.sessions.clone(),
            PathBuf::new(),
        )
        .with_android_files(files.clone()),
        store: readonly,
        ..state.clone()
    };
    let selected = pick("87654321-0000-4000-8000-000000000001");
    assert!(matches!(
        begin_open(&failing, selected, None, None, None),
        Err(ApiError::Storage)
    ));
    assert_eq!(files.test_pending(), 0);
    let selected = pick("87654321-0000-4000-8000-000000000002");
    let (pending, work) = begin_open(&state, selected, None, None, None).unwrap();
    stop();
    assert!(matches!(work(), Err(ApiError::ContentUnavailable)));
    drop(pending);
    assert_eq!(files.test_pending(), 0);
    let selected = pick("87654321-0000-4000-8000-000000000003");
    assert!(matches!(
        begin_open(&state, selected, None, None, None),
        Err(ApiError::ContentUnavailable)
    ));
    assert_eq!(files.test_pending(), 0);
}

#[cfg(all(unix, not(target_os = "android")))]
#[test]
fn transaction_abandon_preserves_committed_and_concurrently_claimed_files() {
    use crate::android_files::Host;
    let state = mobile_state();
    let stop = state.sessions.connect_test_reader();
    let files = Host::test_picker(state.store.clone());
    let state = AppState {
        library: state.library.with_android_files(files.clone()),
        ..state
    };
    let selected = |path: &Path| SelectedFile {
        path: path.to_owned(),
        files: Some(files.clone()),
    };
    let path = files
        .test_pick("87654321-0000-4000-8000-000000000001")
        .unwrap();
    let (_pending, work) = begin_open(&state, selected(&path), None, None, None).unwrap();
    let saved = work().unwrap();
    assert!(matches!(
        begin_open(&state, selected(&path), None, None, Some(false)),
        Err(ApiError::InvalidInput)
    ));
    assert_eq!(files.open(&path).unwrap().id, saved.info.book);

    let other = files
        .test_pick("87654321-0000-4000-8000-000000000002")
        .unwrap();
    let (pending, work) = begin_open(&state, selected(&other), None, None, None).unwrap();
    let concurrent = files.open(&other).unwrap();
    drop(pending);
    assert!(matches!(work(), Err(ApiError::Cancelled)));
    files.commit(&other).unwrap();
    assert!(concurrent.source_unchanged());
    assert_eq!(files.test_pending(), 0);
    assert_eq!(state.store.books().unwrap()[0].path, path);
    stop();
}
