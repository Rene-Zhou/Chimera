//! 仅以合成 Port 替换原生视图。入口命令、就绪租约、授权、工作线程和线格式均用实际实现。
use super::*;
use crate::protocol::Session;
use crate::protocol::mobile::runtime::dispatch::{CAPACITY, Task, test_window};
use crate::protocol::mobile::runtime::native::{Control, Native, Port, Source};
use crate::protocol::mobile::runtime::{Runtime, System};
use crate::protocol::mobile::{Binding, Platform};
use crate::tests::sample;
use serde_json::json;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(5);
const UNAVAILABLE: ApiError = ApiError::ContentUnavailable;

struct Device {
    now: Instant,
    actions: Vec<(Binding, Value)>,
    source: Option<Source>,
    actual: Option<(Binding, String)>,
    system: Vec<(u64, System)>,
}

impl Port for Device {
    fn now(&self) -> Instant {
        self.now
    }

    fn document_url(&self, binding: Binding) -> Option<&str> {
        self.actual
            .as_ref()
            .filter(|(b, _)| *b == binding)
            .map(|(_, url)| url.as_str())
    }

    fn system(&mut self, generation: u64, result: System) {
        self.system.push((generation, result));
    }

    fn deliver(&mut self, binding: Binding, control: Control<'_>) -> ApiResult<()> {
        self.actions.push((binding, json!(control)));
        if let Control::Init { source, .. } | Control::Rebind { source } = control {
            self.source = Some(source);
            self.actual = None;
        }
        Ok(())
    }
}

struct Window {
    dispatch: Dispatch,
    sessions: Arc<Sessions>,
    host: Runtime<Native<Device>>,
    queue: mpsc::Receiver<Task>,
    post: mpsc::SyncSender<Task>,
}

fn finish(pending: Pending) -> ApiResult<Value> {
    let mut answer = None;
    pending.finish(|result| answer = Some(result));
    Ok(serde_json::from_str(&answer.unwrap()?).unwrap())
}

fn wait(pending: Pending) -> mpsc::Receiver<ApiResult<Value>> {
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || tx.send(finish(pending)).unwrap());
    rx
}

fn page(s: &Session) -> Value {
    json!({"locator":{"book":s.book.id,"path":"/index.htm"},"query":"a=+%2B&b=%2523",
        "theme":{"requestId":1,"css":"body{}","remap":null},"background":"#ffffff","reveal":null})
}

fn mount(s: &Session) -> Value {
    json!({"session":s.token,"page":page(s)})
}

fn layout(id: &Value, seq: u32, visible: bool) -> Value {
    let rect = json!({"x":0,"y":0,"width":400,"height":600});
    json!({"current":id,"seq":seq,"change":{"kind":"layout","layout":{
        "viewport":rect,"rect":rect,"overlays":[],"visible":visible}}})
}

impl Window {
    fn new(platform: Platform) -> Self {
        let sessions = test_window(platform);
        let dispatch = Dispatch::new(sessions.clone()).unwrap();
        let (post, queue) = mpsc::sync_channel(CAPACITY + 2);
        let device = Device {
            now: Instant::now(),
            actions: vec![],
            source: None,
            actual: None,
            system: vec![],
        };
        let host = Runtime::start(sessions.clone(), platform, Native::new(device)).unwrap();
        Self {
            dispatch,
            sessions,
            host,
            post,
            queue,
        }
    }

    fn ready(&mut self, generation: u64) -> ApiResult<()> {
        let post = self.post.clone();
        self.dispatch
            .ready(&mut self.host, generation, move |task| {
                post.try_send(task).map_err(|_| ApiError::Busy)
            })
    }

    fn start(platform: Platform) -> Self {
        let mut window = Self::new(platform);
        window.ready(0).unwrap();
        window
    }

    fn open(&self) -> Arc<Session> {
        self.sessions
            .open(
                sample("anchors.chm"),
                self.sessions.open_permit().unwrap(),
                None,
            )
            .unwrap()
    }

    fn enqueue(&self, name: &str, request: Value) -> ApiResult<Pending> {
        handler(name).unwrap()(Command {
            label: MAIN,
            sessions: &self.sessions,
            reader: Some(&self.dispatch),
            body: &InvokeBody::Json(json!({"request":request})),
        })
    }

    fn pump(&mut self) {
        self.queue.recv_timeout(LIMIT).unwrap().run(&mut self.host);
    }

