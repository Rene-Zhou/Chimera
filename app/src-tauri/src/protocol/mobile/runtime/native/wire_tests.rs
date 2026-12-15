use super::*;
use serde_json::{Value, json};

const BIND: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn packet(fields: Value) -> String {
    let mut v = json!({"r":1,"bind":BIND,"seq":2});
    v.as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    v.to_string()
}

#[test]
fn boot_is_not_an_attached_or_a_sequenced_message() {
    let boot = r#"{"r":1,"kind":"boot"}"#;
    assert!(ios_boot(boot));
    assert!(wire::decode(Platform::Ios, boot).is_none());
    for invalid in [
        r#"{"r":1,"kind":"boot","seq":null}"#,
        r#"{"r":1,"kind":"boot","r":1}"#,
        r#"{"r":1,"kind":"attached","bridge":1}"#,
        r#"[1,"boot"]"#,
    ] {
        assert!(!ios_boot(invalid));
    }
}

#[test]
fn upstream_preserves_wire_fields_and_only_accepts_parent_events() {
    let decode = |v| wire::decode(Platform::Android, &packet(v));
    for v in [
        json!({"kind":"attached","bridge":1,"seq":1}),
        json!({"kind":"state","doc":1,"phase":"loading"}),
        json!({"kind":"state","doc":1,"phase":"failed","reason":"bad-load"}),
        json!({"kind":"state","doc":1,"phase":"unloaded","position":"none"}),
        json!({"kind":"state","doc":1,"phase":"degraded","via":"target","load":1,"reveal":"not-found"}),
    ] {
        assert!(decode(v).is_some());
    }
    let samples: Value = serde_json::from_str(include_str!(
        "../../../../../../ipc/mobile-reader-samples.json"
    ))
    .unwrap();
    for event in samples["reader_poll"]["result"][1].as_array().unwrap() {
        let mut v = json!({"kind":event["kind"],"doc":2,"load":2,"seq":event["seq"]});
        let expected = match event["kind"].as_str() {
            Some("content") => {
                v["message"] = event["message"].clone();
                &event["message"]
            }
            Some("state") => {
                v.as_object_mut()
                    .unwrap()
                    .extend(event["state"].as_object().unwrap().clone());
                &event["state"]
            }
            _ => continue,
        };
        let (
            token,
            seq,
            wire::Up::Parent {
                doc,
                load,
                event: msg,
            },
        ) = decode(v).unwrap()
        else {
            panic!()
        };
        assert_eq!(token.0, BIND);
        assert_eq!(json!(seq), event["seq"]);
        assert_eq!((doc, load), (2, Some(2)));
        let roundtrip = match msg {
            Parent::State(state) => json!(state),
            Parent::Content(content) => json!(content),
            _ => panic!(),
        };
        assert_eq!(roundtrip, *expected);
    }
}

