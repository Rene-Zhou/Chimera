//! 用 A 层 CHM 和可撤销的模拟文件服务覆盖真实书库、哈希和检索路径。

use super::*;
use crate::library::{Intent, Library};
use crate::protocol::Sessions;
use crate::search::{Jobs, Status};
use std::io::{Seek, SeekFrom};
use std::sync::Mutex;

const A: &str = "c204c3fe-93f1-48d6-8677-9868d06c8d5f";
const B: &str = "9a6482e4-f9be-4a20-bf80-e39610bbd0fd";

fn sample(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/chm-built/chmcmd")
        .join(name)
}

#[derive(Default)]
struct Files {
    paths: HashMap<String, PathBuf>,
    kept: HashSet<String>,
    forgotten: Vec<String>,
    discarded: Vec<String>,
    broken_snapshot: bool,
    fail_commit: bool,
    fail_discard: bool,
    staging: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
    #[cfg(feature = "mobile-reader-runtime")]
    committing: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
}

#[derive(Clone, Default)]
struct Provider(Arc<Mutex<Files>>);

impl NativeFiles for Provider {
    fn stage(&mut self, selection: Selection) -> ApiResult<String> {
        let (id, path) = selection;
        let mut files = self.0.lock().unwrap();
        files.paths.insert(id.into(), path);
        if let Some((entered, resume)) = files.staging.take() {
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        Ok(id.into())
    }

    fn open(&mut self, handle: &str) -> ApiResult<File> {
        let files = self.0.lock().unwrap();
        let path = files.paths.get(handle).ok_or(ApiError::Io)?;
        Ok(File::open(path)?)
    }

    fn commit(&mut self, handle: &str) -> ApiResult<()> {
        let mut files = self.0.lock().unwrap();
        #[cfg(feature = "mobile-reader-runtime")]
        if let Some((entered, resume)) = files.committing.take() {
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        if files.fail_commit {
            return Err(ApiError::Io);
        }
        files.kept.insert(handle.into());
        Ok(())
    }

    fn discard(&mut self, handle: &str) -> ApiResult<()> {
        let mut files = self.0.lock().unwrap();
        assert!(!files.kept.contains(handle));
        if files.fail_discard {
            return Err(ApiError::Io);
        }
        files.paths.remove(handle);
        files.discarded.push(handle.into());
        Ok(())
    }

    fn forget(&mut self, handle: &str) -> ApiResult<()> {
        let mut files = self.0.lock().unwrap();
        assert!(files.kept.remove(handle));
        files.paths.remove(handle);
        files.forgotten.push(handle.into());
        Ok(())
    }

    fn kept_handles(&mut self) -> ApiResult<Vec<String>> {
        let files = self.0.lock().unwrap();
        if files.broken_snapshot {
            return Err(ApiError::Io);
        }
        Ok(files.kept.iter().cloned().collect())
    }
}

fn setup(provider: &Provider, db: &Path, root: &Path) -> (Host, Library, Arc<Sessions>) {
    let store = Arc::new(Store::open(db).unwrap());
    let files = Host::start(store.clone(), Box::new(provider.clone())).unwrap();
    let sessions = Arc::new(Sessions::default());
    let library =
        Library::new(store, sessions.clone(), root.to_owned()).with_android_files(files.clone());
    (files, library, sessions)
}

fn add(host: &Host, library: &Library, path: &Path, expected: Option<BookId>) -> ApiResult<Book> {
    let request = library.begin(Intent::Add(expected))?;
    let book = host.open(path)?;
    let prepared = library.prepare(request, book.saved(false)?)?;
    library.commit(prepared)?;
    Ok(book)
}

fn flush(host: &Host) {
    host.call(|_| Ok(())).unwrap();
}

#[cfg(feature = "mobile-reader-runtime")]
impl Host {
    pub(crate) fn test_picker(store: Arc<Store>) -> Self {
        Self::start(store, Box::new(Provider::default())).unwrap()
    }

    pub(crate) fn test_pick(&self, id: &'static str) -> ApiResult<PathBuf> {
        self.stage((id, sample("basic-utf8.chm")))
    }

    pub(crate) fn test_pending(&self) -> usize {
        self.call(|worker| Ok(worker.pending.len())).unwrap()
    }
}

#[test]
fn opaque_reference_is_exact_and_never_a_native_path() {
    let path = format!("android-saf:{A}.chm");
    assert_eq!(
        Handle::parse(Path::new(&path)).unwrap().path(),
        Path::new(&path)
    );
    for invalid in [
        "content://some.provider/book".to_owned(),
        "/data/local/private.chm".to_owned(),
        format!("./{path}"),
        format!("{path}/"),
        path.to_uppercase(),
        path.replace("-48d6", "-18d6"),
        path.replace("-8677", "-0677"),
        format!("{path}\0"),
        format!("android-saf:{}.chm", "a".repeat(36)),
    ] {
        assert!(Handle::parse(Path::new(&invalid)).is_err());
    }
}

#[test]
fn positioned_reads_share_no_cursor_and_check_end_and_overflow() {
    let path = sample("basic-utf8.chm");
    let mut file = File::open(path).unwrap();
    let mut observer = file.try_clone().unwrap();
    file.seek(SeekFrom::Start(19)).unwrap();
    let source = Source::new(file, None).unwrap();
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                let mut bytes = [0; 4];
                source.read_at(0, &mut bytes).unwrap();
                assert_eq!(&bytes, b"ITSF");
                for offset in [source.len() - 1, u64::MAX] {
                    assert_eq!(
                        source.read_at(offset, &mut bytes).unwrap_err().kind(),
                        io::ErrorKind::UnexpectedEof
                    );
                }
            });
        }
    });
    assert_eq!(observer.stream_position().unwrap(), 19);
}

