use super::network::*;
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::sync::Mutex;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::{Duration, advance},
};

async fn received(socket: &mut tokio::net::TcpStream) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(br#"{"model":"demo"}"#) {
        let mut buf = [0; 4096];
        let count = socket.read(&mut buf).await.unwrap();
        assert!(count > 0 && bytes.len() < 8192);
        bytes.extend_from_slice(&buf[..count]);
    }
    String::from_utf8(bytes).unwrap().to_lowercase()
}
#[derive(Default)]
pub(super) struct Memory(Mutex<std::collections::HashMap<String, String>>);
impl Vault for Memory {
    fn present(&self, account: &str) -> ApiResult<bool> {
        Ok(self.0.lock().unwrap().contains_key(account))
    }
    fn get(&self, account: &str) -> ApiResult<Option<Secret>> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(account)
            .cloned()
            .map(Secret::new))
    }
    fn set(&self, account: &str, value: &Secret) -> ApiResult<()> {
        self.0
            .lock()
            .unwrap()
            .insert(account.into(), value.as_str().into());
        Ok(())
    }
    fn clear(&self, account: &str) -> ApiResult<()> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}
fn save(state: &AppState, id: Option<String>, input: ProviderInput) -> ApiResult<Provider> {
    save_checked(state, id, None, input)
}
fn input(url: &str, endpoint: Endpoint) -> ProviderInput {
    ProviderInput {
        name: "test".into(),
        endpoint,
        base_url: url.into(),
        model: "demo".into(),
        models: None,
        preset: None,
    }
}
fn current_grant(
    state: &AppState,
    scope: AgentScope,
    books: Vec<chimera_locator::BookId>,
) -> ApiResult<AgentGrant> {
    open_grant(state, scope, books, &list(&state.history)?.epoch)
}

fn request(state: &AppState, provider: &Provider) -> Fetch {
    Fetch {
        request_id: uuid::Uuid::new_v4().to_string(),
        provider_id: provider.id.clone(),
        revision: provider.revision.clone(),
        endpoint: provider.input.endpoint,
        grant: current_grant(state, AgentScope::Library, vec![])
            .unwrap()
            .grant,
        books: vec![],
        body: r#"{"model":"demo"}"#.into(),
    }
}
fn setup(url: &str, endpoint: Endpoint, key: Option<&str>) -> (AppState, Provider) {
    let mut state = super::super::tests::library_state();
    state.agent = Arc::new(Agent::new(Arc::new(Memory::default())));
    let provider = save(&state, None, input(url, endpoint)).unwrap();
    configure(
        &state,
        Patch {
            enabled: Some(true),
            active_provider: Some(Some(provider.id.clone())),
            ..Default::default()
        },
    )
    .unwrap();
    if let Some(value) = key {
        store_key(
            &state,
            &provider.id,
            &provider.revision,
            Secret::new(value.into()),
        )
        .unwrap();
    }
    (state, provider)
}

#[test]
fn origin_changes_clear_before_save_and_setting_is_separate() {
    let (state, p) = setup(
        "https://Example.com:443/v1",
        Endpoint::Chat,
        Some("unit-key"),
    );
    assert_eq!(p.host, "example.com");
    let old = p.account().unwrap();
    let update = |url| save(&state, Some(p.id.clone()), input(url, Endpoint::Chat));
    assert!(update("https://example.com/v2").unwrap().has_key);
    assert!(!update("https://example.com:8443/v2").unwrap().has_key);
    assert!(state.agent.vault.get(&old).unwrap().is_none());
    assert!(matches!(
        store_key(&state, &p.id, &p.revision, Secret::new("late".into())),
        Err(ApiError::ProviderChanged)
    ));
    assert_ne!(
        p.account().unwrap(),
        update("https://other.test").unwrap().account().unwrap()
    );
    assert!(
        remove(&state, &p.id)
            .unwrap()
            .settings
            .active_provider
            .is_none()
    );
    for url in [
        "file:///v1",
        "https://user:pass@example.com",
        "https://@example.com",
        "http://8.8.8.8",
        "https://example.com?x",
        "https://example.com#",
    ] {
        assert!(save(&state, None, input(url, Endpoint::Messages)).is_err());
    }
}

#[tokio::test]
async fn endpoints_headers_status_stream_utf8_and_no_key() {
    for (ep, path, key) in [
        (Endpoint::Chat, "chat/completions", true),
        (Endpoint::Responses, "responses", true),
        (Endpoint::Messages, "messages", true),
        (Endpoint::Chat, "chat/completions", false),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (state, p) = setup(
            &format!("http://{}/v1/", listener.local_addr().unwrap()),
            ep,
            key.then_some("unit-key"),
        );
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let sent = received(&mut socket).await;
            assert!(sent.starts_with(&format!("post /v1/{path} http/")));
            assert_eq!(
                sent.contains("authorization: bearer unit-key"),
                key && ep != Endpoint::Messages
            );
            assert_eq!(
                sent.contains("x-api-key: unit-key"),
                ep == Endpoint::Messages
            );
            assert_eq!(
                sent.contains("anthropic-version: 2023-06-01"),
                ep == Endpoint::Messages
            );
            socket
                .write_all(
                    b"HTTP/1.1 429 Busy\r\nContent-Type: text/event-stream\r\n\
                     Retry-After: 2\r\nSet-Cookie: hidden\r\nContent-Length: 65539\r\n\r\n\xe4",
                )
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(10)).await;
            socket.write_all(b"\xb8\xad").await.unwrap();
            socket.write_all(&vec![b'x'; 65536]).await.unwrap();
        });
        let req = request(&state, &p);
        let id = req.request_id.clone();
        let head = start(&state, req).await.unwrap();
        assert_eq!(head.status, 429);
        assert_eq!(head.headers.len(), 2);
        let mut data = Vec::new();
        loop {
            let chunk = state.sessions.network.poll(&id).await.unwrap();
            let bytes = STANDARD.decode(chunk.data).unwrap();
            assert!(bytes.len() <= 32768);
            data.extend(bytes);
            if chunk.done {
                break;
            }
        }
        assert_eq!(data.len(), 65539);
        assert_eq!(&data[..3], "中".as_bytes());
        task.await.unwrap();
    }
}
#[tokio::test]
async fn reject_mismatch_missing_key_and_size_before_network() {
    let (state, p) = setup("https://192.0.2.1/v1", Endpoint::Chat, None);
    let mut req = request(&state, &p);
    req.endpoint = Endpoint::Messages;
    assert!(matches!(
        start(&state, req).await,
        Err(ApiError::EndpointDenied)
    ));
    for body in [
        r#"{"model":"other"}"#,
        r#"{"model":"other","model":"demo"}"#,
    ] {
        let mut req = request(&state, &p);
        req.body = body.into();
        assert!(matches!(
            start(&state, req).await,
            Err(ApiError::EndpointDenied)
        ));
    }
    let mut req = request(&state, &p);
    req.body = "x".repeat(2097153);
    assert!(matches!(
        start(&state, req).await,
        Err(ApiError::RequestTooLarge)
    ));
    assert!(matches!(
        start(&state, request(&state, &p)).await,
        Err(ApiError::CredentialMissing)
    ));
    configure(
        &state,
        Patch {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(matches!(
        start(&state, request(&state, &p)).await,
        Err(ApiError::AiDisabled)
    ));
}
#[tokio::test]
async fn redirects_oversized_responses_and_echoes_are_not_delivered() {
    for (line, error) in [
        (
            "302 Found\r\nLocation: http://127.0.0.1:1",
            ApiError::EndpointDenied,
        ),
        (
            "200 OK\r\nContent-Length: 16777217",
            ApiError::ResponseTooLarge,
        ),
        ("401 Denied\r\nRequest-Id: unit-key", ApiError::StreamError),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (state, p) = setup(
            &format!("http://{}", listener.local_addr().unwrap()),
            Endpoint::Chat,
            Some("unit-key"),
        );
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            received(&mut socket).await;
            socket
                .write_all(format!("HTTP/1.1 {line}\r\n\r\n").as_bytes())
                .await
                .unwrap();
        });
        let err = start(&state, request(&state, &p)).await.err().unwrap();
        assert_eq!(err, error);
        assert!(
            !format!("{err:?}{err}{}", serde_json::to_string(&err).unwrap()).contains("unit-key")
        );
    }
}
#[tokio::test]
async fn cancel_before_start_during_headers_and_pending_poll() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, p) = setup(
        &format!("http://{}", listener.local_addr().unwrap()),
        Endpoint::Chat,
        None,
    );
    let net = &state.sessions.network;
    let req = request(&state, &p);
    net.cancel(&req.request_id).unwrap();
    assert!(matches!(start(&state, req).await, Err(ApiError::Cancelled)));
    for headers in [false, true] {
        let req = request(&state, &p);
        let id = req.request_id.clone();
        let s = state.clone();
        let pending = tokio::spawn(async move { start(&s, req).await });
        let (mut socket, _) = listener.accept().await.unwrap();
        received(&mut socket).await;
        if headers {
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n")
                .await
                .unwrap();
            pending.await.unwrap().unwrap();
            let mut poll = std::pin::pin!(net.poll(&id));
            assert!(
                tokio::time::timeout(Duration::from_millis(5), &mut poll)
                    .await
                    .is_err()
            );
            assert!(matches!(net.poll(&id).await, Err(ApiError::Busy)));
            net.cancel(&id).unwrap();
            assert!(matches!(poll.await, Err(ApiError::Cancelled)));
        } else {
            net.cancel(&id).unwrap();
            assert!(matches!(pending.await.unwrap(), Err(ApiError::Cancelled)));
        }
    }
}

