use super::*;
use crate::tests::sample;
use std::sync::Barrier;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(5);

fn window(platform: Platform) -> Arc<Sessions> {
    let mut window = match platform {
        Platform::Ios => Sessions::for_platform("ios", true),
        Platform::Android => Sessions::for_platform("android", false),
    };
    window.dev_origin = Some("http://localhost:5173".into());
    Arc::new(window)
}

fn reader(window: &Sessions, platform: Platform) -> Reader {
    Reader::with_host(platform, window.registry.clone()).unwrap()
}

fn open(window: &Sessions, file: &str) -> Arc<Session> {
    window
        .open(sample(file), window.open_permit().unwrap(), None)
        .unwrap()
}

fn request(
    reader: &Reader,
    binding: Binding,
    session: &Session,
    number: u64,
    path: &str,
) -> Ticket {
    let pending = reader
        .submit(
            binding,
            number,
            "GET",
            &format!("{}{path}", session.base),
            None,
        )
        .unwrap();
    pending.wait_ready(LIMIT).unwrap();
    pending.ticket
}

#[test]
fn only_a_matching_live_reader_can_confirm_readiness() {
    for platform in [Platform::Ios, Platform::Android] {
        let sessions = window(platform);
        let other = window(platform);
        let wrong = reader(
            &sessions,
            if platform == Platform::Ios {
                Platform::Android
            } else {
                Platform::Ios
            },
        );
        assert!(matches!(
            wrong.adapter_ready(&sessions, 0),
            Err(ApiError::ContentUnavailable)
        ));
        wrong.shutdown().join().unwrap();

        let backend = reader(&sessions, platform);
        assert!(matches!(
            sessions.open_permit(),
            Err(ApiError::ContentUnavailable)
        ));
        assert!(matches!(
            backend.adapter_ready(&other, 0),
            Err(ApiError::ContentUnavailable)
        ));
        assert!(matches!(
            backend.adapter_ready(&sessions, 1),
            Err(ApiError::SessionClosed)
        ));
        let lease = backend.adapter_ready(&sessions, 0).unwrap();
        assert!(matches!(
            backend.adapter_ready(&sessions, 0),
            Err(ApiError::Busy)
        ));
        assert!(matches!(
            sessions.open(sample("anchors.chm"), 0, None),
            Err(ApiError::ContentUnavailable)
        ));
        assert!(matches!(
            other.open(sample("anchors.chm"), sessions.open_permit().unwrap(), None),
            Err(ApiError::ContentUnavailable)
        ));
        drop(lease);
        assert!(matches!(
            sessions.open_permit(),
            Err(ApiError::ContentUnavailable)
        ));
        backend.shutdown().join().unwrap();
    }
}

#[test]
fn benchmark_default_page_is_readable_only_through_the_native_binding() {
    use std::path::{Path, PathBuf};

    let path = std::env::var_os("CHIMERA_BENCHMARK_CHM")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("CHIMERA_CORPUS_C")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/corpus-c")
                })
                .join("DND.26.09.13.chm")
        });
    if !path.is_file() {
        return;
    }
    let book = Arc::new(Book::open(&path).unwrap());
    let mut page = book.default_page().unwrap();
    page.fragment = None;
    let resource = page.url("").unwrap();
    for platform in [Platform::Ios, Platform::Android] {
        let sessions = window(platform);
        let backend = reader(&sessions, platform);
        let _lease = backend.adapter_ready(&sessions, 0).unwrap();
        let session = sessions
            .open(book.clone(), sessions.open_permit().unwrap(), None)
            .unwrap();
        let url = page.url(&session.base).unwrap();
        assert!(!sessions.allows_navigation(&url));
        let req = Request::builder().uri(url).body(Vec::new()).unwrap();
        assert_eq!(sessions.serve(MAIN, &req, false).status(), 501);
        let binding = backend.bind(0, &session).unwrap();
        let ticket = request(&backend, binding, &session, 1, &resource);
        assert_eq!(backend.claim_head(ticket).unwrap().status(), 200);
        assert!(matches!(
            backend.read_chunk(ticket, &mut [0; 16]),
            Some(Poll::Ready(16))
        ));
        backend.release(ticket);
        sessions.close(&session.token).unwrap();
        backend.shutdown().join().unwrap();
    }
}