#[test]
fn failed_or_unused_selections_never_register_or_replace_a_book() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, library, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let path = host.stage((A, sample("basic-utf8.chm"))).unwrap();
    let id = add(&host, &library, &path, None).unwrap().id;
    let wrong = host.stage((B, sample("anchors.chm"))).unwrap();
    assert!(matches!(
        add(&host, &library, &wrong, Some(id.clone())),
        Err(ApiError::InvalidInput)
    ));
    flush(&host);
    assert!(host.open(&wrong).is_err());
    assert_eq!(host.open(&path).unwrap().id, id);
    let unused = host.stage((B, sample("anchors.chm"))).unwrap();
    host.abandon(&unused);
    flush(&host);
    assert!(host.open(&unused).is_err());
    provider.0.lock().unwrap().fail_commit = true;
    let failed = host.stage((B, sample("anchors.chm"))).unwrap();
    assert!(matches!(
        add(&host, &library, &failed, None),
        Err(ApiError::Io)
    ));
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().discarded, [B, B, B]);
    assert_eq!(library.snapshot().unwrap().0[0].path, path);
}

#[test]
fn restart_reopens_verified_book_and_search_reports_changes_or_revocation() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("db");
    let (path, id) = {
        let (host, library, _) = setup(&provider, &db, temp.path());
        let path = host.stage((A, sample("basic-utf8.chm"))).unwrap();
        let id = add(&host, &library, &path, None).unwrap().id;
        flush(&host);
        (path, id)
    };
    let (host, library, sessions) = setup(&provider, &db, temp.path());
    assert_eq!(host.open(&path).unwrap().id, id);
    let search = || {
        let jobs = Arc::new(Jobs::default());
        let generation = sessions.generation().unwrap();
        let request = serde_json::from_value(serde_json::json!({
            "scope":{"type":"library"}, "query":"brass shutter", "exact":true, "limit":5
        }))
        .unwrap();
        let job = jobs
            .start(request, &sessions, &library, generation)
            .unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match jobs.status(&job, generation).unwrap() {
                Status::Finished { result } => break serde_json::to_value(result).unwrap(),
                Status::Running { .. } if Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                _ => panic!("书库检索失败"),
            }
        }
    };
    assert_eq!(search()["groups"][0]["hits"][0]["path"], "/beacon.htm");
    provider
        .0
        .lock()
        .unwrap()
        .paths
        .insert(A.into(), sample("anchors.chm"));
    assert!(matches!(host.open(&path), Err(ApiError::InvalidInput)));
    assert_eq!(search()["unavailable_books"], serde_json::json!([id]));
    provider.0.lock().unwrap().paths.remove(A);
    assert!(matches!(host.open(&path), Err(ApiError::Io)));
    assert_eq!(search()["unavailable_books"], serde_json::json!([id]));
    assert!(provider.0.lock().unwrap().forgotten.is_empty());
}

