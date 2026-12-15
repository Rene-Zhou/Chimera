//! WP4.1r 评审回归。所有期限由 Native::now 驱动，慢事务通过屏障显式放行。
use super::*;
use std::sync::Barrier;

fn theme(n: u32) -> Value {
    json!({"kind":"theme","theme":{"css":"","requestId":n,"remap":null},"background":"#123abc"})
}

fn before_show(h: &mut Host, s: &Session, reveal: bool) {
    let mut r = mount(s);
    if reveal {
        r.page.reveal = Some(InitialReveal {
            request_id: Serial(9),
            highlight: true,
        });
    }
    h.attach(r);
    h.load(1);
    h.loading(None);
    h.content(ready(json!("")));
    h.state(json!({"phase":"ready","match":true}));
    h.drain();
}

fn shown() -> Value {
    json!({"phase":"shown","via":"target","reveal":"none"})
}

fn rejected_rebind(reload: bool) {
    let (mut h, s) = fixture(Platform::Android);
    h.visible(&s);
    let old = h.binding();
    h.adapter.reject = Some("rebind");
    if reload {
        h.navigating(old, &h.adapter.url.clone());
    } else {
        assert!(matches!(
            h.change(3, json!({"kind":"load","page":page(&s,2)})),
            Err(ApiError::ContentUnavailable)
        ));
    }
    assert_eq!(h.count("destroy"), 1);
    assert!(h.reader.host.read().unwrap().view.is_none());
    assert!(matches!(h.mount(0, mount(&s)), Err(ApiError::Busy)));
    h.destroyed(old);
    h.adapter.reject = None;
    h.attach(mount(&s));
    h.destroyed(old);
    assert!(h.change(1, layout(false)).is_ok());
    h.stop();
}

#[test]
fn rejected_document_rebind_removes_original_view() {
    rejected_rebind(false);
}

#[test]
fn rejected_reload_rebind_removes_original_view() {
    rejected_rebind(true);
}

#[test]
fn focus_loss_keeps_completed_hide_while_waiting_for_theme() {
    let (mut h, s) = fixture(Platform::Ios);
    before_show(&mut h, &s, false);
    h.change(2, theme(2)).unwrap();
    h.content(ack(1));
    h.state(shown());
    let id = h.change(3, json!({"kind":"layout","layout":null})).unwrap();
    h.layout_ready(h.binding(), 3);
    h.focus(0, false).unwrap();
    assert_eq!(
        h.drain(),
        json!([{"kind":"layout","current":id,"seq":3,"visible":false}])
    );
    assert_eq!(h.drain(), json!([]));
    h.stop();
}

#[test]
fn focus_loss_drops_visible_and_superseded_layouts() {
    let (mut h, s) = fixture(Platform::Android);
    h.visible(&s);
    h.focus(0, false).unwrap();
    let events = h.drain();
    assert!(
        events
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["kind"] != "layout")
    );
    for seq in [3, 4] {
        h.change(seq, json!({"kind":"layout","layout":null}))
            .unwrap();
        h.layout_ready(h.binding(), seq);
    }
    h.focus(0, false).unwrap();
    assert_eq!(
        h.drain(),
        json!([{"kind":"layout","current":h.id(),"seq":4,"visible":false}])
    );
    h.stop();
}

#[test]
fn in_flight_parent_show_waits_for_latest_theme_once() {
    let (mut h, s) = fixture(Platform::Ios);
    before_show(&mut h, &s, false);
    h.change(2, theme(2)).unwrap();
    h.content(ack(1));
    h.state(shown());
    h.state(shown());
    assert_eq!(h.count("destroy"), 0, "单次揭页先于最新主题确认不能销毁");
    assert_eq!(h.drain(), json!([]));
    assert!(h.change(3, layout(true)).is_err());
    h.layout_ready(h.binding(), 3);
    assert_eq!(h.count("apply"), 1);
    h.advance(4999);
    h.content(ack(2));
    let batch = h.drain();
    assert_eq!(batch.as_array().unwrap().len(), 2);
    assert_eq!(batch[0]["state"], shown());
    assert_eq!(batch[1]["message"], ack(2));
    assert!(batch[0]["seq"].as_u64() < batch[1]["seq"].as_u64());
    h.state(shown());
    h.change(3, layout(true)).unwrap();
    assert_eq!(h.drain(), json!([]));
    h.layout_ready(h.binding(), 3);
    h.layout_ready(h.binding(), 3);
    let events = h.drain();
    assert_eq!(events.as_array().unwrap().len(), 1);
    assert_eq!(events[0]["visible"], true);
    h.stop();
}

