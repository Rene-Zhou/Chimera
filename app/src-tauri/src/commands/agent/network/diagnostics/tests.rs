use super::*;
use crate::commands::agent::network_tests::Memory;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

const KEY: &str = "synthetic-secret";

fn input(url: &str, endpoint: Endpoint, model: &str) -> ProviderInput {
    serde_json::from_value(json!({
        "name":"test", "endpoint":endpoint, "baseUrl":url, "model":model,
    }))
    .unwrap()
}

async fn setup(endpoint: Endpoint, model: &str) -> (AppState, Provider, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/proxy/v1/", listener.local_addr().unwrap());
    let mut state = crate::commands::tests::library_state();
    state.agent = Arc::new(Agent::new(Arc::new(Memory::default())));
    let p = save_checked(&state, None, None, input(&url, endpoint, model)).unwrap();
    configure(
        &state,
        Patch {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    store_key(&state, &p.id, &p.revision, Secret::new(KEY.to_owned())).unwrap();
    (state, p, listener)
}

fn operation(p: &Provider, test: bool) -> Diagnostic {
    Diagnostic {
        id: p.id.clone(),
        revision: p.revision.clone(),
        model: test.then(|| p.input.model.clone()),
    }
}

async fn receive(listener: &TcpListener) -> (TcpStream, String, String) {
    let (socket, _) = listener.accept().await.unwrap();
    let mut stream = BufReader::new(socket);
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        assert!(stream.read_line(&mut head).await.unwrap() > 0);
    }
    let length = head
        .to_ascii_lowercase()
        .lines()
        .find_map(|line| {
            line.strip_prefix("content-length: ")
                .and_then(|v| v.parse().ok())
        })
        .unwrap_or(0);
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    (stream.into_inner(), head, String::from_utf8(body).unwrap())
}

async fn reply(listener: &TcpListener, status: &str, body: &str) -> (String, String) {
    let (mut socket, head, sent) = receive(listener).await;
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    socket.write_all(response.as_bytes()).await.unwrap();
    (head, sent)
}

async fn call(state: &AppState, p: &Provider, test: bool) -> ApiResult<Value> {
    let result = run(state, operation(p, test), state.sessions.network.epoch()?).await?;
    Ok(json!(result))
}

#[tokio::test]
async fn probe_uses_only_saved_target_key_and_fixed_prompt() {
    for (ep, model, reply_json, expected) in [
        (
            Endpoint::Chat,
            "o3-mini",
            json!({"choices":[{"message":{"role":"assistant","content":"OK"}}]}),
            json!({"model":"o3-mini","messages":[{"role":"user","content":"Reply OK"}],"max_completion_tokens":16}),
        ),
        (
            Endpoint::Chat,
            "deepseek-chat",
            json!({"choices":[{"message":{"role":"assistant","reasoning_content":"ok"},"finish_reason":"length"}]}),
            json!({"model":"deepseek-chat","messages":[{"role":"user","content":"Reply OK"}],"max_tokens":16}),
        ),
        (
            Endpoint::Responses,
            "gpt-5",
            json!({"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"OK"}]}]}),
            json!({"model":"gpt-5","input":"Reply OK","max_output_tokens":16,"store":false}),
        ),
        (
            Endpoint::Messages,
            "claude",
            json!({"type":"message","role":"assistant","content":[{"type":"text","text":"OK"}]}),
            json!({"model":"claude","messages":[{"role":"user","content":"Reply OK"}],"max_tokens":16}),
        ),
    ] {
        let (state, p, listener) = setup(ep, model).await;
        let body = reply_json.to_string();
        let (result, (head, sent)) =
            tokio::join!(call(&state, &p, true), reply(&listener, "200 OK", &body));
        assert_eq!(result.unwrap(), json!({"status":200,"ok":true}));
        assert!(head.starts_with(&format!("POST /proxy/v1/{} HTTP/", ep.path())));
        assert_eq!(
            head.contains("authorization: Bearer synthetic-secret"),
            ep != Endpoint::Messages
        );
        assert_eq!(
            head.contains("x-api-key: synthetic-secret"),
            ep == Endpoint::Messages
        );
        assert_eq!(
            head.contains("anthropic-version: 2023-06-01"),
            ep == Endpoint::Messages
        );
        assert_eq!(serde_json::from_str::<Value>(&sent).unwrap(), expected);
        assert!(state.store.ai_settings().unwrap().active_provider.is_none());
    }
}

#[tokio::test]
async fn failed_http_and_invalid_success_are_not_usable() {
    let (state, p, listener) = setup(Endpoint::Chat, "demo").await;
    for (status, body) in [
        (401, "synthetic-secret"),
        (404, "missing model"),
        (429, "quota"),
        (200, "<html>oops</html>"),
        (200, r#"{"choices":[]}"#),
        (
            200,
            r#"{"error":{"message":"failed"},"choices":[{"message":{"role":"assistant","content":"OK"}}]}"#,
        ),
        (
            200,
            r#"{"choices":[{"message":{"role":"user","content":"OK"}}]}"#,
        ),
        (
            200,
            r#"{"choices":[{"message":{"role":"assistant","content":""}}]}"#,
        ),
    ] {
        let line = format!("{status} Reply");
        let (result, _) = tokio::join!(call(&state, &p, true), reply(&listener, &line, body));
        assert_eq!(result.unwrap(), json!({"ok":false,"status":status}));
    }
    let (result, _) = tokio::join!(
        call(&state, &p, false),
        reply(&listener, "403 Forbidden", "synthetic-secret")
    );
    assert_eq!(
        result.unwrap(),
        json!({"models":[],"status":403,"truncated":false})
    );
}

#[tokio::test]
async fn lists_preserve_prefix_use_fixed_pagination_and_filter_ids() {
    let (state, p, listener) = setup(Endpoint::Messages, "demo").await;
    let pages = async {
        let first = json!({"data":[{"id":" A "},{"id":"A"},{"id":""},{"id":"b\n"},{"id":"x".repeat(201)},{"id":"sk-suspicious-key-here"}],"has_more":true,"last_id":"next&x=1"});
        let (head, body) = reply(&listener, "200 OK", &first.to_string()).await;
        assert!(head.starts_with("GET /proxy/v1/models HTTP/"));
        assert!(head.contains("x-api-key: synthetic-secret"));
        assert!(head.contains("anthropic-version: 2023-06-01"));
        assert!(body.is_empty());
        let (head, _) = reply(
            &listener,
            "200 OK",
            r#"{"data":[{"id":"B"}],"has_more":true,"last_id":"next&x=1"}"#,
        )
        .await;
        assert!(head.starts_with("GET /proxy/v1/models?after_id=next%26x%3D1 HTTP/"));
    };
    let (result, _) = tokio::join!(call(&state, &p, false), pages);
    assert_eq!(
        result.unwrap(),
        json!({"models":["A","B"],"status":200,"truncated":true})
    );
}

#[tokio::test]
async fn compatible_lists_are_bounded_and_never_follow_links() {
    for ep in [Endpoint::Chat, Endpoint::Responses] {
        let (state, p, listener) = setup(ep, "demo").await;
        let body = r#"{"models":["demo",{"name":"other"},{"id":"demo"}],"next":"https://untrusted.invalid/"}"#;
        let (result, (head, _)) =
            tokio::join!(call(&state, &p, false), reply(&listener, "200 OK", body));
        assert_eq!(
            result.unwrap(),
            json!({"models":["demo","other"],"status":200,"truncated":true})
        );
        assert!(head.starts_with("GET /proxy/v1/models HTTP/"));
        assert!(head.contains("authorization: Bearer synthetic-secret"));
        let body = json!(
            (0..=MAX_MODELS)
                .map(|i| format!("model-{i}"))
                .collect::<Vec<_>>()
        )
        .to_string();
        let (result, _) = tokio::join!(call(&state, &p, false), reply(&listener, "200 OK", &body));
        let result = result.unwrap();
        assert_eq!(result["models"].as_array().unwrap().len(), MAX_MODELS);
        assert_eq!(result["truncated"], true);
    }
}

#[tokio::test]
async fn invalid_targets_and_disabled_or_superseded_calls_are_rejected() {
    let (state, p, _listener) = setup(Endpoint::Chat, "demo").await;
    let epoch = state.sessions.network.epoch().unwrap();
    for model in ["", "not-saved"] {
        let mut req = operation(&p, true);
        req.model = Some(model.into());
        assert!(matches!(
            run(&state, req, epoch).await,
            Err(ApiError::EndpointDenied)
        ));
    }
    configure(
        &state,
        Patch {
            enabled: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    for test in [false, true] {
        assert_eq!(call(&state, &p, test).await, Err(ApiError::AiDisabled));
    }
    configure(
        &state,
        Patch {
            enabled: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(matches!(
        run(&state, operation(&p, false), epoch).await,
        Err(ApiError::Cancelled)
    ));
    save_checked(
        &state,
        Some(p.id.clone()),
        None,
        input(&p.input.base_url, Endpoint::Messages, "demo"),
    )
    .unwrap();
    for test in [false, true] {
        assert_eq!(call(&state, &p, test).await, Err(ApiError::ProviderChanged));
    }
}

#[tokio::test]
async fn redirects_echoes_and_malformed_lists_fail_closed() {
    let (state, p, listener) = setup(Endpoint::Chat, "demo").await;
    for (test, status, body, error) in [
        (
            false,
            "307 Moved\r\nLocation: http://127.0.0.1:1",
            "",
            ApiError::EndpointDenied,
        ),
        (
            true,
            "302 Moved\r\nLocation: http://127.0.0.1:1",
            "",
            ApiError::EndpointDenied,
        ),
        (
            false,
            "200 OK",
            r#"{"data":[{"id":"synthetic-secret"}]}"#,
            ApiError::StreamError,
        ),
        (
            false,
            "200 OK",
            r#"{"data":[{"id":"synthetic-\u0073ecret"}]}"#,
            ApiError::StreamError,
        ),
        (
            true,
            "200 OK",
            r#"{"content":"synthetic-secret"}"#,
            ApiError::StreamError,
        ),
        (
            false,
            "200 OK",
            r#"{"data":["demo"],"error":"failed"}"#,
            ApiError::StreamError,
        ),
        (false, "200 OK", "<html>", ApiError::StreamError),
    ] {
        let (result, _) = tokio::join!(call(&state, &p, test), reply(&listener, status, body));
        assert_eq!(result, Err(error));
    }
}
