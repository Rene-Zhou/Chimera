use super::*;
use crate::book::Book;
use crate::tests::sample;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::task::Poll as Read;
use tauri::http::{Request, StatusCode};

mod lifecycle;
// 在桌面测试中复用 iOS 实际的安装提交和回滚逻辑，不链接 UIKit。
#[cfg(not(target_os = "ios"))]
#[path = "native/ios/flow.rs"]
mod ios_flow;

struct Native {
    accepted: Option<Binding>,
    destroy_attempts: usize,
    now: Instant,
    actions: Vec<Value>,
    url: String,
    resources: Weak<Resources>,
    system: Vec<System>,
    reject: Option<&'static str>,
}

impl Adapter for Native {
    fn now(&self) -> Instant {
        self.now
    }
    fn document_url(&self, _: Binding) -> Option<&str> {
        Some(&self.url)
    }
    fn system(&mut self, _: u64, result: System) {
        self.system.push(result);
    }

    fn dispatch(&mut self, binding: Binding, id: &ReaderId, action: Action<'_>) -> ApiResult<()> {
        let installs = matches!(action, Action::Init { .. } | Action::Rebind);
        if !installs && self.accepted != Some(binding) {
            return Err(UNAVAILABLE);
        }
        let value = match action {
            Action::Init { prefix, resources } => {
                self.resources = resources;
                json!({"kind":"init", "prefix":prefix})
            }
            Action::Rebind => json!({"kind":"rebind"}),
            Action::Hide => json!({"kind":"hide"}),
            Action::Destroy => {
                self.destroy_attempts += 1;
                json!({"kind":"destroy"})
            }
            Action::Prepare { seq, layout } => json!({"kind":"prepare","seq":seq,"layout":layout}),
            Action::Apply { seq, layout } => json!({"kind":"apply","seq":seq,"layout":layout}),
            Action::Post(post) => {
                let value = json!(post);
                if let Some(url) = value["url"].as_str() {
                    self.url = url.into();
                }
                value
            }
        };
        if self.reject.is_some_and(|kind| value["kind"] == kind) {
            return Err(UNAVAILABLE);
        }
        if installs {
            self.accepted = Some(binding);
        }
        self.actions.push(json!({"id":id,"action":value}));
        Ok(())
    }
}

type Host = Runtime<Native>;
fn wire<T: DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).unwrap()
}
fn test_adapter() -> Native {
    Native {
        accepted: None,
        destroy_attempts: 0,
        now: Instant::now(),
        actions: vec![],
        url: String::new(),
        resources: Weak::new(),
        system: vec![],
        reject: None,
    }
}
fn fixture(platform: Platform) -> (Host, Arc<Session>) {
    let sessions = Arc::new(match platform {
        Platform::Ios => Sessions::for_platform("ios", false),
        Platform::Android => Sessions::for_platform("android", true),
    });
    let host = Host::start(sessions, platform, test_adapter()).unwrap();
    let session = register(&host, "basic-utf8.chm");
    (host, session)
}

// 只在测试中直接登记 A 层 Session，使用与真实打开和派生相同的注册表。
fn register(host: &Host, file: &str) -> Arc<Session> {
    register_book(host, sample(file))
}

fn register_book(host: &Host, book: Arc<Book>) -> Arc<Session> {
    let platform = host.reader.platform;
    let session = Session::new(book, platform == Platform::Android, |_| {
        platform.ancestors()
    })
    .unwrap();
    let generation = host.sessions.generation().unwrap();
    host.sessions
        .registry
        .write()
        .unwrap()
        .sessions
        .register(generation, None, &session)
        .unwrap();
    session
}

fn page(session: &Session, theme: u32) -> Value {
    json!({"locator":{"book":session.book.id,"path":"/index.htm"},"query":"",
        "theme":{"requestId":theme,"css":"body{}","remap":null},"background":"#ffffff","reveal":null})
}
fn mount(session: &Session) -> Mount {
    wire(json!({"session":session.token,"page":page(session,1)}))
}
fn layout(visible: bool) -> Value {
    json!({"kind":"layout","layout":{"viewport":{"x":0,"y":2,"width":480,"height":800},
        "rect":{"x":0,"y":-12,"width":480,"height":870},
        "overlays":[{"x":0,"y":630,"width":480,"height":172}],"visible":visible}})
}
fn position() -> Value {
    json!({"type":"position","payload":{"locator":{"path":"/index.htm","progress":0.2}}})
}
fn ready(query: Value) -> Value {
    json!({"type":"ready","payload":{"path":"/index.htm","query":query,"title":"test","headings":[]}})
}
fn ack(n: u32) -> Value {
    json!({"type":"themeApplied","payload":{"requestId":n,"large":false}})
}

