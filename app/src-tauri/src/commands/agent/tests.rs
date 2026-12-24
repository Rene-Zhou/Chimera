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
    p.revision = "version".into();
    p.status(KeyStatus::Present);
    assert_eq!(fetch.revision, p.revision);
    let _: AgentScope = serde_json::from_value(wire["search"]["scope"].clone()).unwrap();
    let _: Vec<chimera_locator::BookId> =
        serde_json::from_value(wire["check"]["books"].clone()).unwrap();
    assert_eq!(
        wire["grantOpen"],
        json!({
            "scope": wire["check"]["scope"], "books": wire["check"]["books"], "epoch": wire["list"]["epoch"]
        })
    );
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
        next_before: None,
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
        wire["list"],
        json!(HistoryList {
            epoch: "generation".into(),
            items: vec![history.summary]
        })
    );
    assert_eq!(
        wire["grant"],
        json!(AgentGrant {
            grant: fetch.grant,
            allowed: fetch.books
        })
    );
    assert!(fetch.confirmation == Confirmation::NotRequired);
    for required in ["books", "confirmation", "grant"] {
        let mut payload = wire["fetch"].clone();
        payload.as_object_mut().unwrap().remove(required);
        assert!(serde_json::from_value::<Fetch>(payload).is_err());
    }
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
            RequestExpired,
            ProviderChanged,
            ConfirmationRequired,
            CredentialPending,
            HistoryCleared,
            NotDelivered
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

#[test]
fn review_agent_results_recheck_session_library_and_source() {
    use crate::search::Status;
    let temp = tempfile::tempdir().unwrap();
    let mut state = super::super::tests::library_state();
    state.library = crate::library::Library::new(
        state.store.clone(),
        state.sessions.clone(),
        temp.path().join("cache"),
    );
    let path = temp.path().join("sample.chm");
    std::fs::copy(&sample("basic-utf8.chm").file, &path).unwrap();
    let book = Arc::new(crate::book::Book::open(&path).unwrap());
    state.library.register(book.saved(false).unwrap()).unwrap();
    let session = state.sessions.open(book.clone(), 0, None).unwrap();
    let single = AgentScope::Session {
        session: session.token.clone(),
    };
    let library = AgentScope::Library;
    let run = |scope: &AgentScope| {
        let request = serde_json::from_value(
            json!({"scope":scope,"query":"brass shutter","exact":true,"limit":8}),
        )
        .unwrap();
        let id = state
            .jobs
            .start(request, &state.sessions, &state.library, 0)
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while matches!(state.jobs.status(&id, 0).unwrap(), Status::Running { .. }) {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let result = search_delivery(&state, scope, &id).unwrap();
        assert_eq!(json!(result)["result"]["groups"][0]["book"], json!(book.id));
        id
    };
    let job = run(&single);
    assert!(search_delivery(&state, &library, &job).is_err());
    state.sessions.close(&session.token).unwrap();
    assert!(matches!(
        search_delivery(&state, &single, &job),
        Err(ApiError::SessionClosed)
    ));
    assert_eq!(
        check_scope(&state, &single, &[]),
        Err(ApiError::SessionClosed)
    );
    let job = run(&library);
    let ids = std::slice::from_ref(&book.id);
    assert_eq!(check_scope(&state, &library, ids), Ok(()));
    state.library.remove(&book.id).unwrap();
    assert_eq!(check_scope(&state, &library, ids), Err(ApiError::NotFound));
    assert_eq!(
        json!(search_delivery(&state, &library, &job).unwrap())["result"]["groups"],
        json!([])
    );
    assert_eq!(
        json!(state.jobs.status(&job, 0).unwrap())["result"]["groups"][0]["book"],
        json!(book.id)
    );
    state.library.register(book.saved(false).unwrap()).unwrap();
    assert_eq!(
        json!(search_delivery(&state, &library, &job).unwrap())["result"]["groups"],
        json!([])
    );
    let job = run(&library);
    std::fs::copy(&sample("anchors.chm").file, &path).unwrap();
    assert_eq!(check_scope(&state, &library, ids), Err(ApiError::NotFound));
    assert_eq!(
        json!(search_delivery(&state, &library, &job).unwrap())["result"]["groups"],
        json!([])
    );
}

#[test]
fn mobile_history_uses_a_directory_excluded_before_sqlite_opens() {
    let source = include_str!("../../lib.rs");
    assert!(source.contains("app_local_data_dir()"));
    assert!(source.contains("open_history"));
    assert!(include_str!("credentials/apple.m").contains("NSURLIsExcludedFromBackupKey"));
    assert!(include_str!("credentials/android.rs").contains("noBackupFilesDir"));
    let windows = include_str!("credentials/windows.rs");
    assert!(windows.contains("CRED_PERSIST_LOCAL_MACHINE"));
    assert!(!windows.contains("CRED_PERSIST_ENTERPRISE"));
}

#[test]
fn clear_rotates_even_empty_history_and_invalidates_queued_creation() {
    let state = super::super::tests::library_state();
    let first = list(&state.history).unwrap();
    assert!(first.items.is_empty());
    let chat = create(&state, &first.epoch, "test", db::Scope::Library).unwrap();
    let snapshot = list(&state.history).unwrap();
    assert_eq!(snapshot.epoch, first.epoch);
    assert_eq!(snapshot.items[0].id, chat.id);
    let cleared = clear_history(&state).unwrap();
    assert!(matches!(
        create(&state, &first.epoch, "stale", db::Scope::Library),
        Err(ApiError::HistoryCleared)
    ));
    assert_eq!(append(&state, &chat.id, "{}"), Err(ApiError::NotFound));
    let next = list(&state.history).unwrap();
    assert!(next.items.is_empty());
    assert_ne!(next.epoch, first.epoch);
    assert_eq!(next.epoch, cleared);
    clear_history(&state).unwrap();
    assert_ne!(next.epoch, list(&state.history).unwrap().epoch);
}
