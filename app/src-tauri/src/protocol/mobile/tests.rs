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
    let ticket = wait(pending);
    let head = reader.claim_head(ticket).unwrap();
    assert!(reader.claim_head(ticket).is_none());
    let mut body = Vec::new();
    let mut chunk = [0; 13];
    loop {
        let n = reader.read_chunk(ticket, &mut chunk).unwrap();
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
    assert_eq!(reader.read_chunk(new, &mut [0; 8]), Some(8));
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

// A 层没有大媒体与独立样式表。合成容器仍走 ContentService 的索引、范围和改写逻辑。
const CSS: &[u8] = b"p { background: url(media.png) }";
type Gate = (mpsc::Sender<()>, mpsc::Receiver<()>);

struct Assets {
    entries: [Entry; 2],
    gate: Mutex<Option<Gate>>,
}

fn assets(reader: &Reader, gate: Option<Gate>) -> Arc<Session> {
    let entry = |path: &str, length: usize| Entry {
        path: path.into(),
        raw_path: path.as_bytes().into(),
        section: Section::Uncompressed,
        offset: 0,
        length: length as u64,
    };
    let container = Assets {
        entries: [
            entry("/media.png", MAX_RETAINED + 1),
            entry("/style.css", CSS.len()),
        ],
        gate: Mutex::new(gate),
    };
    register(reader, sample("anchors.chm"), Arc::new(container))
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
        if entry.path == "/style.css" {
            return Ok(CSS.to_vec());
        }
        self.read_range(entry, 0..entry.length)
    }
    fn read_range(&self, _: &Entry, range: Range<u64>) -> chimera_chm::Result<Vec<u8>> {
        let gate = self.gate.lock().unwrap().take();
        if let Some((entered, resume)) = gate {
            entered.send(()).unwrap();
            resume.recv_timeout(TIMEOUT).unwrap();
        }
        let mut bytes = vec![0; (range.end - range.start) as usize];
        bytes[0] = 1;
        *bytes.last_mut().unwrap() = 2;
        Ok(bytes)
    }
}

#[test]
fn late_completion_cannot_replace_a_new_document_request_with_the_same_number() {
    let (entered, reading) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let reader = Reader::start(Platform::Ios).unwrap();
    let session = assets(&reader, Some((entered, paused)));
    let before = reader.bind(0, &session).unwrap();
    let uri = format!("{}media.png", session.base);
    let old = reader
        .submit(before, 1, "GET", &uri, Some("bytes=1-2"))
        .unwrap();
    reading.recv_timeout(TIMEOUT).unwrap();
    let cancelled = submit(&reader, before, 2, &session, "style.css");
    reader.cancel(cancelled.ticket);
    assert!(reader.claim_head(cancelled.ticket).is_none());
    let after = reader.replace_document(before).unwrap();
    assert_eq!(before.instance, after.instance);
    assert_ne!(before.document, after.document);
    assert!(reader.replace_document(before).is_err());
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
    let session = assets(&reader, Some((entered, paused)));
    let binding = reader.bind(0, &session).unwrap();
    let uri = format!("{}media.png", session.base);
    let get = |id| {
        reader
            .submit(binding, id, "GET", &uri, Some("bytes=0-31"))
            .unwrap()
    };
    let old = get(1);
    reading.recv_timeout(TIMEOUT).unwrap();
    reader.cancel(old.ticket);
    let next = get(2);
    resume.send(()).unwrap();
    let stream = wait(next);
    assert_eq!(
        old.ready.recv_timeout(TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert!(reader.claim_head(old.ticket).is_none());
    assert_eq!(reader.read_chunk(stream, &mut [0; 8]), None);
    reader.claim_head(stream).unwrap();
    assert_eq!(reader.read_chunk(stream, &mut [0; 8]), Some(8));
    reader.cancel(stream);
    assert_eq!(reader.read_chunk(stream, &mut [0; 8]), None);
    reader.release(stream);
}

#[test]
fn whole_and_ranged_head_have_the_same_per_response_limit_as_get() {
    let reader = Reader::start(Platform::Ios).unwrap();
    let session = assets(&reader, None);
    let binding = reader.bind(0, &session).unwrap();
    let uri = format!("{}media.png", session.base);
    for (id, method, range) in [
        (1, "HEAD", None),
        (2, "GET", Some("bytes=0-")),
        (3, "HEAD", Some("bytes=0-")),
    ] {
        let response = collect(
            &reader,
            reader.submit(binding, id, method, &uri, range).unwrap(),
        );
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(response.body().is_empty());
    }
}

#[test]
fn oversized_get_is_empty_503_but_range_fits_and_copies_bounded_chunks() {
    let reader = Reader::start(Platform::Android).unwrap();
    let session = assets(&reader, None);
    let binding = reader.bind(0, &session).unwrap();
    let full = collect(&reader, submit(&reader, binding, 1, &session, "media.png"));
    assert_eq!(full.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(full.body().is_empty());
    assert_eq!(full.headers()[header::CACHE_CONTROL], "no-store");
    let uri = format!("{}media.png", session.base);
    let range = format!("bytes=1-{}", MAX_CHUNK + 3);
    let ticket = wait(
        reader
            .submit(binding, 2, "GET", &uri, Some(&range))
            .unwrap(),
    );
    let head = reader.claim_head(ticket).unwrap();
    assert_eq!(head.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        head.headers()[header::CONTENT_LENGTH],
        (MAX_CHUNK + 3).to_string()
    );
    let mut buffer = vec![9; MAX_CHUNK + 10];
    assert_eq!(reader.read_chunk(ticket, &mut buffer), Some(64 * 1024));
    assert_eq!((buffer[0], buffer[MAX_CHUNK]), (1, 9));
    assert_eq!(reader.read_chunk(ticket, &mut buffer), Some(3));
    assert_eq!(&buffer[..3], &[0, 0, 2]);
    assert_eq!(reader.read_chunk(ticket, &mut buffer), Some(0));
    reader.release(ticket);
}

#[test]
fn byte_budget_includes_unclaimed_and_streaming_bodies_and_recovers() {
    let reader = Reader::start(Platform::Ios).unwrap();
    let session = assets(&reader, None);
    let binding = reader.bind(0, &session).unwrap();
    let uri = format!("{}media.png", session.base);
    let range = format!("bytes=1-{MAX_RETAINED}");
    let large = |id| {
        wait(
            reader
                .submit(binding, id, "GET", &uri, Some(&range))
                .unwrap(),
        )
    };
    let small = |id| collect(&reader, submit(&reader, binding, id, &session, "style.css")).status();
    let first = large(1);
    assert_eq!(small(2), StatusCode::SERVICE_UNAVAILABLE);
    reader.cancel(first);
    assert_eq!(small(3), StatusCode::OK);
    let second = large(4);
    assert_eq!(
        reader.claim_head(second).unwrap().status(),
        StatusCode::PARTIAL_CONTENT
    );
    assert_eq!(reader.read_chunk(second, &mut [0; 1]), Some(1));
    assert_eq!(small(5), StatusCode::SERVICE_UNAVAILABLE);
    reader.release(second);
    assert_eq!(small(6), StatusCode::OK);
}
