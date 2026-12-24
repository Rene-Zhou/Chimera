//! 平台替身只记录原生交接。握手、资源授权、确认与撤销均走真实 Runtime。
use super::*;
use crate::tests::sample;
use serde_json::{Value, json};
use std::task::Poll as Read;
use tauri::http::StatusCode;

struct Device {
    now: Instant,
    installed: Option<Source>,
    bind: Value,
    observed: Option<(Binding, String)>,
    controls: Vec<(Binding, Value)>,
    results: Vec<(u64, System)>,
    refuse: &'static str,
}

impl Port for Device {
    fn now(&self) -> Instant {
        self.now
    }
    fn document_url(&self, binding: Binding) -> Option<&str> {
        self.observed
            .as_ref()
            .filter(|(b, _)| *b == binding)
            .map(|(_, u)| u.as_str())
    }
    fn system(&mut self, generation: u64, result: System) {
        self.results.push((generation, result));
    }
    fn deliver(&mut self, binding: Binding, op: Control<'_>) -> ApiResult<()> {
        let value = json!(op);
        let reject = value["kind"] == self.refuse;
        self.controls.push((binding, value));
        match op {
            // init 拒收也可能已创建视图，仍要收到同一身份的销毁。
            Control::Init { source, text, .. } => {
                self.bind = serde_json::from_str::<Value>(&text).unwrap()["bind"].take();
                self.installed = Some(source);
            }
            Control::Rebind { source } if !reject => self.installed = Some(source),
            Control::Rebind { .. } => {}
            _ => assert!(
                self.installed
                    .as_ref()
                    .is_some_and(|s| s.binding == binding)
            ),
        }
        if reject { Err(UNAVAILABLE) } else { Ok(()) }
    }
}

type Host = Runtime<Native<Device>>;

fn fixture(platform: Platform) -> (Host, Arc<Session>) {
    let android = platform == Platform::Android;
    let sessions = Arc::new(Sessions::for_platform(
        if android { "android" } else { "ios" },
        android,
    ));
    let session = Session::new(sample("anchors.chm"), android, |_| platform.ancestors()).unwrap();
    sessions
        .registry
        .write()
        .unwrap()
        .sessions
        .register(0, None, &session)
        .unwrap();
    let device = Device {
        now: Instant::now(),
        installed: None,
        bind: Value::Null,
        observed: None,
        controls: vec![],
        results: vec![],
        refuse: "",
    };
    (
        Host::start(sessions, platform, Native::new(device)).unwrap(),
        session,
    )
}

fn mount(s: &Session) -> Mount {
    serde_json::from_value(json!({"session":s.token,"page":{
        "locator":{"book":s.book.id,"path":"/index.htm","fragment":"intro"},"query":"a=+%2B&b=%2523",
        "theme":{"requestId":1,"css":"body{}","remap":null},"background":"#ffffff","reveal":{"requestId":2,"highlight":true}
    }})).unwrap()
}