#[test]
fn theme_crossing_initial_location_keeps_found_and_degraded_distinct() {
    for result in ["found", "not-found", "timeout"] {
        let (mut h, s) = fixture(Platform::Android);
        before_show(&mut h, &s, true);
        h.change(2, theme(2)).unwrap();
        h.content(ack(1));
        if result == "timeout" {
            h.advance(3000);
        } else {
            h.content(json!({"type":"revealResult","payload":{"requestId":9,"found":result=="found","resolvedBy":if result=="found" {"quote"} else {"none"}}}));
        }
        let state = json!({"phase":if result=="found" {"shown"} else {"degraded"},"via":"target","reveal":result});
        h.state(state.clone());
        assert_eq!(h.count("destroy"), 0, "定位结果与主题交错 {result}");
        assert!(
            !h.drain()
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["kind"] == "state")
        );
        assert!(h.change(3, layout(true)).is_err());
        h.content(ack(2));
        assert_eq!(h.drain()[0]["state"], state);
        h.change(3, layout(true)).unwrap();
        h.layout_ready(h.binding(), 3);
        assert_eq!(h.drain()[0]["visible"], true);
        h.stop();
    }
}

#[test]
fn stale_theme_cannot_bypass_deadline_or_pending_measurement() {
    let (mut h, s) = fixture(Platform::Ios);
    before_show(&mut h, &s, false);
    h.content(ack(1));
    h.state(shown());
    h.change(2, layout(true)).unwrap();
    h.change(3, theme(2)).unwrap();
    h.layout_ready(h.binding(), 2);
    assert_eq!(h.count("apply"), 1, "过期布局不应启用交互");
    assert_eq!(h.count("destroy"), 0);
    h.content(ack(2));
    h.change(4, layout(true)).unwrap();
    h.layout_ready(h.binding(), 4);
    assert_eq!(h.count("apply"), 2);
    h.stop();
}

#[test]
fn missing_latest_ack_never_publishes_parent_show() {
    let (mut h, s) = fixture(Platform::Ios);
    before_show(&mut h, &s, false);
    h.change(2, theme(2)).unwrap();
    h.content(ack(1));
    h.state(shown());
    h.advance(4999);
    assert_eq!(h.count("destroy"), 0);
    assert_eq!(h.drain(), json!([]));
    h.advance(1);
    h.content(ack(2));
    assert_eq!(h.count("destroy"), 1);
    h.destroyed(h.binding());
    let batch = h.drain();
    assert_eq!(batch.as_array().unwrap().len(), 1);
    assert_eq!(batch[0]["kind"], "closed");
    h.stop();
}

#[test]
fn delayed_show_and_theme_are_local_to_doc_and_load() {
    let (mut h, s) = fixture(Platform::Android);
    before_show(&mut h, &s, false);
    h.change(2, theme(2)).unwrap();
    h.content(ack(1));
    h.state(shown());
    let old = h.binding();
    h.change(3, json!({"kind":"load","page":page(&s,3)}))
        .unwrap();
    h.load(4);
    h.loading(None);
    h.content(ready(json!("")));
    h.state(json!({"phase":"ready","match":true}));
    let seq = h.active.as_ref().unwrap().parent_seq;
    h.parent(old, seq + 1, 1, Some(1), Parent::Content(wire(ack(2))));
    h.parent(old, seq + 2, 1, Some(1), Parent::State(wire(shown())));
    h.content(ack(3));
    assert!(h.change(5, layout(true)).is_err());
    h.loading(Some(2));
    h.content(ready(json!("")));
    h.state(json!({"phase":"ready","match":false}));
    h.change(5, json!({"kind":"confirm"})).unwrap();
    h.upstream(Some(1), Parent::Content(wire(ack(3))));
    h.upstream(Some(1), Parent::State(wire(shown())));
    assert!(h.change(6, layout(true)).is_err());
    h.content(ack(3));
    assert!(h.change(6, layout(true)).is_err());
    h.state(json!({"phase":"shown","via":"confirm","reveal":"none"}));
    h.change(6, layout(true)).unwrap();
    h.layout_ready(h.binding(), 6);
    let batch = h.drain();
    assert!(
        batch
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["current"] == json!(h.id()))
    );
    h.stop();
}