#[test]
fn key_is_write_only_trimmed_and_bound_to_revision() {
    let (state, p) = setup("https://example.com:8443/v1", Endpoint::Chat, None);
    let set =
        |revision: &str, value: &str| store_key(&state, &p.id, revision, Secret::new(value.into()));
    let account = p.account().unwrap();
    assert_eq!(set("example.com", "wrong"), Err(ApiError::ProviderChanged));
    assert!(state.agent.vault.get(&account).unwrap().is_none());
    for invalid in ["\n ", "x y", "x\ny", "x\u{7f}", "é", &"a".repeat(4097)] {
        assert_eq!(set(&p.revision, invalid), Err(ApiError::InvalidInput));
    }
    set(&p.revision, &"x".repeat(4096)).unwrap();
    set(&p.revision, "\n\t unit-sensitive-42  ").unwrap();
    let current = state.agent.vault.get(&account).unwrap().unwrap();
    assert!(current.as_str() == "unit-sensitive-42");
    let config = serde_json::to_string(&config(&state).unwrap()).unwrap();
    assert!(!config.contains(current.as_str()));
    assert!(
        !state
            .store
            .settings()
            .unwrap()
            .to_string()
            .contains(current.as_str())
    );
    let err = serde_json::from_value::<Secret>(serde_json::json!({"unit-sensitive-42":0}))
        .err()
        .unwrap();
    assert!(!format!("{err:?}{err}").contains(current.as_str()));
    save(
        &state,
        Some(p.id.clone()),
        input("https://other.test", Endpoint::Chat),
    )
    .unwrap();
    assert_eq!(set(&p.revision, "late"), Err(ApiError::ProviderChanged));
    assert!(state.agent.vault.get(&account).unwrap().is_none());
}

async fn waiting() -> (
    AppState,
    String,
    tokio::net::TcpStream,
    tokio::task::JoinHandle<ApiResult<Started>>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, p) = setup(
        &format!("http://{}", listener.local_addr().unwrap()),
        Endpoint::Chat,
        None,
    );
    let req = request(&state, &p);
    let id = req.request_id.clone();
    let s = state.clone();
    let pending = tokio::spawn(async move { start(&s, req).await });
    let (mut socket, _) = listener.accept().await.unwrap();
    received(&mut socket).await;
    (state, id, socket, pending)
}

#[tokio::test]
async fn waiting_for_headers_times_out() {
    let (_state, _id, _socket, pending) = waiting().await;
    tokio::time::pause();
    advance(Duration::from_secs(121)).await;
    assert!(matches!(pending.await.unwrap(), Err(ApiError::Timeout)));
}

#[tokio::test]
async fn idle_poll_and_abandoned_queue_have_separate_deadlines() {
    for polling in [true, false] {
        let (state, id, mut socket, pending) = waiting().await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n")
            .await
            .unwrap();
        pending.await.unwrap().unwrap();
        tokio::time::pause();
        let net = &state.sessions.network;
        if polling {
            let mut poll = std::pin::pin!(net.poll(&id));
            assert!(
                tokio::time::timeout(Duration::from_secs(90), &mut poll)
                    .await
                    .is_err()
            );
            advance(Duration::from_secs(31)).await;
            assert!(matches!(poll.await, Err(ApiError::Timeout)));
        } else {
            advance(Duration::from_secs(61)).await;
            tokio::task::yield_now().await;
            assert!(matches!(net.poll(&id).await, Err(ApiError::RequestExpired)));
        }
        tokio::time::resume();
    }
}

#[tokio::test]
async fn total_deadline_even_with_a_live_poll() {
    let (state, id, mut socket, pending) = waiting().await;
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n")
        .await
        .unwrap();
    pending.await.unwrap().unwrap();
    tokio::time::pause();
    for _ in 0..11 {
        advance(Duration::from_secs(50)).await;
        socket.write_all(b"x").await.unwrap();
        tokio::time::resume();
        let chunk = state.sessions.network.poll(&id).await.unwrap();
        assert_eq!(chunk.data, "eA==");
        tokio::time::pause();
    }
    advance(Duration::from_secs(51)).await;
    assert!(matches!(
        state.sessions.network.poll(&id).await,
        Err(ApiError::Timeout)
    ));
}