    fn call(&mut self, name: &str, request: Value) -> ApiResult<Value> {
        let result = self.enqueue(name, request)?;
        self.pump();
        finish(result)
    }

    fn poll(&mut self) -> Value {
        self.call("reader_poll", json!({"reply":null})).unwrap()
    }

    fn binding(&mut self) -> Binding {
        self.host.native_port().actions.last().unwrap().0
    }

    fn last(&mut self) -> Value {
        self.host.native_port().actions.last().unwrap().1.clone()
    }

    fn posted(&mut self) -> Value {
        serde_json::from_str(self.last()["text"].as_str().unwrap()).unwrap()
    }

    fn send(&mut self, id: &Value, seq: u32, mut event: Value) {
        event["r"] = json!(1);
        event["bind"] = id["bind"].clone();
        event["seq"] = json!(seq);
        let binding = self.binding();
        self.host.receive(binding, &event.to_string());
    }

    fn attach(&mut self, session: &Session) -> Value {
        let rx = wait(self.enqueue("reader_mount", mount(session)).unwrap());
        self.pump();
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let init = self.posted();
        assert_eq!(init["kind"], "init");
        assert_eq!(init["prefix"], session.base);
        let id = json!({"bind":init["bind"],"doc":1,"load":1});
        self.send(&id, 1, json!({"kind":"attached","bridge":1}));
        assert_eq!(rx.recv_timeout(LIMIT).unwrap().unwrap(), id);
        id
    }

    fn load(&mut self, s: &Session) -> Value {
        let id = self.attach(s);
        assert_eq!(
            self.call("reader_update", layout(&id, 1, false)).unwrap(),
            id
        );
        assert_eq!(self.last()["kind"], "prepare");
        let b = self.binding();
        self.host.layout_ready(b, 1);
        let url = format!("{}index.htm?a=+%2B&b=%2523", s.base);
        assert_eq!(self.posted()["url"], url);
        self.host.native_port().actual = Some((b, url));
        self.send(&id, 2, json!({"kind":"state","doc":1,"phase":"loading"}));
        id
    }

    fn stop(self) {
        let generation = self.sessions.generation().unwrap();
        let mut slot = Some(self.host);
        let done = match self.dispatch.shutdown(&mut slot, generation) {
            Err(ApiError::Busy) => {
                let host = slot.as_mut().unwrap();
                let (binding, op) = host.native_port().actions.last().unwrap();
                assert_eq!(op["kind"], "destroy");
                let binding = *binding;
                host.destroyed(binding);
                self.dispatch.shutdown(&mut slot, generation).unwrap()
            }
            result => result.unwrap(),
        };
        assert!(slot.is_none());
        done.recv_timeout(LIMIT).unwrap().unwrap();
    }
}

