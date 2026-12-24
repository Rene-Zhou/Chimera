use super::*;
use tokio::{net::TcpStream, task::JoinHandle, time::timeout};

const LIMIT: Duration = Duration::from_secs(3);

async fn local() -> (TcpListener, AppState, Provider) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, provider) = setup(
        &format!("http://{}", listener.local_addr().unwrap()),
        Endpoint::Chat,
        None,
    );
    (listener, state, provider)
}

async fn accepted(
    listener: &TcpListener,
    state: &AppState,
    req: Fetch,
) -> (TcpStream, JoinHandle<ApiResult<Started>>) {
    let s = state.clone();
    let task = tokio::spawn(async move { start(&s, req).await });
    let (socket, _) = timeout(LIMIT, listener.accept()).await.unwrap().unwrap();
    (socket, task)
}

async fn held(
    listener: &TcpListener,
    state: &AppState,
    req: Fetch,
) -> (
    TcpStream,
    JoinHandle<ApiResult<Started>>,
    std::sync::mpsc::Sender<()>,
) {
    let (entered, rx) = tokio::sync::oneshot::channel();
    let (tx, resume) = std::sync::mpsc::channel();
    *state.agent.before_body.lock().unwrap() = Some(Box::new(move || {
        entered.send(()).unwrap();
        let _ = resume.recv_timeout(LIMIT * 3);
    }));
    let (mut socket, task) = accepted(listener, state, req).await;
    timeout(LIMIT, async {
        rx.await.unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            bytes.push(socket.read_u8().await.unwrap());
        }
    })
    .await
    .unwrap();
    (socket, task, tx)
}

async fn no_body(socket: &mut TcpStream) {
    match timeout(LIMIT, socket.read(&mut [0])).await.unwrap() {
        Ok(n) => assert_eq!(n, 0, "撤销后仍收到正文"),
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset),
    }
}