impl Host {
    fn source(&self) -> Source {
        self.adapter.port.installed.clone().unwrap()
    }
    fn binding(&self) -> Binding {
        self.source().binding
    }
    fn last(&self) -> &Value {
        &self.adapter.port.controls.last().unwrap().1
    }
    fn posted(&self) -> Value {
        serde_json::from_str(self.last()["text"].as_str().unwrap()).unwrap()
    }
    fn send(&mut self, binding: Binding, seq: u32, mut event: Value) {
        event["r"] = json!(1);
        event["bind"] = self.adapter.port.bind.clone();
        event["seq"] = json!(seq);
        self.receive(binding, &event.to_string());
    }
    fn attach(&mut self, s: &Session) -> ReaderId {
        let rx = self.mount(0, mount(s)).unwrap();
        assert_eq!(self.last()["offline"], crate::protocol::OFFLINE_SCRIPT);
        let init = self.posted();
        assert_eq!(
            init,
            json!({"kind":"init","r":1,"seq":1,"bind":init["bind"],"prefix":s.base})
        );
        assert!(rx.try_recv().is_err());
        self.send(self.binding(), 1, json!({"kind":"attached","bridge":1}));
        let id = rx.try_recv().unwrap().unwrap();
        assert_eq!(json!(id.bind), init["bind"]);
        id
    }
    fn change(&mut self, id: &ReaderId, seq: u32, change: Value) -> ApiResult<ReaderId> {
        self.update(
            0,
            serde_json::from_value(json!({"current":id,"seq":seq,"change":change})).unwrap(),
        )
    }
    fn layout(&mut self, id: &ReaderId, seq: u32, visible: bool) {
        let rect = json!({"x":0.0,"y":0.0,"width":390.0,"height":600.0});
        let l = json!({"viewport":rect,"rect":rect,"overlays":[],"visible":visible});
        self.change(id, seq, json!({"kind":"layout","layout":l}))
            .unwrap();
        assert_eq!(*self.last(), json!({"kind":"prepare","seq":seq,"layout":l}));
    }
    fn load(&mut self, s: &Session) -> ReaderId {
        let id = self.attach(s);
        let b = self.binding();
        self.layout(&id, 1, false);
        let url = format!("{}index.htm?a=+%2B&b=%2523", s.base);
        assert!(matches!(
            self.source().submit(1, "GET", &url, None),
            Err(StatusCode::FORBIDDEN)
        ));
        self.layout_ready(b, 1);
        assert_eq!(
            self.posted(),
            json!({"kind":"load","r":1,"seq":2,"bind":id.bind,"doc":1,
            "url":url,"theme":{"requestId":1,"css":"body{}","remap":null},"background":"#ffffff",
            "reveal":{"requestId":2,"highlight":true,"locator":{"path":"/index.htm","fragment":"intro"}}})
        );
        self.send(b, 2, json!({"kind":"state","doc":1,"phase":"loading"}));
        id
    }
    fn batch(&mut self, reply: Value) -> Value {
        let mut batch = Value::Null;
        self.poll(
            0,
            serde_json::from_value(json!({"reply":reply})).unwrap(),
            |b| {
                batch = json!(b);
                Ok(())
            },
        )
        .unwrap();
        batch
    }
    fn finish(mut self) {
        if let Some(active) = self.active.as_ref() {
            let b = active.binding;
            self.lost(b);
            self.destroyed(b);
        }
        self.shutdown().join().unwrap();
    }
}

#[test]
fn partial_init_and_failed_async_send_still_wait_for_real_removal() {
    for refused in [true, false] {
        let (mut h, s) = fixture(Platform::Ios);
        if refused {
            h.native_port().refuse = "init";
        }
        let rx = h.mount(0, mount(&s)).unwrap();
        let b = h.binding();
        if !refused {
            h.lost(b);
        }
        assert!(matches!(
            rx.try_recv(),
            Ok(Err(ApiError::ContentUnavailable))
        ));
        assert_eq!(h.last()["kind"], "destroy");
        assert!(matches!(h.mount(0, mount(&s)), Err(ApiError::Busy)));
        h.destroyed(b);
        h.native_port().refuse = "";
        h.attach(&s);
        h.destroyed(b);
        assert!(h.binding() != b);
        assert_eq!(h.batch(Value::Null), json!([]));
        h.finish();
    }
}