#[test]
fn native_pages_use_only_reader_origins_and_no_desktop_cache() {
    for platform in [Platform::Ios, Platform::Android] {
        let sessions = window(platform);
        let backend = reader(&sessions, platform);
        let _lease = backend.adapter_ready(&sessions, 0).unwrap();
        let session = open(&sessions, "basic-utf8.chm");
        assert!(Arc::ptr_eq(
            &session,
            &sessions.get(&session.token).unwrap()
        ));
        assert!(Arc::ptr_eq(
            &session.book,
            &sessions.book(&session.book.id).unwrap().unwrap()
        ));
        assert_eq!(
            session.base,
            base_url(
                &session.book.id,
                &session.token,
                platform == Platform::Android
            )
        );
        // Reader 另行收紧响应头。也直接验证会话内服务的策略，避免这层遮蔽配置错误。
        let content = session.service.serve("index.htm", None, None);
        assert!(
            content
                .headers
                .contains(&("Content-Security-Policy".into(), csp(&platform.ancestors()),))
        );
        let view = backend.bind(0, &session).unwrap();
        for (i, path) in ["index.htm?", "_chimera/bridge.js"].into_iter().enumerate() {
            let url = format!("{}{path}", session.base);
            assert!(!sessions.allows_navigation(&url));
            let req = Request::builder().uri(url).body(Vec::new()).unwrap();
            let refused = sessions.serve(MAIN, &req, false);
            assert_eq!(refused.status(), 501);
            assert!(refused.body().is_empty());
            let ticket = request(&backend, view, &session, i as u64 + 1, path);
            let response = backend.claim_head(ticket).unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            let policy = response.headers()[header::CONTENT_SECURITY_POLICY]
                .to_str()
                .unwrap();
            assert!(policy.contains("worker-src 'none'"));
            assert!(!policy.contains("localhost:5173"));
            assert!(!policy.contains("tauri"));
            match platform {
                Platform::Ios => assert!(
                    policy.contains("frame-ancestors chimera-reader://localhost chm://localhost")
                ),
                Platform::Android => assert!(!policy.contains("frame-ancestors")),
            }
            let mut bytes = [0; MAX_CHUNK];
            let Some(Poll::Ready(n)) = backend.read_chunk(ticket, &mut bytes) else {
                panic!()
            };
            if i == 0 {
                assert!(
                    std::str::from_utf8(&bytes[..n])
                        .unwrap()
                        .contains("Signal Station")
                );
            } else {
                assert!(n > 0);
                assert_eq!(&bytes[..n], &bridge(false).body);
            }
            backend.release(ticket);
        }
        assert!(session.pages.lock().unwrap().is_empty());
        sessions.close(&session.token).unwrap();
        assert!(backend.submit(view, 3, "GET", &session.base, None).is_err());
        assert!(sessions.open_permit().is_ok());
        backend.shutdown().join().unwrap();
    }
}

#[test]
fn late_cross_book_registration_rechecks_the_source_and_capacity() {
    let sessions = window(Platform::Ios);
    let backend = reader(&sessions, Platform::Ios);
    let _lease = backend.adapter_ready(&sessions, 0).unwrap();
    let source = open(&sessions, "cross-book-a.chm");
    let target = sample("cross-book-b.chm");
    let permit = sessions.open_permit().unwrap();
    let sibling = sessions
        .open(
            source.book.clone(),
            sessions.open_permit().unwrap(),
            Some(&source),
        )
        .unwrap();
    sessions.close(&source.token).unwrap();
    assert!(matches!(
        sessions.open(target.clone(), permit, Some(&source)),
        Err(ApiError::SessionClosed)
    ));
    for _ in 1..MAX_SESSIONS {
        sessions
            .open(
                sibling.book.clone(),
                sessions.open_permit().unwrap(),
                Some(&sibling),
            )
            .unwrap();
    }
    assert!(matches!(
        sessions.open(
            target.clone(),
            sessions.open_permit().unwrap(),
            Some(&sibling)
        ),
        Err(ApiError::Busy)
    ));
    assert!(sessions.book(&target.id).unwrap().is_none());
    assert!(sessions.get(&sibling.token).is_ok());
    backend.shutdown().join().unwrap();
}