impl Host {
    fn count(&self, kind: &str) -> usize {
        self.adapter
            .actions
            .iter()
            .filter(|a| a["action"]["kind"] == kind)
            .count()
    }
    fn binding(&self) -> Binding {
        self.active.as_ref().unwrap().binding
    }
    fn id(&self) -> ReaderId {
        self.active.as_ref().unwrap().id.clone()
    }
    fn attach(&mut self, request: Mount) -> ReaderId {
        let rx = self.mount(0, request).unwrap();
        assert!(rx.try_recv().is_err());
        self.attached(self.binding(), 1, 1);
        let id = rx.try_recv().unwrap().unwrap();
        assert!(id == self.id());
        id
    }
    fn change(&mut self, n: u32, change: Value) -> ApiResult<ReaderId> {
        self.update(
            0,
            wire(json!({"current":self.id(),"seq":n,"change":change})),
        )
    }
    fn load(&mut self, n: u32) {
        self.change(n, layout(false)).unwrap();
        self.layout_ready(self.binding(), n);
    }
    fn upstream(&mut self, load: Option<u32>, event: Parent) {
        let v = self.active.as_ref().unwrap();
        self.parent(v.binding, v.parent_seq + 1, v.id.doc.0, load, event);
    }
    fn content(&mut self, message: Value) {
        self.upstream(Some(self.id().load.0), Parent::Content(wire(message)))
    }
    fn state(&mut self, state: Value) {
        self.upstream(Some(self.id().load.0), Parent::State(wire(state)))
    }
    fn loading(&mut self, load: Option<u32>) {
        self.upstream(load, Parent::State(ReaderState::Loading {}));
    }
    fn visible(&mut self, session: &Session) {
        self.attach(mount(session));
        self.load(1);
        self.loading(None);
        self.content(ready(json!("")));
        self.state(json!({"phase":"ready","match":true}));
        self.content(ack(1));
        self.state(json!({"phase":"shown","via":"target","reveal":"none"}));
        self.change(2, layout(true)).unwrap();
        self.layout_ready(self.binding(), 2);
    }
    fn batch(&mut self, generation: u64, reply: Value) -> Value {
        let mut out = Value::Null;
        self.poll(generation, wire(json!({"reply":reply})), |batch| {
            assert!(batch.len() <= 32 && serde_json::to_vec(&batch).unwrap().len() <= 256 * 1024);
            out = json!(batch);
            Ok(())
        })
        .unwrap();
        out
    }
    fn drain(&mut self) -> Value {
        self.batch(0, Value::Null)
    }
    fn begin(&mut self, capture: bool) -> mpsc::Receiver<ApiResult<ReaderUnload>> {
        self.unmount(
            0,
            Unmount {
                current: self.id(),
                capture,
            },
        )
        .unwrap()
    }
    fn finish(&mut self, rx: mpsc::Receiver<ApiResult<ReaderUnload>>) -> Value {
        assert!(rx.try_recv().is_err());
        self.destroyed(self.binding());
        json!(rx.try_recv().unwrap().unwrap())
    }
    fn advance(&mut self, ms: u64) {
        self.adapter.now += Duration::from_millis(ms);
        self.tick();
    }
    fn stop(mut self) {
        if let Some(v) = &self.active {
            let b = v.binding;
            self.lost(b);
            self.destroyed(b);
        }
        self.shutdown().join().unwrap();
    }
}