#[test]
fn both_platforms_use_authorized_session_and_wait_for_attach_layout_and_removal() {
    for platform in [Platform::Ios, Platform::Android] {
        let mut w = Window::start(platform);
        let s = w.open();
        let id = w.load(&s);
        let b = w.binding();
        let source = w.host.native_port().source.clone().unwrap();
        let url = w.posted()["url"].as_str().unwrap().to_owned();
        let (ready, stream) = source.submit(1, "GET", &url, None).unwrap();
        ready.wait_ready(LIMIT).unwrap();
        assert_eq!(stream.claim_head().unwrap().status(), 200);
        assert!(matches!(
            stream.read_chunk(&mut [0; 32]),
            Some(std::task::Poll::Ready(32))
        ));
        w.send(
            &id,
            3,
            json!({"kind":"content","doc":1,"load":1,"message":{"type":"ready","payload":{
                "path":"/index.htm","query":"a=+%2B&b=%2523","title":"导言","headings":[]
            }}}),
        );
        w.send(
            &id,
            4,
            json!({"kind":"state","doc":1,"load":1,"phase":"ready","match":true}),
        );
        w.send(&id,5,json!({"kind":"content","doc":1,"load":1,"message":{"type":"themeApplied","payload":{"requestId":1,"large":false}}}));
        w.send(
            &id,
            6,
            json!({"kind":"state","doc":1,"load":1,"phase":"shown","via":"target","reveal":"none"}),
        );
        assert_eq!(
            w.call("reader_update", layout(&id, 2, true)),
            Ok(id.clone())
        );
        w.host.layout_ready(b, 2);
        let batch = w.poll();
        assert_eq!(batch[0]["state"]["phase"], "loading");
        assert_eq!(batch[1]["message"]["payload"]["query"], "a=+%2B&b=%2523");
        assert_eq!(batch[4]["state"]["phase"], "shown");
        assert_eq!(
            batch[5],
            json!({"kind":"layout","current":id,"seq":2,"visible":true})
        );
        let rx = wait(
            w.enqueue("reader_unmount", json!({"current":id,"capture":true}))
                .unwrap(),
        );
        w.pump();
        assert_eq!(w.posted()["kind"], "unload");
        assert!(stream.read_chunk(&mut [0; 32]).is_none());
        let loc = json!({"path":"/index.htm","progress":0.25});
        w.send(&id,7,json!({"kind":"content","doc":1,"load":1,"message":{"type":"position","payload":{"locator":loc}}}));
        w.send(
            &id,
            8,
            json!({"kind":"state","doc":1,"load":1,"phase":"unloaded","position":"captured"}),
        );
        assert_eq!(w.last()["kind"], "destroy");
        assert!(matches!(rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert_eq!(w.call("reader_mount", mount(&s)), Err(ApiError::Busy));
        w.host.destroyed(b);
        assert_eq!(
            rx.recv_timeout(LIMIT).unwrap().unwrap(),
            json!({"position":"captured","locator":loc})
        );
        assert!(Arc::ptr_eq(&s, &w.sessions.get(&s.token).unwrap()));
        w.stop();
    }
}

#[test]
fn no_platform_wrong_window_and_unauthorized_or_malformed_arguments_are_rejected() {
    let mut w = Window::new(Platform::Android);
    assert_eq!(
        w.enqueue("reader_poll", json!({"reply":null})).err(),
        Some(UNAVAILABLE)
    );
    assert!(matches!(
        w.sessions.open_permit(),
        Err(ApiError::ContentUnavailable)
    ));
    assert!(handler("open_book").is_none());
    w.ready(0).unwrap();
    let s = w.open();
    let poll = |label, reader, body: InvokeBody| {
        reader_poll(Command {
            label,
            reader,
            sessions: &w.sessions,
            body: &body,
        })
        .err()
    };
    assert_eq!(
        poll("preferences", Some(&w.dispatch), json!({}).into()),
        Some(ApiError::Forbidden)
    );
    assert_eq!(poll(MAIN, None, json!({}).into()), Some(UNAVAILABLE));
    let wrong = Dispatch::new(test_window(Platform::Ios)).unwrap();
    assert_eq!(
        poll(MAIN, Some(&wrong), json!({}).into()),
        Some(UNAVAILABLE)
    );
    for input in [
        json!({}),
        json!({"request":[null]}),
        json!({"request":{}}),
        json!({"request":{"reply":null,"session":s.token}}),
        json!({"generation":0,"request":{"reply":null}}),
        json!({"request":{"reply":{"kind":"save","id":"bad","saved":true}}}),
    ] {
        assert_eq!(
            poll(MAIN, Some(&w.dispatch), input.into()),
            Some(ApiError::InvalidInput)
        );
    }
    assert_eq!(
        poll(MAIN, Some(&w.dispatch), InvokeBody::Raw(vec![])),
        Some(ApiError::InvalidInput)
    );
    let mut missing = mount(&s);
    missing["page"].as_object_mut().unwrap().remove("query");
    let mut array = mount(&s);
    array["page"]["theme"] = json!([1, "body{}", null]);
    for input in [
        missing,
        json!({"session":s.token,"page":page(&s),"url":"file:///tmp"}),
        array,
    ] {
        assert_eq!(
            w.enqueue("reader_mount", input).err(),
            Some(ApiError::InvalidInput)
        );
    }
    assert!(w.queue.try_recv().is_err());
    w.stop();
}

#[test]
fn no_book_poll_is_single_flight_through_delivery_and_settles_window_replies() {
    let mut w = Window::start(Platform::Ios);
    assert_eq!(w.poll(), json!([]));
    w.host.back(0, LIMIT).unwrap();
    w.host.save(0, LIMIT).unwrap();
    let pending = w.enqueue("reader_poll", json!({"reply":null})).unwrap();
    let busy = |w: &Window| {
        assert_eq!(
            w.enqueue("reader_poll", json!({"reply":null})).err(),
            Some(ApiError::Busy)
        )
    };
    busy(&w);
    w.pump();
    busy(&w);
    let mut batch = Value::Null;
    pending.finish(|answer| {
        busy(&w);
        batch = serde_json::from_str(&answer.unwrap()).unwrap();
    });
    assert_eq!(batch[0]["kind"], "back");
    assert_eq!(batch[1]["kind"], "save");
    let back = json!({"reply":{"kind":"back","id":batch[0]["id"],"handled":false}});
    assert_eq!(
        w.call("reader_poll", back.clone()).unwrap(),
        json!([batch[1]])
    );
    w.call("reader_poll", back).unwrap();
    assert_eq!(
        w.call(
            "reader_poll",
            json!({"reply":{"kind":"save","id":batch[1]["id"],"saved":true}})
        )
        .unwrap(),
        json!([])
    );
    assert_eq!(
        w.host.native_port().system,
        [(0, System::DefaultBack), (0, System::Saved(true))]
    );
    w.stop();
}

#[test]
fn bounded_queue_retains_cancelled_slots_until_the_view_consumes_them() {
    let mut w = Window::start(Platform::Android);
    let s = w.open();
    for _ in 0..CAPACITY {
        drop(w.enqueue("reader_mount", mount(&s)).unwrap());
    }
    assert_eq!(
        w.enqueue("reader_mount", mount(&s)).err(),
        Some(ApiError::Busy)
    );
    for _ in 0..CAPACITY {
        w.pump();
    }
    assert!(w.host.native_port().actions.is_empty());
    let p = w.enqueue("reader_poll", json!({"reply":null})).unwrap();
    drop(w.queue.try_recv().unwrap());
    assert_eq!(finish(p), Err(UNAVAILABLE));
    assert_eq!(w.poll(), json!([]));
    w.stop();
}

#[test]
fn losing_an_accepted_batch_closes_only_its_binding_and_keeps_system_events() {
    let mut w = Window::start(Platform::Ios);
    let s = w.open();
    w.poll();
    let id = w.load(&s);
    let b = w.binding();
    w.host.save(0, LIMIT).unwrap();
    let p = w.enqueue("reader_poll", json!({"reply":null})).unwrap();
    w.pump();
    drop(p);
    w.pump();
    assert_eq!(w.last()["kind"], "destroy");
    w.host.destroyed(b);
    let batch = w.poll();
    assert_eq!(batch[0]["kind"], "save");
    assert_eq!(batch[1], json!({"kind":"closed","current":id}));
    assert_ne!(w.attach(&s), id);
    w.stop();
}

#[test]
fn deadlines_do_not_turn_removal_timeout_into_permission_to_remount() {
    let mut w = Window::start(Platform::Android);
    let s = w.open();
    let id = w.attach(&s);
    let b = w.binding();
    let p = w
        .enqueue("reader_unmount", json!({"current":id,"capture":false}))
        .unwrap();
    w.pump();
    w.host.native_port().now += Duration::from_secs(2);
    w.host.tick();
    assert_eq!(finish(p), Err(UNAVAILABLE));
    assert_eq!(w.call("reader_mount", mount(&s)), Err(ApiError::Busy));
    w.host.destroyed(b);
    assert_eq!(w.poll(), json!([{"kind":"closed","current":id}]));
    let next = w.attach(&s);
    let p = w
        .enqueue("reader_unmount", json!({"current":next,"capture":true}))
        .unwrap();
    w.pump();
    let binding = w.binding();
    w.host.destroyed(binding);
    assert_eq!(finish(p), Ok(json!({"position":"none"})));
    w.stop();
}

#[test]
fn clear_invalidates_queued_requests_and_completed_answers_before_waiting_for_storage() {
    let mut w = Window::start(Platform::Android);
    let s = w.open();
    let id = w.load(&s);
    let b = w.binding();
    let source = w.host.native_port().source.clone().unwrap();
    let pending = w.enqueue("reader_poll", json!({"reply":null})).unwrap();
    w.pump();
    let queued = w.enqueue("reader_update", layout(&id, 2, false)).unwrap();
    let old_task = w.queue.try_recv().unwrap();
    let (entered, started) = mpsc::sync_channel(1);
    let (release, held) = mpsc::sync_channel(1);
    let sessions = w.sessions.clone();
    let writer = thread::spawn(move || {
        sessions.while_current(0, None, || {
            entered.send(()).unwrap();
            held.recv_timeout(LIMIT).unwrap();
            Ok(())
        })
    });
    started.recv_timeout(LIMIT).unwrap();
    let sessions = w.sessions.clone();
    let (done, cleared) = mpsc::sync_channel(1);
    w.dispatch.clear(move || {
        done.send(sessions.clear()).unwrap();
    });
    w.dispatch.clear(|| panic!("重复清理"));
    assert_eq!(w.sessions.generation().unwrap(), 0);
    assert!(w.sessions.open_permit().is_err());
    assert!(w.sessions.get(&s.token).is_err());
    assert!(
        source
            .submit(1, "GET", &format!("{}index.htm", s.base), None)
            .is_err()
    );
    assert!(w.enqueue("reader_poll", json!({"reply":null})).is_err());
    assert_eq!(w.ready(0), Err(ApiError::Busy));
    w.pump();
    assert_eq!(w.last()["kind"], "destroy");
    release.send(()).unwrap();
    writer.join().unwrap().unwrap();
    assert_eq!(cleared.recv_timeout(LIMIT).unwrap(), Some(0));
    w.pump();
    assert_eq!(w.ready(1), Err(ApiError::Busy));
    w.host.destroyed(b);
    assert_eq!(w.ready(0), Err(ApiError::SessionClosed));
    w.ready(1).unwrap();
    let p2 = w.enqueue("reader_poll", json!({"reply":null})).unwrap();
    old_task.run(&mut w.host);
    assert_eq!(finish(queued), Err(ApiError::SessionClosed));
    assert_eq!(finish(pending), Err(ApiError::SessionClosed));
    assert_eq!(
        w.enqueue("reader_poll", json!({"reply":null})).err(),
        Some(ApiError::Busy)
    );
    w.pump();
    assert_eq!(finish(p2), Ok(json!([])));
    assert_eq!(
        w.dispatch.disconnect(&mut w.host, 0),
        Err(ApiError::SessionClosed)
    );
    let fresh = w.open();
    let mut leftover = vec![];
    while let Ok(task) = w.queue.try_recv() {
        leftover.push(task);
    }
    let next = w.attach(&fresh);
    for task in leftover {
        task.run(&mut w.host);
    }
    assert_ne!(id, next);
    assert_eq!(w.last()["kind"], "init");
    assert_eq!(w.sessions.generation().unwrap(), 1);
    w.stop();
}

#[test]
fn background_close_acknowledges_only_after_actual_revocation_and_ticks_without_poll() {
    let mut w = Window::start(Platform::Ios);
    let s = w.open();
    let id = w.load(&s);
    let b = w.binding();
    let (entered, started) = mpsc::sync_channel(1);
    let (release, held) = mpsc::sync_channel(1);
    let (finished, result) = mpsc::sync_channel(1);
    let dispatch = w.dispatch.clone();
    let sessions = w.sessions.clone();
    let token = s.token.clone();
    tauri::async_runtime::spawn(async move {
        let outcome = dispatch
            .close(move || {
                entered.send(()).unwrap();
                held.recv_timeout(LIMIT).unwrap();
                sessions.close(&token)
            })
            .await;
        finished.send(outcome).unwrap();
    });
    started.recv_timeout(LIMIT).unwrap();
    assert!(matches!(result.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(w.sessions.get(&s.token).is_ok());
    assert_eq!(
        w.call("reader_update", layout(&id, 2, false)),
        Ok(id.clone())
    );
    release.send(()).unwrap();
    assert_eq!(result.recv_timeout(LIMIT).unwrap(), Ok(()));
    assert!(w.sessions.get(&s.token).is_err());
    w.pump();
    assert_eq!(w.last()["kind"], "destroy");
    w.host.destroyed(b);
    assert_eq!(w.poll(), json!([{"kind":"closed","current":id}]));
    w.stop();
}

#[test]
fn a_dropped_mount_response_and_port_loss_cannot_strand_or_reuse_the_view() {
    let mut w = Window::start(Platform::Ios);
    let s = w.open();
    let p = w.enqueue("reader_mount", mount(&s)).unwrap();
    w.pump();
    let init = w.posted();
    w.send(&init, 1, json!({"kind":"attached","bridge":1}));
    drop(p);
    w.pump();
    assert_eq!(w.last()["kind"], "destroy");
    let b = w.binding();
    assert_eq!(w.dispatch.disconnect(&mut w.host, 0), Err(ApiError::Busy));
    assert!(w.sessions.open_permit().is_err());
    assert_eq!(
        w.enqueue("reader_poll", json!({"reply":null})).err(),
        Some(UNAVAILABLE)
    );
    w.host.destroyed(b);
    w.stop();
}

#[test]
fn platform_rejection_releases_admission_and_lost_cleanup_disables_the_original_lease() {
    let mut w = Window::new(Platform::Ios);
    let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let post = w.post.clone();
    w.dispatch
        .ready(&mut w.host, 0, move |task| {
            match count.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
                0 | 3 => Err(UNAVAILABLE),
                _ => post.try_send(task).map_err(|_| ApiError::Busy),
            }
        })
        .unwrap();
    assert_eq!(
        w.enqueue("reader_poll", json!({"reply":null})).err(),
        Some(UNAVAILABLE)
    );
    assert_eq!(w.poll(), json!([]));
    let s = w.open();
    let p = w.enqueue("reader_mount", mount(&s)).unwrap();
    w.pump();
    let init = w.posted();
    w.send(&init, 1, json!({"kind":"attached","bridge":1}));
    drop(p);
    assert!(w.sessions.open_permit().is_err());
    w.host.tick();
    assert_eq!(w.last()["kind"], "destroy");
    w.stop();
}

#[test]
fn late_mount_and_unmount_are_not_delivered_to_a_reloaded_window() {
    for mount_reply in [true, false] {
        let mut w = Window::start(Platform::Android);
        let s = w.open();
        let pending = if mount_reply {
            let pending = w.enqueue("reader_mount", mount(&s)).unwrap();
            w.pump();
            let init = w.posted();
            w.send(&init, 1, json!({"kind":"attached","bridge":1}));
            pending
        } else {
            let id = w.attach(&s);
            let pending = w
                .enqueue("reader_unmount", json!({"current":id,"capture":false}))
                .unwrap();
            w.pump();
            let binding = w.binding();
            w.host.destroyed(binding);
            pending
        };
        let owner = w.sessions.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        w.dispatch.clear(move || tx.send(owner.clear()).unwrap());
        assert_eq!(rx.recv_timeout(LIMIT).unwrap(), Some(0));
        assert_eq!(finish(pending), Err(ApiError::SessionClosed));
        w.pump();
        w.stop();
    }
}

#[test]
fn load_preserves_null_and_empty_query_and_stale_updates_never_reach_the_port() {
    let mut w = Window::start(Platform::Ios);
    let s = w.open();
    let mut id = w.load(&s);
    for (n, query, suffix) in [(1, Value::Null, ""), (2, json!(""), "?")] {
        let mut next = page(&s);
        next["theme"]["requestId"] = json!(n + 1);
        next["query"] = query;
        let old = id.clone();
        id = w
            .call(
                "reader_update",
                json!({"current":old,"seq":2*n,"change":{"kind":"load","page":next}}),
            )
            .unwrap();
        assert_eq!(id["doc"], n + 1);
        assert_eq!(id["bind"], old["bind"]);
        let before = w.host.native_port().actions.len();
        assert_eq!(
            w.call("reader_update", layout(&old, 2 * n + 1, false)),
            Err(ApiError::SessionClosed)
        );
        assert_eq!(
            w.call("reader_update", layout(&id, 2 * n, false)),
            Err(ApiError::InvalidInput)
        );
        assert_eq!(w.host.native_port().actions.len(), before);
        assert_eq!(
            w.call("reader_update", layout(&id, 2 * n + 1, false)),
            Ok(id.clone())
        );
        let b = w.binding();
        w.host.layout_ready(b, 2 * n + 1);
        assert_eq!(w.posted()["url"], format!("{}index.htm{suffix}", s.base));
    }
    w.stop();
}

#[test]
fn expired_view_handoff_does_not_mount_when_the_platform_resumes() {
    let mut w = Window::start(Platform::Ios);
    let s = w.open();
    let pending = wait(w.enqueue("reader_mount", mount(&s)).unwrap());
    assert_eq!(pending.recv_timeout(LIMIT).unwrap(), Err(UNAVAILABLE));
    w.pump();
    assert!(w.host.native_port().actions.is_empty());
    w.attach(&s);
    w.stop();
}