#[test]
fn rejected_document_or_load_rebind_destroys_only_the_previous_binding() {
    for reload in [true, false] {
        let (mut h, s) = fixture(Platform::Android);
        let id = h.load(&s);
        let old = h.source();
        h.native_port().refuse = "rebind";
        if reload {
            h.navigating(old.binding, &format!("{}index.htm?a=+%2B&b=%2523", s.base));
        } else {
            let mut page = json!(mount(&s).page);
            page["theme"]["requestId"] = json!(3);
            assert!(matches!(
                h.change(&id, 2, json!({"kind":"load","page":page})),
                Err(ApiError::ContentUnavailable)
            ));
        }
        let actions = &h.native_port().controls;
        let (proposed, op) = &actions[actions.len() - 3];
        assert_eq!(op["kind"], "rebind");
        let proposed = *proposed;
        assert!(proposed != old.binding);
        assert_eq!(h.last()["kind"], "destroy");
        assert!(h.binding() == old.binding);
        assert!(
            old.submit(1, "GET", &format!("{}index.htm", s.base), None)
                .is_err()
        );
        h.destroyed(proposed);
        assert!(matches!(h.mount(0, mount(&s)), Err(ApiError::Busy)));
        h.destroyed(old.binding);
        assert_eq!(
            h.batch(Value::Null),
            json!([{"kind":"closed","current":id}])
        );
        h.finish();
    }
}

fn ready(load: u32) -> Value {
    json!({"kind":"content","doc":1,"load":load,"message":{"type":"ready","payload":{
        "path":"/index.htm","query":"a=+%2B&b=%2523","title":"导言","headings":[]
    }}})
}

fn ack(load: u32, theme: u32) -> Value {
    json!({"kind":"content","doc":1,"load":load,"message":{"type":"themeApplied","payload":{"requestId":theme,"large":false}}})
}

#[test]
fn both_loaders_read_chunks_and_capture_only_after_a_real_hidden_layout() {
    for platform in [Platform::Ios, Platform::Android] {
        let (mut h, s) = fixture(platform);
        let id = h.load(&s);
        let source = h.source();
        let b = source.binding;
        let url = h.last()["url"].as_str().unwrap().to_owned();
        assert_eq!(url, format!("{}index.htm?a=+%2B&b=%2523", s.base));
        let (head, html) = source.submit(1, "GET", &url, None).unwrap();
        head.wait_ready(5 * SECOND).unwrap();
        assert_eq!(html.claim_head().unwrap().status(), StatusCode::OK);
        assert_eq!(html.read_chunk(&mut [0; 32]), Some(Read::Ready(32)));
        h.native_port().observed = Some((b, url));
        let image = format!("{}tall.png", s.base);
        let (pending, stream) = source
            .submit(2, "GET", &image, Some("bytes=7-789"))
            .unwrap();
        pending.wait_ready(5 * SECOND).unwrap();
        let response = stream.claim_head().unwrap();
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers()["content-range"], "bytes 7-789/2427");
        let mut bytes = vec![];
        let mut buf = [0; 193];
        let mut count = 0;
        loop {
            match stream.read_chunk(&mut buf).unwrap() {
                Read::Pending => pending.wait_ready(5 * SECOND).unwrap(),
                Read::Ready(0) => break,
                Read::Ready(n) => {
                    count += 1;
                    bytes.extend_from_slice(&buf[..n]);
                }
            }
        }
        assert_eq!(count, 5);
        assert_eq!(
            bytes,
            &include_bytes!("../../../../../../../fixtures/chm-src/anchors/tall.png")[7..790]
        );
        drop(stream);
        let (pending, cancel) = source.submit(3, "GET", &image, None).unwrap();
        cancel.cancel();
        cancel.cancel();
        assert!(cancel.claim_head().is_none());
        drop(pending);

        h.send(b, 3, ready(1));
        h.send(
            b,
            4,
            json!({"kind":"state","doc":1,"load":1,"phase":"ready","match":true}),
        );
        h.send(b, 5, ack(1, 1));
        h.send(b,6,json!({"kind":"content","doc":1,"load":1,"message":{"type":"revealResult","payload":{"requestId":2,"found":true,"resolvedBy":"fragment"}}}));
        h.send(b,7,json!({"kind":"state","doc":1,"load":1,"phase":"shown","via":"target","reveal":"found"}));
        h.layout(&id, 2, true);
        h.focus(0, false).unwrap();
        h.layout_ready(b, 2);
        assert_eq!(h.last()["kind"], "hide");
        h.focus(0, true).unwrap();
        h.layout(&id, 3, true);
        h.layout_ready(b, 3);
        assert_eq!(h.last()["kind"], "apply");
        let batch = h.batch(Value::Null);
        assert_eq!(
            batch.as_array().unwrap().last().unwrap(),
            &json!({"kind":"layout","current":id,"seq":3,"visible":true})
        );

        let message = json!({"type":"requestPosition","payload":{}});
        h.change(&id, 4, json!({"kind":"content","message":message}))
            .unwrap();
        assert_eq!(
            h.posted(),
            json!({"r":1,"bind":id.bind,"kind":"content","seq":3,"doc":1,"load":1,"message":message})
        );
        let rx = h
            .unmount(
                0,
                Unmount {
                    current: id.clone(),
                    capture: true,
                },
            )
            .unwrap();
        assert_eq!(
            h.posted(),
            json!({"r":1,"bind":id.bind,"kind":"unload","seq":4,"doc":1,"capture":true})
        );
        assert!(html.read_chunk(&mut buf).is_none());
        let locator = json!({"path":"/index.htm","progress":0.25});
        h.send(b,8,json!({"kind":"content","doc":1,"load":1,"message":{"type":"position","payload":{"locator":locator}}}));
        h.send(
            b,
            9,
            json!({"kind":"state","doc":1,"load":1,"phase":"unloaded","position":"captured"}),
        );
        assert_eq!(h.last()["kind"], "destroy");
        assert!(rx.try_recv().is_err());
        h.destroyed(b);
        assert_eq!(
            json!(rx.try_recv().unwrap().unwrap()),
            json!({"position":"captured","locator":locator})
        );
        h.shutdown().join().unwrap();
        // 原生尚持旧流、等待端和来源，也不能延长资源服务寿命。
        assert!(source.resources.upgrade().is_none());
        assert!(html.read_chunk(&mut buf).is_none());
        assert!(source.submit(4, "GET", &image, None).is_err());
    }
}