async fn early_response(response: &[u8], switch: bool) {
    let (listener, state, p) = local().await;
    let req = request(&state, &p);
    let id = req.request_id.clone();
    let (mut socket, task, resume) = held(&listener, &state, req).await;
    if switch {
        configure(
            &state,
            Patch {
                confirm_before_send: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    }
    socket.write_all(response).await.unwrap();
    let result = timeout(LIMIT, task).await.unwrap().unwrap();
    assert_eq!(result.err(), Some(ApiError::NotDelivered));
    assert!(state.sessions.network.poll(&id).await.is_err());
    no_body(&mut socket).await;
    resume.send(()).unwrap();
}

#[tokio::test]
async fn headers_before_delivery() {
    early_response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n", false).await;
}
#[tokio::test]
async fn full_response_before_delivery() {
    early_response(
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
        true,
    )
    .await;
}
#[tokio::test]
async fn rejection_before_delivery() {
    early_response(
        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n",
        false,
    )
    .await;
}

#[tokio::test]
async fn cancellation_and_header_timeout_stop_pending_delivery() {
    for cancel in [true, false] {
        let (listener, state, p) = local().await;
        let req = request(&state, &p);
        let id = req.request_id.clone();
        let (mut socket, task, resume) = held(&listener, &state, req).await;
        if cancel {
            state.sessions.network.cancel(&id).unwrap();
        } else {
            tokio::time::pause();
            advance(Duration::from_secs(121)).await;
            tokio::time::resume();
        }
        let result = timeout(LIMIT, task).await.unwrap().unwrap();
        resume.send(()).unwrap();
        assert_eq!(
            result.err(),
            Some(if cancel {
                ApiError::Cancelled
            } else {
                ApiError::Timeout
            })
        );
        no_body(&mut socket).await;
    }
}

#[tokio::test]
async fn clear_history_blocks_pending_delivery() {
    for single in [false, true] {
        let (listener, state, p) = local().await;
        let book = crate::tests::sample("anchors.chm");
        state.library.register(book.saved(false).unwrap()).unwrap();
        let session = state.sessions.open(book.clone(), 0, None).unwrap();
        let mut req = request(&state, &p);
        if single {
            req.grant = current_grant(
                &state,
                AgentScope::Session {
                    session: session.token.clone(),
                },
                vec![],
            )
            .unwrap()
            .grant;
        }
        req.books = vec![book.id.clone()];
        let epoch = list(&state.history).unwrap().epoch;
        let old = create(&state, &epoch, "synthetic", db::Scope::Library).unwrap();
        append(&state, &old.id, "synthetic-history").unwrap();
        req.body = r#"{"model":"demo","messages":[{"content":"synthetic-history"}]}"#.into();
        let (mut socket, task, resume) = held(&listener, &state, req).await;
        clear_history(&state).unwrap();
        assert!(list(&state.history).unwrap().items.is_empty());
        resume.send(()).unwrap();
        no_body(&mut socket).await;
        assert_eq!(task.await.unwrap().err(), Some(ApiError::HistoryCleared));
    }
}

async fn reading(listener: &TcpListener, state: &AppState, req: Fetch) -> TcpStream {
    let (mut socket, task) = accepted(listener, state, req).await;
    received(&mut socket).await;
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n")
        .await
        .unwrap();
    task.await.unwrap().unwrap();
    socket
}

#[tokio::test]
async fn replacement_cancels_active_response() {
    for action in ["import", "relocate", "register"] {
        let (listener, state, p) = local().await;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("book.chm");
        let original = crate::tests::sample("anchors.chm");
        std::fs::copy(&original.file, &path).unwrap();
        let book = crate::book::Book::open(&path).unwrap();
        state.library.register(book.saved(false).unwrap()).unwrap();
        let mut req = request(&state, &p);
        req.books = vec![book.id.clone()];
        let id = req.request_id.clone();
        let mut socket = reading(&listener, &state, req).await;
        if action == "relocate" {
            state
                .library
                .register(original.saved(false).unwrap())
                .unwrap();
        } else {
            std::fs::remove_file(&path).unwrap();
            std::fs::copy(&crate::tests::sample("basic-utf8.chm").file, &path).unwrap();
            if action == "import" {
                std::fs::write(
                    root.join("ReadingState.json"),
                    serde_json::to_vec(&serde_json::json!({"recents":[&path]})).unwrap(),
                )
                .unwrap();
                super::super::super::import_v1_from(&state, Some(root))
                    .await
                    .unwrap();
            } else {
                let other = crate::book::Book::open(&path).unwrap();
                state.library.register(other.saved(false).unwrap()).unwrap();
            }
            assert_eq!(
                state.store.book_location(&book.id).unwrap(),
                chimera_store::BookLocation::Hidden
            );
        }
        let _ = socket.write_all(b"ok").await;
        assert_eq!(
            timeout(LIMIT, state.sessions.network.poll(&id))
                .await
                .unwrap()
                .err(),
            Some(ApiError::Cancelled),
            "{action}"
        );
    }
}

#[cfg(feature = "mobile-reader-runtime")]
#[tokio::test]
async fn retiring_native_reader_interrupts_pending_poll() {
    let (listener, mut state, p) = local().await;
    state.sessions = crate::protocol::Sessions::mobile_test_window();
    state.library = crate::library::Library::new(
        state.store.clone(),
        state.sessions.clone(),
        Default::default(),
    );
    let retire = state.sessions.connect_test_reader();
    let book = crate::tests::sample("anchors.chm");
    state.library.register(book.saved(false).unwrap()).unwrap();
    let session = state
        .sessions
        .open(book.clone(), state.sessions.open_permit().unwrap(), None)
        .unwrap();
    let mut req = request(&state, &p);
    req.grant = current_grant(
        &state,
        AgentScope::Session {
            session: session.token.clone(),
        },
        vec![],
    )
    .unwrap()
    .grant;
    req.books = vec![book.id.clone()];
    let id = req.request_id.clone();
    let mut socket = reading(&listener, &state, req).await;
    let mut poll = std::pin::pin!(state.sessions.network.poll(&id));
    assert!(timeout(Duration::from_millis(10), &mut poll).await.is_err());
    tokio::task::spawn_blocking(retire).await.unwrap();
    assert!(state.sessions.get(&session.token).is_err());
    let _ = socket.write_all(b"ok").await;
    assert_eq!(
        timeout(LIMIT, poll).await.unwrap().err(),
        Some(ApiError::Cancelled)
    );
}

#[test]
fn layered_credentials_and_limits() {
    let (state, _) = setup("http://127.0.0.1:1", Endpoint::Chat, None);
    let session = state
        .sessions
        .open(crate::tests::sample("anchors.chm"), 0, None)
        .unwrap();
    let token = &session.token;
    let epoch = list(&state.history).unwrap().epoch;
    let chat = create(&state, &epoch, "synthetic", db::Scope::Library).unwrap();
    let coded = |prefix: &str| {
        token
            .bytes()
            .map(|b| format!("{prefix}{b:02x}"))
            .collect::<String>()
    };
    for value in [
        coded("%25"),
        coded("%5Cu00"),
        coded("\\u005cu00"),
        coded("&bsol;u00"),
        coded("&percnt;"),
        token
            .bytes()
            .enumerate()
            .map(|(i, b)| match i % 3 {
                0 => format!("&amp;#x{b:02X};"),
                1 => format!("%26%23{b};"),
                _ => format!("\\u0025{b:02x}"),
            })
            .collect(),
        format!("%{}41", "25".repeat(20)),
    ] {
        let body = serde_json::json!({"model":"demo","messages":[{"content":value}]}).to_string();
        assert_eq!(reject_token(&state, &body), Err(ApiError::InvalidInput));
        assert_eq!(append(&state, &chat.id, &body), Err(ApiError::InvalidInput));
    }
    assert!(
        append(
            &state,
            &chat.id,
            r#"C:\docs\usage.htm 100% &amp; &#x4e2d; \u4e2d %20 %FF %zz"#
        )
        .is_ok()
    );
}

#[test]
fn credentials_in_titles() {
    let (state, _) = setup("http://127.0.0.1:1", Endpoint::Chat, None);
    let session = state
        .sessions
        .open(crate::tests::sample("anchors.chm"), 0, None)
        .unwrap();
    let epoch = list(&state.history).unwrap().epoch;
    let chat = create(&state, &epoch, "synthetic", db::Scope::Library).unwrap();
    let nested = format!(
        "&amp;#{};{}",
        session.token.as_bytes()[0],
        &session.token[1..]
    );
    let encoded = format!(
        "%25{:02x}{}",
        session.token.as_bytes()[0],
        &session.token[1..]
    );
    for value in [&session.token, &nested, &encoded] {
        assert_eq!(
            create(&state, &epoch, value, db::Scope::Library).err(),
            Some(ApiError::InvalidInput)
        );
        assert_eq!(rename(&state, &chat.id, value), Err(ApiError::InvalidInput));
    }
    let items = list(&state.history).unwrap().items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].title, "synthetic");
}

