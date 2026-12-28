use chimera_store::{Store, StoreError, agent::*};
use rusqlite::Connection;
use serde_json::json;
use std::path::Path;

#[test]
fn old_readers_see_empty_ai_without_upgrading() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    drop(Store::open(&path).unwrap());
    let sql = Connection::open(&path).unwrap();
    sql.execute_batch("DROP TABLE ai_provider_models; DROP TABLE ai_pending_cleanup; DROP TABLE ai_settings; DROP TABLE ai_providers; PRAGMA user_version=8;").unwrap();
    let old = Store::open_read_only(&path).unwrap();
    assert_eq!(old.ai_settings().unwrap(), Settings::default());
    assert!(old.ai_providers().unwrap().is_empty());
    assert!(old.conversations().unwrap().is_empty());
    assert!(old.conversation("id").unwrap().is_none());
    assert!(matches!(
        old.clear_conversations(),
        Err(StoreError::ReadOnly)
    ));
    let version = || {
        sql.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
            .unwrap()
    };
    assert_eq!(version(), 8);
    let upgraded = Store::open(&path).unwrap();
    assert_eq!(version(), 10);
    upgraded
        .merge_settings(&json!({"enabled":true,"ai_settings":{"enabled":true}}))
        .unwrap();
    assert_eq!(upgraded.ai_settings().unwrap(), Settings::default());
}

#[test]
fn history_orders_limits_and_cascades() {
    let store = Store::open_history(Path::new(":memory:")).unwrap();
    for i in 0..201 {
        store
            .create_conversation(&i.to_string(), "title", Scope::Library, i)
            .unwrap();
    }
    assert_eq!(store.conversations().unwrap().len(), 200);
    assert_eq!(store.conversations().unwrap()[0].id, "200");
    assert!(store.rename_conversation("0", "new", 250).unwrap());
    assert_eq!(store.conversations().unwrap()[0].title, "new");
    assert_eq!(
        store.append_message("missing", "{}", 251).unwrap(),
        Append::Missing
    );
    assert_eq!(
        store
            .append_message("0", &"中".repeat(350000), 251)
            .unwrap(),
        Append::Full
    );
    for n in 1..=500 {
        assert_eq!(
            store.append_message("0", "{}", 250 + n).unwrap(),
            Append::Saved(n)
        );
    }
    assert_eq!(store.append_message("0", "{}", 751).unwrap(), Append::Full);
    let item = store.conversation("0").unwrap().unwrap();
    assert_eq!(item.summary.updated_at, 750);
    assert_eq!(item.messages.len(), 500);
    assert_eq!(item.messages[499].seq, 500);
    assert!(store.remove_conversation("0").unwrap());
    assert!(store.conversation("0").unwrap().is_none());
    store
        .create_conversation("0", "new", Scope::Library, 752)
        .unwrap();
    assert!(
        store
            .conversation("0")
            .unwrap()
            .unwrap()
            .messages
            .is_empty()
    );
    store.clear_conversations().unwrap();
    assert!(store.conversations().unwrap().is_empty());
}

#[test]
fn review_main_store_does_not_contain_conversation_tables() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("library.sqlite");
    drop(Store::open(&path).unwrap());
    let db = Connection::open(path).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name IN ('conversations','messages')",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}
#[test]
fn review_history_size_and_page_bounds() {
    let store = Store::open_history(Path::new(":memory:")).unwrap();
    let body = "中".repeat(349525) + "x";
    store
        .create_conversation("one", "title", Scope::Library, 0)
        .unwrap();
    for seq in 1..=32 {
        assert_eq!(
            store.append_message("one", &body, seq).unwrap(),
            Append::Saved(seq)
        );
    }
    assert_eq!(store.append_message("one", "x", 33).unwrap(), Append::Full);
    let recent = store.conversation("one").unwrap().unwrap();
    assert_eq!(recent.messages.len(), 4);
    assert_eq!(recent.messages[0].seq, 29);
    let mut before = recent.next_before;
    for n in (1..=25).rev().step_by(4) {
        let page = store.conversation_page("one", before).unwrap().unwrap();
        assert_eq!(before, Some(n + 4));
        assert_eq!(
            page.messages.iter().map(|m| m.seq).collect::<Vec<_>>(),
            (n..n + 4).collect::<Vec<_>>()
        );
        before = page.next_before;
    }
    assert_eq!(before, None);
    assert!(
        store
            .rename_conversation("one", &"字".repeat(201), 1)
            .is_err()
    );
}