#[tokio::test]
async fn reset_and_disable_wake_inflight_start() {
    for disable in [true, false] {
        let (state, _id, _socket, pending) = waiting().await;
        if disable {
            configure(
                &state,
                Patch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        } else {
            state.reset_window();
        }
        assert!(matches!(pending.await.unwrap(), Err(ApiError::Cancelled)));
    }
}

#[tokio::test]
async fn no_content_length_still_enforces_16_mib() {
    let (state, id, mut socket, pending) = waiting().await;
    let writer = tokio::spawn(async move {
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let block = vec![b'x'; 32768];
        for _ in 0..512 {
            socket.write_all(&block).await.unwrap();
        }
        socket.write_all(b"x").await.unwrap();
    });
    pending.await.unwrap().unwrap();
    loop {
        match state.sessions.network.poll(&id).await {
            Ok(chunk) => assert!(!chunk.done),
            Err(error) => {
                assert_eq!(error, ApiError::ResponseTooLarge);
                break;
            }
        }
    }
    writer.await.unwrap();
}

#[tokio::test]
async fn unavailable_vault_never_falls_back_or_changes_origin() {
    struct Locked;
    impl Vault for Locked {
        fn get(&self, _: &str) -> ApiResult<Option<Secret>> {
            Err(ApiError::CredentialUnavailable)
        }
        fn set(&self, _: &str, _: &Secret) -> ApiResult<()> {
            Err(ApiError::CredentialUnavailable)
        }
        fn clear(&self, _: &str) -> ApiResult<()> {
            Err(ApiError::CredentialUnavailable)
        }
    }
    let (mut state, p) = setup("https://origin.test", Endpoint::Chat, None);
    state.agent = Arc::new(Agent::new(Arc::new(Locked)));
    let error = ApiError::CredentialUnavailable;
    assert_eq!(
        store_key(&state, &p.id, &p.revision, Secret::new("synthetic".into())),
        Err(error)
    );
    assert!(matches!(
        save(
            &state,
            Some(p.id.clone()),
            input("https://changed.test", Endpoint::Chat)
        ),
        Err(ApiError::CredentialUnavailable)
    ));
    assert_eq!(provider(&state, &p.id).unwrap().host, p.host);
    assert!(matches!(
        start(&state, request(&state, &p)).await,
        Err(ApiError::CredentialUnavailable)
    ));
}

#[test]
fn key_write_only_excludes_same_provider_changes() {
    struct CheckingVault(std::sync::Weak<Agent>);
    impl Vault for CheckingVault {
        fn set(&self, account: &str, _: &Secret) -> ApiResult<()> {
            let agent = self.0.upgrade().unwrap();
            assert!(agent.gate.try_lock().is_ok());
            assert!(matches!(
                agent.work.reserve(account[..36].into()),
                Err(ApiError::Busy)
            ));
            Ok(())
        }
        fn get(&self, _: &str) -> ApiResult<Option<Secret>> {
            unreachable!()
        }
        fn clear(&self, _: &str) -> ApiResult<()> {
            unreachable!()
        }
    }
    let (mut state, p) = setup("https://example.test", Endpoint::Chat, None);
    state.agent = Arc::new_cyclic(|agent| Agent::new(Arc::new(CheckingVault(agent.clone()))));
    store_key(&state, &p.id, &p.revision, Secret::new("synthetic".into())).unwrap();
}

#[tokio::test]
async fn invalid_tls_returns_only_the_error_code() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, p) = setup(
        &format!("https://{}/v1", listener.local_addr().unwrap()),
        Endpoint::Chat,
        None,
    );
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut hello = [0; 1024];
        assert!(socket.read(&mut hello).await.unwrap() > 0);
        socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
    });
    let err = start(&state, request(&state, &p)).await.err().unwrap();
    assert_eq!(err, ApiError::TlsError);
    assert_eq!(
        serde_json::to_value(err).unwrap(),
        serde_json::json!({"code":"tls_error"})
    );
    task.await.unwrap();
}

#[test]
fn review_stale_input_after_scheme_change_and_aba() {
    let (state, p) = setup("https://127.0.0.1/v1", Endpoint::Chat, None);
    let revision = p.revision.clone();
    let update = |input| save(&state, Some(p.id.clone()), input).unwrap();
    let mut renamed = input("https://127.0.0.1/v1", Endpoint::Chat);
    renamed.name = "renamed".into();
    assert_ne!(update(renamed).revision, revision);
    let http = update(input("http://127.0.0.1/v1", Endpoint::Chat));
    assert_eq!(p.host, http.host);
    let err = store_key(&state, &p.id, &revision, Secret::new("synthetic".into())).err();
    assert_eq!(serde_json::json!(err)["code"], "provider_changed");
    assert!(
        state
            .agent
            .vault
            .get(&http.account().unwrap())
            .unwrap()
            .is_none()
    );
    let back = update(input("https://127.0.0.1/v1", Endpoint::Chat));
    assert_ne!(back.revision, revision);
    let path = update(input("https://127.0.0.1/v2", Endpoint::Chat));
    assert_ne!(path.revision, back.revision);
    let ep = update(input("https://127.0.0.1/v2", Endpoint::Responses));
    assert_ne!(ep.revision, path.revision);
    let mut model = input("https://127.0.0.1/v2", Endpoint::Responses);
    model.model = "changed".into();
    assert_ne!(update(model).revision, ep.revision);
}
#[tokio::test]
async fn stale_provider_revision_never_connects_to_changed_path() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (state, p) = setup(&url, Endpoint::Chat, None);
    let stale = request(&state, &p);
    save(
        &state,
        Some(p.id.clone()),
        input(&format!("{url}/other"), Endpoint::Chat),
    )
    .unwrap();
    tokio::select! {
        _=listener.accept()=>panic!("旧请求已发往新地址"),
        result=start(&state,stale)=>assert_eq!(serde_json::json!(result.err())["code"],"provider_changed"),
    }
}
#[tokio::test]
async fn review_queued_start_cannot_survive_reload_or_disable_enable() {
    for reload in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (state, p) = setup(
            &format!("http://{}", listener.local_addr().unwrap()),
            Endpoint::Chat,
            None,
        );
        let future = start(&state, request(&state, &p));
        if reload {
            state.reset_window()
        } else {
            for enabled in [false, true] {
                configure(
                    &state,
                    Patch {
                        enabled: Some(enabled),
                        ..Default::default()
                    },
                )
                .unwrap();
            }
        }
        tokio::select! {
            _=listener.accept()=>panic!("旧代请求已连接"),
            result=future=>assert!(matches!(result,Err(ApiError::Cancelled))),
        }
    }
}
#[test]
fn review_bad_entry_does_not_block_read_disable_or_removal() {
    struct Broken;
    impl Vault for Broken {
        fn get(&self, _: &str) -> ApiResult<Option<Secret>> {
            panic!("状态查询读取了明文")
        }
        fn set(&self, _: &str, _: &Secret) -> ApiResult<()> {
            unreachable!()
        }
        fn clear(&self, _: &str) -> ApiResult<()> {
            Err(ApiError::CredentialUnavailable)
        }
    }
    let (mut state, p) = setup("https://example.test", Endpoint::Chat, None);
    state.agent = Arc::new(Agent::new(Arc::new(Broken)));
    let result = config(&state).unwrap();
    assert_eq!(
        serde_json::json!(result)["providers"][0]["keyStatus"],
        "unavailable"
    );
    assert!(
        !configure(
            &state,
            Patch {
                enabled: Some(false),
                ..Default::default()
            }
        )
        .unwrap()
        .settings
        .enabled
    );
    assert!(remove(&state, &p.id).unwrap().providers.is_empty());
}
#[test]
fn review_bounded_providers_and_presets() {
    let (state, _) = setup("https://example.test", Endpoint::Chat, None);
    for value in ["x".repeat(65), "中文".to_string()] {
        let mut p = input("https://example.test", Endpoint::Chat);
        p.preset = Some(value);
        assert!(matches!(save(&state, None, p), Err(ApiError::InvalidInput)));
    }
    for _ in 1..50 {
        save(&state, None, input("https://example.test", Endpoint::Chat)).unwrap();
    }
    assert!(matches!(
        save(&state, None, input("https://example.test", Endpoint::Chat)),
        Err(ApiError::InvalidInput)
    ));
}