#[test]
fn reload_changes_resources_once_and_ignores_late_callbacks() {
    for early in [true, false] {
        let (mut h, s) = fixture(Platform::Android);
        let id = h.load(&s);
        let url = h.last()["url"].as_str().unwrap().to_owned();
        let old = h.source();
        let (pending, stream) = old.submit(1, "GET", &url, None).unwrap();
        pending.wait_ready(5 * SECOND).unwrap();
        h.layout(&id, 2, false);
        if early {
            h.navigating(old.binding, &url);
            assert!(h.binding() != old.binding);
            assert_eq!(h.batch(Value::Null), json!([]));
            assert!(h.active.as_ref().unwrap().id == id);
        }
        h.send(
            h.binding(),
            3,
            json!({"kind":"state","doc":1,"phase":"loading","load":2}),
        );
        let b = h.binding();
        assert!(b != old.binding);
        assert_eq!(stream.claim_head().unwrap().status(), StatusCode::FORBIDDEN);
        assert!(old.submit(2, "GET", &url, None).is_err());
        let new = h.source().submit(1, "GET", &url, None).unwrap();
        new.0.wait_ready(5 * SECOND).unwrap();
        assert_eq!(new.1.claim_head().unwrap().status(), StatusCode::OK);
        h.native_port().observed = Some((b, url));
        h.layout_ready(old.binding, 2);
        h.lost(old.binding);
        h.send(old.binding, 4, ready(1));
        h.receive(old.binding, &"x".repeat(65537));
        h.send(b, 5, ready(2));
        h.send(
            b,
            6,
            json!({"kind":"state","doc":1,"load":2,"phase":"ready","match":false}),
        );
        let batch = h.batch(Value::Null);
        assert_eq!(batch[0]["seq"], 3);
        assert_eq!(batch[1]["seq"], 5);
        let current: ReaderId = serde_json::from_value(batch[0]["current"].clone()).unwrap();
        assert!(current.follows_reload(&id));
        h.change(&current, 3, json!({"kind":"confirm"})).unwrap();
        assert_eq!(
            h.posted(),
            json!({"r":1,"bind":id.bind,"seq":3,"kind":"confirm","doc":1,"load":2})
        );
        let theme = json!({"requestId":3,"css":"p{}","remap":null});
        h.change(
            &current,
            4,
            json!({"kind":"theme","background":"#ffffff","theme":theme}),
        )
        .unwrap();
        assert_eq!(
            h.posted(),
            json!({"r":1,"bind":id.bind,"seq":4,"kind":"theme","doc":1,"theme":theme,"background":"#ffffff"})
        );
        h.send(b, 7, ack(2, 3));
        h.send(b,8,json!({"kind":"state","phase":"shown","doc":1,"load":2,"via":"confirm","reveal":"none"}));
        assert_eq!(h.batch(Value::Null)[1]["state"]["phase"], "shown");
        assert_eq!(
            h.native_port()
                .controls
                .iter()
                .filter(|(_, v)| v["kind"] == "rebind")
                .count(),
            1
        );
        let rx = h
            .unmount(
                0,
                Unmount {
                    current,
                    capture: true,
                },
            )
            .unwrap();
        h.send(
            b,
            9,
            json!({"kind":"state","doc":1,"phase":"loading","load":3}),
        );
        h.send(
            b,
            10,
            json!({"kind":"state","doc":1,"phase":"unloaded","position":"none","load":2}),
        );
        assert_eq!(h.last()["kind"], "post");
        h.send(
            b,
            11,
            json!({"kind":"state","doc":1,"phase":"unloaded","position":"captured","load":3}),
        );
        assert_eq!(h.last()["kind"], "destroy");
        h.destroyed(b);
        assert!(matches!(rx.try_recv(), Ok(Ok(ReaderUnload::Aborted {}))));
        h.finish();
    }
}

