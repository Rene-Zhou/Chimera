use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use tauri::http::{HeaderMap, Method, Request, StatusCode, header};

use crate::{IPC_HEADER, MAIN, book::Book, ipc_authorized, protocol::Sessions};

fn sample(name: &str) -> Arc<Book> {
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
fn application_capability_is_local_and_matches_all_commands() {
    let app: Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let capability: Value =
        serde_json::from_str(include_str!("../capabilities/main.json")).unwrap();
    assert_eq!(app["app"]["security"]["capabilities"], json!(["main"]));
    assert_eq!(capability["identifier"], "main");
    assert_eq!(capability["local"], true);
    assert_eq!(capability["webviews"], json!(["main"]));
    assert!(capability.get("remote").is_none());
    assert!(capability.get("windows").is_none());
    macro_rules! permissions {
        ($($name:ident),*) => { vec![$(format!("allow-{}", stringify!($name).replace('_', "-"))),*] };
    }
    assert_eq!(capability["permissions"], json!(app_commands!(permissions)));

    let contract = include_str!("../../ipc/commands.ts");
    for command in capability["permissions"].as_array().unwrap() {
        let name = command
            .as_str()
            .unwrap()
            .trim_start_matches("allow-")
            .replace('-', "_");
        assert!(contract.contains(&format!("  {name}: {{ args:")), "{name}");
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
fn registered_a_cannot_read_or_embed_b_on_either_scheme() {
    for mapped in [false, true] {
        let sessions = Sessions::new(mapped);
        let generation = sessions.generation().unwrap();
        let a = sessions
            .open(sample("cross-book-a.chm"), generation)
            .unwrap();
        let b = sessions
            .open(sample("cross-book-b.chm"), generation)
            .unwrap();
        let b_path = b.book.default_page().unwrap().0;
        let right = &b.base;
        let wrong = b.base.replace(&b.token, &a.token);
        let missing = if mapped {
            format!("http://chm.localhost/{}/", b.book.id)
        } else {
            format!("chm://{}/", b.book.id)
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
        sessions.clear();
        assert!(sessions.get(&a.token).is_err());
        assert!(matches!(
            sessions.open(a.book.clone(), generation),
            Err(crate::ApiError::SessionClosed)
        ));
    }
}

#[test]
fn range_and_head_preserve_protocol_headers() {
    let sessions = Sessions::new(false);
    let a = sessions
        .open(sample("anchors.chm"), sessions.generation().unwrap())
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