#[test]
fn destroy_rejection_is_retried_without_spinning_or_premature_remount() {
    let (mut h, s) = fixture(Platform::Android);
    h.attach(mount(&s));
    let old = h.binding();
    h.adapter.reject = Some("destroy");
    let done = h.begin(true);
    assert_eq!(h.adapter.destroy_attempts, 1);
    h.adapter.reject = None;
    for _ in 0..100 {
        h.tick();
    }
    assert_eq!(h.adapter.destroy_attempts, 1);
    h.advance(100);
    assert_eq!(h.count("destroy"), 1, "平台恢复后必须能重新接收销毁请求");
    assert!(matches!(h.mount(0, mount(&s)), Err(ApiError::Busy)));
    assert_eq!(h.finish(done), json!({"position":"none"}));
    h.attach(mount(&s));
    h.lost(old);
    h.destroyed(old);
    h.advance(2000);
    assert_eq!(h.count("destroy"), 1);
    assert!(h.change(1, layout(false)).is_ok());
    h.stop();
}

#[test]
fn persistent_destroy_rejection_times_out_but_retains_removal_barrier() {
    let (mut h, s) = fixture(Platform::Ios);
    h.attach(mount(&s));
    let b = h.binding();
    h.adapter.reject = Some("destroy");
    let done = h.begin(true);
    h.advance(999);
    assert!(done.try_recv().is_err());
    h.advance(1);
    assert!(
        matches!(done.try_recv(), Ok(Err(ApiError::ContentUnavailable))),
        "销毁未获接收不能永久占用调用方"
    );
    let n = h.adapter.destroy_attempts;
    for _ in 0..100 {
        h.tick();
    }
    assert_eq!(h.adapter.destroy_attempts, n);
    assert!(matches!(h.mount(0, mount(&s)), Err(ApiError::Busy)));
    assert_eq!(h.drain(), json!([]));
    h.adapter.reject = None;
    h.advance(1000);
    assert_eq!(h.count("destroy"), 1);
    h.destroyed(b);
    h.destroyed(b);
    assert_eq!(h.drain().as_array().unwrap().len(), 1);
    h.attach(mount(&s));
    h.stop();
}

#[test]
fn accepted_destroy_without_confirmation_drops_position_at_original_deadline() {
    let (mut h, s) = fixture(Platform::Ios);
    h.visible(&s);
    let b = h.binding();
    let p = h.reader.submit(b, 1, "GET", &h.adapter.url, None).unwrap();
    p.wait_ready(SECOND).unwrap();
    let done = h.begin(true);
    assert_eq!(h.reader.claim_head(p.ticket).unwrap().status(), 403);
    h.advance(150);
    h.content(position());
    h.upstream(Some(1), Parent::Unloaded(End::Captured));
    h.advance(849);
    assert_eq!(h.count("destroy"), 1);
    assert!(done.try_recv().is_err());
    h.advance(1);
    assert!(
        matches!(done.try_recv(), Ok(Err(ApiError::ContentUnavailable))),
        "未确认移除时不能成功交付取位或无限等待"
    );
    assert!(matches!(h.mount(0, mount(&s)), Err(ApiError::Busy)));
    assert_eq!(h.drain(), json!([]));
    h.destroyed(b);
    assert_eq!(h.drain()[0]["kind"], "closed");
    h.attach(mount(&s));
    h.destroyed(b);
    h.lost(b);
    assert!(h.change(1, layout(false)).is_ok());
    h.stop();
}