// 同一份长标题列表可以卡在原始信封上限，也可以卡在投影后的单条批次上限。
fn long_ready(bind: &Token, bytes: usize) -> String {
    let mut event = ready(1);
    event["r"] = json!(1);
    event["seq"] = json!(3);
    event["bind"] = json!(bind);
    event["message"]["payload"]["title"] = json!("");
    let heading = json!({"level":2,"text":"目录".repeat(120),"locator":{"path":"/index.htm","css":"body>h2"}});
    let count = (bytes - event.to_string().len() + 1) / (heading.to_string().len() + 1);
    event["message"]["payload"]["headings"] = json!(vec![heading; count]);
    let fill = bytes - event.to_string().len();
    event["message"]["payload"]["title"] =
        json!(format!("{}{}", "章".repeat(fill / 3), "x".repeat(fill % 3)));
    let text = event.to_string();
    assert_eq!(text.len(), bytes);
    text
}

fn delayed_ready(reload: bool, current_handler: bool) {
    let (mut h, s) = fixture(Platform::Ios);
    let id = h.load(&s);
    let old = h.binding();
    let next = if reload {
        h.navigating(old, &format!("{}index.htm?a=+%2B&b=%2523", s.base));
        json!({"kind":"state","doc":1,"load":2,"phase":"loading"})
    } else {
        let mut page = json!(mount(&s).page);
        page["theme"]["requestId"] = json!(3);
        let next = h
            .change(&id, 2, json!({"kind":"load","page":page}))
            .unwrap();
        h.layout(&next, 3, false);
        h.layout_ready(h.binding(), 3);
        json!({"kind":"state","doc":2,"phase":"loading"})
    };
    let current = h.binding();
    assert!(current != old);
    h.batch(Value::Null);
    let large = long_ready(&id.bind, 320_000);
    if !reload && !current_handler {
        // 对 doc 2 来说两者都已过期，但捕获 load 1 的回调不能替 load 2 占序号。
        h.receive(old, &large.replace("\"load\":1", "\"load\":2"));
        assert_eq!(h.active.as_ref().unwrap().parent_seq, 2);
    }
    let callback = if current_handler { current } else { old };
    h.receive(callback, &large);
    h.receive(callback, &large);
    assert_eq!(h.active.as_ref().unwrap().parent_seq, 3);
    h.send(
        callback,
        4,
        json!({"kind":"state","doc":1,"load":1,"phase":"ready","match":true}),
    );
    assert_eq!(h.batch(Value::Null), json!([]));
    h.send(current, 5, next);
    let batch = h.batch(Value::Null);
    assert_eq!(batch[0]["seq"], 5);
    assert_eq!(batch[0]["state"]["phase"], "loading");
    assert_eq!(batch.as_array().unwrap().len(), 1);
    h.finish();
}

