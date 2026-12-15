use super::*;
use crate::tests::sample;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn samples() -> Value {
    serde_json::from_str(include_str!(
        "../../../../../ipc/mobile-reader-samples.json"
    ))
    .unwrap()
}

fn check<A: DeserializeOwned + Serialize, R: DeserializeOwned + Serialize>(command: &Value) {
    fn round_trip<T: DeserializeOwned + Serialize>(wire: &Value) {
        let typed: T = serde_json::from_value(wire.clone()).unwrap();
        let encoded = serde_json::to_string(&typed).unwrap();
        let decoded: T = serde_json::from_str(&encoded).unwrap();
        assert_eq!(serde_json::to_string(&decoded).unwrap(), encoded);
        assert_eq!(serde_json::to_value(typed).unwrap(), *wire);
    }
    for args in command["args"].as_array().unwrap() {
        round_trip::<A>(&args["request"]);
    }
    for result in command["result"].as_array().unwrap() {
        round_trip::<R>(result);
    }
}

#[test]
fn typescript_requests_and_results_round_trip() {
    let wire = samples();
    check::<Mount, ReaderId>(&wire["reader_mount"]);
    check::<Update, ReaderId>(&wire["reader_update"]);
    check::<Poll, Vec<ReaderEvent>>(&wire["reader_poll"]);
    check::<Unmount, ReaderUnload>(&wire["reader_unmount"]);
}

#[test]
fn both_platforms_rebuild_only_the_resolved_document_and_preserve_raw_query() {
    let wire = samples();
    for mapped in [true, false] {
        let session = Session::new(sample("basic-utf8.chm"), mapped, |_| vec![]).unwrap();
        for args in wire["reader_mount"]["args"].as_array().unwrap() {
            let mut request: Mount = serde_json::from_value(args["request"].clone()).unwrap();
            let page = &mut request.page;
            assert!(page.target(&session).is_err());
            page.locator.book = session.book.id.clone();
            let target = page.target(&session).unwrap();
            assert_eq!(target.query, page.query);
            let suffix = page
                .query
                .as_ref()
                .map_or(String::new(), |s| format!("?{s}"));
            assert_eq!(target.url, format!("{}index.htm{suffix}", session.base));
            assert_eq!(target.fragment, None);
            for path in [
                "/_chimera/bridge.js",
                "/missing.htm",
                "/INDEX.HTM",
                "//index.htm",
            ] {
                page.locator.path = path.into();
                assert!(page.target(&session).is_err());
            }
        }
    }
}

#[test]
fn query_is_required_and_not_a_fragment_or_a_url_override() {
    let mut mount = samples()["reader_mount"]["args"][0]["request"].clone();
    mount["page"].as_object_mut().unwrap().remove("query");
    assert!(serde_json::from_value::<Mount>(mount.clone()).is_err());
    for query in ["a#b", "a b", "a\nb", "a\\b"] {
        mount["page"]["query"] = json!(query);
        assert!(serde_json::from_value::<Mount>(mount.clone()).is_err());
    }
    mount["page"]["query"] = Value::Null;
    for field in ["url", "prefix", "script", "headers", "bytes", "bind"] {
        let mut invalid = mount.clone();
        invalid["page"][field] = json!("unexpected");
        assert!(serde_json::from_value::<Mount>(invalid).is_err());
    }
    let mut ready = samples()["reader_poll"]["result"][1][5].clone();
    ready["message"]["payload"]
        .as_object_mut()
        .unwrap()
        .remove("query");
    assert!(serde_json::from_value::<ReaderEvent>(ready).is_err());
}

#[test]
fn reload_requires_same_binding_same_doc_and_exact_successor() {
    let id = |bind: &str, doc: u32, load: u32| -> ReaderId {
        serde_json::from_value(json!({"bind":bind.repeat(43),"doc":doc,"load":load})).unwrap()
    };
    let current = id("a", 1, 3);
    assert!(id("a", 1, 4).follows_reload(&current));
    for stale in [
        id("a", 1, 2),
        id("a", 1, 3),
        id("a", 1, 5),
        id("a", 2, 4),
        id("b", 1, 4),
    ] {
        assert!(!stale.follows_reload(&current));
    }
    for value in [json!(0), json!(-1), json!(1.5), json!(2147483648_u32)] {
        assert!(serde_json::from_value::<Serial>(value).is_err());
    }
    assert!(serde_json::from_str::<Token>(r#""short""#).is_err());
}

#[test]
fn layout_and_content_cannot_be_confused_with_control_messages() {
    let wire = samples();
    let mut request = wire["reader_update"]["args"][0]["request"].clone();
    request["change"]["layout"]["rect"]["width"] = json!(0);
    assert!(serde_json::from_value::<Update>(request.clone()).is_err());
    request["change"] = json!({"kind":"confirm","url":"file:///example"});
    assert!(serde_json::from_value::<Update>(request).is_err());
    for kind in [
        "back", "save", "layout", "closed", "state", "theme", "load", "script",
    ] {
        let message = json!({"type":kind,"payload":{}});
        assert!(serde_json::from_value::<FromContent>(message.clone()).is_err());
        assert!(serde_json::from_value::<ToContent>(message).is_err());
    }
    let mut event = wire["reader_poll"]["result"][1][0].clone();
    event["current"] = wire["reader_mount"]["result"][0].clone();
    assert!(serde_json::from_value::<ReaderEvent>(event).is_err());
}

#[test]
fn capture_and_reveal_must_use_bookless_page_locators() {
    let wire = samples();
    let mut capture = wire["reader_unmount"]["result"][0].clone();
    capture["locator"]["book"] = json!("00".repeat(32));
    assert!(serde_json::from_value::<ReaderUnload>(capture.clone()).is_err());
    let mut update = wire["reader_update"]["args"][5]["request"].clone();
    update["change"]["message"]["payload"]["locator"] = capture["locator"].clone();
    assert!(serde_json::from_value::<Update>(update).is_err());
    assert!(serde_json::from_value::<ReaderUnload>(json!({"position":"captured"})).is_err());
    assert!(
        serde_json::from_value::<ReaderUnload>(
            json!({"position":"timeout","locator":{"path":"/a"}})
        )
        .is_err()
    );
}
