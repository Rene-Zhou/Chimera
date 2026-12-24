use super::*;
use crate::tests::sample;
use serde_json::json;

#[test]
fn scopes_and_anchors_are_checked_for_each_read() {
    let state = super::super::tests::library_state();
    let book = sample("anchors.chm");
    let other = sample("basic-utf8.chm");
    let session = state
        .sessions
        .open(book.clone(), state.sessions.generation().unwrap(), None)
        .unwrap();
    let scope = AgentScope::Session {
        session: session.token.clone(),
    };
    assert!(matches!(
        scoped(&state, &scope, &other.id, Sitemap::toc),
        Err(ApiError::Forbidden)
    ));
    assert!(matches!(
        scoped(&state, &AgentScope::Library, &book.id, Sitemap::toc),
        Err(ApiError::Forbidden)
    ));
    state
        .store
        .upsert_book(&book.saved(false).unwrap())
        .unwrap();
    scoped(&state, &AgentScope::Library, &book.id, Sitemap::toc).unwrap();
    state.library.remove(&book.id).unwrap();
    assert!(matches!(
        scoped(&state, &AgentScope::Library, &book.id, Sitemap::toc),
        Err(ApiError::Forbidden)
    ));
    let expected: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/chm-src/anchors/expected.json"
    ))
    .unwrap();
    for anchor in expected["anchors"].as_array().unwrap() {
        let request: ReadInput = serde_json::from_value(json!({
            "scope":scope, "book":book.id, "path":anchor["path"],
            "fragment":anchor["fragment"], "maxChars":5
        }))
        .unwrap();
        let result = read(&state, request);
        if anchor["exists"] == false {
            assert!(matches!(result, Err(ApiError::NotFound)));
            continue;
        }
        let page = result.unwrap();
        assert_eq!(
            page.text,
            match anchor["fragment"].as_str().unwrap() {
                "intro" => "Intro",
                "legacy-name" => "End o",
                _ => "Photo",
            }
        );
        assert_eq!(page.next_offset, Some(page.offset + 5));
    }
    let cite_at = |exact: &str, near: u32| {
        cite(
            &state,
            serde_json::from_value(
                json!({"book":book.id,"path":"/index.htm","scope":scope,"exact":exact,"near":near}),
            )
            .unwrap(),
        )
    };
    assert!(matches!(cite_at("invented", 0), Err(ApiError::NotFound)));
    let citation = cite_at("Introduction", 500).unwrap();
    assert!(citation.locator.progress.unwrap() > 0.5);
    assert_eq!(
        cite_at("Photo\n  notes", 0)
            .unwrap()
            .locator
            .quote
            .unwrap()
            .exact,
        "Photo notes"
    );
    state.reset_window();
    assert!(matches!(
        cite_at("Introduction", 0),
        Err(ApiError::SessionClosed)
    ));
}

#[test]
fn wire_matches_typescript() {
    use ApiError::*;
    let wire: serde_json::Value =
        serde_json::from_str(include_str!("../../../../ipc/agent-samples.json")).unwrap();
    let patch: Patch = serde_json::from_value(wire["patch"].clone()).unwrap();
    assert_eq!(patch.active_provider, Some(None));
    assert_eq!(patch.confirm_before_send, Some(true));
    let fetch: Fetch = serde_json::from_value(wire["fetch"].clone()).unwrap();
    assert!(fetch.endpoint == Endpoint::Messages);
    assert_eq!(fetch.provider_id, "provider");
    let _: ReadInput = serde_json::from_value(wire["read"].clone()).unwrap();
    let _: CiteInput = serde_json::from_value(wire["cite"].clone()).unwrap();
    let mut p = Provider::new(
        "provider".into(),
        ProviderInput {
            name: "Demo".into(),
            base_url: "https://example.org/v1".into(),
            model: "sample".into(),
            endpoint: Endpoint::Messages,
            preset: None,
        },
    )
    .unwrap();
    p.has_key = true;
    let mut locator =
        chimera_locator::Locator::page("00".repeat(32).parse().unwrap(), "/sample.htm");
    locator.quote = Some(chimera_locator::TextQuote {
        exact: "word".into(),
        prefix: String::new(),
        suffix: String::new(),
    });
    locator.progress = Some(0.5);
    let book = locator.book.clone();
    let title = "Sample".to_owned();
    let section_path = vec![title.clone()];
    let history = db::Conversation {
        summary: db::Summary {
            id: "chat".into(),
            title: title.clone(),
            scope: db::Scope::Book { book: book.clone() },
            created_at: 10,
            updated_at: 11,
        },
        messages: vec![db::Message {
            seq: 1,
            content: "{}".into(),
        }],
    };
    assert_eq!(wire["history"], json!(history));
    assert_eq!(
        wire["page"],
        json!(Page {
            schema_version: 1,
            book,
            path: "/sample.htm".into(),
            title: title.clone(),
            section_path: section_path.clone(),
            text: "中😀".into(),
            offset: 1,
            total_chars: 3,
            next_offset: None
        })
    );
    assert_eq!(
        wire["citation"],
        json!(Citation {
            locator,
            title,
            section_path
        })
    );
    assert_eq!(
        wire["config"],
        json!(Config {
            schema_version: 1,
            settings: db::Settings {
                enabled: true,
                active_provider: Some(p.id.clone()),
                confirm_before_send: false
            },
            providers: vec![p]
        })
    );
    assert_eq!(
        wire["head"],
        json!(Started {
            status: 200,
            headers: [("content-type".into(), "text/event-stream".into())].into(),
            host: "example.org".into()
        })
    );
    assert_eq!(
        wire["chunk"],
        json!(Chunk {
            data: "5Lit".into(),
            done: false
        })
    );
    assert_eq!(
        wire["errors"],
        json!([
            AiDisabled,
            ProviderNotConfigured,
            EndpointDenied,
            CredentialMissing,
            CredentialUnavailable,
            NetworkError,
            TlsError,
            Timeout,
            StreamError,
            RequestTooLarge,
            ResponseTooLarge,
            RequestExpired
        ])
    );
}

#[test]
fn ranges_are_unicode_based_and_revocation_prevents_delivery() {
    let state = super::super::tests::library_state();
    let book = sample("anchors.chm");
    state
        .store
        .upsert_book(&book.saved(false).unwrap())
        .unwrap();
    let scope = AgentScope::Library;
    let page = |offset: u64, limit: usize| {
        read(
            &state,
            serde_json::from_value(json!({
                "book":book.id, "path":"/chapter.htm", "scope":scope, "fragment":"after-image",
                "offset":offset, "maxChars":limit
            }))
            .unwrap(),
        )
    };
    assert_eq!(page(1, 4).unwrap().text, "hoto");
    assert!(page(0, 8000).unwrap().next_offset.is_none());
    for (offset, limit) in [(0, 0), (0, 8001), (u64::MAX, 1)] {
        assert!(matches!(page(offset, limit), Err(ApiError::InvalidInput)));
    }
    let result = scoped(&state, &scope, &book.id, |_| state.library.remove(&book.id));
    assert_eq!(result, Err(ApiError::Forbidden));
}
