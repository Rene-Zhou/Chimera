use std::ops::Range;
use std::time::Duration;

use chimera_chm::{ContainerRead, Entry, Section};

use super::*;
use crate::tests::sample;

const TIMEOUT: Duration = Duration::from_secs(5);

// 只为合成测试登记会话，不改变 Sessions::open 的平台条件。
fn register(reader: &Reader, book: Arc<Book>, container: Arc<dyn ContainerRead>) -> Arc<Session> {
    let token = random_token().unwrap();
    let base = base_url(&book.id, &token, reader.platform == Platform::Android);
    let service = ContentService::new(
        container,
        ServeOptions {
            book: book.id.clone(),
            book_encoding: book.document_encoding,
            path_encoding: book.path_encoding,
            origin_base: base.clone(),
            inject_theme: false,
            frame_ancestors: reader.platform.ancestors(),
        },
    );
    let session = Arc::new(Session {
        token: token.clone(),
        base,
        book,
        service,
        pages: Mutex::default(),
    });
    reader
        .host
        .write()
        .unwrap()
        .sessions
        .records
        .insert(token, session.clone());
    session
}

fn fixture(reader: &Reader, name: &str) -> Arc<Session> {
    let book = sample(name);
    register(reader, book.clone(), book.chm.container().clone())
}

fn submit(reader: &Reader, binding: Binding, id: u64, session: &Session, path: &str) -> Pending {
    reader
        .submit(binding, id, "GET", &format!("{}{path}", session.base), None)
        .unwrap()
}

fn wait(pending: Pending) -> Ticket {
    pending.ready.recv_timeout(TIMEOUT).unwrap();
    pending.ticket
}

fn collect(reader: &Reader, pending: Pending) -> Response<Vec<u8>> {
    let ticket = pending.ticket;
    let head = head(reader, &pending);
    assert!(reader.claim_head(ticket).is_none());
    let mut body = Vec::new();
    let mut chunk = [0; 13];
    loop {
        let n = pull(reader, &pending, &mut chunk);
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    reader.release(ticket);
    head.map(|()| body)
}

#[test]
fn both_readers_serve_real_pages_and_only_the_bundled_bridge() {
    for platform in [Platform::Ios, Platform::Android] {
        let reader = Reader::start(platform).unwrap();
        let session = fixture(&reader, "basic-utf8.chm");
        let binding = reader.bind(0, &session).unwrap();
        let get = |id, path| collect(&reader, submit(&reader, binding, id, &session, path));
        let page = get(1, "index.htm");
        assert_eq!(page.status(), StatusCode::OK);
        let html = std::str::from_utf8(page.body()).unwrap();
        assert!(html.contains("Signal Station"));
        assert!(html.contains(&format!("{}_chimera/bridge.js", session.base)));
        let headers = page.headers();
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        let csp = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        for directive in [
            "sandbox allow-scripts",
            "connect-src 'none'",
            "worker-src 'none'",
        ] {
            assert!(csp.contains(directive));
        }
        assert!(csp.contains(&format!("frame-src {}", session.base)));
        assert!(csp.contains(&format!("default-src {}", session.base)));
        match platform {
            Platform::Ios => assert!(
                csp.split("; ")
                    .any(|d| d == "frame-ancestors chimera-reader://localhost chm://localhost")
            ),
            Platform::Android => assert!(!csp.contains("frame-ancestors")),
        }
        let script = get(2, "_chimera/bridge.js");
        let bundled = bridge(false);
        assert_eq!(script.status().as_u16(), bundled.status);
        assert_eq!(script.body(), &bundled.body);
        assert_eq!(get(3, "missing.htm").status(), StatusCode::NOT_FOUND);
        let reserved = get(4, "_chimera/theme.css");
        assert_eq!(reserved.status(), StatusCode::FORBIDDEN);
        assert!(reserved.body().is_empty());
        assert!(session.pages.lock().unwrap().is_empty());
    }
}

#[test]
fn raw_query_survives_until_content_lookup_and_paths_use_the_book_index() {
    let reader = Reader::start(Platform::Android).unwrap();
    let session = fixture(&reader, "path-tolerance.chm");
    let binding = reader.bind(0, &session).unwrap();
    for (id, suffix, expected) in [
        (1, "", None),
        (2, "?", Some("")),
        (3, "?a=%2f%23+b#location", Some("a=%2f%23+b")),
    ] {
        let uri = format!("{}GUIDE/mixed%20case.HTM{suffix}", session.base);
        let request = parse_request(&session, "GET", &uri, None).unwrap();
        assert_eq!(request.uri().query(), expected);
        let response = collect(
            &reader,
            reader.submit(binding, id, "GET", &uri, None).unwrap(),
        );
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            std::str::from_utf8(response.body())
                .unwrap()
                .contains("Field Note")
        );
    }
}

