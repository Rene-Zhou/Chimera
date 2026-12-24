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
fn input(url: &str, endpoint: Endpoint) -> ProviderInput {
    ProviderInput {
        name: "test".into(),
        endpoint,
        base_url: url.into(),
        model: "demo".into(),
        preset: None,
    }
}
fn request(provider: &Provider) -> Fetch {
    Fetch {
        request_id: uuid::Uuid::new_v4().to_string(),
        provider_id: provider.id.clone(),
        revision: provider.revision.clone(),
        endpoint: provider.input.endpoint,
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
        let req = request(&p);
        let id = req.request_id.clone();
        let head = start(&state, req).await.unwrap();
        assert_eq!(head.status, 429);
        assert_eq!(head.headers.len(), 2);
        let mut data = Vec::new();
        loop {
            let chunk = state.agent.network.poll(&id).await.unwrap();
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
    let mut req = request(&p);
    req.endpoint = Endpoint::Messages;
    assert!(matches!(
        start(&state, req).await,
        Err(ApiError::EndpointDenied)
    ));
    for body in [
        r#"{"model":"other"}"#,
        r#"{"model":"other","model":"demo"}"#,
    ] {
        let mut req = request(&p);
        req.body = body.into();
        assert!(matches!(
            start(&state, req).await,
            Err(ApiError::EndpointDenied)
        ));
    }
    let mut req = request(&p);
    req.body = "x".repeat(2097153);
    assert!(matches!(
        start(&state, req).await,
        Err(ApiError::RequestTooLarge)
    ));
    assert!(matches!(
        start(&state, request(&p)).await,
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
        start(&state, request(&p)).await,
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
        let err = start(&state, request(&p)).await.err().unwrap();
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
    let net = &state.agent.network;
    let req = request(&p);
    net.cancel(&req.request_id).unwrap();
    assert!(matches!(start(&state, req).await, Err(ApiError::Cancelled)));
    for headers in [false, true] {
        let req = request(&p);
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
    let req = request(&p);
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
        let net = &state.agent.network;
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
        let chunk = state.agent.network.poll(&id).await.unwrap();
        assert_eq!(chunk.data, "eA==");
        tokio::time::pause();
    }
    advance(Duration::from_secs(51)).await;
    assert!(matches!(
        state.agent.network.poll(&id).await,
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
        match state.agent.network.poll(&id).await {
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
        start(&state, request(&p)).await,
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
    let err = start(&state, request(&p)).await.err().unwrap();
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
    assert_eq!(update(renamed).revision, revision);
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
async fn review_old_confirmation_never_connects_to_changed_path() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (state, p) = setup(&url, Endpoint::Chat, None);
    let confirmed = request(&p);
    save(
        &state,
        Some(p.id.clone()),
        input(&format!("{url}/other"), Endpoint::Chat),
    )
    .unwrap();
    tokio::select! {
        _=listener.accept()=>panic!("旧确认已发往新地址"),
        result=start(&state,confirmed)=>assert_eq!(serde_json::json!(result.err())["code"],"provider_changed"),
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
        let future = start(&state, request(&p));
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
                .find("resolve_before(until, destination(&url))")
                .unwrap()
    );
}
