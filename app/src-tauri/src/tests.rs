use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use tauri::http::{HeaderMap, Method, Request, StatusCode, header};

use crate::{IPC_HEADER, MAIN, book::Book, ipc_authorized, protocol::Sessions};

pub(crate) fn sample(name: &str) -> Arc<Book> {
    Arc::new(
        Book::open(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/chm-built/chmcmd")
                .join(name),
        )
        .unwrap(),
    )
}

#[test]
fn mobile_window_keeps_the_shell_config_and_drops_desktop_minimums() {
    let mut config: tauri::Config =
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let main = config
        .app
        .windows
        .iter_mut()
        .find(|w| w.label == MAIN)
        .unwrap();
    assert_eq!((main.min_width, main.min_height), (Some(640.), Some(480.)));
    assert!(!main.create);
    // 即便平台配置误开自动创建，也必须由 setup 安装宿主脚本后再建窗。
    main.create = true;
    let mut other = main.clone();
    other.label = "other".into();
    config.app.windows.insert(0, other);
    let mut expected = config.clone();
    let expected_main = &mut expected.app.windows[1];
    expected_main.create = false;
    expected_main.min_width = None;
    expected_main.min_height = None;

    crate::configure_mobile_window(&mut config).unwrap();
    assert_eq!(config, expected);
}

#[test]
fn mobile_window_requires_the_configured_main_label() {
    let mut config = tauri::Config::default();
    config.app.windows.clear();
    assert!(crate::configure_mobile_window(&mut config).is_err());
    assert!(config.app.windows.is_empty());
}

#[test]
fn application_capability_is_local_and_matches_all_commands() {
    let app: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let capability: Value =
        serde_json::from_str(include_str!("../capabilities/main.json")).unwrap();
    let caps = app["app"]["security"]["capabilities"].as_array().unwrap();
    assert_eq!(caps.len(), 2);
    assert_eq!(caps[0], "main");
    assert_eq!(caps[1]["webviews"], json!(["preferences"]));
    assert_eq!(caps[1]["platforms"], json!(["macOS"]));
    assert_eq!(caps[1]["local"], true);
    assert!(caps[1].get("remote").is_none());
    assert_eq!(
        caps[1]["permissions"],
        json!([
            "allow-desktop-window",
            "allow-settings-get",
            "allow-settings-merge",
            "allow-ai-config-get",
            "allow-ai-config-set",
            "allow-ai-provider-save",
            "allow-ai-provider-remove",
            "allow-ai-key-set",
            "allow-ai-key-clear",
            "allow-conversations-clear",
            "allow-ai-models-list",
            "allow-ai-model-test"
        ])
    );
    assert_eq!(capability["identifier"], "main");
    assert_eq!(capability["local"], true);
    assert_eq!(capability["webviews"], json!(["main"]));
    assert!(capability.get("remote").is_none());
    assert!(capability.get("windows").is_none());
    macro_rules! permissions {
        ($($name:ident),*) => { vec![$(format!("allow-{}", stringify!($name).replace('_', "-"))),*] };
    }
    assert_eq!(
        capability["permissions"],
        json!(production_commands!(permissions))
    );

    let contract = concat!(
        include_str!("../../ipc/commands.ts"),
        "\n",
        include_str!("../../ipc/agent.ts")
    )
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ");
    assert!(!contract.contains("smoke_setup"));
    assert!(!contract.contains("smoke_finish"));
    assert!(!contract.contains("smoke_snapshot"));
    let generated: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/capabilities.json"))).unwrap();
    assert_eq!(
        generated["main"]["permissions"],
        json!(app_commands!(permissions))
    );
    for command in capability["permissions"].as_array().unwrap() {
        let name = command
            .as_str()
            .unwrap()
            .trim_start_matches("allow-")
            .replace('-', "_");
        assert!(contract.contains(&format!(" {name}: {{ args:")), "{name}");
    }
}

#[test]
fn authorization_rejects_missing_forged_and_duplicate_ipc_headers() {
    let mut headers = HeaderMap::new();
    assert!(!ipc_authorized(MAIN, &headers, "main-value"));
    headers.insert(IPC_HEADER, "wrong-value".parse().unwrap());
    assert!(!ipc_authorized(MAIN, &headers, "main-value"));
    headers.insert(IPC_HEADER, "main-value".parse().unwrap());
    assert!(!ipc_authorized("secondary", &headers, "main-value"));
    assert!(ipc_authorized(MAIN, &headers, "main-value"));
    headers.append(IPC_HEADER, "main-value".parse().unwrap());
    assert!(!ipc_authorized(MAIN, &headers, "main-value"));
}

#[test]
fn association_and_bundle_id_require_the_release_overlay() {
    let debug: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let release: Value = serde_json::from_str(include_str!("../tauri.release.conf.json")).unwrap();
    assert_eq!(debug["identifier"], "io.github.rene.chimera.debug");
    assert_eq!(debug["bundle"]["fileAssociations"], json!([]));
    assert_eq!(release["identifier"], "io.github.rene.chimera");
    assert_eq!(
        release["bundle"]["fileAssociations"][0]["ext"],
        json!(["chm"])
    );
    assert_eq!(
        release["plugins"]["deep-link"]["desktop"]["schemes"],
        json!(["chimera"])
    );
}