#[test]
fn review_android_lan_permission_precedes_local_dns_even_for_keyed_https() {
    for raw in [
        "https://reader.local./v1",
        "https://reader.local/v1",
        "https://192.168.1.12",
        "https://[fd00::2]",
        "http://inference",
        "https://router.home.arpa",
    ] {
        assert!(needs_lan(&url::Url::parse(raw).unwrap()));
    }
    for raw in [
        "https://api.openai.com",
        "https://api.example.org",
        "http://127.0.0.1",
        "https://[::1]",
        "https://localhost",
        "https://example.local.evil.org",
    ] {
        assert!(!needs_lan(&url::Url::parse(raw).unwrap()));
    }
    let source = include_str!("network.rs");
    assert!(
        source
            .find("blocking(credentials::android::request_lan)")
            .unwrap()
            < source
                .find("resolve_before(until, destination(&url, &state))")
                .unwrap()
    );
}

// 用通道交错两个窗口的动作，不接触用户的真实条目。
struct Waiting {
    entered: std::sync::mpsc::Sender<()>,
    resume: Mutex<std::sync::mpsc::Receiver<()>>,
}
impl Waiting {
    fn wait(&self) {
        self.entered.send(()).unwrap();
        self.resume
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
    }
}
impl Vault for Waiting {
    fn get(&self, _: &str) -> ApiResult<Option<Secret>> {
        self.wait();
        Ok(None)
    }
    fn set(&self, _: &str, _: &Secret) -> ApiResult<()> {
        Ok(())
    }
    fn present(&self, _: &str) -> ApiResult<bool> {
        self.wait();
        Ok(false)
    }
    fn clear(&self, _: &str) -> ApiResult<()> {
        self.wait();
        Ok(())
    }
}
fn waiting_vault(
    state: &mut AppState,
) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (entered, rx) = std::sync::mpsc::channel();
    let (tx, resume) = std::sync::mpsc::channel();
    state.agent = Arc::new(Agent::new(Arc::new(Waiting {
        entered,
        resume: Mutex::new(resume),
    })));
    (rx, tx)
}

#[test]
fn delayed_status_cannot_undo_new_key_or_hold_up_disable() {
    let (mut state, p) = setup("https://example.test", Endpoint::Chat, None);
    let (entered, resume) = waiting_vault(&mut state);
    let s = state.clone();
    let status = std::thread::spawn(move || config(&s).unwrap());
    entered.recv_timeout(Duration::from_secs(2)).unwrap();
    let changed = configure(
        &state,
        Patch {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(!changed.settings.enabled);
    store_key(&state, &p.id, &p.revision, Secret::new("sample".into())).unwrap();
    resume.send(()).unwrap();
    let latest = status.join().unwrap();
    assert!(!latest.settings.enabled);
    assert_eq!(latest.providers[0].key_status, KeyStatus::Present);
}

#[test]
fn timed_out_origin_cleanup_cannot_commit_in_the_background() {
    let (mut state, p) = setup("https://example.test", Endpoint::Chat, None);
    let (entered, resume) = waiting_vault(&mut state);
    let result = save(
        &state,
        Some(p.id.clone()),
        input("https://new.test", Endpoint::Chat),
    );
    assert!(matches!(result, Err(ApiError::CredentialPending)));
    assert_eq!(
        snapshot(&state).unwrap().providers[0].key_status,
        KeyStatus::Pending
    );
    entered.try_recv().unwrap();
    resume.send(()).unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(2);
    while state.agent.work.reserve(p.id.clone()).is_err() {
        assert!(std::time::Instant::now() < until);
        std::thread::yield_now();
    }
    assert_eq!(provider(&state, &p.id).unwrap().revision, p.revision);
}

#[tokio::test]
async fn changing_revision_while_reading_key_stops_before_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (mut state, p) = setup(&url, Endpoint::Chat, None);
    let (entered, resume) = waiting_vault(&mut state);
    let req = request(&state, &p);
    let s = state.clone();
    let task = tokio::spawn(async move { start(&s, req).await });
    tokio::task::spawn_blocking(move || entered.recv_timeout(Duration::from_secs(2)))
        .await
        .unwrap()
        .unwrap();
    save(
        &state,
        Some(p.id),
        input(&format!("{url}/new"), Endpoint::Chat),
    )
    .unwrap();
    resume.send(()).unwrap();
    tokio::select! {
        _=listener.accept()=>panic!("读取密钥期间目标已经变化"),
        result=task=>assert!(matches!(result.unwrap(),Err(ApiError::ProviderChanged))),
    }
}

#[test]
fn cleanup_persists_across_restart_and_never_reuses_retired_account() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("store.sqlite");
    let (mut state, _) = setup("https://example.test", Endpoint::Chat, None);
    state.store = Arc::new(chimera_store::Store::open(&db).unwrap());
    let p = save(&state, None, input("https://example.test", Endpoint::Chat)).unwrap();
    let account = p.account().unwrap();
    let vault = state.agent.vault.clone();
    store_key(&state, &p.id, &p.revision, Secret::new("synthetic".into())).unwrap();
    struct Offline;
    impl Vault for Offline {
        fn clear(&self, _: &str) -> ApiResult<()> {
            Err(ApiError::CredentialUnavailable)
        }
        fn get(&self, _: &str) -> ApiResult<Option<Secret>> {
            unreachable!()
        }
        fn set(&self, _: &str, _: &Secret) -> ApiResult<()> {
            unreachable!()
        }
    }
    state.agent = Arc::new(Agent::new(Arc::new(Offline)));
    assert!(remove(&state, &p.id).unwrap().providers.is_empty());
    drop(state);
    let mut state = super::super::tests::library_state();
    state.store = Arc::new(chimera_store::Store::open(&db).unwrap());
    state.agent = Arc::new(Agent::new(vault.clone()));
    assert!(vault.present(&account).unwrap());
    assert_eq!(
        state.store.pending_credentials().unwrap(),
        std::slice::from_ref(&account)
    );
    let replacement = save(&state, None, input("https://example.test", Endpoint::Chat)).unwrap();
    assert_ne!(replacement.account().unwrap(), account);
    retry_credentials(&state);
    let until = std::time::Instant::now() + Duration::from_secs(2);
    while !state.store.pending_credentials().unwrap().is_empty() {
        assert!(std::time::Instant::now() < until);
        std::thread::yield_now();
    }
    assert!(!vault.present(&account).unwrap());
}