#[test]
fn relocation_and_removal_wait_for_reader_and_search_snapshot() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, library, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let first = host.stage((A, sample("basic-utf8.chm"))).unwrap();
    let reader = add(&host, &library, &first, None).unwrap();
    let (books, search) = library.snapshot().unwrap();
    let next = host.stage((B, sample("basic-utf8.chm"))).unwrap();
    let second = add(&host, &library, &next, Some(reader.id.clone())).unwrap();
    drop(reader);
    flush(&host);
    assert!(provider.0.lock().unwrap().forgotten.is_empty());
    assert!(host.open(&first).is_err());
    assert_eq!(search.open(&books[0]).unwrap().id, second.id);
    drop(search);
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().forgotten, [A]);
    library.remove(&second.id).unwrap();
    flush(&host);
    assert!(host.open(&next).is_err());
    assert_eq!(provider.0.lock().unwrap().forgotten, [A]);
    drop(second);
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().forgotten, [A, B]);
    assert!(sample("basic-utf8.chm").is_file());
}

#[test]
fn lost_picker_reply_expires_and_forged_references_never_reach_the_provider() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, _, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let path = host.stage((A, sample("basic-utf8.chm"))).unwrap();
    host.call(|worker| {
        worker.expire(Instant::now() + PICK_TTL);
        Ok(())
    })
    .unwrap();
    assert!(matches!(host.open(&path), Err(ApiError::NotFound)));
    assert!(matches!(
        host.open(&Handle::new(B).unwrap().path()),
        Err(ApiError::NotFound)
    ));
    assert_eq!(provider.0.lock().unwrap().discarded, [A]);
}

#[test]
fn crash_recovery_preserves_incomplete_snapshots_and_forgets_only_the_orphan() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("db");
    let path = {
        let (host, library, _) = setup(&provider, &db, temp.path());
        let path = host.stage((A, sample("basic-utf8.chm"))).unwrap();
        drop(add(&host, &library, &path, None).unwrap());
        flush(&host);
        path
    };
    {
        let mut files = provider.0.lock().unwrap();
        // 上个进程在原生 commit 后、写入书库之前退出。
        files.kept.insert(B.into());
        files.broken_snapshot = true;
    }
    let (host, _, _) = setup(&provider, &db, temp.path());
    flush(&host);
    assert!(provider.0.lock().unwrap().forgotten.is_empty());
    provider.0.lock().unwrap().broken_snapshot = false;
    host.collect();
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().forgotten, [B]);
    assert!(host.open(&path).is_ok());
}

#[test]
fn recheck_during_commit_then_rejected_registration_preserves_the_active_reader() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, library, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let first = host.stage((A, sample("basic-utf8.chm"))).unwrap();
    let id = add(&host, &library, &first, None).unwrap().id;
    let second = host.stage((B, sample("basic-utf8.chm"))).unwrap();
    let request = library.begin(Intent::Add(Some(id.clone()))).unwrap();
    let reader = host.open(&second).unwrap();
    let prepared = library
        .prepare(request, reader.saved(false).unwrap())
        .unwrap();
    library.remove(&id).unwrap();
    // 书库版本已过期，原生 commit 仍可能成功。读取者存活时任何对账都不能抢先释放。
    assert!(matches!(library.commit(prepared), Err(ApiError::NotFound)));
    host.collect();
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().forgotten, [A]);
    assert!(reader.source_unchanged());
    drop(reader);
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().forgotten, [A, B]);
}

#[test]
fn readding_while_old_snapshot_is_alive_keeps_the_new_selection() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, library, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let first = host.stage((A, sample("basic-utf8.chm"))).unwrap();
    let id = add(&host, &library, &first, None).unwrap().id;
    let (_, snapshot) = library.snapshot().unwrap();
    library.remove(&id).unwrap();
    let second = host.stage((B, sample("basic-utf8.chm"))).unwrap();
    drop(add(&host, &library, &second, Some(id.clone())).unwrap());
    drop(snapshot);
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().forgotten, [A]);
    assert_eq!(host.open(&second).unwrap().id, id);
}

fn view_queue() -> (Arc<Views>, Arc<crate::OpenRequests>) {
    let queue = Arc::new(crate::OpenRequests::default());
    (Views::new(queue.clone()), queue)
}