#[test]
fn application_dev_url_requires_debug_assertions_and_exact_origin() {
    use url::Url;

    let url = |value: &str| Url::parse(value).unwrap();
    let mut context: tauri::Context<tauri::Wry> = tauri::generate_context!();
    let configured = context.config().build.dev_url.clone().unwrap();
    let dev = crate::configure_dev_origin(context.config_mut(), true);
    if option_env!("TAURI_CONFIG")
        .and_then(|config| serde_json::from_str::<Value>(config).ok())
        .is_some_and(|config| config["identifier"] == "io.github.rene.chimera")
    {
        assert_eq!(context.config().identifier, "io.github.rene.chimera");
        assert!(context.config().bundle.active);
    }
    assert_eq!(dev.is_some(), cfg!(debug_assertions));
    assert_eq!(
        context.config().build.dev_url.is_some(),
        cfg!(debug_assertions)
    );
    assert_eq!(
        crate::is_shell_url(&configured, dev.as_deref()),
        cfg!(debug_assertions)
    );
    let script = crate::initialization_script("sample-value", false, dev.as_deref());
    assert_eq!(
        script.contains("http://localhost:5173"),
        cfg!(debug_assertions)
    );
    let sessions = Sessions::with_dev_origin(dev.clone());
    assert!(!sessions.allows_navigation(configured.as_str()));
    let session = sessions
        .open(
            sample("basic-utf8.chm"),
            sessions.generation().unwrap(),
            None,
        )
        .unwrap();
    let request = Request::builder()
        .uri(format!("{}index.htm", session.base))
        .body(Vec::new())
        .unwrap();
    let csp = sessions.serve(MAIN, &request, false);
    assert_eq!(
        csp.headers()[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("http://localhost:5173"),
        cfg!(all(debug_assertions, not(windows)))
    );

    for other in [
        "http://localhost",
        "http://localhost:5174",
        "http://127.0.0.1:5173",
        "https://localhost:5173",
        "http://localhost.example.invalid:5173",
    ] {
        // 改变 devUrl 配置不能扩大编译时信任范围。
        let other = url(other);
        assert_eq!(crate::dev_shell_origin(Some(&other)), None);
        assert!(!crate::is_shell_url(&other, dev.as_deref()));
    }
    assert!(!crate::is_shell_url(
        &url("http://localhost:5173/other"),
        dev.as_deref()
    ));
    assert!(!crate::is_shell_url(
        &url("http://u@localhost:5173/"),
        dev.as_deref()
    ));
    assert!(crate::is_shell_url(
        &url(&format!("{}/index.html", crate::APP_ORIGIN)),
        dev.as_deref()
    ));
}

#[test]
fn registered_a_cannot_read_or_embed_b_on_either_scheme() {
    for mapped in [false, true] {
        let sessions = Sessions::new(mapped);
        let generation = sessions.generation().unwrap();
        let a = sessions
            .open(sample("cross-book-a.chm"), generation, None)
            .unwrap();
        let b = sessions
            .open(sample("cross-book-b.chm"), generation, None)
            .unwrap();
        let b_path = b.book.default_page().unwrap().path;
        let right = &b.base;
        let wrong = b.base.replace(&b.token, &a.token);
        let missing = if mapped {
            format!("http://chm.localhost/{}/", b.book.id)
        } else {
            format!("chm://localhost/{}/", b.book.id)
        };
        for dest in ["image", "iframe", "empty"] {
            for base in [&wrong, &missing] {
                let req = Request::builder()
                    .uri(format!("{base}{}", b_path.trim_start_matches('/')))
                    .header("Origin", "null")
                    .header("Referer", &a.base)
                    .header("Sec-Fetch-Dest", dest)
                    .header("X-Chimera-Session", &b.token)
                    .body(Vec::new())
                    .unwrap();
                let response = sessions.serve(MAIN, &req, false);
                assert_eq!(response.status(), StatusCode::FORBIDDEN);
                assert!(response.body().is_empty());
                assert!(
                    response
                        .headers()
                        .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                        .is_none()
                );
            }
        }

        let b_url = format!("{right}{}", b_path.trim_start_matches('/'));
        let req = Request::builder().uri(&b_url).body(Vec::new()).unwrap();
        assert_eq!(
            sessions.serve("secondary", &req, false).status(),
            StatusCode::FORBIDDEN
        );
        let response = sessions.serve(MAIN, &req, false);
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
        assert!(
            response.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap()
                .contains(right)
        );
        sessions.close(&b.token).unwrap();
        assert_eq!(
            sessions.serve(MAIN, &req, false).status(),
            StatusCode::FORBIDDEN
        );
        assert!(sessions.get(&a.token).is_ok());
        assert_eq!(sessions.clear(), Some(generation));
        assert!(sessions.get(&a.token).is_err());
        assert!(matches!(
            sessions.open(a.book.clone(), generation, None),
            Err(crate::ApiError::SessionClosed)
        ));
    }
}

#[test]
fn range_and_head_preserve_protocol_headers() {
    let sessions = Sessions::new(false);
    let a = sessions
        .open(sample("anchors.chm"), sessions.generation().unwrap(), None)
        .unwrap();
    let entry = a
        .book
        .chm
        .container()
        .entries()
        .iter()
        .find(|entry| entry.path.ends_with("/tall.png"))
        .unwrap();
    let url = crate::book::page_url(&a.base, &entry.path, None).unwrap();
    let request = |method, range| {
        Request::builder()
            .method(method)
            .uri(&url)
            .header(header::RANGE, range)
            .body(Vec::new())
            .unwrap()
    };
    let partial = sessions.serve(MAIN, &request(Method::GET, "bytes=1-2"), false);
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        partial.headers()[header::CONTENT_RANGE],
        format!("bytes 1-2/{}", entry.length)
    );
    assert_eq!(partial.headers()[header::ACCEPT_RANGES], "bytes");
    assert_eq!(partial.body().len(), 2);
    let head = sessions.serve(MAIN, &request(Method::HEAD, "bytes=-2"), false);
    assert_eq!(head.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(head.headers()[header::CONTENT_LENGTH], "2");
    assert!(head.body().is_empty());
    let bad = sessions.serve(MAIN, &request(Method::GET, "bytes=1-2,4-5"), false);
    assert_eq!(bad.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert!(bad.body().is_empty());
}

#[test]
fn protocol_response_bodies_never_contain_the_ipc_authorization_value() {
    for mapped in [false, true] {
        let sessions = Sessions::new(mapped);
        let session = sessions.open(sample("anchors.chm"), 0, None).unwrap();
        let value = crate::protocol::random_token().unwrap();
        let init = crate::initialization_script(&value, true, None);
        assert!(init.contains(&value));

        for (method, path) in [
            ("GET", "index.htm"),
            ("HEAD", "index.htm"),
            ("POST", "index.htm"),
            ("GET", "missing.htm"),
            ("GET", "_chimera/bridge.js"),
            ("GET", "_chimera/smoke"),
            ("GET", "_chimera/smoke-child.html"),
            ("GET", "_chimera/smoke-script.js"),
            ("GET", "_chimera/smoke-fetch"),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(format!("{}{path}", session.base))
                .header(IPC_HEADER, &value)
                .body(Vec::new())
                .unwrap();
            for smoke in [false, true] {
                for view in [MAIN, "other"] {
                    let response = sessions.serve(view, &request, smoke);
                    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
                    assert_eq!(
                        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
                        "nosniff"
                    );
                    assert!(
                        !response
                            .body()
                            .windows(value.len())
                            .any(|bytes| bytes == value.as_bytes())
                    );
                }
            }
        }
    }
}

#[test]
fn input_limits_apply_to_unicode_fields_and_encoded_addresses() {
    use crate::{
        ApiError, MAX_LINK,
        book::{page_url, validate_file_path, validate_locator},
    };
    use chimera_locator::TextQuote;

    let path = "/".to_string() + &"a".repeat(MAX_LINK - 1);
    assert!(page_url("chm://localhost/", &path, None).is_ok());
    let expanded = format!("/{}", "中".repeat(MAX_LINK / 9 + 1));
    assert!(expanded.len() < MAX_LINK);
    assert_eq!(
        page_url("chm://localhost/", &expanded, None),
        Err(ApiError::InvalidInput)
    );
    assert_eq!(
        validate_file_path(Path::new(&"a".repeat(MAX_LINK + 1))),
        Err(ApiError::InvalidInput)
    );

    let mut locator =
        chimera_locator::Locator::page(sample("anchors.chm").id.clone(), "/index.htm");
    locator.css = Some("a".repeat(1024));
    locator.fragment = Some("锚".repeat(1024));
    locator.quote = Some(TextQuote {
        prefix: "中".repeat(256),
        exact: "😀".repeat(2000),
        suffix: "文".repeat(256),
    });
    assert!(validate_locator(&locator).is_ok());
    for field in ["css", "fragment", "prefix", "exact", "suffix"] {
        let mut invalid = locator.clone();
        match field {
            "css" => invalid.css.as_mut().unwrap().push('a'),
            "fragment" => invalid.fragment.as_mut().unwrap().push('锚'),
            "prefix" => invalid.quote.as_mut().unwrap().prefix.push('中'),
            "exact" => invalid.quote.as_mut().unwrap().exact.push('😀'),
            _ => invalid.quote.as_mut().unwrap().suffix.push('文'),
        }
        assert_eq!(
            validate_locator(&invalid),
            Err(ApiError::InvalidInput),
            "{field}"
        );
    }
}