// 等待超时仅用于让修复前堵住的测试能退出。业务期限全部通过可控时钟触发。
fn with_preview_write(h: Host, s: Arc<Session>, work: impl FnOnce(&mut Host, &Session) + Send) {
    let sessions = h.sessions.clone();
    let writing = s.clone();
    let start = Barrier::new(2);
    let release = Barrier::new(2);
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            sessions.while_current(0, Some(&writing), || {
                start.wait();
                release.wait();
                Ok(())
            })
        });
        start.wait();
        let view = scope.spawn(move || {
            let mut h = h;
            work(&mut h, &s);
            tx.send(()).unwrap();
            h.stop();
        });
        let result = rx.recv_timeout(Duration::from_secs(2));
        release.wait();
        writer.join().unwrap().unwrap();
        view.join().unwrap();
        assert!(result.is_ok(), "视图调度被 while_current 慢事务阻塞");
    });
}

#[test]
fn slow_first_write_does_not_block_unmount_or_revoke_late_bytes() {
    let (mut h, s) = fixture(Platform::Ios);
    h.visible(&s);
    with_preview_write(h, s, |h, _| {
        let b = h.binding();
        let p = h.reader.submit(b, 1, "GET", &h.adapter.url, None).unwrap();
        p.wait_ready(SECOND).unwrap();
        assert_eq!(h.reader.claim_head(p.ticket).unwrap().status(), 200);
        let rx = h.begin(false);
        assert!(h.reader.read_chunk(p.ticket, &mut [0; 8]).is_none());
        assert!(h.reader.submit(b, 2, "GET", &h.adapter.url, None).is_err());
        h.upstream(Some(1), Parent::Unloaded(End::None));
        assert_eq!(h.finish(rx), json!({"position":"none"}));
    });
}

#[test]
fn slow_first_write_allows_switch_reload_and_timed_revocation() {
    let (mut h, s) = fixture(Platform::Android);
    h.visible(&s);
    with_preview_write(h, s, |h, s| {
        let old = h.binding();
        let p = h
            .reader
            .submit(old, 1, "GET", &h.adapter.url, None)
            .unwrap();
        p.wait_ready(SECOND).unwrap();
        h.change(3, json!({"kind":"load","page":page(s,2)}))
            .unwrap();
        assert_eq!(h.reader.claim_head(p.ticket).unwrap().status(), 403);
        h.load(4);
        h.loading(None);
        h.loading(Some(2));
        let newer = h.binding();
        let fresh = h
            .reader
            .submit(newer, 1, "GET", &h.adapter.url, None)
            .unwrap();
        fresh.wait_ready(SECOND).unwrap();
        h.change(5, layout(false)).unwrap();
        h.advance(1000);
        assert_eq!(h.count("destroy"), 1);
        assert_eq!(h.reader.claim_head(fresh.ticket).unwrap().status(), 403);
        h.destroyed(newer);
    });
}

#[test]
fn destroy_retries_are_bounded_and_recovery_targets_only_the_old_instance() {
    let (mut h, s) = fixture(Platform::Ios);
    h.attach(mount(&s));
    let old = h.binding();
    h.adapter.reject = Some("destroy");
    let rx = h.begin(true);
    h.advance(1000);
    assert!(matches!(
        rx.try_recv(),
        Ok(Err(ApiError::ContentUnavailable))
    ));
    let attempts = h.adapter.destroy_attempts;
    for _ in 0..20 {
        h.advance(1000);
    }
    assert_eq!(attempts, h.adapter.destroy_attempts);
    h.adapter.reject = None;
    h.removal_ready(old);
    h.removal_ready(old);
    assert_eq!(h.count("destroy"), 1);
    h.destroyed(old);
    h.attach(mount(&s));
    h.removal_ready(old);
    h.destroyed(old);
    h.advance(5000);
    assert_eq!(h.count("destroy"), 1);
    h.stop();
}