#[tokio::test]
async fn repeated_policy_changes_fail_closed_after_two_retries() {
    let (listener, state, p) = local().await;
    let book = crate::tests::sample("anchors.chm");
    state.library.register(book.saved(false).unwrap()).unwrap();
    let mut req = request(&state, &p);
    req.books = vec![book.id.clone()];
    let (mut socket, task, resume) = held(&listener, &state, req).await;
    let mut resume = resume;
    for _ in 0..2 {
        state.sessions.network.changed();
        let (entered, rx) = tokio::sync::oneshot::channel();
        let (tx, wait) = std::sync::mpsc::channel();
        resume.send(()).unwrap();
        *state.agent.before_body.lock().unwrap() = Some(Box::new(move || {
            entered.send(()).unwrap();
            let _ = wait.recv_timeout(LIMIT * 2);
        }));
        timeout(LIMIT, rx).await.unwrap().unwrap();
        resume = tx;
    }
    state.sessions.network.changed();
    resume.send(()).unwrap();
    let result = timeout(LIMIT, task).await.unwrap().unwrap();
    assert_eq!(result.err(), Some(ApiError::Busy));
    no_body(&mut socket).await;
}

#[tokio::test]
async fn oversized_source_lists_are_rejected_before_hashing() {
    let (_listener, state, p) = local().await;
    let ids = vec![crate::tests::sample("anchors.chm").id.clone(); 257];
    assert!(serde_json::from_value::<SourceBooks>(serde_json::json!(&ids[..256])).is_ok());
    assert!(serde_json::from_value::<SourceBooks>(serde_json::json!(&ids)).is_err());
    assert_eq!(
        current_grant(&state, AgentScope::Library, ids.clone()).err(),
        Some(ApiError::InvalidInput)
    );
    assert_eq!(
        check_scope(&state, &AgentScope::Library, &ids),
        Err(ApiError::InvalidInput)
    );
    let mut req = request(&state, &p);
    req.books = ids;
    assert_eq!(start(&state, req).await.err(), Some(ApiError::InvalidInput));
}

#[test]
fn normal_two_mib_body() {
    let (state, _) = setup("http://127.0.0.1:1", Endpoint::Chat, None);
    state
        .sessions
        .open(crate::tests::sample("anchors.chm"), 0, None)
        .unwrap();
    let mut body = String::from(r#"{"model":"demo","messages":[{"content":""#);
    let prose =
        r#"普通正文和示例 https://example.invalid/a%20b C:\\docs\\index.htm &amp; 100% \u4E2D "#;
    let suffix = r#""}]}"#;
    let size = 2 * 1024 * 1024;
    body.push_str(&prose.repeat((size - suffix.len() - body.len()) / prose.len()));
    body.push_str(&" ".repeat(size - suffix.len() - body.len()));
    body.push_str(suffix);
    let mut samples = Vec::new();
    for _ in 0..11 {
        let begin = std::time::Instant::now();
        reject_token(&state, &body).unwrap();
        samples.push(begin.elapsed());
    }
    samples.sort_unstable();
    eprintln!("2 MiB 凭证检查（11 次中位数） {:?}", samples[5]);
}

#[tokio::test]
async fn clear_revokes_unregistered_grants_queued_starts_and_streams() {
    let (listener, state, p) = local().await;
    let epoch = list(&state.history).unwrap().epoch;
    let req = request(&state, &p);
    let id = req.request_id.clone();
    let mut socket = reading(&listener, &state, req).await;
    let old = request(&state, &p);
    let queued = start(&state, request(&state, &p));
    clear_history(&state).unwrap();
    let _ = socket.write_all(b"ok").await;
    assert_eq!(
        state.sessions.network.poll(&id).await.err(),
        Some(ApiError::HistoryCleared)
    );
    assert_eq!(
        open_grant(&state, AgentScope::Library, vec![], &epoch).err(),
        Some(ApiError::HistoryCleared)
    );
    assert_eq!(queued.await.err(), Some(ApiError::HistoryCleared));
    tokio::select! {
        _ = listener.accept() => panic!("清空前的授权仍能联网"),
        result = start(&state, old) => assert_eq!(result.err(), Some(ApiError::HistoryCleared))
    }
    current_grant(&state, AgentScope::Library, vec![]).unwrap();
}