#[test]
fn oversized_old_content_consumes_only_its_own_sequence() {
    for reload in [false, true] {
        delayed_ready(reload, false);
    }
}

#[test]
fn current_ios_handler_accepts_delayed_document_header() {
    delayed_ready(false, true);
}

#[test]
fn current_ios_handler_accepts_delayed_load_header_before_loading() {
    delayed_ready(true, true);
}

#[test]
fn stale_callback_must_match_its_generation_document_and_load() {
    let (mut h, s) = fixture(Platform::Ios);
    let id = h.load(&s);
    let old = h.binding();
    h.navigating(old, &format!("{}index.htm?a=+%2B&b=%2523", s.base));
    let current = h.binding();
    let large = long_ready(&id.bind, 320_000);
    let different_generation = Binding {
        generation: old.generation + 1,
        ..old
    };
    let different_instance = Binding {
        instance: old.instance + 1,
        ..current
    };
    for callback in [different_generation, different_instance] {
        h.receive(callback, &large);
        h.send(callback, 3, ready(1));
        assert_eq!(h.active.as_ref().unwrap().parent_seq, 2);
    }
    h.receive(old, &large.replace("\"load\":1", "\"load\":2"));
    h.send(old, 3, ready(2));
    h.send(old, 3, json!({"kind":"state","doc":2,"phase":"loading"}));
    assert_eq!(h.active.as_ref().unwrap().parent_seq, 2);
    h.receive(current, &large);
    assert_eq!(h.active.as_ref().unwrap().parent_seq, 3);
    h.finish();
}

#[test]
fn current_ios_handler_cannot_bridge_a_gap_or_excuse_oversized_current_content() {
    for case in [
        "gap",
        "wrong bind",
        "current",
        "future",
        "duplicate field",
        "unknown type",
        "platform limit",
    ] {
        let (mut h, s) = fixture(Platform::Ios);
        let id = h.load(&s);
        h.navigating(h.binding(), &format!("{}index.htm?a=+%2B&b=%2523", s.base));
        let current = h.binding();
        let large = long_ready(&id.bind, 320_000);
        let input = match case {
            "gap" => large.replace("\"seq\":3", "\"seq\":4"),
            "wrong bind" => large.replace(&id.bind.0, &"x".repeat(43)),
            "current" => large.replace("\"load\":1", "\"load\":2"),
            "future" => large.replace("\"doc\":1", "\"doc\":2"),
            "duplicate field" => large.replace("\"doc\":1", "\"doc\":1,\"doc\":1"),
            "unknown type" => large.replace("\"ready\"", "\"unknown\""),
            _ => large + &" ".repeat(4 << 20),
        };
        h.receive(current, &input);
        assert_eq!(h.active.as_ref().unwrap().parent_seq, 2, "{case}");
        if case == "gap" {
            h.send(
                current,
                5,
                json!({"kind":"state","doc":1,"load":2,"phase":"loading"}),
            );
        }
        assert_eq!(h.last()["kind"], "destroy", "{case}");
        h.finish();
    }
}