fn wait_for_trim(condition: impl Fn() -> bool) {
    let deadline = Instant::now() + 5 * SECOND;
    while !condition() {
        assert!(Instant::now() < deadline, "等待后台缓存清理超时");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn android_activity_shutdown_releases_active_reader_before_window_reset() {
    let (mut old, session) = fixture(Platform::Android);
    old.visible(&session);
    let pending = old
        .reader
        .submit(old.binding(), 1, "GET", &old.adapter.url, None)
        .unwrap();
    pending.wait_ready(5 * SECOND).unwrap();
    let resources = old.adapter.resources.clone();
    let sessions = old.sessions.clone();
    // Activity 已移除视图，不能再依赖下一帧 clock 或 destroyed 回执。
    old.shutdown().join().unwrap();
    assert!(resources.upgrade().is_none());
    assert_eq!(sessions.generation(), Ok(0));
    let mut next = Host::start(sessions, Platform::Android, test_adapter()).unwrap();
    next.visible(&session);
    assert_eq!(
        next.reader.claim_head(pending.ticket).unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert!(
        next.reader
            .read_chunk(pending.ticket, &mut [0; 16])
            .is_none()
    );
    let fresh = next
        .reader
        .submit(next.binding(), 1, "GET", &next.adapter.url, None)
        .unwrap();
    fresh.wait_ready(5 * SECOND).unwrap();
    assert_eq!(next.reader.claim_head(fresh.ticket).unwrap().status(), 200);
    next.reader.release(fresh.ticket);
    next.stop();
}

#[test]
fn memory_pressure_does_not_wait_for_busy_cache_and_coalesces_follow_up() {
    for platform in [Platform::Ios, Platform::Android] {
        let (mut h, s) = fixture(platform);
        let id = h.attach(mount(&s));
        h.load(1);
        h.save(0, SECOND).unwrap();
        let body = s.content("/index.htm", None, None).body;
        let late = std::thread::scope(|scope| {
            let (locked, ready) = mpsc::channel();
            let (release, resume) = mpsc::channel();
            let session = &s;
            let reader = scope.spawn(move || {
                let pages = session.pages.lock().unwrap();
                assert_eq!(pages.len(), 1);
                locked.send(()).unwrap();
                // 退化成同步清理时也能释放锁，让用例失败而非挂起。
                resume.recv_timeout(5 * SECOND)
            });
            ready.recv_timeout(SECOND).unwrap();
            let before = Arc::strong_count(&s);
            let start = Instant::now();
            h.trim_memory(0).unwrap();
            assert!(start.elapsed() < SECOND, "视图线程等待了缓存锁");
            // 第一轮已克隆注册表快照，但仍在等这本书的缓存锁。
            wait_for_trim(|| Arc::strong_count(&s) == before + 1);
            let late = register(&h, "anchors.chm");
            assert_eq!(late.content("/index.htm", None, None).status, 200);
            for _ in 0..64 {
                h.trim_memory(0).unwrap();
            }
            assert_eq!(Arc::strong_count(&s), before + 1);
            let events = h.drain();
            assert_eq!(events[0]["kind"], "save");
            assert_eq!(
                events[1],
                json!({"kind":"layout","current":id,"seq":1,"visible":false})
            );
            assert!(
                h.batch(0, json!({"kind":"save","id":events[0]["id"],"saved":true}))
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(late.pages.lock().unwrap().len(), 1);
            release.send(()).unwrap();
            reader.join().unwrap().expect("视图线程等待了缓存锁");
            late
        });
        wait_for_trim(|| !h.window.trimming());
        assert!(s.pages.lock().unwrap().is_empty());
        assert!(late.pages.lock().unwrap().is_empty());
        assert_eq!(s.content("/index.htm", None, None).body, body);
        assert_eq!(late.content("/index.htm", None, None).status, 200);
        h.stop();
    }
}

#[test]
fn memory_pressure_evicts_session_pages_and_lzx_blocks() {
    use chimera_chm::{FileSource, RandomAccess, Section};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountedSource {
        file: FileSource,
        reads: AtomicUsize,
    }

    impl RandomAccess for CountedSource {
        fn len(&self) -> u64 {
            self.file.len()
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            self.file.read_at(offset, buf)
        }
    }

    for platform in [Platform::Ios, Platform::Android] {
        let (mut h, active) = fixture(platform);
        h.attach(mount(&active));
        let path = &active.book.file;
        let source = Arc::new(CountedSource {
            file: FileSource::open(path).unwrap(),
            reads: AtomicUsize::new(0),
        });
        let book =
            Book::from_source(path.clone(), path.metadata().unwrap(), source.clone()).unwrap();
        let idle = register_book(&h, Arc::new(book));
        let pages = [&active, &idle].map(|session| {
            let page = session.content("/index.htm", None, None);
            assert_eq!(page.status, 200);
            assert_eq!(session.pages.lock().unwrap().len(), 1);
            (session, page.body)
        });

        // 绕过 HTML 缓存，直接观察同一压缩条目在清理前后的底层读取。
        let container = idle.book.chm.container();
        let entry = container.entry("/index.htm").unwrap();
        assert_eq!(entry.section, Section::Compressed);
        let raw = container.read(entry).unwrap();
        let reads = source.reads.load(Ordering::Relaxed);
        assert_eq!(h.trim_memory(1), Err(ApiError::SessionClosed));
        assert_eq!(container.read(entry).unwrap(), raw);
        assert_eq!(source.reads.load(Ordering::Relaxed), reads);
        assert_eq!(idle.pages.lock().unwrap().len(), 1);

        h.trim_memory(0).unwrap();
        wait_for_trim(|| !h.window.trimming());
        assert_eq!(container.read(entry).unwrap(), raw);
        assert!(source.reads.load(Ordering::Relaxed) > reads);
        for (session, body) in pages {
            assert!(session.pages.lock().unwrap().is_empty());
            assert_eq!(session.content("/index.htm", None, None).body, body);
            assert_eq!(session.pages.lock().unwrap().len(), 1);
        }
        h.stop();
    }
}

#[test]
fn memory_pressure_preserves_active_work_and_pending_window_events() {
    for platform in [Platform::Ios, Platform::Android] {
        let (mut h, s) = fixture(platform);
        h.trim_memory(0).unwrap();
        let id = h.attach(mount(&s));
        h.trim_memory(0).unwrap();
        h.load(1);
        let b = h.binding();
        let p = h.reader.submit(b, 1, "GET", &h.adapter.url, None).unwrap();
        p.wait_ready(5 * SECOND).unwrap();
        h.save(0, SECOND).unwrap();
        assert_eq!(h.trim_memory(1), Err(ApiError::SessionClosed));
        h.trim_memory(0).unwrap();
        assert_eq!(
            h.reader.claim_head(p.ticket).unwrap().status(),
            StatusCode::OK
        );
        assert!(matches!(
            h.reader.read_chunk(p.ticket, &mut [0; 16]),
            Some(Read::Ready(16))
        ));
        h.reader.release(p.ticket);
        let batch = h.drain();
        assert_eq!(batch[0]["kind"], "save");
        assert_eq!(
            batch[1],
            json!({"kind":"layout","current":id,"seq":1,"visible":false})
        );
        h.batch(0, json!({"kind":"save","id":batch[0]["id"],"saved":true}));
        h.lost(b);
        h.trim_memory(0).unwrap();
        assert!(matches!(h.mount(0, mount(&s)), Err(ApiError::Busy)));
        h.destroyed(b);
        h.trim_memory(0).unwrap();
        assert_eq!(h.drain(), json!([{"kind":"closed","current":id}]));
        h.sessions.clear();
        assert_eq!(h.trim_memory(0), Err(ApiError::SessionClosed));
        h.stop();
    }
}

#[test]
fn both_platforms_share_session_and_worker_without_opening_main() {
    for platform in [Platform::Ios, Platform::Android] {
        let (mut h, s) = fixture(platform);
        let other = register(&h, "basic-utf8.chm");
        assert!(Arc::ptr_eq(&s, &h.sessions.get(&s.token).unwrap()));
        assert!(matches!(
            h.sessions.open(s.book.clone(), 0, None),
            Err(ApiError::ContentUnavailable)
        ));
        let mut request = mount(&s);
        request.page.query = Some("a=+%2B&b=%2523".into());
        request.page.locator.fragment = Some("part".into());
        request.page.reveal = Some(InitialReveal {
            request_id: Serial(2),
            highlight: true,
        });
        let id = h.attach(request);
        assert!(id.bind.0 != s.token);
        let b = h.binding();
        let resources = h.adapter.resources.upgrade().unwrap();
        let url = format!("{}index.htm?a=+%2B&b=%2523", s.base);
        assert!(resources.submit(b, 1, "GET", &url, None).is_err());
        assert!(matches!(h.mount(0, mount(&other)), Err(ApiError::Busy)));
        h.load(1);
        let action = &h.adapter.actions.last().unwrap()["action"];
        assert_eq!(action["url"], url);
        assert_eq!(
            action["reveal"]["locator"],
            json!({"path":"/index.htm","fragment":"part"})
        );
        assert_eq!(action["reveal"]["requestId"], 2);
        assert!(!h.sessions.allows_navigation(&url));
        let req = Request::builder().uri(&url).body(Vec::new()).unwrap();
        assert_eq!(h.sessions.serve(crate::MAIN, &req, false).status(), 501);
        assert!(
            resources
                .submit(b, 1, "GET", &format!("{}index.htm", other.base), None)
                .is_err()
        );
        let p = resources.submit(b, 2, "GET", &url, None).unwrap();
        p.wait_ready(Duration::from_secs(5)).unwrap();
        let t = p.ticket;
        assert_eq!(resources.claim_head(t).unwrap().status(), StatusCode::OK);
        assert!(matches!(
            resources.read_chunk(t, &mut [0; 16]),
            Some(Read::Ready(16))
        ));
        h.loading(None);
        h.content(ready(json!("a=+%2B&b=%2523")));
        h.state(json!({"phase":"ready","match":true}));
        h.content(ack(1));
        h.content(json!({"type":"revealResult","payload":{"requestId":2,"found":true,"resolvedBy":"fragment"}}));
        h.state(json!({"phase":"shown","via":"target","reveal":"found"}));
        let batch = h.drain();
        assert_eq!(batch[6]["state"]["phase"], "shown");
        assert!(!batch.to_string().contains(&s.token));
        h.sessions.close(&other.token).unwrap();
        assert!(resources.read_chunk(t, &mut [0; 8]).is_some());
        h.sessions.close(&s.token).unwrap();
        assert!(resources.read_chunk(t, &mut [0; 8]).is_none());
        resources.cancel(t);
        resources.release(t);
        assert_eq!(h.drain(), json!([]));
        h.destroyed(b);
        assert_eq!(h.drain(), json!([{"kind":"closed","current":id}]));
        drop(resources);
        h.stop();
    }
}

#[test]
fn targets_use_active_session_and_exact_raw_query() {
    let (mut h, s) = fixture(Platform::Android);
    let other = register(&h, "anchors.chm");
    for q in [s.token.clone(), other.token.clone(), "a=#x".into()] {
        let mut r = mount(&s);
        r.page.query = Some(q);
        assert!(h.mount(0, r).is_err());
    }
    let mut r = mount(&s);
    r.page.locator.book = other.book.id.clone();
    assert!(h.mount(0, r).is_err());
    for path in ["/missing.htm", "/INDEX.HTM", "/_chimera/bridge.js"] {
        let mut r = mount(&s);
        r.page.locator.path = path.into();
        assert!(h.mount(0, r).is_err());
    }
    assert!(h.adapter.actions.is_empty());
    h.stop();
}

#[test]
fn only_latest_valid_measured_hidden_layout_sends_once_and_focus_cancels_show() {
    let (mut h, s) = fixture(Platform::Ios);
    h.attach(mount(&s));
    let b = h.binding();
    assert!(h.change(1, layout(true)).is_err());
    let mut covered = layout(false);
    covered["layout"]["overlays"] =
        json!([{"x":0,"y":0,"width":215,"height":900},{"x":215,"y":0,"width":265,"height":900}]);
    assert!(h.change(1, covered).is_err());
    let mut many = layout(false);
    many["layout"]["overlays"] = json!(vec![many["layout"]["overlays"][0].clone(); 17]);
    assert!(h.change(1, many).is_err());
    h.change(1, layout(false)).unwrap();
    h.change(2, json!({"kind":"layout","layout":null})).unwrap();
    h.layout_ready(b, 1);
    h.layout_ready(b, 2);
    assert_eq!(h.count("load"), 0);
    assert_eq!(h.drain()[0]["visible"], false);
    h.load(3);
    h.layout_ready(b, 3);
    h.load(4);
    assert_eq!(h.count("load"), 1);
    assert!(h.change(3, layout(false)).is_err());
    h.loading(None);
    h.content(ready(json!("")));
    h.state(json!({"phase":"ready","match":true}));
    h.content(ack(1));
    h.state(json!({"phase":"shown","via":"target","reveal":"none"}));
    h.change(5, layout(true)).unwrap();
    h.focus(0, false).unwrap();
    h.layout_ready(b, 5);
    assert_eq!(h.count("apply"), 3);
    assert!(h.change(6, layout(true)).is_err());
    h.focus(0, true).unwrap();
    h.change(6, layout(true)).unwrap();
    h.change(7, json!({"kind":"layout","layout":null})).unwrap();
    h.layout_ready(b, 6);
    h.layout_ready(b, 7);
    assert_eq!(h.count("apply"), 4);
    assert!(!h.drain().to_string().contains("\"visible\":true"));
    h.stop();
}

#[test]
fn replacement_and_reload_invalidate_work_and_require_new_confirm() {
    let (mut h, s) = fixture(Platform::Android);
    h.visible(&s);
    let old = h.binding();
    let old_id = h.id();
    let url = h.adapter.url.clone();
    let pending = h.reader.submit(old, 1, "GET", &url, None).unwrap();
    pending.wait_ready(SECOND).unwrap();
    assert!(
        h.change(3, json!({"kind":"load","page":page(&s,1)}))
            .is_err()
    );
    let id = h
        .change(3, json!({"kind":"load","page":page(&s,2)}))
        .unwrap();
    assert!(id.doc.0 == 2 && id.load.0 == 1 && id.bind == old_id.bind);
    assert_eq!(h.reader.claim_head(pending.ticket).unwrap().status(), 403);
    assert!(h.drain().as_array().unwrap().is_empty());
    h.lost(old);
    h.layout_ready(old, 4);
    assert_eq!(h.count("load"), 1);
    assert!(matches!(
        h.unmount(
            0,
            Unmount {
                current: old_id,
                capture: true
            }
        ),
        Err(ApiError::SessionClosed)
    ));
    assert!(h.change(3, layout(false)).is_err());
    h.load(4);
    h.loading(None);
    h.content(ready(json!("")));
    h.state(json!({"phase":"ready","match":true}));
    let previous = h.binding();
    h.navigating(previous, &url);
    assert!(h.reader.submit(previous, 2, "GET", &url, None).is_err());
    let next = h.binding();
    assert!(next != previous && h.id().load.0 == 1);
    let main = h.reader.submit(next, 1, "GET", &url, None).unwrap();
    main.wait_ready(SECOND).unwrap();
    h.content(ack(2));
    h.loading(Some(2));
    assert!(h.binding() == next);
    assert_eq!(h.reader.claim_head(main.ticket).unwrap().status(), 200);
    h.reader.release(main.ticket);
    assert!(matches!(
        h.unmount(
            0,
            Unmount {
                current: id,
                capture: false
            }
        ),
        Err(ApiError::SessionClosed)
    ));
    assert!(h.reader.submit(previous, 3, "GET", &url, None).is_err());
    let t = h
        .reader
        .submit(h.binding(), 2, "GET", &url, None)
        .unwrap()
        .ticket;
    h.reader.cancel(t);
    h.content(ready(json!("")));
    h.state(json!({"phase":"ready","match":false}));
    h.content(ack(2));
    assert!(h.change(5, layout(true)).is_err());
    h.change(5, json!({"kind":"confirm"})).unwrap();
    assert!(h.change(6, json!({"kind":"confirm"})).is_err());
    h.state(json!({"phase":"shown","via":"confirm","reveal":"none"}));
    let batch = h.drain();
    assert_eq!(batch[0]["state"]["phase"], "loading");
    assert_eq!(batch[4]["state"]["phase"], "shown");
    assert!(
        batch
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["current"] == json!(h.id()))
    );
    assert_eq!(h.count("rebind"), 2);
    assert_eq!(h.count("confirm"), 1);
    h.stop();
}

#[test]
fn reservation_cancellation_and_in_flight_unload_wait_for_actual_removal() {
    let (mut h, s) = fixture(Platform::Ios);
    for sent in [false, true] {
        h.attach(mount(&s));
        let b = h.binding();
        h.change(1, layout(false)).unwrap();
        if sent {
            h.layout_ready(b, 1);
        }
        let rx = h.begin(true);
        h.layout_ready(b, 1);
        assert_eq!(h.count("unload"), usize::from(sent));
        assert_eq!(h.count("load"), usize::from(sent));
        if sent {
            h.loading(None);
            h.upstream(None, Parent::Unloaded(End::None));
        }
        assert!(matches!(h.mount(0, mount(&s)), Err(ApiError::Busy)));
        assert_eq!(h.finish(rx), json!({"position":"none"}));
        h.destroyed(b);
        assert!(h.sessions.get(&s.token).is_ok());
    }
    h.stop();
}

#[test]
fn unload_only_returns_current_in_time_position_with_corresponding_end() {
    let (mut h, s) = fixture(Platform::Android);
    for (capture, arrives, ms, expected) in [
        (true, true, 100, "captured"),
        (true, true, 201, "timeout"),
        (true, false, 0, "aborted"),
        (false, true, 0, "aborted"),
    ] {
        h.visible(&s);
        h.content(position());
        let rx = h.begin(capture);
        h.advance(ms);
        if arrives {
            h.content(position());
        }
        h.upstream(Some(1), Parent::Unloaded(End::Captured));
        let result = h.finish(rx);
        assert_eq!(result["position"], expected);
        assert_eq!(result.get("locator").is_some(), expected == "captured");
    }
    h.visible(&s);
    let rx = h.begin(true);
    h.advance(200);
    h.upstream(Some(1), Parent::Unloaded(End::Timeout));
    assert_eq!(h.finish(rx), json!({"position":"timeout"}));
    h.visible(&s);
    let rx = h.begin(true);
    h.advance(1000);
    // 父页失联且外层期限已到，不能在未移除视图时返回一个成功值。
    assert!(matches!(
        rx.try_recv(),
        Ok(Err(ApiError::ContentUnavailable))
    ));
    h.destroyed(h.binding());
    h.stop();
}

#[test]
fn unloading_reload_only_advances_cleanup_cursor_never_rebinds_or_shows() {
    let (mut h, s) = fixture(Platform::Ios);
    h.visible(&s);
    let b = h.binding();
    let rx = h.begin(true);
    let before = h.adapter.actions.len();
    h.content(position());
    h.loading(Some(3));
    h.loading(Some(2));
    h.upstream(Some(1), Parent::Unloaded(End::Captured));
    h.upstream(Some(2), Parent::Content(wire(position())));
    h.upstream(
        Some(2),
        Parent::State(ReaderState::Shown {
            via: Via::Confirm,
            reveal: Shown::None,
        }),
    );
    h.loading(Some(3));
    h.upstream(Some(2), Parent::Failed);
    h.upstream(None, Parent::Unloaded(End::None));
    assert_eq!(h.adapter.actions.len(), before);
    assert!(b == h.binding() && h.id().load.0 == 1);
    assert!(h.reader.submit(b, 1, "GET", &h.adapter.url, None).is_err());
    h.upstream(Some(3), Parent::Unloaded(End::Captured));
    assert_eq!(h.finish(rx), json!({"position":"aborted"}));
    assert_eq!(h.count("confirm"), 0);
    assert_eq!(h.count("rebind"), 0);
    h.stop();
}

#[test]
fn bad_handshake_layout_timeout_lost_send_and_unconfirmed_ready_fail_closed() {
    let (mut h, s) = fixture(Platform::Ios);
    for timeout in [true, false] {
        let rx = h.mount(0, mount(&s)).unwrap();
        if timeout {
            h.advance(10_000);
        } else {
            h.attached(h.binding(), 1, 2);
        }
        assert!(matches!(
            rx.try_recv(),
            Ok(Err(ApiError::ContentUnavailable))
        ));
        assert_eq!(h.drain(), json!([]));
        h.destroyed(h.binding());
    }
    for scenario in 0..9 {
        let id = h.attach(mount(&s));
        h.change(1, layout(false)).unwrap();
        let b = h.binding();
        if scenario == 0 {
            h.advance(900);
            h.change(2, layout(false)).unwrap();
            h.advance(100);
        } else {
            if scenario == 1 {
                h.adapter.reject = Some("load");
            }
            h.layout_ready(b, 1);
            h.adapter.reject = None;
            if scenario >= 2 {
                h.loading(None);
                match scenario {
                    2 => h.advance(15_000),
                    3 => h.content(ready(Value::Null)),
                    4 => {
                        h.adapter.url.push('x');
                        h.content(ready(json!("")));
                    }
                    5 => h.upstream(None, Parent::Failed),
                    6 => h.loading(Some(3)),
                    7 => {
                        h.content(ready(json!("")));
                        h.state(json!({"phase":"ready","match":true}));
                        h.advance(5_000);
                    }
                    _ => {
                        h.loading(Some(2));
                        h.content(ready(json!("")));
                        h.state(json!({"phase":"ready","match":false}));
                        h.content(ack(1));
                        h.advance(10_000);
                    }
                }
            }
        }
        h.layout_ready(b, 1);
        h.destroyed(h.binding());
        let batch = h.drain();
        assert_eq!(batch[0]["kind"], "closed", "scenario {scenario}");
        assert_eq!(batch[0]["current"]["bind"], json!(id.bind));
        assert_eq!(batch.as_array().unwrap().len(), 1);
    }
    h.stop();
}

#[test]
fn request_ids_protect_theme_initial_degradation_and_subsequent_content() {
    let (mut h, s) = fixture(Platform::Ios);
    let mut r = mount(&s);
    r.page.reveal = Some(InitialReveal {
        request_id: Serial(2),
        highlight: false,
    });
    h.attach(r);
    h.load(1);
    h.loading(None);
    h.content(ready(json!("")));
    h.state(json!({"phase":"ready","match":true}));
    let change = json!({"kind":"theme","theme":{"css":"","requestId":3,"remap":null},"background":"#123abc"});
    h.change(2, change.clone()).unwrap();
    assert!(h.change(3, change).is_err());
    h.content(ack(1));
    h.content(ack(3));
    h.advance(3000);
    h.state(json!({"phase":"degraded","via":"target","reveal":"timeout"}));
    h.content(
        json!({"type":"revealResult","payload":{"requestId":2,"found":true,"resolvedBy":"quote"}}),
    );
    let batch = h.drain();
    assert_eq!(batch[4]["message"]["payload"]["requestId"], 3);
    assert_eq!(
        batch.as_array().unwrap().last().unwrap()["state"]["phase"],
        "degraded"
    );
    let mut reveal = json!({"kind":"content","message":{"type":"reveal","payload":{
        "locator":{"path":"/another.htm"},"requestId":4,"highlight":true}}});
    assert!(h.change(3, reveal.clone()).is_err());
    reveal["message"]["payload"]["locator"]["path"] = json!("/index.htm");
    h.change(3, reveal).unwrap();
    h.change(4,json!({"kind":"content","message":{"type":"find","payload":{"query":"a","direction":"next","requestId":5}}})).unwrap();
    h.change(
        5,
        json!({"kind":"content","message":{"type":"requestPosition","payload":{}}}),
    )
    .unwrap();
    for id in [2, 4, 5, 4] {
        h.content(json!({"type":"revealResult","payload":{"requestId":id,"found":true,"resolvedBy":"quote"}}));
        h.content(json!({"type":"findResult","payload":{"requestId":id,"index":1,"total":2}}));
    }
    assert_eq!(h.drain().as_array().unwrap().len(), 2);
    h.stop();
}

#[test]
fn window_requests_retry_once_per_id_and_survive_view_removal() {
    let (mut h, s) = fixture(Platform::Android);
    h.back(0, SECOND).unwrap();
    assert_eq!(h.adapter.system, vec![System::DefaultBack]);
    h.drain();
    h.save(0, SECOND).unwrap();
    let old = h.drain()[0]["id"].clone();
    h.save(0, SECOND).unwrap();
    h.back(0, SECOND).unwrap();
    let events = h.drain();
    h.back(0, SECOND).unwrap();
    assert_eq!(events, h.drain());
    assert_eq!(events[0]["kind"], "back");
    assert_eq!(events[1]["kind"], "save");
    assert_ne!(events[1]["id"], old);
    h.visible(&s);
    let rx = h.begin(false);
    assert_eq!(
        events,
        h.batch(0, json!({"kind":"save","id":old,"saved":true}))
    );
    h.upstream(Some(1), Parent::Unloaded(End::None));
    h.finish(rx);
    let back = json!({"kind":"back","id":events[0]["id"],"handled":false});
    for _ in 0..2 {
        assert_eq!(h.batch(0, back.clone()), json!([events[1]]));
    }
    assert_eq!(
        h.batch(0, json!({"kind":"save","id":events[1]["id"],"saved":true})),
        json!([])
    );
    assert_eq!(
        h.adapter.system,
        vec![
            System::DefaultBack,
            System::DefaultBack,
            System::Saved(true)
        ]
    );
    h.back(0, Duration::from_millis(50)).unwrap();
    h.save(0, Duration::from_secs(10)).unwrap();
    h.advance(50);
    h.back(0, SECOND).unwrap();
    h.advance(950);
    assert_eq!(
        &h.adapter.system[3..],
        &[
            System::Disconnected,
            System::DefaultBack,
            System::Saved(false)
        ]
    );
    h.stop();
}

#[test]
fn clear_revokes_stream_capture_system_events_and_previous_window_callbacks() {
    let (mut h, s) = fixture(Platform::Ios);
    h.visible(&s);
    let old = h.binding();
    h.drain();
    h.back(0, SECOND).unwrap();
    let back = h.drain()[0]["id"].clone();
    let rx = h.begin(true);
    h.content(position());
    h.upstream(Some(1), Parent::Unloaded(End::Captured));
    assert_eq!(h.sessions.clear(), Some(0));
    assert_eq!(h.finish(rx), json!({"position":"aborted"}));
    assert_eq!(
        h.batch(1, json!({"kind":"back","id":back,"handled":false})),
        json!([])
    );
    assert!(h.adapter.system.is_empty());
    let fresh = register(&h, "basic-utf8.chm");
    assert!(h.mount(0, mount(&fresh)).is_err());
    let mounted = h.mount(1, mount(&fresh)).unwrap();
    h.attached(old, 1, 1);
    h.lost(old);
    h.destroyed(old);
    h.parent(old, 10, 1, None, Parent::Failed);
    h.attached(h.binding(), 1, 1);
    assert!(mounted.try_recv().unwrap().is_ok());
    assert!(h.poll(0, Poll { reply: None }, |_| panic!()).is_err());
    assert_eq!(h.batch(1, Value::Null), json!([]));
    h.stop();
}

#[test]
fn poll_limits_utf8_coalescing_order_overflow_and_lost_delivery() {
    let (mut h, s) = fixture(Platform::Ios);
    let key = json!({"type":"key","payload":{"key":"x","meta":false,"ctrl":false,"alt":false,"shift":false}});
    let selection =
        json!({"type":"selection","payload":{"text":"界".repeat(16000),"locator":null}});
    for failure in 0..3 {
        let id = h.attach(mount(&s));
        h.load(1);
        h.loading(None);
        h.content(ready(json!("")));
        h.state(json!({"phase":"ready","match":true}));
        h.drain();
        h.content(position());
        h.content(position());
        h.content(key.clone());
        h.content(position());
        let batch = h.drain();
        assert_eq!(batch.as_array().unwrap().len(), 3);
        assert_eq!(batch[0]["seq"], 6);
        for _ in 0..34 {
            h.content(key.clone());
        }
        assert_eq!(h.drain().as_array().unwrap().len(), 32);
        assert_eq!(h.drain().as_array().unwrap().len(), 2);
        for _ in 0..7 {
            h.content(selection.clone());
            h.content(key.clone());
        }
        assert_eq!(h.drain().as_array().unwrap().len(), 10);
        assert_eq!(h.drain().as_array().unwrap().len(), 4);
        h.back(0, SECOND).unwrap();
        match failure {
            0 => {
                for _ in 0..129 {
                    h.content(key.clone());
                }
            }
            1 => {
                for _ in 0..22 {
                    h.content(selection.clone());
                    h.content(key.clone());
                }
            }
            _ => {
                h.content(key.clone());
                assert!(
                    h.poll(0, Poll { reply: None }, |_| Err(ApiError::Cancelled))
                        .is_err()
                );
            }
        }
        h.destroyed(h.binding());
        let closed = h.drain();
        assert_eq!(closed[0]["kind"], "back");
        assert_eq!(closed[1], json!({"kind":"closed","current":id}));
        assert_eq!(
            h.batch(
                0,
                json!({"kind":"back","id":closed[0]["id"],"handled":true})
            ),
            json!([])
        );
    }
    assert_eq!(
        h.adapter.system,
        vec![System::Handled, System::Handled, System::Handled]
    );
    h.stop();
}

#[test]
fn old_callbacks_and_unsent_replacement_never_address_the_previous_document() {
    let (mut h, s) = fixture(Platform::Android);
    h.visible(&s);
    let old = h.binding();
    h.change(3, json!({"kind":"load","page":page(&s,2)}))
        .unwrap();
    let next = h.binding();
    h.parent(old, 99, 1, Some(1), Parent::Failed);
    h.change(4, layout(false)).unwrap();
    let done = h.begin(true);
    h.layout_ready(next, 4);
    h.lost(old);
    h.destroyed(old);
    assert_eq!(h.drain(), json!([]));
    assert_eq!(h.count("load"), 1);
    assert_eq!(h.count("unload"), 0);
    assert_eq!(h.finish(done), json!({"position":"none"}));
    h.stop();
}

#[test]
fn window_clear_interrupts_delivery_and_removal_confirmation_precedes_closed() {
    let (mut h, s) = fixture(Platform::Android);
    h.visible(&s);
    let b = h.binding();
    let p = h.reader.submit(b, 1, "GET", &h.adapter.url, None).unwrap();
    p.wait_ready(SECOND).unwrap();
    assert_eq!(h.sessions.clear(), Some(0));
    assert_eq!(h.reader.claim_head(p.ticket).unwrap().status(), 403);
    assert_eq!(h.batch(1, Value::Null), json!([]));
    h.destroyed(b);
    let next = register(&h, "basic-utf8.chm");
    let rx = h.mount(1, mount(&next)).unwrap();
    let b = h.binding();
    h.attached(b, 1, 1);
    let id = rx.try_recv().unwrap().unwrap();
    h.lost(b);
    assert_eq!(h.batch(1, Value::Null), json!([]));
    h.destroyed(b);
    // 新绑定可在上一条 closed 被取走前建立。
    let rx = h.mount(1, mount(&next)).unwrap();
    h.attached(h.binding(), 1, 1);
    assert!(rx.try_recv().unwrap().unwrap() != id);
    assert_eq!(
        h.batch(1, Value::Null),
        json!([{"kind":"closed","current":id}])
    );
    h.stop();
}

#[test]
fn oversized_single_ready_and_changed_actual_document_before_show_are_terminal() {
    let (mut h, s) = fixture(Platform::Ios);
    let id = h.attach(mount(&s));
    h.load(1);
    h.loading(None);
    let mut msg = ready(json!(""));
    msg["payload"]["headings"] = json!(vec![
        json!({"text":"例".repeat(200),"level":1,"locator":{"css":"h1","path":"/index.htm"}});
        500
    ]);
    h.content(msg);
    h.destroyed(h.binding());
    assert_eq!(h.drain(), json!([{"kind":"closed","current":id}]));
    h.visible(&s);
    h.change(3, layout(true)).unwrap();
    h.adapter.url.push_str("other");
    h.layout_ready(h.binding(), 3);
    h.destroyed(h.binding());
    assert_eq!(h.drain()[0]["kind"], "closed");
    h.stop();
}

#[test]
fn closed_and_current_events_share_the_queue_and_preserve_order_across_poll_failure() {
    let (mut h, s) = fixture(Platform::Ios);
    let first = h.attach(mount(&s));
    h.lost(h.binding());
    h.destroyed(h.binding());
    h.visible(&s);
    let next = h.id();
    // ready 流程已经入队 6 条，加上旧 closed 与 121 条 key 正好到达上限。
    for _ in 0..121 {
        h.content(json!({"type":"key","payload":{"key":"a","meta":false,"ctrl":false,"shift":false,"alt":false}}));
    }
    assert_eq!(h.count("destroy"), 1);
    h.content(position());
    assert_eq!(h.count("destroy"), 2);
    h.destroyed(h.binding());
    assert!(
        h.poll(0, Poll { reply: None }, |_| Err(ApiError::Cancelled))
            .is_err()
    );
    assert_eq!(
        h.drain(),
        json!([{"kind":"closed","current":first},{"kind":"closed","current":next}])
    );
    h.stop();
}