fn contains_marker(path: &Path, marker: &str) -> bool {
    std::fs::read(path)
        .unwrap_or_default()
        .windows(marker.len())
        .any(|s| s == marker.as_bytes())
}

#[test]
fn deletion_scrubs_database_and_truncates_wal_including_legacy_free_pages() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let wal = dir.path().join("history.sqlite-wal");
    let store = Store::open_history(&path).unwrap();
    let db = Connection::open(&path).unwrap();
    let seed = |id: &str, marker: &str| {
        store
            .create_conversation(id, marker, Scope::Library, 1)
            .unwrap();
        store.append_message(id, &marker.repeat(5000), 2).unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        assert!(contains_marker(&path, marker));
        store.append_message(id, marker, 3).unwrap();
        assert!(contains_marker(&wal, marker));
    };
    let check = |marker: &str| {
        assert!(!contains_marker(&path, marker));
        assert!(!contains_marker(&wal, marker));
        assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
    };
    seed("one", "SYNTHETIC-DELETED-SINGLE");
    assert!(store.remove_conversation("one").unwrap());
    check("SYNTHETIC-DELETED-SINGLE");
    seed("two", "SYNTHETIC-DELETED-ALL");
    seed("legacy", "SYNTHETIC-OLD-FREE-PAGE");
    db.execute_batch(
        "PRAGMA secure_delete=OFF; PRAGMA foreign_keys=ON;
        DELETE FROM conversations WHERE id='legacy'; PRAGMA wal_checkpoint(TRUNCATE)",
    )
    .unwrap();
    assert!(contains_marker(&path, "SYNTHETIC-OLD-FREE-PAGE"));
    store.clear_conversations().unwrap();
    check("SYNTHETIC-DELETED-ALL");
    check("SYNTHETIC-OLD-FREE-PAGE");
}

#[test]
fn checkpoint_retries_when_a_reader_held_the_previous_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let wal = dir.path().join("history.sqlite-wal");
    let store = Store::open_history(&path).unwrap();
    let marker = "SYNTHETIC-BUSY-READER";
    store
        .create_conversation("c", marker, Scope::Library, 1)
        .unwrap();
    store.append_message("c", marker, 2).unwrap();
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT * FROM messages;")
        .unwrap();
    store.clear_conversations().unwrap();
    assert!(contains_marker(&wal, marker));
    reader.execute_batch("ROLLBACK").unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while std::fs::metadata(&wal).unwrap().len() > 0 {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(!contains_marker(&path, marker));
}