#[test]
fn real_preview_commit_precedes_close_or_clear_while_view_and_resources_still_progress() {
    use crate::library::{Intent, Library};
    use chimera_locator::Locator;
    use chimera_store::Store;

    for reload in [false, true] {
        let (mut h, s) = fixture(Platform::Android);
        let sessions = h.sessions.clone();
        let store = Arc::new(Store::open(std::path::Path::new(":memory:")).unwrap());
        let dir = tempfile::tempdir().unwrap();
        let library = Library::new(store.clone(), sessions.clone(), dir.path().to_owned());
        let saved = s.book.saved(false).unwrap();
        library.register(saved.clone()).unwrap();
        let request = library.begin(Intent::Preview(s.book.id.clone())).unwrap();
        let prepared = library.prepare(request, saved).unwrap();
        library.commit_with_toc(prepared, None, Some(&s)).unwrap();
        h.visible(&s);
        let b = h.binding();
        let p = h.reader.submit(b, 1, "GET", &h.adapter.url, None).unwrap();
        p.wait_ready(SECOND).unwrap();
        let deferred = h.reader.submit(b, 2, "GET", &h.adapter.url, None).unwrap();
        deferred.wait_ready(SECOND).unwrap();

        let page = Locator::page(s.book.id.clone(), "/index.htm");
        let (inside, entered) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        let (order, received) = mpsc::channel();
        let start_close = Barrier::new(2);
        std::thread::scope(|scope| {
            let committed = order.clone();
            let (book, db, writer, locator) =
                (s.clone(), store.clone(), library.clone(), page.clone());
            let transaction = scope.spawn(move || {
                writer.consume_preview(&book.token, &book.book.id, |revision, path| {
                    inside.send(()).unwrap();
                    wait.recv().unwrap();
                    assert!(db.set_first_read_position(revision, path, &locator)?);
                    committed.send("commit").unwrap();
                    Ok(())
                })
            });
            entered.recv_timeout(SECOND).unwrap();
            let revoke = scope.spawn(|| {
                start_close.wait();
                if reload {
                    assert_eq!(sessions.clear(), Some(0));
                } else {
                    sessions.close(&s.token).unwrap();
                }
                order.send("revoke").unwrap();
            });
            start_close.wait();
            // 在撤销与首次提交互斥的同时，视图不应排在等待写事务的撤销后面。
            let (view, finished) = mpsc::sync_channel(1);
            let active = &mut h;
            let delivery = scope.spawn(move || {
                active.tick();
                assert!(active.change(3, layout(false)).is_ok());
                assert_eq!(active.reader.claim_head(p.ticket).unwrap().status(), 200);
                assert!(matches!(
                    active.reader.read_chunk(p.ticket, &mut [0; 8]),
                    Some(Read::Ready(8))
                ));
                view.send(()).unwrap();
            });
            let progress = finished.recv_timeout(Duration::from_secs(2));
            release.send(()).unwrap();
            transaction.join().unwrap().unwrap();
            revoke.join().unwrap();
            delivery.join().unwrap();
            assert!(progress.is_ok());
        });
        assert_eq!(received.try_recv().unwrap(), "commit");
        assert_eq!(received.try_recv().unwrap(), "revoke");
        assert_eq!(store.position(&s.book.id).unwrap(), Some(page));
        assert!(store.books().unwrap()[0].last_opened_at.is_some());
        assert_eq!(h.reader.claim_head(deferred.ticket).unwrap().status(), 403);
        assert!(h.reader.read_chunk(p.ticket, &mut [0; 8]).is_none());
        assert!(matches!(
            library.consume_preview(&s.token, &s.book.id, |_, _| panic!("撤销后不得再写入")),
            Err(ApiError::SessionClosed)
        ));
        h.tick();
        assert_eq!(h.count("destroy"), 1);
        h.stop();
    }
}

#[test]
fn waiting_for_theme_does_not_delay_a_native_hide_confirmation() {
    let (mut h, s) = fixture(Platform::Ios);
    before_show(&mut h, &s, false);
    h.change(2, theme(2)).unwrap();
    h.content(ack(1));
    h.state(shown());
    h.content(position());
    let id = h.change(3, json!({"kind":"layout","layout":null})).unwrap();
    h.layout_ready(h.binding(), 3);
    assert_eq!(
        h.drain(),
        json!([{"kind":"layout","current":id,"seq":3,"visible":false}])
    );
    h.advance(3000);
    assert_eq!(h.drain(), json!([]));
    h.content(ack(2));
    let batch = h.drain();
    assert_eq!(batch[0]["state"], shown());
    assert_eq!(batch[1]["message"], position());
    assert_eq!(batch[2]["message"], ack(2));
    assert_eq!(batch.as_array().unwrap().len(), 3);
    h.stop();
}