fn take_file(queue: &crate::OpenRequests) -> PathBuf {
    let requests = queue.drain();
    assert!(queue.drain().is_empty());
    let [crate::open_requests::OpenRequest::File { path }] = requests.as_slice() else {
        panic!("应只交付一次文件请求")
    };
    assert_eq!(
        serde_json::to_value(&requests[0]).unwrap(),
        serde_json::json!({"type":"file","path":format!("android-saf:{A}.chm")})
    );
    path.clone()
}

#[test]
fn view_checks_before_delivery_and_binds_identity_without_registering() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, library, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let (views, queue) = view_queue();
    views
        .begin()
        .unwrap()
        .import(&host, (A, sample("basic-utf8.chm")));
    let path = take_file(&queue);
    provider
        .0
        .lock()
        .unwrap()
        .paths
        .insert(A.into(), sample("anchors.chm"));
    assert!(matches!(host.open(&path), Err(ApiError::InvalidInput)));
    flush(&host);
    assert!(host.open(&path).is_err());
    assert!(library.snapshot().unwrap().0.is_empty());
    assert_eq!(provider.0.lock().unwrap().discarded, [A]);

    // 模拟正文关闭时 open_book 的 abandon 分支。
    views
        .begin()
        .unwrap()
        .import(&host, (A, sample("basic-utf8.chm")));
    let path = take_file(&queue);
    host.abandon(&path);
    flush(&host);
    assert!(host.open(&path).is_err());
    assert!(provider.0.lock().unwrap().kept.is_empty());
    assert_eq!(provider.0.lock().unwrap().discarded, [A, A]);
}

#[test]
fn view_failures_only_report_error_codes_and_reclaim_staged_files() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, _, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let (views, queue) = view_queue();
    let invalid = temp.path().join("private.chm");
    std::fs::write(&invalid, b"invalid CHM").unwrap();
    for (file, code) in [(invalid, "book"), (temp.path().join("absent"), "not_found")] {
        views.begin().unwrap().import(&host, (A, file));
        flush(&host);
        assert_eq!(
            serde_json::to_value(queue.drain()).unwrap(),
            serde_json::json!([{"type":"rejected","error":{"code":code}}])
        );
        assert!(provider.0.lock().unwrap().paths.is_empty());
    }
}

#[test]
fn view_deadline_is_checked_while_the_next_copy_is_blocked() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, _, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let (views, queue) = view_queue();
    views
        .begin()
        .unwrap()
        .import(&host, (A, sample("basic-utf8.chm")));
    let deadline = host
        .call(|worker| Ok(worker.pending[&Handle::new(A)?].deadline))
        .unwrap();
    queue.url("file:///tmp/other.chm");

    let (entered, wait) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    provider.0.lock().unwrap().staging = Some((entered, paused));
    let requests = std::thread::scope(|scope| {
        scope.spawn(|| {
            views
                .begin()
                .unwrap()
                .import(&host, (B, sample("anchors.chm")))
        });
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        let batch = queue.drain_with_clock(|| deadline);
        resume.send(()).unwrap();
        batch
    });
    assert!(matches!(requests.as_slice(),
        [crate::open_requests::OpenRequest::File { path }] if path == Path::new("/tmp/other.chm")));
    host.call(move |worker| {
        worker.expire(deadline);
        Ok(())
    })
    .unwrap();
    assert_eq!(provider.0.lock().unwrap().discarded, [A]);
    assert!(matches!(queue.drain().as_slice(),
        [crate::open_requests::OpenRequest::File { path }] if path == &Handle::new(B).unwrap().path()));
    views.close(&host);
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().discarded, [A, B]);
}

#[test]
fn view_expiry_reclaims_queued_evicted_and_drained_requests() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, _, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let (views, queue) = view_queue();
    for case in 0..3 {
        views
            .begin()
            .unwrap()
            .import(&host, (A, sample("basic-utf8.chm")));
        if case == 1 {
            for i in 0..64 {
                queue.url(&format!("file:///tmp/{i}.chm"));
            }
        } else if case == 2 {
            take_file(&queue);
        }
        host.call(|worker| {
            worker.expire(Instant::now() + PICK_TTL);
            Ok(())
        })
        .unwrap();
        assert_eq!(queue.drain().len(), if case == 1 { 64 } else { 0 });
        assert!(provider.0.lock().unwrap().paths.is_empty());
    }
}