#[test]
fn invalid_shapes_types_and_counter_overflow_are_rejected() {
    let state = json!({"kind":"state","doc":1,"phase":"loading"});
    for bad in [
        json!({"kind":"attached","seq":1,"bridge":1,"doc":1}),
        json!({"kind":"attached","seq":1,"bridge":2}),
        json!({"kind":"attached","seq":2,"bridge":1}),
        json!({"kind":"state","doc":1,"phase":"ready","match":true}),
        json!({"kind":"state","doc":1,"load":null,"phase":"loading"}),
        json!({"kind":"state","doc":1,"load":1,"phase":"loading","match":true}),
        json!({"kind":"state","doc":1,"phase":"failed"}),
        json!({"kind":"state","doc":1,"phase":"failed","reason":"unknown"}),
        json!({"kind":"state","doc":1,"load":1,"phase":"shown","via":"target","reveal":"timeout"}),
        json!({"kind":"state","doc":1,"phase":"unloaded","position":"captured","locator":{}}),
        json!({"kind":"back","id":BIND}),
        json!({"kind":"layout","seq":3,"visible":true}),
    ] {
        assert!(
            wire::decode(Platform::Ios, &packet(bad.clone())).is_none(),
            "{bad}"
        );
    }
    for (key, value) in [
        ("r", json!(2)),
        ("doc", json!(0)),
        ("load", json!(-1)),
        ("bind", json!("short")),
        ("seq", json!(1.5)),
        ("seq", json!(i32::MAX)),
        ("load", json!(2147483648u32)),
        ("extra", Value::Null),
    ] {
        let mut bad = state.clone();
        bad[key] = value;
        assert!(wire::decode(Platform::Ios, &packet(bad)).is_none(), "{key}");
    }
    let good = packet(state);
    for duplicate in [
        r#""r":1"#,
        r#""doc":1"#,
        r#""kind":"state""#,
        r#""phase":"loading""#,
    ] {
        assert!(
            wire::decode(
                Platform::Ios,
                &good.replacen('{', &format!("{{{duplicate},"), 1)
            )
            .is_none()
        );
    }
    for bad in [
        json!(["themeApplied",{"requestId":1,"large":false}]),
        json!({"type":"themeApplied","payload":[1,false]}),
        json!({"type":"ready","payload":{"path":"/index.htm","title":"","headings":[]}}),
        json!({"type":"position","payload":{"locator":{"book":"x","path":"/index.htm"}}}),
        json!({"type":"back","payload":{}}),
        json!({"type":"position","payload":{"locator":{"path":"/index.htm"}},"script":false}),
    ] {
        let v = packet(json!({"kind":"content","doc":1,"load":1,"message":bad}));
        assert!(wire::decode(Platform::Ios, &v).is_none(), "{v}");
    }
}

#[test]
fn channel_limits_apply_to_the_complete_envelope() {
    let heading = json!({"level":1,"text":"书📚".repeat(80),
        "locator":{"path":"/index.htm","css":"body>h1"}});
    let mut text = packet(json!({"kind":"content","doc":1,"load":1,
        "message":{"type":"ready","payload":{"path":"/index.htm","query":null,
            "title":"目录","headings":vec![heading;200]}}}));
    assert!(text.len() > 65536);
    text.push_str(&" ".repeat(65536 - text.encode_utf16().count()));
    assert!(wire::decode(Platform::Android, &text).is_some());
    text.push(' ');
    assert!(wire::decode(Platform::Android, &text).is_none());
    assert!(wire::decode(Platform::Ios, &text).is_some());
    assert!(wire::decode(Platform::Ios, &" ".repeat((4 << 20) + 1)).is_none());
}

#[test]
fn string_discriminants_cannot_be_numeric_indices_or_tagged_objects() {
    let mut accepted = vec![];
    for v in [
        json!({"kind":0,"bridge":1,"seq":1}),
        json!({"kind":"state","doc":1,"phase":0}),
        json!({"kind":"state","doc":1,"phase":"unloaded","position":{"none":null}}),
        json!({"kind":"state","doc":1,"load":1,"phase":"shown","via":{"target":null},"reveal":"none"}),
        json!({"kind":"state","doc":1,"load":1,"phase":"shown","via":"target","reveal":{"none":null}}),
        json!({"kind":"content","doc":1,"load":1,"message":{"type":1,"payload":{"requestId":1,"large":false}}}),
        json!({"kind":"content","doc":1,"load":1,"message":{"type":"revealResult","payload":{"requestId":1,"found":true,"resolvedBy":{"css":null}}}}),
        json!({"kind":"content","doc":1,"load":1,"message":{"type":"scroll","payload":{"atTop":true,"atEnd":false,"direction":{"down":null}}}}),
    ] {
        if wire::decode(Platform::Ios, &packet(v.clone())).is_some() {
            accepted.push(v);
        }
    }
    assert!(accepted.is_empty(), "{accepted:?}");
}