#[test]
fn reload_rejects_old_permits_and_late_lease_drop() {
    let sessions = window(Platform::Android);
    let backend = reader(&sessions, Platform::Android);
    let old = backend.adapter_ready(&sessions, 0).unwrap();
    let pending = sessions.open_permit().unwrap();
    let source = open(&sessions, "anchors.chm");
    let binding = backend.bind(0, &source).unwrap();
    let ticket = request(&backend, binding, &source, 1, "index.htm");
    assert_eq!(sessions.clear(), Some(0));
    assert_eq!(backend.claim_head(ticket).unwrap().status(), 403);
    assert!(matches!(
        sessions.open_permit(),
        Err(ApiError::ContentUnavailable)
    ));
    assert!(matches!(
        backend.adapter_ready(&sessions, 0),
        Err(ApiError::SessionClosed)
    ));
    let fresh = backend.adapter_ready(&sessions, 1).unwrap();
    let current = open(&sessions, "anchors.chm");
    drop(old);
    assert!(matches!(
        sessions.open(source.book.clone(), pending, None),
        Err(ApiError::SessionClosed)
    ));
    assert!(matches!(
        sessions.get(&source.token),
        Err(ApiError::SessionClosed)
    ));
    assert!(sessions.get(&current.token).is_ok());
    let view = backend.bind(1, &current).unwrap();
    backend.unbind(binding);
    let live = request(&backend, view, &current, 1, "index.htm");
    assert_eq!(backend.claim_head(live).unwrap().status(), 200);
    drop(fresh);
    assert!(backend.read_chunk(live, &mut [0; 4]).is_none());
    backend.shutdown().join().unwrap();
}

#[test]
fn rechecking_the_same_reader_never_revives_a_previous_lease() {
    let sessions = window(Platform::Ios);
    let backend = reader(&sessions, Platform::Ios);
    let first = backend.adapter_ready(&sessions, 0).unwrap();
    let permit = sessions.open_permit().unwrap();
    let old = open(&sessions, "basic-utf8.chm");
    first.invalidate();
    first.retired.recv_timeout(LIMIT).unwrap();
    let second = backend.adapter_ready(&sessions, 0).unwrap();
    let current = open(&sessions, "basic-utf8.chm");
    drop(first);
    assert!(matches!(
        sessions.open(old.book.clone(), permit, None),
        Err(ApiError::ContentUnavailable)
    ));
    assert_eq!(
        sessions.commit_open(
            Some(&Opening {
                session: &old,
                permit: sessions.open_permit().unwrap(),
                source: None
            }),
            || panic!("失效会话不得登记书库")
        ),
        Err::<(), _>(ApiError::SessionClosed)
    );
    assert!(sessions.get(&current.token).is_ok());
    let view = backend.bind(0, &current).unwrap();
    let pending = request(&backend, view, &current, 1, "index.htm");
    drop(second);
    assert_eq!(backend.claim_head(pending).unwrap().status(), 403);
    backend.shutdown().join().unwrap();
}

#[test]
fn disconnection_fences_inflight_opens_even_when_window_generation_is_reused() {
    for platform in [Platform::Android, Platform::Ios] {
        let sessions = window(platform);
        let previous = reader(&sessions, platform);
        let old = previous.adapter_ready(&sessions, 0).unwrap();
        let a = open(&sessions, "cross-book-a.chm");
        let captured = Barrier::new(2);
        let (resume, paused) = mpsc::sync_channel(1);
        std::thread::scope(|scope| {
            let window = &sessions;
            let ready = &captured;
            let late = scope.spawn(move || {
                let permit = window.open_permit().unwrap();
                ready.wait();
                paused.recv_timeout(LIMIT).unwrap();
                window.open(sample("cross-book-b.chm"), permit, None)
            });
            captured.wait();
            let retained = previous.resources.clone();
            let worker = previous.shutdown();
            assert!(matches!(
                sessions.open_permit(),
                Err(ApiError::ContentUnavailable)
            ));
            assert!(sessions.book(&a.book.id).unwrap().is_none());
            drop(retained);
            worker.join().unwrap();
            old.retired.recv_timeout(LIMIT).unwrap();
            let next = reader(&sessions, platform);
            let _lease = next.adapter_ready(&sessions, 0).unwrap();
            let current = open(&sessions, "cross-book-a.chm");
            old.invalidate();
            drop(old);
            resume.send(()).unwrap();
            assert!(matches!(
                late.join().unwrap(),
                Err(ApiError::ContentUnavailable)
            ));
            assert!(matches!(
                sessions.open(a.book.clone(), sessions.open_permit().unwrap(), Some(&a)),
                Err(ApiError::SessionClosed)
            ));
            assert!(sessions.get(&current.token).is_ok());
            assert_eq!(sessions.registry.read().unwrap().sessions.records.len(), 1);
            next.shutdown().join().unwrap();
        });
    }
}