#[test]
fn closing_views_preserves_picks_and_committed_books() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, library, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let (views, queue) = view_queue();
    let picked = host.stage((B, sample("anchors.chm"))).unwrap();
    views
        .begin()
        .unwrap()
        .import(&host, (A, sample("basic-utf8.chm")));
    views.close(&host);
    assert!(queue.drain().is_empty());
    let saved = add(&host, &library, &picked, None).unwrap();
    views
        .begin()
        .unwrap()
        .import(&host, (A, sample("basic-utf8.chm")));
    let drained = take_file(&queue);
    views.close(&host);
    assert!(host.open(&drained).is_err());
    assert_eq!(host.open(&picked).unwrap().id, saved.id);
    assert_eq!(provider.0.lock().unwrap().discarded, [A, A]);
}

#[test]
fn close_before_or_during_stage_invalidates_only_that_generation() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, _, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let (views, queue) = view_queue();
    let late = views.begin().unwrap();
    views.close(&host);
    late.import(&host, (A, sample("anchors.chm")));
    assert!(provider.0.lock().unwrap().discarded.is_empty());

    let (entered, wait) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    provider.0.lock().unwrap().staging = Some((entered, paused));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            views
                .begin()
                .unwrap()
                .import(&host, (A, sample("anchors.chm")))
        });
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        views.close(&host);
        resume.send(()).unwrap();
    });
    assert!(queue.drain().is_empty());
    assert_eq!(provider.0.lock().unwrap().discarded, [A]);
    views
        .begin()
        .unwrap()
        .import(&host, (A, sample("basic-utf8.chm")));
    let path = take_file(&queue);
    let book = host.open(&path).unwrap();
    assert!(host.open(&path).is_err());
    views.close(&host);
    assert!(book.source_unchanged());
    drop(book);
    flush(&host);
    assert_eq!(provider.0.lock().unwrap().discarded, [A, A]);
}

#[test]
fn late_verification_after_close_or_expiry_cannot_publish_or_restore_a_handle() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, _, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let (views, queue) = view_queue();
    for close in [true, false] {
        let import = views.begin().unwrap();
        let staged = import.stage(&host, (A, sample("basic-utf8.chm"))).unwrap();
        assert!(queue.drain().is_empty());
        if close {
            views.close(&host);
        } else {
            host.call(|worker| {
                worker.expire(Instant::now() + PICK_TTL);
                Ok(())
            })
            .unwrap();
        }
        flush(&host);
        assert!(provider.0.lock().unwrap().paths.is_empty());
        import.verify(&host, staged);
        assert!(queue.drain().is_empty());
        assert!(host.open(&Handle::new(A).unwrap().path()).is_err());
    }
    assert_eq!(provider.0.lock().unwrap().discarded, [A, A]);
}

#[test]
fn failed_discard_retries_without_reauthorizing_the_view() {
    let provider = Provider::default();
    let temp = tempfile::tempdir().unwrap();
    let (host, _, _) = setup(&provider, &temp.path().join("db"), temp.path());
    let (views, queue) = view_queue();
    views
        .begin()
        .unwrap()
        .import(&host, (A, sample("basic-utf8.chm")));
    provider.0.lock().unwrap().fail_discard = true;
    views.close(&host);
    assert!(queue.drain().is_empty());
    assert!(host.open(&Handle::new(A).unwrap().path()).is_err());
    provider.0.lock().unwrap().fail_discard = false;
    host.call(|worker| {
        worker.expire(Instant::now() + PICK_TTL);
        Ok(())
    })
    .unwrap();
    assert_eq!(provider.0.lock().unwrap().discarded, [A]);
}

#[cfg(feature = "mobile-reader-runtime")]
#[test]
fn transaction_lost_while_committing_saf_does_not_publish_and_collects_orphan() {
    blocked_saf_commit(false);
}

#[cfg(feature = "mobile-reader-runtime")]
#[test]
fn transaction_source_closed_while_committing_saf_rejects_cross_book_registration() {
    blocked_saf_commit(true);
}