#[test]
fn binary_head_matches_partial_get_and_html_ignores_range() {
    let reader = Reader::start(Platform::Ios).unwrap();
    let session = fixture(&reader, "anchors.chm");
    let binding = reader.bind(0, &session).unwrap();
    let request = |id, method, path, range| {
        let uri = format!("{}{path}", session.base);
        collect(
            &reader,
            reader
                .submit(binding, id, method, &uri, Some(range))
                .unwrap(),
        )
    };
    let partial = request(1, "GET", "tall.png", "bytes=1-2");
    assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(partial.body(), b"PN");
    assert_eq!(partial.headers()[header::CONTENT_LENGTH], "2");
    assert_eq!(partial.headers()[header::ACCEPT_RANGES], "bytes");
    assert!(
        partial.headers()[header::CONTENT_RANGE]
            .to_str()
            .unwrap()
            .starts_with("bytes 1-2/")
    );
    let head = request(2, "HEAD", "tall.png", "bytes=1-2");
    assert_eq!(head.status(), partial.status());
    assert_eq!(head.headers(), partial.headers());
    assert!(head.body().is_empty());
    let invalid = request(3, "GET", "tall.png", "bytes=10-5");
    assert_eq!(invalid.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert!(
        invalid.headers()[header::CONTENT_RANGE]
            .to_str()
            .unwrap()
            .starts_with("bytes */")
    );
    assert!(invalid.body().is_empty());
    let page = request(4, "GET", "chapter.htm", "bytes=0-5");
    assert_eq!(page.status(), StatusCode::OK);
    assert!(
        std::str::from_utf8(page.body())
            .unwrap()
            .contains("after-image")
    );
    let unsupported = request(5, "POST", "chapter.htm", "bytes=0-5");
    assert_eq!(unsupported.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert!(unsupported.body().is_empty());
}

#[test]
fn one_view_even_for_two_sessions_of_the_same_book() {
    let reader = Reader::start(Platform::Android).unwrap();
    let first = fixture(&reader, "basic-utf8.chm");
    let second = register(
        &reader,
        first.book.clone(),
        first.book.chm.container().clone(),
    );
    let a = reader.bind(0, &first).unwrap();
    assert!(reader.bind(0, &second).is_err());
    let old = wait(submit(&reader, a, 1, &first, "index.htm"));
    reader.unbind(a);
    let b = reader.bind(0, &second).unwrap();
    assert_ne!(a.instance, b.instance);
    let new = wait(submit(&reader, b, 1, &second, "index.htm"));
    reader.unbind(a);
    assert_eq!(
        reader.claim_head(old).unwrap().status(),
        StatusCode::FORBIDDEN
    );
    reader.release(old);
    assert_eq!(reader.claim_head(new).unwrap().status(), StatusCode::OK);
    assert!(matches!(
        reader.submit(b, 2, "GET", &format!("{}index.htm", first.base), None),
        Err(StatusCode::FORBIDDEN)
    ));
    reader.close(&first);
    assert_eq!(reader.read_chunk(new, &mut [0; 8]), Some(Poll::Ready(8)));
    reader.close(&second);
    assert_eq!(reader.read_chunk(new, &mut [0; 8]), None);
    assert!(reader.bind(0, &second).is_err());
}

#[test]
fn switching_books_and_reloading_revoke_heads_and_open_streams() {
    let reader = Reader::start(Platform::Ios).unwrap();
    let first = fixture(&reader, "cross-book-a.chm");
    let second = fixture(&reader, "cross-book-b.chm");
    let a = reader.bind(0, &first).unwrap();
    let old = wait(submit(&reader, a, 1, &first, "index.htm"));
    reader.claim_head(old).unwrap();
    reader.unbind(a);
    let b = reader.bind(0, &second).unwrap();
    assert_eq!(reader.read_chunk(old, &mut [0; 8]), None);
    let html = collect(&reader, submit(&reader, b, 1, &second, "index.htm"));
    assert!(std::str::from_utf8(html.body()).unwrap().contains("port-b"));
    let queued = wait(submit(&reader, b, 2, &second, "index.htm"));
    let stream = wait(submit(&reader, b, 3, &second, "index.htm"));
    reader.claim_head(stream).unwrap();
    assert_eq!(reader.clear().unwrap(), 0);
    assert_eq!(
        reader.claim_head(queued).unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(reader.read_chunk(stream, &mut [0; 8]), None);
    assert!(reader.bind(1, &second).is_err());
    let reopened = fixture(&reader, "cross-book-b.chm");
    assert!(reader.bind(0, &reopened).is_err());
    let c = reader.bind(1, &reopened).unwrap();
    let page = collect(&reader, submit(&reader, c, 1, &reopened, "index.htm"));
    assert_eq!(page.status(), StatusCode::OK);
}

#[test]
fn pending_and_claimed_responses_share_slots_until_cancel_or_release() {
    let reader = Reader::start(Platform::Ios).unwrap();
    let session = fixture(&reader, "basic-utf8.chm");
    let binding = reader.bind(0, &session).unwrap();
    let get = |id| submit(&reader, binding, id, &session, "index.htm");
    let tickets: Vec<_> = (1..=MAX_REQUESTS as u64).map(|id| wait(get(id))).collect();
    let next = MAX_REQUESTS as u64 + 1;
    let url = format!("{}index.htm", session.base);
    reader.claim_head(tickets[0]).unwrap();
    assert!(matches!(
        reader.submit(binding, next, "GET", &url, None),
        Err(StatusCode::SERVICE_UNAVAILABLE)
    ));
    reader.cancel(tickets[1]);
    reader.cancel(tickets[1]);
    assert!(reader.claim_head(tickets[1]).is_none());
    assert!(matches!(
        reader.submit(binding, 2, "GET", &url, None),
        Err(StatusCode::FORBIDDEN)
    ));
    let recovered = wait(get(next + 1));
    reader.release(tickets[0]);
    reader.release(tickets[0]);
    assert_eq!(reader.read_chunk(tickets[0], &mut [0; 1]), None);
    assert_eq!(collect(&reader, get(next + 2)).status(), StatusCode::OK);
    assert_eq!(
        reader.claim_head(recovered).unwrap().status(),
        StatusCode::OK
    );
}

// A 层没有大媒体与独立样式表。按绝对偏移生成字节，不分配整份媒体。
const CSS: &[u8] = b"p { background: url(media.png) }";
const HUGE: usize = 64 * 1024 * 1024 + 37;
type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);

struct Assets {
    entries: Vec<Entry>,
    gate: Mutex<Option<Gate>>,
    reads: Mutex<Vec<Range<u64>>>,
}

fn assets(reader: &Reader, gate: Option<Gate>) -> (Arc<Session>, Arc<Assets>) {
    let entry = |path: &str, length: usize| Entry {
        path: path.into(),
        raw_path: path.as_bytes().into(),
        section: Section::Uncompressed,
        offset: 0,
        length: length as u64,
    };
    let container = Arc::new(Assets {
        entries: vec![
            entry("/big.png", HUGE),
            entry("/broken.png", HUGE),
            entry("/full.css", MAX_RETAINED),
            entry("/media.png", MAX_RETAINED + 1),
            entry("/short.png", HUGE),
            entry("/sniff", HUGE),
            entry("/style.css", CSS.len()),
        ],
        gate: Mutex::new(gate),
        reads: Mutex::default(),
    });
    (
        register(reader, sample("anchors.chm"), container.clone()),
        container,
    )
}

// 周期与块长互质，相邻块的期望值不同，任意拆分下同一位置的字节不变。
fn generated(range: Range<u64>) -> &'static [u8] {
    const PERIOD: usize = MAX_CHUNK + 1;
    static DATA: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
        (0..PERIOD)
            .map(|i| (i ^ (i >> 8)) as u8)
            .collect::<Vec<_>>()
            .repeat(2)
    });
    let start = range.start as usize % PERIOD;
    &DATA[start..start + (range.end - range.start) as usize]
}