#[test]
fn oversized_old_content_cannot_fill_a_real_gap() {
    let (mut h, s) = fixture(Platform::Ios);
    let id = h.load(&s);
    let old = h.binding();
    h.navigating(old, &format!("{}index.htm?a=+%2B&b=%2523", s.base));
    let large = long_ready(&id.bind, 320_000);
    assert!(
        wire::oversized_stale_seq(Platform::Android, &large, old, h.binding(), &id.bind).is_none()
    );
    for invalid in [
        large.replace("\"ready\"", "\"unknown\""),
        large.replace("\"content\"", "\"state\""),
        large.replace("\"r\":1", "\"r\":2"),
        large.replace(&id.bind.0, &"x".repeat(43)),
        large.replace("\"doc\":1", "\"doc\":2"),
        large.replace("\"load\":1", "\"load\":2"),
        large.replace("\"seq\":3", "\"seq\":4"),
        large.replace("\"seq\":3", "\"seq\":3,\"seq\":3"),
    ] {
        h.receive(old, &invalid);
        assert_eq!(h.active.as_ref().unwrap().parent_seq, 2);
    }
    h.send(
        h.binding(),
        4,
        json!({"kind":"state","doc":1,"load":2,"phase":"loading"}),
    );
    assert_eq!(h.last()["kind"], "destroy");
    h.finish();
}

#[test]
fn multibyte_envelope_and_poll_have_separate_limits_and_preserve_window_events() {
    const MAX: usize = 256 << 10;
    let (mut h, s) = fixture(Platform::Ios);
    let id = h.load(&s);
    let b = h.binding();
    h.native_port().observed = Some((b, h.last()["url"].as_str().unwrap().into()));
    h.batch(Value::Null);
    let exact = long_ready(&id.bind, MAX);
    assert!(wire::decode(Platform::Ios, &exact).is_some());
    let over = long_ready(&id.bind, MAX + 1);
    assert!(over.encode_utf16().count() < MAX);
    assert!(wire::decode(Platform::Ios, &over).is_none());
    let (
        _,
        _,
        wire::Up::Parent {
            event: Parent::Content(message),
            ..
        },
    ) = wire::decode(Platform::Ios, &exact).unwrap()
    else {
        panic!()
    };
    let projected = json!([{"kind":"content","current":id,"seq":3,"message":message}]);
    let overhead = projected.to_string().len() - MAX;
    assert!(overhead > 0);
    h.receive(b, &long_ready(&id.bind, MAX - overhead));
    let batch = h.batch(Value::Null);
    assert_eq!(batch.to_string().len(), MAX);
    assert!(
        batch[0]["message"]["payload"]["headings"]
            .as_array()
            .unwrap()
            .len()
            > 300
    );
    h.lost(b);
    h.destroyed(b);
    h.batch(Value::Null);
    // 原始信封合格，投影超预算一字节，整条拒收。窗口的系统操作仍在等待。
    let id = h.load(&s);
    let current = h.binding();
    let observed = h.last()["url"].as_str().unwrap().to_owned();
    h.native_port().observed = Some((current, observed));
    h.receive(b, &over);
    assert!(h.active.as_ref().unwrap().id == id);
    h.back(0, SECOND).unwrap();
    h.save(0, SECOND).unwrap();
    h.receive(current, &long_ready(&id.bind, MAX - overhead + 1));
    assert_eq!(h.last()["kind"], "destroy");
    h.destroyed(current);
    let batch = h.batch(Value::Null);
    assert_eq!(batch[0]["kind"], "back");
    assert_eq!(batch[1]["kind"], "save");
    assert_eq!(batch[2]["kind"], "closed");
    assert_eq!(batch.as_array().unwrap().len(), 3);
    let id = h.load(&s);
    h.receive(h.binding(), &long_ready(&id.bind, MAX + 1));
    assert_eq!(h.last()["kind"], "destroy");
    h.finish();
}