#[test]
fn mixed_key_status_is_per_entry_and_never_loads_plaintext() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Mixed {
        present: String,
        missing: String,
        reads: AtomicUsize,
    }
    impl Vault for Mixed {
        fn present(&self, id: &str) -> ApiResult<bool> {
            if id == self.present {
                Ok(true)
            } else if id == self.missing {
                Ok(false)
            } else {
                Err(ApiError::CredentialUnavailable)
            }
        }
        fn get(&self, _: &str) -> ApiResult<Option<Secret>> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            Err(ApiError::CredentialUnavailable)
        }
        fn set(&self, _: &str, _: &Secret) -> ApiResult<()> {
            unreachable!()
        }
        fn clear(&self, _: &str) -> ApiResult<()> {
            unreachable!()
        }
    }
    let (mut state, a) = setup("https://example.test", Endpoint::Chat, None);
    let b = save(&state, None, input("https://example.test", Endpoint::Chat)).unwrap();
    save(&state, None, input("https://example.test", Endpoint::Chat)).unwrap();
    let vault = Arc::new(Mixed {
        present: a.account().unwrap(),
        missing: b.account().unwrap(),
        reads: AtomicUsize::new(0),
    });
    state.agent = Arc::new(Agent::new(vault.clone()));
    let cfg = config(&state).unwrap();
    assert_eq!(
        cfg.providers
            .iter()
            .map(|p| (p.key_status, p.has_key))
            .collect::<Vec<_>>(),
        [
            (KeyStatus::Present, true),
            (KeyStatus::Missing, false),
            (KeyStatus::Unavailable, false)
        ]
    );
    assert_eq!(vault.reads.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn revocation_while_reading_key_prevents_connection() {
    before_connection(false).await;
}

#[tokio::test]
async fn revocation_during_resolution_prevents_connection() {
    before_connection(true).await;
}

async fn before_connection(during_resolution: bool) {
    for action in ["close", "remove", "readd", "disable", "switch"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (mut state, p) = setup(
            &format!("http://{}", listener.local_addr().unwrap()),
            Endpoint::Chat,
            None,
        );
        let (entered, resume) = if during_resolution {
            let (entered, rx) = std::sync::mpsc::channel();
            let (tx, resume) = std::sync::mpsc::channel();
            *state.agent.resolving.lock().unwrap() = Some(Box::new(move || {
                entered.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(5)).unwrap();
            }));
            (rx, tx)
        } else {
            waiting_vault(&mut state)
        };
        let book = crate::tests::sample("anchors.chm");
        state.library.register(book.saved(false).unwrap()).unwrap();
        let session = state.sessions.open(book.clone(), 0, None).unwrap();
        let scope = if action == "close" {
            AgentScope::Session {
                session: session.token.clone(),
            }
        } else {
            AgentScope::Library
        };
        let ids = std::slice::from_ref(&book.id);
        check_scope(&state, &scope, ids).unwrap();
        let mut req = request(&state, &p);
        req.books = ids.to_vec();
        req.grant = current_grant(&state, scope, req.books.clone())
            .unwrap()
            .grant;
        let s = state.clone();
        let task = tokio::spawn(async move { start(&s, req).await });
        tokio::task::spawn_blocking(move || entered.recv_timeout(Duration::from_secs(2)))
            .await
            .unwrap()
            .unwrap();
        revoke(&state, action, &session);
        resume.send(()).unwrap();
        tokio::select! {
            _=listener.accept()=>panic!("撤权后仍然建立连接 {action}"),
            result=task=>{
                let error=result.unwrap().err().unwrap();
                if action == "switch" { assert_eq!(error, ApiError::ProviderChanged); }
            },
        }
    }
}