impl ContainerRead for Assets {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }
    fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }
    fn header_lcid(&self) -> u32 {
        0
    }
    fn read(&self, entry: &Entry) -> chimera_chm::Result<Vec<u8>> {
        match entry.path.as_str() {
            "/style.css" => Ok(CSS.to_vec()),
            "/full.css" => Ok(vec![b' '; MAX_RETAINED]),
            _ => panic!("二进制条目不能整份读取"),
        }
    }
    fn read_range(&self, entry: &Entry, range: Range<u64>) -> chimera_chm::Result<Vec<u8>> {
        assert!(range.end <= entry.length);
        assert!((1..=MAX_CHUNK as u64).contains(&(range.end - range.start)));
        self.reads.lock().unwrap().push(range.clone());
        let gate = self.gate.lock().unwrap().take();
        if let Some((entered, resume)) = gate {
            entered.send(()).unwrap();
            resume.recv_timeout(TIMEOUT).unwrap();
        }
        if range.start != 0 {
            match entry.path.as_str() {
                "/broken.png" => return Err(chimera_chm::ChmError::NotChm),
                "/short.png" => return Ok(Vec::new()),
                _ => {}
            }
        }
        Ok(generated(range).to_vec())
    }
}

fn head(reader: &Reader, pending: &Pending) -> Response<()> {
    pending.ready.recv_timeout(TIMEOUT).unwrap();
    reader.claim_head(pending.ticket).unwrap()
}