impl Sessions {
    pub(crate) fn mobile_test_window() -> Arc<Self> {
        window(Platform::Android)
    }

    // 命令测试使用同一注册表和工作线程。返回的收尾操作仅在测试后台执行。
    pub(crate) fn connect_test_reader(self: &Arc<Self>) -> impl FnOnce() + use<> {
        let backend = reader(self, Platform::Android);
        let lease = backend
            .adapter_ready(self, self.generation().unwrap())
            .unwrap();
        move || {
            lease.invalidate();
            lease.retired.recv_timeout(LIMIT).unwrap();
            backend.shutdown().join().unwrap();
        }
    }
}

#[test]
fn loss_stops_delivery_without_waiting_for_an_admitted_first_write() {
    use crate::library::{Intent, Library};
    use chimera_locator::Locator;
    use chimera_store::Store;

    let sessions = window(Platform::Android);
    let backend = reader(&sessions, Platform::Android);
    let lease = backend.adapter_ready(&sessions, 0).unwrap();
    let session = open(&sessions, "basic-utf8.chm");
    let store = Arc::new(Store::open(std::path::Path::new(":memory:")).unwrap());
    let library = Library::new(store.clone(), sessions.clone(), Default::default());
    let saved = session.book.saved(false).unwrap();
    library.register(saved.clone()).unwrap();
    let preview = library.begin(Intent::Preview(saved.id.clone())).unwrap();
    let prepared = library.prepare(preview, saved).unwrap();
    library
        .commit_open(
            prepared,
            None,
            &Opening {
                session: &session,
                permit: sessions.open_permit().unwrap(),
                source: None,
            },
        )
        .unwrap();

    let view = backend.bind(0, &session).unwrap();
    let sent = request(&backend, view, &session, 1, "index.htm");
    let pending = request(&backend, view, &session, 2, "index.htm");
    assert_eq!(backend.claim_head(sent).unwrap().status(), 200);
    let locator = Locator::page(session.book.id.clone(), "/index.htm");
    let entered = Barrier::new(2);
    let release = Barrier::new(2);
    let (finished, wait) = mpsc::sync_channel(1);
    std::thread::scope(|scope| {
        let transaction = scope.spawn(|| {
            library.consume_preview(&session.token, &session.book.id, |revision, path| {
                entered.wait();
                release.wait();
                assert!(store.set_first_read_position(revision, path, &locator)?);
                Ok(())
            })
        });
        entered.wait();
        let window = &sessions;
        let source = &session;
        let reader = &backend;
        let adapter = scope.spawn(move || {
            lease.invalidate();
            assert_eq!(lease.retired.try_recv(), Err(mpsc::TryRecvError::Empty));
            assert!(matches!(
                window.open_permit(),
                Err(ApiError::ContentUnavailable)
            ));
            assert!(matches!(
                window.get(&source.token),
                Err(ApiError::SessionClosed)
            ));
            assert!(window.book(&source.book.id).unwrap().is_none());
            assert!(
                window
                    .registry
                    .read()
                    .unwrap()
                    .sessions
                    .records
                    .contains_key(&source.token)
            );
            assert_eq!(reader.claim_head(pending).unwrap().status(), 403);
            assert!(reader.read_chunk(sent, &mut [0; 8]).is_none());
            assert!(reader.submit(view, 3, "GET", &source.base, None).is_err());
            finished.send(lease).unwrap();
        });
        // 即使断言失败，也须先放行写线程。
        let result = wait.recv_timeout(LIMIT);
        release.wait();
        transaction.join().unwrap().unwrap();
        adapter.join().unwrap();
        let lease = result.expect("适配器失效不能等待首次写入");
        lease.retired.recv_timeout(LIMIT).unwrap();
    });
    assert!(
        sessions
            .registry
            .read()
            .unwrap()
            .sessions
            .records
            .is_empty()
    );
    assert_eq!(store.position(&session.book.id).unwrap(), Some(locator));
    assert!(store.books().unwrap()[0].last_opened_at.is_some());
    assert!(matches!(
        library.consume_preview(&session.token, &session.book.id, |_, _| panic!()),
        Err(ApiError::SessionClosed)
    ));
    backend.shutdown().join().unwrap();
}