fn revoke(state: &AppState, action: &str, session: &crate::protocol::Session) {
    match action {
        "close" => state.sessions.close(&session.token).unwrap(),
        "remove" | "readd" => {
            state.library.remove(&session.book.id).unwrap();
            if action == "readd" {
                state
                    .library
                    .register(session.book.saved(false).unwrap())
                    .unwrap();
            }
        }
        "switch" => {
            let next = save(state, None, input("http://127.0.0.1:1", Endpoint::Chat)).unwrap();
            configure(
                state,
                Patch {
                    active_provider: Some(Some(next.id)),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        "disable" => {
            configure(
                state,
                Patch {
                    enabled: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn first_body_pull_after_connection_observes_revocation() {
    for action in [
        "close", "remove", "readd", "disable", "revision", "switch", "reload", "evict",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (state, p) = setup(&url, Endpoint::Chat, None);
        let book = crate::tests::sample("anchors.chm");
        state.library.register(book.saved(false).unwrap()).unwrap();
        let session = state.sessions.open(book.clone(), 0, None).unwrap();
        let mut req = request(&state, &p);
        req.books = vec![book.id.clone()];
        if action == "close" {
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
        let (entered, rx) = std::sync::mpsc::channel();
        let (tx, resume) = std::sync::mpsc::channel();
        *state.agent.before_body.lock().unwrap() = Some(Box::new(move || {
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
        }));
        let s = state.clone();
        let task = tokio::spawn(async move { start(&s, req).await });
        let (mut socket, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
            .await
            .unwrap()
            .unwrap();
        tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(3)))
            .await
            .unwrap()
            .unwrap();
        match action {
            "revision" => {
                save(
                    &state,
                    Some(p.id),
                    input(&format!("{url}/new"), Endpoint::Chat),
                )
                .unwrap();
            }
            "reload" => state.reset_window(),
            "evict" => {
                for _ in 0..8 {
                    current_grant(&state, AgentScope::Library, vec![]).unwrap();
                }
            }
            _ => revoke(&state, action, &session),
        }
        tx.send(()).unwrap();
        let error = tokio::time::timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap()
            .err()
            .unwrap();
        if matches!(action, "revision" | "switch") {
            assert_eq!(error, ApiError::ProviderChanged);
        }
        let mut bytes = Vec::new();
        let result = tokio::time::timeout(Duration::from_secs(3), socket.read_to_end(&mut bytes))
            .await
            .unwrap();
        if let Err(e) = result {
            assert_eq!(e.kind(), std::io::ErrorKind::ConnectionReset);
        }
        assert!(
            bytes.is_empty() || bytes.ends_with(b"\r\n\r\n"),
            "拒绝后收到正文 {action}"
        );
    }
}

#[tokio::test]
async fn removal_or_close_interrupts_active_response_only_for_matching_sources() {
    for action in ["close", "remove"] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (state, p) = setup(
            &format!("http://{}", listener.local_addr().unwrap()),
            Endpoint::Chat,
            None,
        );
        let book = crate::tests::sample("anchors.chm");
        state.library.register(book.saved(false).unwrap()).unwrap();
        let session = state.sessions.open(book.clone(), 0, None).unwrap();
        let mut req = request(&state, &p);
        req.books = vec![book.id.clone()];
        let id = req.request_id.clone();
        let s = state.clone();
        let task = tokio::spawn(async move { start(&s, req).await });
        let (mut socket, _) = listener.accept().await.unwrap();
        received(&mut socket).await;
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n")
            .await
            .unwrap();
        task.await.unwrap().unwrap();
        let other = crate::tests::sample("basic-utf8.chm");
        state.library.register(other.saved(false).unwrap()).unwrap();
        state.library.remove(&other.id).unwrap();
        let mut poll = std::pin::pin!(state.sessions.network.poll(&id));
        assert!(
            tokio::time::timeout(Duration::from_millis(10), &mut poll)
                .await
                .is_err()
        );
        revoke(&state, action, &session);
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(1), poll)
                .await
                .unwrap(),
            Err(ApiError::Cancelled)
        ));
    }
}

#[tokio::test]
async fn grants_bind_session_membership_and_registration_even_after_readdition() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, p) = setup(
        &format!("http://{}", listener.local_addr().unwrap()),
        Endpoint::Chat,
        None,
    );
    let book = crate::tests::sample("anchors.chm");
    let other = crate::tests::sample("basic-utf8.chm");
    state.library.register(book.saved(false).unwrap()).unwrap();
    let session = state.sessions.open(book.clone(), 0, None).unwrap();
    let scoped = current_grant(
        &state,
        AgentScope::Session {
            session: session.token.clone(),
        },
        vec![book.id.clone(), other.id.clone()],
    )
    .unwrap();
    assert_eq!(scoped.allowed, std::slice::from_ref(&book.id));
    let library = current_grant(
        &state,
        AgentScope::Library,
        vec![book.id.clone(), other.id.clone()],
    )
    .unwrap();
    assert_eq!(library.allowed, std::slice::from_ref(&book.id));
    state.library.register(other.saved(false).unwrap()).unwrap();
    revoke(&state, "readd", &session);
    for grant in [scoped.grant, library.grant] {
        for source in [&book.id, &other.id] {
            let mut req = request(&state, &p);
            req.grant = grant.clone();
            req.books = vec![source.clone()];
            tokio::select! {
                _=listener.accept()=>panic!("过期授权已联网"),
                result=start(&state,req)=>assert!(matches!(result,Err(ApiError::NotFound|ApiError::SessionClosed))),
            }
        }
    }
}

#[tokio::test]
async fn active_page_credentials_are_rejected_in_requests_and_messages() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, p) = setup(
        &format!("http://{}", listener.local_addr().unwrap()),
        Endpoint::Chat,
        None,
    );
    let session = state
        .sessions
        .open(crate::tests::sample("anchors.chm"), 0, None)
        .unwrap();
    let token = &session.token;
    let history = state.history.open().unwrap();
    history
        .create_conversation("chat", "synthetic", db::Scope::Library, 1)
        .unwrap();
    for value in [
        token.clone(),
        token.bytes().map(|b| format!("\\u{b:04x}")).collect(),
        token.bytes().map(|b| format!("\\\\u{b:04x}")).collect(),
        format!("%{:02X}{}", token.as_bytes()[0], &token[1..]),
    ] {
        let mut req = request(&state, &p);
        req.body = format!(r#"{{"model":"demo","messages":[{{"title":"{value}","title":"ok"}}]}}"#);
        assert_eq!(
            append(&state, "chat", &req.body),
            Err(ApiError::InvalidInput)
        );
        tokio::select! {
            _=listener.accept()=>panic!("含会话凭证的请求已连接"),
            result=start(&state,req)=>assert!(matches!(result,Err(ApiError::InvalidInput))),
        }
    }
    assert!(
        history
            .conversation("chat")
            .unwrap()
            .unwrap()
            .messages
            .is_empty()
    );
}

#[test]
fn keyed_localhost_is_pinned_without_lan_permission() {
    for host in ["localhost", "localhost.", "a.localhost", "a.localhost."] {
        let url = Url::parse(&format!("https://{host}/v1")).unwrap();
        assert!(!needs_lan(&url));
        assert!(must_pin(&url, true));
    }
    assert!(!must_pin(&Url::parse("https://example.org").unwrap(), true));
}

#[test]
fn pending_set_and_clear_stay_exclusive_until_the_system_answers() {
    struct Delayed(Memory, Mutex<std::sync::mpsc::Receiver<()>>);
    impl Vault for Delayed {
        fn present(&self, id: &str) -> ApiResult<bool> {
            self.0.present(id)
        }
        fn set(&self, id: &str, s: &Secret) -> ApiResult<()> {
            self.1
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
            self.0.set(id, s)
        }
        fn get(&self, id: &str) -> ApiResult<Option<Secret>> {
            self.0.get(id)
        }
        fn clear(&self, id: &str) -> ApiResult<()> {
            self.1
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3))
                .unwrap();
            self.0.clear(id)
        }
    }
    let (mut state, p) = setup("https://example.test", Endpoint::Chat, None);
    let (tx, rx) = std::sync::mpsc::channel();
    state.agent = Arc::new(Agent::new(Arc::new(Delayed(
        Memory::default(),
        Mutex::new(rx),
    ))));
    let set = || store_key(&state, &p.id, &p.revision, Secret::new("synthetic".into()));
    for result in [KeyStatus::Present, KeyStatus::Missing] {
        let pending = if result == KeyStatus::Present {
            set()
        } else {
            clear_key(&state, &p.id)
        };
        assert_eq!(pending, Err(ApiError::CredentialPending));
        assert_eq!(
            config(&state).unwrap().providers[0].key_status,
            KeyStatus::Pending
        );
        assert_eq!(set(), Err(ApiError::Busy));
        let (done, notified) = std::sync::mpsc::channel();
        state
            .agent
            .work
            .on_completion(&p.id, Box::new(move || done.send(()).unwrap()));
        tx.send(()).unwrap();
        notified.recv_timeout(Duration::from_secs(2)).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while state.agent.work.reserve(p.id.clone()).is_err() {
            assert!(std::time::Instant::now() < until);
            std::thread::yield_now();
        }
        assert_eq!(snapshot(&state).unwrap().providers[0].key_status, result);
        assert_eq!(config(&state).unwrap().providers[0].key_status, result);
    }
}