fn pull(reader: &Reader, pending: &Pending, buffer: &mut [u8]) -> usize {
    match reader.read_chunk(pending.ticket, buffer).unwrap() {
        Poll::Ready(n) => n,
        Poll::Pending => {
            pending.ready.recv_timeout(TIMEOUT).unwrap();
            let Some(Poll::Ready(n)) = reader.read_chunk(pending.ticket, buffer) else {
                panic!("唤醒后必须有数据");
            };
            n
        }
    }
}

fn reserved(reader: &Reader) -> usize {
    let host = reader.host.read().unwrap();
    host.view
        .as_ref()
        .unwrap()
        .requests
        .lock()
        .unwrap()
        .retained()
}

fn buffered(reader: &Reader, ticket: Ticket) -> usize {
    reader
        .with_slot(ticket, |slot| {
            let State::Ready(delivery) = &slot.state else {
                return None;
            };
            Some(delivery.blocks.iter().map(|block| block.len()).sum())
        })
        .flatten()
        .unwrap()
}

#[test]
fn whole_and_ranged_head_report_large_binary_lengths() {
    let reader = Reader::start(Platform::Ios).unwrap();
    let (session, assets) = assets(&reader, None);
    let binding = reader.bind(0, &session).unwrap();
    let uri = format!("{}big.png", session.base);
    for (id, range, status, size) in [
        (1, None, StatusCode::OK, HUGE),
        (2, Some("bytes=7-"), StatusCode::PARTIAL_CONTENT, HUGE - 7),
        (3, Some("bytes=-37"), StatusCode::PARTIAL_CONTENT, 37),
        (4, Some("bytes=-0"), StatusCode::RANGE_NOT_SATISFIABLE, 0),
    ] {
        let response = collect(
            &reader,
            reader.submit(binding, id, "HEAD", &uri, range).unwrap(),
        );
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()[header::CONTENT_LENGTH], size.to_string());
        assert!(response.body().is_empty());
    }
    assert!(assets.reads.lock().unwrap().is_empty());
    let unknown = format!("{}sniff", session.base);
    let response = collect(
        &reader,
        reader.submit(binding, 5, "HEAD", &unknown, None).unwrap(),
    );
    assert_eq!(response.headers()[header::CONTENT_LENGTH], HUGE.to_string());
    let reads = assets.reads.lock().unwrap();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0], 0..512);
}