#[test]
fn no_view_tick_honours_shorter_deadlines_and_late_reply_does_not_pop_again() {
    let (mut h, _) = fixture(Platform::Ios);
    h.batch(Value::Null);
    h.back(0, Duration::from_millis(25)).unwrap();
    h.save(0, SECOND * 5).unwrap();
    let batch = h.batch(Value::Null);
    h.native_port().now += Duration::from_millis(24);
    h.tick();
    assert!(h.native_port().results.is_empty());
    h.native_port().now += Duration::from_millis(1);
    h.tick();
    h.batch(json!({"kind":"back","id":batch[0]["id"],"handled":false}));
    assert_eq!(h.native_port().results, [(0, System::Disconnected)]);
    h.native_port().now += Duration::from_millis(975);
    h.tick();
    h.batch(json!({"kind":"save","id":batch[1]["id"],"saved":true}));
    assert_eq!(
        h.native_port().results,
        [(0, System::Disconnected), (0, System::Saved(false))]
    );
    h.finish();
}

#[test]
fn missing_evidence_wrong_bind_and_downstream_exhaustion_close_the_view() {
    for case in ["missing document", "wrong bind", "gap", "counter", "size"] {
        let (mut h, s) = fixture(Platform::Android);
        let id = h.load(&s);
        let b = h.binding();
        match case {
            "missing document" => h.send(b, 3, ready(1)),
            "wrong bind" => {
                let wrong = json!({"r":1,"kind":"state","bind":"x".repeat(43),
                    "doc":1,"seq":3,"phase":"loading","load":2});
                h.receive(b, &wrong.to_string());
            }
            "gap" => h.send(
                b,
                4,
                json!({"kind":"state","doc":1,"phase":"loading","load":2}),
            ),
            _ => {
                if case == "counter" {
                    h.adapter.sent = i32::MAX as u32 - 1;
                }
                let css = if case == "size" {
                    "\0".repeat(512 << 10)
                } else {
                    String::new()
                };
                let theme = json!({"requestId":2,"css":css,"remap":null});
                let change = json!({"kind":"theme","theme":theme,"background":"#ffffff"});
                assert!(matches!(
                    h.change(&id, 2, change),
                    Err(ApiError::ContentUnavailable)
                ));
            }
        }
        assert_eq!(h.last()["kind"], "destroy", "{case}");
        h.finish();
    }
}

#[test]
fn preflight_requires_verified_attachment_removal_and_the_original_generation() {
    for platform in [Platform::Android, Platform::Ios] {
        for (valid, reload) in [(true, false), (false, false), (true, true)] {
            let (mut host, session) = fixture(platform);
            host.sessions.close(&session.token).unwrap();
            let dispatch = dispatch::Dispatch::new(host.sessions.clone()).unwrap();
            host.preflight(0, dispatch.clone(), |_| Err(UNAVAILABLE))
                .unwrap();
            let binding = host.binding();
            assert_eq!(binding.instance, 0);
            assert!(matches!(
                host.sessions.open_permit(),
                Err(ApiError::ContentUnavailable)
            ));
            assert!(matches!(
                host.source().submit(1, "GET", &session.base, None),
                Err(StatusCode::FORBIDDEN)
            ));
            let bind = if valid {
                host.posted()["bind"].clone()
            } else {
                json!(random_token().unwrap())
            };
            let attached = json!({"r":1,"bind":bind,"kind":"attached","seq":1,"bridge":1});
            host.checked(binding, Some(&attached.to_string())).unwrap();
            assert_eq!(host.last()["kind"], "destroy");
            assert!(host.sessions.open_permit().is_err());
            if reload {
                host.sessions.clear();
            }
            let accepted = valid && !reload;
            assert_eq!(host.checked_removal(binding).is_ok(), accepted);
            assert_eq!(host.sessions.open_permit().is_ok(), accepted);
            assert!(!host.sessions.allows_navigation(&session.base));
            host.sessions.clear();
            host.shutdown().join().unwrap();
        }
    }
}