#[tokio::test]
async fn legacy_database_with_confirmation_enabled_still_sends_after_restart() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://reader.localhost:{}",
        listener.local_addr().unwrap().port()
    );
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("store.sqlite");
    let vault = Arc::new(Memory::default());
    let open = || {
        let mut state = super::super::tests::state_at(&path, temp.path().join("cache"));
        state.agent = Arc::new(Agent::new(vault.clone()));
        state
    };
    let book = crate::tests::sample("anchors.chm");
    let p = {
        let state = open();
        assert!(!state.store.ai_settings().unwrap().enabled);
        state.library.register(book.saved(false).unwrap()).unwrap();
        let p = save(&state, None, input(&url, Endpoint::Chat)).unwrap();
        store_key(
            &state,
            &p.id,
            &p.revision,
            Secret::new("synthetic-key".into()),
        )
        .unwrap();
        p
    };
    // 在已关闭的合成书库中还原旧版问答设置，重开后直接发送，不先改写配置。
    assert_eq!(
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE ai_settings SET enabled=1, active_provider=?1, confirm_before_send=1
                 WHERE singleton=1",
                [&p.id],
            )
            .unwrap(),
        1
    );
    let state = open();
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert!(
                received(&mut socket)
                    .await
                    .contains("authorization: bearer synthetic-key")
            );
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
        }
    });
    for _ in 0..2 {
        let mut req = request(&state, &p);
        req.books = vec![book.id.clone()];
        let id = req.request_id.clone();
        assert_eq!(start(&state, req).await.unwrap().status, 200);
        assert!(state.sessions.network.poll(&id).await.unwrap().done);
    }
    server.await.unwrap();
}

#[tokio::test]
async fn only_last_eight_grants_survive_and_all_history_sources_must_match() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, p) = setup(
        &format!("http://{}", listener.local_addr().unwrap()),
        Endpoint::Chat,
        None,
    );
    let first = crate::tests::sample("anchors.chm");
    let second = crate::tests::sample("basic-utf8.chm");
    for book in [&first, &second] {
        state.library.register(book.saved(false).unwrap()).unwrap();
    }
    let owner = state.sessions.open(first.clone(), 0, None).unwrap();
    let mut wrong = request(&state, &p);
    wrong.grant = current_grant(
        &state,
        AgentScope::Session {
            session: owner.token.clone(),
        },
        vec![],
    )
    .unwrap()
    .grant;
    wrong.books = vec![second.id.clone()];
    tokio::select! {
        _=listener.accept()=>panic!("单书授权包含了其他来源"),
        result=start(&state,wrong)=>assert!(matches!(result,Err(ApiError::NotFound))),
    }
    let expired = request(&state, &p);
    let survivor = request(&state, &p);
    let mut history = request(&state, &p);
    history.books = vec![first.id.clone(), second.id.clone()];
    for _ in 0..6 {
        current_grant(&state, AgentScope::Library, vec![]).unwrap();
    }
    state.library.remove(&second.id).unwrap();
    state
        .library
        .register(second.saved(false).unwrap())
        .unwrap();
    for req in [expired, history] {
        tokio::select! {
            _=listener.accept()=>panic!("过期授权或历史来源已联网"),
            result=start(&state,req)=>assert!(matches!(result,Err(ApiError::NotFound))),
        }
    }
    let mut survivor = survivor;
    survivor.books = vec![first.id.clone()];
    let s = state.clone();
    let task = tokio::spawn(async move { start(&s, survivor).await });
    let (mut socket, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
        .await
        .unwrap()
        .unwrap();
    received(&mut socket).await;
    socket
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
        .await
        .unwrap();
    assert_eq!(task.await.unwrap().unwrap().status, 200);
}

mod revocation;

const SYNTHETIC: &str = "sk-sample-123";

async fn echo_stream(
    endpoint: Endpoint,
    key: Option<&str>,
    status: &str,
    mime: &str,
) -> (AppState, String, tokio::net::TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, provider) = setup(
        &format!("http://{}", listener.local_addr().unwrap()),
        endpoint,
        key,
    );
    let req = request(&state, &provider);
    let id = req.request_id.clone();
    let s = state.clone();
    let pending = tokio::spawn(async move { start(&s, req).await });
    let (mut socket, _) = listener.accept().await.unwrap();
    received(&mut socket).await;
    socket
        .write_all(
            format!("HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    pending.await.unwrap().unwrap();
    (state, id, socket)
}

async fn receive_until(state: &AppState, id: &str, expected: &[u8]) {
    let mut delivered = Vec::new();
    while delivered.len() < expected.len() {
        let chunk = tokio::time::timeout(Duration::from_secs(2), state.sessions.network.poll(id))
            .await
            .unwrap()
            .unwrap();
        assert!(!chunk.done);
        let bytes = STANDARD.decode(chunk.data).unwrap();
        assert!(bytes.len() <= 32768);
        delivered.extend(bytes);
    }
    assert_eq!(delivered, expected);
}

#[tokio::test]
async fn poll_rejects_escaped_json_echoes_before_delivery() {
    for (status, mime, body) in [
        (
            "401 Denied",
            "application/json",
            r#"{
            "error": {"message": "denied: sk-\u0073ample-123"}
        }"#,
        ),
        (
            "403 Denied",
            "text/plain",
            r#"{"error":[{"sk-sample-12\u0033":"bad"}]}"#,
        ),
        (
            "200 OK",
            "text/event-stream",
            "data: {\"choices\":[{\"delta\":{\"content\":\"中文\\u0073k-sample-123\"}}]}\n\n",
        ),
    ] {
        let (state, id, mut socket) =
            echo_stream(Endpoint::Chat, Some(SYNTHETIC), status, mime).await;
        socket.write_all(body.as_bytes()).await.unwrap();
        socket.shutdown().await.unwrap();
        assert!(matches!(
            state.sessions.network.poll(&id).await,
            Err(ApiError::StreamError)
        ));
    }
}