#[test]
fn full_and_open_ended_large_gets_only_read_each_demanded_chunk() {
    let reader = Reader::start(Platform::Android).unwrap();
    let (session, assets) = assets(&reader, None);
    let binding = reader.bind(0, &session).unwrap();
    for (id, path, len, start) in [
        (1, "media.png", MAX_RETAINED + 1, 0),
        (2, "big.png", HUGE, 0),
        (3, "big.png", HUGE, 11),
    ] {
        let uri = format!("{}{path}", session.base);
        let range = (start != 0).then_some("bytes=11-");
        let pending = reader.submit(binding, id, "GET", &uri, range).unwrap();
        let response = head(&reader, &pending);
        assert_eq!(
            response.headers()[header::CONTENT_LENGTH],
            (len - start).to_string()
        );
        assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        if start != 0 {
            assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
            assert_eq!(
                response.headers()[header::CONTENT_RANGE],
                format!("bytes {start}-{}/{len}", len - 1)
            );
        } else {
            assert_eq!(response.status(), StatusCode::OK);
            assert!(!response.headers().contains_key(header::CONTENT_RANGE));
        }
        assert!(assets.reads.lock().unwrap().is_empty());
        let mut offset = start;
        let mut buffer = vec![99; MAX_CHUNK + 1];
        while offset < len {
            let n = pull(&reader, &pending, &mut buffer);
            assert_eq!(n, (len - offset).min(MAX_CHUNK));
            assert_eq!(buffer[MAX_CHUNK], 99);
            let end = offset + n;
            let mut reads = assets.reads.lock().unwrap();
            assert_eq!(reads.pop(), Some(offset as u64..end as u64));
            assert!(reads.is_empty());
            assert!(&buffer[..n] == generated(offset as u64..end as u64));
            offset = end;
        }
        assert_eq!(pull(&reader, &pending, &mut buffer), 0);
        assert_eq!(reserved(&reader), 0);
        reader.release(pending.ticket);
    }
}

#[test]
fn large_suffix_closed_and_unsatisfiable_ranges_match_get_and_head() {
    let reader = Reader::start(Platform::Ios).unwrap();
    let (session, assets) = assets(&reader, None);
    let binding = reader.bind(0, &session).unwrap();
    let uri = format!("{}big.png", session.base);
    let mut id = 0;
    for (range, span) in [
        ("bytes=-33", Some(HUGE - 33..HUGE)),
        ("bytes=17-37", Some(17..38)),
        ("bytes=18446744073709551615-", None),
        ("bytes=4-2", None),
        ("bytes=0-3,5-8", None),
    ] {
        let mut request = |method| {
            id += 1;
            collect(
                &reader,
                reader
                    .submit(binding, id, method, &uri, Some(range))
                    .unwrap(),
            )
        };
        let get = request("GET");
        let headers = request("HEAD");
        assert_eq!(headers.status(), get.status());
        assert_eq!(headers.headers(), get.headers());
        assert!(headers.body().is_empty());
        let mut reads = assets.reads.lock().unwrap();
        if let Some(span) = span {
            assert_eq!(get.status(), StatusCode::PARTIAL_CONTENT);
            assert_eq!(
                get.headers()[header::CONTENT_RANGE],
                format!("bytes {}-{}/{HUGE}", span.start, span.end - 1)
            );
            assert_eq!(
                get.headers()[header::CONTENT_LENGTH],
                span.len().to_string()
            );
            assert_eq!(get.body(), generated(span.start as u64..span.end as u64));
            assert!(reads.iter().all(|r| r.end - r.start <= 13));
            reads.clear();
        } else {
            assert_eq!(get.status(), StatusCode::RANGE_NOT_SATISFIABLE);
            assert_eq!(
                get.headers()[header::CONTENT_RANGE],
                format!("bytes */{HUGE}")
            );
            assert_eq!(get.headers()[header::CONTENT_LENGTH], "0");
            assert!(get.body().is_empty() && reads.is_empty());
        }
    }
}