#[cfg(feature = "mobile-reader-runtime")]
fn blocked_saf_commit(close_source: bool) {
    let provider = Provider::default();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let host = Host::start(store.clone(), Box::new(provider.clone())).unwrap();
    let sessions = Sessions::mobile_test_window();
    let stop = sessions.connect_test_reader();
    let library = Library::new(store.clone(), sessions.clone(), PathBuf::new())
        .with_android_files(host.clone());
    let path = host.test_pick(A).unwrap();
    let permit = sessions.open_permit().unwrap();
    let source = close_source.then(|| {
        sessions
            .open(crate::tests::sample("anchors.chm"), permit.clone(), None)
            .unwrap()
    });
    let request = library
        .begin(if close_source {
            Intent::CrossBook
        } else {
            Intent::Open(None)
        })
        .unwrap();
    let book = host.open(&path).unwrap();
    let pending = library.prepare(request, book.saved(true).unwrap()).unwrap();
    let session = sessions
        .open(Arc::new(book), permit.clone(), source.as_deref())
        .unwrap();
    let (entered, wait) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    provider.0.lock().unwrap().committing = Some((entered, paused));
    std::thread::scope(|scope| {
        let open = scope.spawn(|| {
            library.commit_open(
                pending,
                None,
                &crate::protocol::Opening {
                    session: &session,
                    permit,
                    source: source.as_deref(),
                },
            )
        });
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        if let Some(source) = &source {
            sessions.close(&source.token).unwrap();
        } else {
            sessions.lose_test_reader();
        }
        resume.send(()).unwrap();
        assert_eq!(
            open.join().unwrap().err(),
            Some(if close_source {
                ApiError::SessionClosed
            } else {
                ApiError::ContentUnavailable
            })
        );
    });
    stop();
    drop(session);
    flush(&host);
    assert!(
        store.books().unwrap().is_empty(),
        "文件提交期间失联却仍登记"
    );
    let files = provider.0.lock().unwrap();
    assert!(files.kept.is_empty());
    assert_eq!(files.forgotten, [A]);
    assert!(files.discarded.is_empty());
}

#[cfg(feature = "mobile-reader-runtime")]
#[test]
fn transaction_rechecks_after_activity_before_saf_commit() {
    use crate::protocol::Opening;
    let provider = Provider::default();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    let host = Host::start(store.clone(), Box::new(provider.clone())).unwrap();
    let sessions = Sessions::mobile_test_window();
    let stop = sessions.connect_test_reader();
    let library = Library::new(store.clone(), sessions.clone(), PathBuf::new())
        .with_android_files(host.clone());
    let first = host.test_pick(A).unwrap();
    let book = add(&host, &library, &first, None).unwrap();
    let permit = sessions.open_permit().unwrap();
    let request = library.begin(Intent::Preview(book.id.clone())).unwrap();
    let prepared = library
        .prepare(request, book.saved(false).unwrap())
        .unwrap();
    let home = sessions.open(Arc::new(book), permit.clone(), None).unwrap();
    library
        .commit_open(
            prepared,
            None,
            &Opening {
                session: &home,
                permit: permit.clone(),
                source: None,
            },
        )
        .unwrap();
    let request = library.begin(Intent::Open(None)).unwrap();
    let other = host.stage((B, sample("anchors.chm"))).unwrap();
    let book = host.open(&other).unwrap();
    let pending = library.prepare(request, book.saved(true).unwrap()).unwrap();
    let target = sessions.open(Arc::new(book), permit.clone(), None).unwrap();
    let opening = Opening {
        session: &target,
        permit,
        source: None,
    };
    let page = chimera_locator::Locator::page(home.book.id.clone(), "/index.htm");
    let (reached, wait) = mpsc::channel();
    std::thread::scope(|scope| {
        let mut task = None;
        library
            .consume_preview(&home.token, &home.book.id, |revision, path| {
                task = Some(scope.spawn(|| {
                    sessions.check_open(&opening)?;
                    reached.send(()).unwrap();
                    library.commit_open(pending, None, &opening)
                }));
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                sessions.lose_test_reader();
                assert!(store.set_first_read_position(revision, path, &page)?);
                Ok(())
            })
            .unwrap();
        assert_eq!(
            task.unwrap().join().unwrap().err(),
            Some(ApiError::ContentUnavailable)
        );
    });
    stop();
    drop(target);
    flush(&host);
    assert_eq!(store.position(&home.book.id).unwrap(), Some(page));
    assert_eq!(store.books().unwrap().len(), 1);
    let files = provider.0.lock().unwrap();
    assert_eq!(files.kept, HashSet::from([A.into()]));
    assert_eq!(files.discarded, [B]);
    assert!(files.forgotten.is_empty());
}