fn waiting_open(case: &str) {
    use crate::library::{Intent, Library};
    use chimera_locator::Locator;
    use chimera_store::Store;

    let window = window(Platform::Android);
    let reader = reader(&window, Platform::Android);
    let lease = reader.adapter_ready(&window, 0).unwrap();
    let store = Arc::new(Store::open(std::path::Path::new(":memory:")).unwrap());
    let library = Library::new(store.clone(), window.clone(), Default::default());
    let first = open(&window, "basic-utf8.chm");
    let saved = first.book.saved(false).unwrap();
    library.register(saved.clone()).unwrap();
    let request = library.begin(Intent::Preview(saved.id.clone())).unwrap();
    let preview = library.prepare(request, saved).unwrap();
    library
        .commit_with_toc(preview, None, Some(&first))
        .unwrap();

    let permit = window.open_permit().unwrap();
    let target = window
        .open(sample("anchors.chm"), permit.clone(), None)
        .unwrap();
    let book = target.book.saved(case != "preview").unwrap();
    if case != "new" {
        let mut old = target.book.saved(false).unwrap();
        old.title = "原登记".into();
        if case == "move" {
            old.path = old.path.with_file_name("old.chm");
        }
        library.register(old).unwrap();
    }
    let before = store.books().unwrap().into_iter().find(|b| b.id == book.id);
    let intent = match case {
        "preview" => Intent::Preview(book.id.clone()),
        "known" => Intent::Open(Some(book.id.clone())),
        _ => Intent::Open(None),
    };
    let pending = library
        .prepare(library.begin(intent).unwrap(), book)
        .unwrap();
    let locator = Locator::page(first.book.id.clone(), "/index.htm");
    let (locked, held) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let (waiting, queued) = mpsc::channel();
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let paused = paused;
            library.consume_preview(&first.token, &first.book.id, |revision, path| {
                locked.send(()).unwrap();
                paused.recv_timeout(LIMIT).unwrap();
                assert!(store.set_first_read_position(revision, path, &locator)?);
                Ok(())
            })
        });
        held.recv_timeout(LIMIT).unwrap();
        let opening = scope.spawn(|| {
            let origin = Opening {
                session: &target,
                permit,
                source: None,
            };
            window.check_open(&origin)?;
            waiting.send(()).unwrap();
            library.commit_open(pending, None, &origin)
        });
        queued.recv_timeout(LIMIT).unwrap();
        lease.invalidate();
        resume.send(()).unwrap();
        writer.join().unwrap().unwrap();
        assert!(opening.join().unwrap().is_err());
    });
    lease.retired.recv_timeout(LIMIT).unwrap();
    reader.shutdown().join().unwrap();
    assert_eq!(store.position(&first.book.id).unwrap(), Some(locator));
    let after = store.books().unwrap();
    assert!(
        after
            .iter()
            .find(|b| b.id == first.book.id)
            .unwrap()
            .last_opened_at
            .is_some()
    );
    assert!(
        after.into_iter().find(|b| b.id == target.book.id) == before,
        "失效后仍写入书库 {case}"
    );
}

#[test]
fn transaction_waiting_open_cannot_add() {
    waiting_open("new");
}
#[test]
fn transaction_waiting_open_cannot_touch_recents() {
    waiting_open("known");
}
#[test]
fn transaction_waiting_open_cannot_relocate() {
    waiting_open("move");
}
#[test]
fn transaction_waiting_preview_cannot_register() {
    waiting_open("preview");
}

#[cfg(all(unix, not(target_os = "android")))]
impl Sessions {
    pub(crate) fn lose_test_reader(&self) {
        retire(&self.registry, |_| true);
    }
}