#[test]
fn byte_budget_charges_pending_reads_and_releases_consumed_blocks() {
    let reader = Reader::start(Platform::Ios).unwrap();
    let (session, _) = assets(&reader, None);
    let binding = reader.bind(0, &session).unwrap();
    let get = |id, path| submit(&reader, binding, id, &session, path);
    let css = wait(get(1, "full.css"));
    assert_eq!(reserved(&reader), MAX_RETAINED);
    let denied = collect(&reader, get(2, "big.png"));
    assert_eq!(denied.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(denied.body().is_empty());
    assert_eq!(denied.headers()[header::CACHE_CONTROL], "no-store");
    let uri = format!("{}big.png", session.base);
    let metadata = collect(
        &reader,
        reader.submit(binding, 3, "HEAD", &uri, None).unwrap(),
    );
    assert_eq!(metadata.status(), StatusCode::OK);
    assert_eq!(reader.claim_head(css).unwrap().status(), StatusCode::OK);
    assert_eq!(reader.read_chunk(css, &mut [0]), Some(Poll::Ready(1)));
    assert_eq!(reserved(&reader), MAX_RETAINED);
    let mut out = vec![0; MAX_CHUNK];
    assert_eq!(
        reader.read_chunk(css, &mut out),
        Some(Poll::Ready(MAX_CHUNK - 1))
    );
    assert_eq!(reserved(&reader), MAX_RETAINED - MAX_CHUNK);
    assert_eq!(buffered(&reader, css), MAX_RETAINED - MAX_CHUNK);
    let image = get(4, "big.png");
    assert_eq!(head(&reader, &image).status(), StatusCode::OK);
    assert_eq!(reserved(&reader), MAX_RETAINED);
    assert_eq!(
        reader.read_chunk(image.ticket, &mut out),
        Some(Poll::Pending)
    );
    image.ready.recv_timeout(TIMEOUT).unwrap();
    assert_eq!(buffered(&reader, image.ticket), MAX_CHUNK);
    assert_eq!(
        collect(&reader, get(5, "style.css")).status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        reader.read_chunk(image.ticket, &mut out),
        Some(Poll::Ready(MAX_CHUNK))
    );
    assert_eq!(buffered(&reader, image.ticket), 0);
    reader.cancel(image.ticket);
    assert_eq!(reserved(&reader), MAX_RETAINED - MAX_CHUNK);
    assert_eq!(
        collect(&reader, get(6, "style.css")).status(),
        StatusCode::OK
    );
    reader.release(css);
    assert_eq!(reserved(&reader), 0);
}

#[test]
fn errors_after_head_close_the_stream_and_free_the_reservation() {
    let reader = Reader::start(Platform::Android).unwrap();
    let (session, _) = assets(&reader, None);
    let binding = reader.bind(0, &session).unwrap();
    for (id, path) in [(1, "short.png"), (2, "broken.png")] {
        let pending = submit(&reader, binding, id, &session, path);
        assert_eq!(head(&reader, &pending).status(), StatusCode::OK);
        let mut out = [0; 17];
        assert_eq!(pull(&reader, &pending, &mut out), 17);
        assert_eq!(
            reader.read_chunk(pending.ticket, &mut out),
            Some(Poll::Pending)
        );
        assert_eq!(
            pending.ready.recv_timeout(TIMEOUT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
        assert_eq!(reader.read_chunk(pending.ticket, &mut out), None);
        assert!(reader.claim_head(pending.ticket).is_none());
        assert_eq!(reserved(&reader), 0);
    }
}

#[test]
fn late_chunk_cannot_replace_a_new_document_request_with_the_same_number() {
    let (entered, reading) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let reader = Reader::start(Platform::Ios).unwrap();
    let (session, _) = assets(&reader, Some((entered, paused)));
    let before = reader.bind(0, &session).unwrap();
    let old = submit(&reader, before, 1, &session, "big.png");
    assert_eq!(head(&reader, &old).status(), StatusCode::OK);
    assert_eq!(
        reader.read_chunk(old.ticket, &mut [0; 8]),
        Some(Poll::Pending)
    );
    reading.recv_timeout(TIMEOUT).unwrap();
    let cancelled = submit(&reader, before, 2, &session, "style.css");
    reader.cancel(cancelled.ticket);
    assert!(reader.claim_head(cancelled.ticket).is_none());
    let after = reader.replace_document(before).unwrap();
    assert_eq!(before.instance, after.instance);
    assert_ne!(before.document, after.document);
    assert!(reader.replace_document(before).is_err());
    assert_eq!(reserved(&reader), 0);
    let new = reader
        .submit(
            after,
            1,
            "GET",
            &format!("{}style.css", session.base),
            Some("bytes=0-1"),
        )
        .unwrap();
    resume.send(()).unwrap();
    let css = collect(&reader, new);
    assert_eq!(css.status(), StatusCode::OK);
    assert!(
        std::str::from_utf8(css.body())
            .unwrap()
            .contains(&format!("{}media.png", session.base))
    );
    assert_eq!(
        old.ready.recv_timeout(TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert_eq!(reader.read_chunk(old.ticket, &mut [0; 8]), None);
    assert_eq!(
        reader.claim_head(old.ticket).unwrap().status(),
        StatusCode::FORBIDDEN
    );
}

#[test]
fn cancelling_during_read_and_mid_stream_stops_delivery() {
    let (entered, reading) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let reader = Reader::start(Platform::Android).unwrap();
    let (session, assets) = assets(&reader, Some((entered, paused)));
    let binding = reader.bind(0, &session).unwrap();
    let uri = format!("{}media.png", session.base);
    let get = |id| {
        reader
            .submit(binding, id, "GET", &uri, Some("bytes=0-31"))
            .unwrap()
    };
    let old = get(1);
    head(&reader, &old);
    assert_eq!(
        reader.read_chunk(old.ticket, &mut [0; 8]),
        Some(Poll::Pending)
    );
    reading.recv_timeout(TIMEOUT).unwrap();
    assert_eq!(reserved(&reader), 32);
    assert_eq!(
        reader.read_chunk(old.ticket, &mut [0; 8]),
        Some(Poll::Pending)
    );
    reader.cancel(old.ticket);
    assert_eq!(reserved(&reader), 0);
    let next = get(2);
    resume.send(()).unwrap();
    next.ready.recv_timeout(TIMEOUT).unwrap();
    assert_eq!(
        old.ready.recv_timeout(TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert!(reader.claim_head(old.ticket).is_none());
    assert_eq!(reader.read_chunk(next.ticket, &mut [0; 8]), None);
    reader.claim_head(next.ticket).unwrap();
    assert_eq!(pull(&reader, &next, &mut [0; 8]), 8);
    assert_eq!(reserved(&reader), 24);
    assert_eq!(*assets.reads.lock().unwrap(), [0..8, 0..8]);
    reader.cancel(next.ticket);
    assert_eq!(reader.read_chunk(next.ticket, &mut [0; 8]), None);
    reader.release(next.ticket);
    assert_eq!(reserved(&reader), 0);
}

#[test]
fn shutdown_disconnects_requests_then_joins_before_recreation() {
    let (entered, reading) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let reader = Reader::start(Platform::Ios).unwrap();
    let (session, _) = assets(&reader, Some((entered, paused)));
    let binding = reader.bind(0, &session).unwrap();
    let old = submit(&reader, binding, 1, &session, "media.png");
    head(&reader, &old);
    assert_eq!(
        reader.read_chunk(old.ticket, &mut [0; 8]),
        Some(Poll::Pending)
    );
    reading.recv_timeout(TIMEOUT).unwrap();
    let worker = reader.shutdown();
    assert_eq!(
        old.ready.recv_timeout(TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert!(!worker.is_finished());
    resume.send(()).unwrap();
    worker.join().unwrap();
    let reader = Reader::start(Platform::Ios).unwrap();
    let session = fixture(&reader, "anchors.chm");
    let fresh = reader.bind(0, &session).unwrap();
    assert_ne!(fresh.instance, binding.instance);
    let new = submit(&reader, fresh, 1, &session, "tall.png");
    reader.cancel(old.ticket);
    assert_eq!(collect(&reader, new).status(), StatusCode::OK);
    reader.shutdown().join().unwrap();
}
