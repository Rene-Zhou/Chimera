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
    sql.execute_batch("DROP TABLE messages; DROP TABLE conversations; DROP TABLE ai_settings; DROP TABLE ai_providers; PRAGMA user_version=8;").unwrap();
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
    assert_eq!(version(), 9);
    upgraded
        .merge_settings(&json!({"enabled":true,"ai_settings":{"enabled":true}}))
        .unwrap();
    assert_eq!(upgraded.ai_settings().unwrap(), Settings::default());
}

#[test]
fn history_orders_limits_and_cascades() {
    let store = Store::open(Path::new(":memory:")).unwrap();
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