#[tokio::test]
async fn poll_withholds_split_answer_across_unrelated_events() {
    for (endpoint, first, other, last) in [
        (
            Endpoint::Chat,
            r#"{"choices":[{"delta":{"content":"中文sk-\u0073am"}}]}"#,
            r#"{"choices":[{"delta":{"reasoning_content":"think"}}]}"#,
            r#"{"choices":[{"delta":{"content":[{"type":"text","text":"ple-"}],"refusal":"123"}}]}"#,
        ),
        (
            Endpoint::Responses,
            r#"{"type":"response.output_text.delta","item_id":"a","output_index":0,"delta":"sk-sam"}"#,
            r#"{"type":"response.function_call_arguments.delta","output_index":1,"delta":"{}"}"#,
            r#"{"type":"response.output_text.delta","item_id":"b","output_index":2,"delta":"ple-123"}"#,
        ),
        (
            Endpoint::Messages,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"sk-sam"}}"#,
            r#"{"type":"content_block_delta","index":1,"delta":{"type":"thinking_delta","thinking":"think"}}"#,
            r#"{"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"ple-123"}}"#,
        ),
    ] {
        let (state, id, mut socket) =
            echo_stream(endpoint, Some(SYNTHETIC), "200 OK", "text/event-stream").await;
        let prelude = ": ready\r\n\r\n";
        socket.write_all(prelude.as_bytes()).await.unwrap();
        receive_until(&state, &id, prelude.as_bytes()).await;
        let data = format!("data:{first}\r\n\r\n: ping\r\ndata: {other}\r\n\r\n");
        socket.write_all(data.as_bytes()).await.unwrap();
        let mut poll = std::pin::pin!(state.sessions.network.poll(&id));
        assert!(
            tokio::time::timeout(Duration::from_millis(25), &mut poll)
                .await
                .is_err()
        );
        socket
            .write_all(format!("data: {last}\r\n\r\n").as_bytes())
            .await
            .unwrap();
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(2), poll)
                .await
                .unwrap(),
            Err(ApiError::StreamError)
        ));
    }
}

#[tokio::test]
async fn poll_streams_clean_tool_and_text_events_before_eof_and_cancels_pending_prefix() {
    let (state, id, mut socket) = echo_stream(
        Endpoint::Chat,
        Some(SYNTHETIC),
        "200 OK",
        "text/event-stream",
    )
    .await;
    for events in [
        "data: {\"choices\":[{\"delta\":{\"content\":\"开始\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"name\":\"search\",\"arguments\":\"{}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"sk-sample-12\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"4\"}}]}\n\n",
    ] {
        socket.write_all(events.as_bytes()).await.unwrap();
        receive_until(&state, &id, events.as_bytes()).await;
    }
    socket
        .write_all(b"data: {\"choices\":[{\"delta\":{\"content\":\"sk-sample-\"}}]}\n\n")
        .await
        .unwrap();
    let mut poll = std::pin::pin!(state.sessions.network.poll(&id));
    assert!(
        tokio::time::timeout(Duration::from_millis(25), &mut poll)
            .await
            .is_err()
    );
    state.sessions.network.cancel(&id).unwrap();
    assert!(matches!(poll.await, Err(ApiError::Cancelled)));
}

#[tokio::test]
async fn poll_keeps_tool_steps_independent_and_flushes_a_prefix_at_eof() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (state, provider) = setup(
        &format!("http://{}", listener.local_addr().unwrap()),
        Endpoint::Chat,
        Some(SYNTHETIC),
    );
    let grant = request(&state, &provider).grant;
    for step in [
        concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"sk-sample-\"}}]}\n\n",
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"t","type":"function","function":{"name":"search","arguments":"{\"query\":\""}}]}}]}"#,
            "\n\n",
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"查书\"}"}}]},"finish_reason":"tool_calls"}]}"#,
            "\n\n",
            "data: [DONE]\n\n",
        ),
        concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"123 中文\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        ),
    ] {
        let mut req = request(&state, &provider);
        req.grant.clone_from(&grant);
        let id = req.request_id.clone();
        let s = state.clone();
        let pending = tokio::spawn(async move { start(&s, req).await });
        let (mut socket, _) = listener.accept().await.unwrap();
        received(&mut socket).await;
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        pending.await.unwrap().unwrap();
        socket.write_all(step.as_bytes()).await.unwrap();
        socket.shutdown().await.unwrap();
        receive_until(&state, &id, step.as_bytes()).await;
        assert!(state.sessions.network.poll(&id).await.unwrap().done);
    }
}

#[tokio::test]
async fn poll_without_a_key_forwards_partial_data_immediately() {
    let (state, id, mut socket) =
        echo_stream(Endpoint::Chat, None, "200 OK", "text/event-stream").await;
    let partial = br#"data: {"choices":[{"delta":{"content":"sk-sample-123"#;
    socket.write_all(partial).await.unwrap();
    receive_until(&state, &id, partial).await;
    socket.shutdown().await.unwrap();
    assert!(state.sessions.network.poll(&id).await.unwrap().done);
}

fn chat_tool_event(call: serde_json::Value) -> String {
    let frame = serde_json::json!({"choices":[{"delta":{"tool_calls":[call]}}]});
    format!("data: {frame}\r\n\r\n")
}

#[tokio::test]
async fn poll_rejects_tool_echo_when_chat_continuations_omit_the_index() {
    use serde_json::json;
    for (first, other, last) in [
        (
            r#"{"query":"sk-sam"#,
            r#"{"query":"other"#,
            json!({"id":"a","function":{"arguments":r#"ple-123"}"#}}),
        ),
        (
            r#"{"query":"sk-sam\u00"#,
            r#"{"query":"other"#,
            json!({"id":"a","function":{"arguments":r#"70le-123"}"#}}),
        ),
        (
            r#"{"query":"sk-sam"#,
            r#"{"query":"other"}"#,
            json!({"function":{"arguments":r#"ple-123"}"#}}),
        ),
    ] {
        let (state, id, mut socket) = echo_stream(
            Endpoint::Chat,
            Some(SYNTHETIC),
            "200 OK",
            "text/event-stream",
        )
        .await;
        let prefix = chat_tool_event(
            json!({"index":7,"id":"a","function":{"name":"search","arguments":first}}),
        ) + &chat_tool_event(
            json!({"index":0,"id":"b","function":{"name":"search","arguments":other}}),
        );
        socket.write_all(prefix.as_bytes()).await.unwrap();
        receive_until(&state, &id, prefix.as_bytes()).await;
        // 在最后一个事件交付前拒绝，SDK 不能组装出完整的 search 参数作为步骤标签。
        socket
            .write_all(chat_tool_event(last).as_bytes())
            .await
            .unwrap();
        socket.shutdown().await.unwrap();
        assert!(matches!(
            state.sessions.network.poll(&id).await,
            Err(ApiError::StreamError)
        ));
    }
}

#[tokio::test]
async fn poll_preserves_chat_tools_with_independent_ids_and_a_single_unfinished_call() {
    use serde_json::json;
    let (state, id, mut socket) = echo_stream(
        Endpoint::Chat,
        Some(SYNTHETIC),
        "200 OK",
        "text/event-stream",
    )
    .await;
    for call in [
        json!({"index":0,"id":"a","function":{"name":"search","arguments":r#"{"query":"sk-sam"#}}),
        json!({"index":7,"id":"b","function":{"arguments":""}}),
        json!({"index":7,"function":{"name":"search","arguments":r#"{"query":"文}字"#}}),
        json!({"id":"b","function":{"arguments":r#"ple-123"}"#}}),
        json!({"function":{"arguments":r#"ple-124"}"#}}),
    ] {
        let frame = chat_tool_event(call);
        socket.write_all(frame.as_bytes()).await.unwrap();
        receive_until(&state, &id, frame.as_bytes()).await;
    }
    socket.shutdown().await.unwrap();
    assert!(state.sessions.network.poll(&id).await.unwrap().done);
}