#[test]
fn interrupted_cleanup_resumes_after_reopening_with_an_old_reader() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let wal = dir.path().join("history.sqlite-wal");
    let store = Store::open_history(&path).unwrap();
    let marker = "SYNTHETIC-WAL-RESTART";
    store
        .create_conversation("c", marker, Scope::Library, 1)
        .unwrap();
    store.append_message("c", &marker.repeat(5000), 2).unwrap();
    let reader = Connection::open(&path).unwrap();
    reader
        .execute_batch("BEGIN; SELECT * FROM messages;")
        .unwrap();
    store.clear_conversations().unwrap();
    assert!(contains_marker(&wal, marker));
    drop(store);
    let reopened = Store::open_history(&path).unwrap();
    reader.execute_batch("ROLLBACK").unwrap();
    drop(reader);
    assert!(reopened.conversations().unwrap().is_empty());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while contains_marker(&path, marker) || contains_marker(&wal, marker) {
        assert!(std::time::Instant::now() < until, "重开后仍有旧记录");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn version_nine_keeps_single_model_identity_and_settings_through_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.sqlite");
    drop(Store::open(&path).unwrap());
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "DROP TABLE ai_provider_models;
         PRAGMA user_version=9;
         INSERT INTO ai_providers(id,name,endpoint,base_url,model,preset,revision)
           VALUES ('p','demo','chat','https://example.test/v1','route/a,b; c','preset','v9');
         UPDATE ai_settings SET enabled=1, active_provider='p';
         INSERT INTO ai_pending_cleanup(account) VALUES ('pending');",
    )
    .unwrap();
    let check = |store: &Store| {
        let (settings, mut providers) = store.ai_config_snapshot().unwrap();
        assert_eq!(
            settings,
            Settings {
                enabled: true,
                active_provider: Some("p".into())
            }
        );
        assert_eq!(providers.len(), 1);
        let row = providers.pop().unwrap();
        assert_eq!(row.provider.model, "route/a,b; c");
        assert_eq!(row.provider.base_url, "https://example.test/v1");
        assert_eq!(row.provider.preset.as_deref(), Some("preset"));
        assert_eq!(row.models, AiModel::single("route/a,b; c"));
        assert_eq!(row.revision, "v9");
        assert_eq!(store.pending_credentials().unwrap(), ["pending"]);
        row.provider
    };
    check(&Store::open_read_only(&path).unwrap());
    assert!(!db.table_exists(None, "ai_provider_models").unwrap());
    let store = Store::open(&path).unwrap();
    let mut p = check(&store);
    assert!(
        Connection::open(&path)
            .unwrap()
            .table_exists(None, "ai_provider_models")
            .unwrap()
    );
    assert_eq!(store.save_ai_provider_revision(&p).unwrap(), "v9");
    p.model = "replacement".into();
    store.save_ai_provider(&p).unwrap();
    drop(store);
    let row = Store::open(&path)
        .unwrap()
        .ai_provider_snapshot("p")
        .unwrap()
        .unwrap();
    assert_ne!(row.revision, "v9");
    assert_eq!(row.models, AiModel::single("replacement"));
}

#[test]
fn model_edits_compare_revisions_across_connections_and_roll_back_activation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("library.sqlite");
    let store = Store::open(&path).unwrap();
    let peer = Store::open(&path).unwrap();
    let mut p = Provider {
        id: "p".into(),
        name: "Demo".into(),
        endpoint: "chat".into(),
        base_url: "https://example.test/v1".into(),
        model: String::new(),
        preset: None,
    };
    let empty = store
        .save_ai_provider_models(&p, &[], None, false)
        .unwrap()
        .unwrap();
    assert!(
        peer.ai_provider_snapshot("p")
            .unwrap()
            .unwrap()
            .models
            .is_empty()
    );
    p.model = "model".into();
    let mut models = AiModel::single("model");
    let current = peer
        .save_ai_provider_models(&p, &models, Some(&empty), false)
        .unwrap()
        .unwrap();
    models[0].favorite = true;
    models[0].effort = AiEffort::Xhigh;
    assert_eq!(
        store
            .save_ai_provider_models(&p, &models, Some(&empty), true)
            .unwrap(),
        None
    );
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_activation BEFORE UPDATE ON ai_settings
        BEGIN SELECT RAISE(ABORT, 'stop'); END;",
    )
    .unwrap();
    assert!(
        store
            .save_ai_provider_models(&p, &models, Some(&current), true)
            .is_err()
    );
    let (settings, rows) = peer.ai_config_snapshot().unwrap();
    assert_eq!(settings, Settings::default());
    assert_eq!(rows[0].revision, current);
    assert_eq!(rows[0].models, AiModel::single("model"));
    db.execute_batch("DROP TRIGGER reject_activation").unwrap();
    let latest = store
        .save_ai_provider_models(&p, &models, Some(&current), true)
        .unwrap()
        .unwrap();
    assert_ne!(latest, current);
    peer.remove_ai_provider("p").unwrap();
    assert_eq!(
        store
            .save_ai_provider_models(&p, &models, Some(&latest), true)
            .unwrap(),
        None
    );
    assert_eq!(store.ai_settings().unwrap(), Settings::default());
    assert_eq!(
        db.query_row("SELECT count(*) FROM ai_provider_models", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}
