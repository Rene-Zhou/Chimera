//! 仅通过测试库公开入口读取落盘的 A 层 CHM。与资源原型的故障注入测试分开。

use crate::mobile_reader_test_host::*;
use std::path::Path;
use std::task::Poll;
use std::time::Duration;
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(5);
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../");
const CSS: &str = "tools/mobile-reader-host/fixtures/reader-css/";
const PLATFORMS: [Platform; 2] = [Platform::Ios, Platform::Android];

fn package() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(ROOT);
    for name in [
        "anchors.chm",
        "basic-utf8.chm",
        "path-tolerance.chm",
        "cross-book-a.chm",
        "cross-book-b.chm",
    ] {
        std::fs::copy(
            root.join("fixtures/chm-built/chmcmd").join(name),
            dir.path().join(name),
        )
        .unwrap();
    }
    std::fs::copy(
        root.join(CSS).join("reader-css.chm"),
        dir.path().join("reader-css.chm"),
    )
    .unwrap();
    dir
}

fn submit(
    host: &TestHost,
    binding: Binding,
    id: u64,
    method: &str,
    url: &str,
    range: Option<&str>,
) -> Pending {
    host.submit(binding, id, method, url, range)
        .unwrap_or_else(|error| panic!("请求被拒绝 {}", error.status))
}

fn head(host: &TestHost, request: &Pending) -> Head {
    request.wait_ready(WAIT).unwrap();
    let head = host.claim_head(request.ticket).unwrap();
    assert!(host.claim_head(request.ticket).is_none());
    head
}

fn collect(host: &TestHost, request: Pending) -> (Head, Vec<u8>) {
    let response = head(host, &request);
    let mut bytes = Vec::new();
    let mut chunk = [0; 193];
    loop {
        match host.read_chunk(request.ticket, &mut chunk).unwrap() {
            Poll::Pending => request.wait_ready(WAIT).unwrap(),
            Poll::Ready(0) => break,
            Poll::Ready(n) => bytes.extend_from_slice(&chunk[..n]),
        }
    }
    host.release(request.ticket);
    assert!(host.read_chunk(request.ticket, &mut chunk).is_none());
    (response, bytes)
}

#[test]
fn real_chm_directory_stylesheet_bridge_and_image_cross_the_host_boundary() {
    let package = package();
    let fixture = Path::new(ROOT).join(CSS);
    let expected: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fixture.join("expected.json")).unwrap()).unwrap();
    let png = std::fs::read(fixture.join("tall.png")).unwrap();
    let bridge = std::fs::read(Path::new(ROOT).join("app/bridge/dist/_chimera/bridge.js")).unwrap();
    assert!(!bridge.is_empty());
    for platform in PLATFORMS {
        let host = TestHost::start(platform, package.path()).unwrap();
        let book = host.open(Fixture::ReaderCss).unwrap();
        assert_eq!(book.title, expected["system"]["title"]);
        assert_eq!(book.toc.len(), 1);
        assert_eq!(book.toc[0].title, expected["toc"][0]["title"]);
        let mounted = host.mount(&book).unwrap();
        let prefix = &mounted.prefix;
        let origin = match platform {
            Platform::Ios => "chm://localhost/",
            Platform::Android => "http://chm.localhost/",
        };
        let hash = chimera_locator::BookId::from_content(
            &std::fs::read(fixture.join("reader-css.chm")).unwrap(),
        );
        assert_eq!(book.book_id, hash.as_str());
        assert!(prefix.starts_with(&format!("{origin}{hash}/")));
        assert!(!prefix.contains(&mounted.bind));
        assert_eq!(mounted.page.path, expected["system"]["default_topic"]);
        assert!(mounted.page.url == format!("{prefix}index.htm"));
        let href = book.toc[0].url.as_deref().unwrap();
        assert!(
            href == format!(
                "{prefix}{}",
                expected["toc"][0]["local"]
                    .as_str()
                    .unwrap()
                    .trim_start_matches('/')
            )
        );
        let page = host.navigate(mounted.page.binding, href).unwrap();
        assert_eq!(page.query.as_deref(), Some("color=%23blue"));
        assert_eq!(page.fragment.as_deref(), Some("sample"));
        let get = |id, method, name, range| {
            collect(
                &host,
                submit(
                    &host,
                    page.binding,
                    id,
                    method,
                    &format!("{prefix}{name}"),
                    range,
                ),
            )
        };
        let (head, html) = collect(
            &host,
            submit(&host, page.binding, 1, "GET", &page.url, Some("bytes=0-1")),
        );
        assert_eq!(head.status, 200);
        assert_eq!(head.headers["content-length"], html.len().to_string());
        assert_eq!(head.headers["cache-control"], "no-store");
        assert!(head.headers["content-security-policy"].contains(&format!("frame-src {prefix}")));
        let html = String::from_utf8(html).unwrap();
        for resource in ["reader.css", "tall.png", "_chimera/bridge.js"] {
            assert!(html.contains(&format!("{prefix}{resource}")));
        }
        let (head, css) = get(2, "GET", "reader.css", Some("bytes=0-1"));
        assert_eq!(head.status, 200);
        assert_eq!(head.headers["content-type"], "text/css; charset=utf-8");
        assert!(
            String::from_utf8(css)
                .unwrap()
                .contains(&format!("{prefix}tall.png"))
        );
        let (head, script) = get(3, "GET", "_chimera/bridge.js", None);
        assert_eq!(head.status, 200);
        assert_eq!(head.headers["content-length"], bridge.len().to_string());
        assert!(script == bridge);
        assert_eq!(get(4, "GET", "_chimera/theme.css", None).0.status, 403);
        let (head, image) = get(5, "GET", "tall.png", None);
        assert_eq!(head.status, 200);
        assert_eq!(head.headers["content-type"], "image/png");
        assert!(image == png);
        let (partial, image) = get(6, "GET", "tall.png", Some("bytes=7-789"));
        assert_eq!(partial.status, 206);
        assert_eq!(
            partial.headers["content-range"],
            format!("bytes 7-789/{}", png.len())
        );
        assert_eq!(partial.headers["accept-ranges"], "bytes");
        assert_eq!(partial.headers["content-length"], "783");
        assert!(image == png[7..=789]);
        let (headers, empty) = get(7, "HEAD", "tall.png", Some("bytes=7-789"));
        assert_eq!(headers.status, 206);
        assert!(headers.headers == partial.headers && empty.is_empty());
        let (invalid, empty) = get(8, "GET", "tall.png", Some("bytes=9-2"));
        assert_eq!(invalid.status, 416);
        assert_eq!(
            invalid.headers["content-range"],
            format!("bytes */{}", png.len())
        );
        assert!(empty.is_empty());
        host.shutdown().join().unwrap();
    }
}

#[test]
fn host_load_and_iframe_reload_revoke_old_tasks_and_keep_distinct_query_values() {
    let package = package();
    for platform in PLATFORMS {
        let host = TestHost::start(platform, package.path()).unwrap();
        let book = host.open(Fixture::PathTolerance).unwrap();
        let mounted = host.mount(&book).unwrap();
        let mut current = mounted.page.binding;
        assert_eq!((current.doc(), current.load()), (1, 1));
        for (doc, suffix, query) in [
            (2, "", None),
            (3, "?", Some("")),
            (4, "?x=%23%2f+#here", Some("x=%23%2f+")),
        ] {
            let pending = submit(&host, current, 2, "GET", &mounted.page.url, None);
            pending.wait_ready(WAIT).unwrap();
            let href = format!("{}GUIDE/mixed%20case.HTM{suffix}", mounted.prefix);
            let page = host.navigate(current, &href).unwrap();
            assert_eq!(page.path, "/Guide/Mixed Case.htm");
            assert_eq!(page.query.as_deref(), query);
            assert!(page.url == format!("{}Guide/Mixed%20Case.htm{suffix}", mounted.prefix));
            assert_eq!((page.binding.doc(), page.binding.load()), (doc, 1));
            assert_eq!(host.claim_head(pending.ticket).unwrap().status, 403);
            assert!(host.navigate(current, &href).is_err());
            current = page.binding;
            let get = |binding| submit(&host, binding, 1, "GET", &page.url, None);
            let old = get(current);
            assert_eq!(head(&host, &old).status, 200);
            assert!(host.iframe_reload(current, 1).is_err());
            assert!(host.iframe_reload(current, 3).is_err());
            current = host.iframe_reload(current, 2).unwrap();
            assert_eq!((current.doc(), current.load()), (doc, 2));
            assert!(host.iframe_reload(page.binding, 2).is_err());
            assert!(host.read_chunk(old.ticket, &mut [0; 4]).is_none());
            let fresh = get(current);
            host.cancel(old.ticket);
            assert!(
                String::from_utf8(collect(&host, fresh).1)
                    .unwrap()
                    .contains("Field Note")
            );
        }
        host.shutdown().join().unwrap();
    }
}

#[test]
fn cancellation_unmount_close_clear_and_shutdown_leave_no_reusable_authority() {
    let package = package();
    for platform in PLATFORMS {
        let host = TestHost::start(platform, package.path()).unwrap();
        let a = host.open(Fixture::Anchors).unwrap();
        let b = host.open(Fixture::Anchors).unwrap();
        let first = host.mount(&a).unwrap();
        assert!(matches!(host.mount(&b), Err(HostError::Busy)));
        let binding = first.page.binding;
        for href in [
            "index.htm",
            "https://example.invalid",
            b.toc[0].url.as_deref().unwrap(),
        ] {
            assert!(host.navigate(binding, href).is_err());
            let error = host.submit(binding, 1, "GET", href, None).err().unwrap();
            assert_eq!(error.status, 403);
            assert_eq!(error.headers["cache-control"], "no-store");
        }
        for name in ["_chimera/bridge.js", "missing.htm", "tall.png"] {
            assert!(
                host.navigate(binding, &format!("{}{name}", first.prefix))
                    .is_err()
            );
        }
        let chapter = host
            .navigate(binding, a.toc[1].url.as_deref().unwrap())
            .unwrap();
        assert_eq!(chapter.fragment.as_deref(), Some("after-image"));
        let image = format!("{}tall.png", first.prefix);
        let stream = submit(&host, chapter.binding, 1, "GET", &image, None);
        assert_eq!(head(&host, &stream).status, 200);
        let mut buffer = [0; 8];
        assert_eq!(
            host.read_chunk(stream.ticket, &mut buffer),
            Some(Poll::Pending)
        );
        stream.wait_ready(WAIT).unwrap();
        assert_eq!(
            host.read_chunk(stream.ticket, &mut buffer),
            Some(Poll::Ready(8))
        );
        assert_eq!(&buffer, b"\x89PNG\r\n\x1a\n");
        host.cancel(stream.ticket);
        host.cancel(stream.ticket);
        host.release(stream.ticket);
        assert!(host.read_chunk(stream.ticket, &mut buffer).is_none());
        assert!(
            host.submit(chapter.binding, 1, "GET", &image, None)
                .is_err()
        );
        let late = submit(&host, chapter.binding, 2, "GET", &image, None);
        host.unmount(chapter.binding);
        let second = host.mount(&b).unwrap();
        assert!(second.prefix != first.prefix && second.bind != first.bind);
        host.unmount(chapter.binding);
        host.close(&a);
        assert_eq!(host.claim_head(late.ticket).unwrap().status, 403);
        assert!(
            host.submit(second.page.binding, 1, "GET", &image, None)
                .is_err()
        );
        let pending = submit(&host, second.page.binding, 1, "GET", &second.page.url, None);
        head(&host, &pending);
        host.close(&b);
        assert!(host.read_chunk(pending.ticket, &mut buffer).is_none());
        assert!(host.mount(&b).is_err());
        let cross_a = host.open(Fixture::CrossBookA).unwrap();
        let cross_b = host.open(Fixture::CrossBookB).unwrap();
        let active = host.mount(&cross_a).unwrap();
        let old = submit(&host, active.page.binding, 1, "GET", &active.page.url, None);
        host.clear().unwrap();
        assert!(host.mount(&cross_b).is_err());
        assert_eq!(host.claim_head(old.ticket).unwrap().status, 403);
        let other = host.open(Fixture::CrossBookB).unwrap();
        let active = host.mount(&other).unwrap();
        let old = submit(&host, active.page.binding, 1, "GET", &active.page.url, None);
        host.shutdown().join().unwrap();
        let host = TestHost::start(platform, package.path()).unwrap();
        assert!(host.mount(&other).is_err());
        let other = host.open(Fixture::CrossBookB).unwrap();
        let fresh = host.mount(&other).unwrap();
        assert!(fresh.prefix != active.prefix && fresh.bind != active.bind);
        let new = submit(&host, fresh.page.binding, 1, "GET", &fresh.page.url, None);
        host.cancel(old.ticket);
        assert!(
            String::from_utf8(collect(&host, new).1)
                .unwrap()
                .contains("port-b")
        );
        host.shutdown().join().unwrap();
    }
}

#[test]
fn package_accepts_only_the_named_public_chm() {
    let package = package();
    let file = package.path().join("basic-utf8.chm");
    let host = TestHost::start(Platform::Android, package.path()).unwrap();
    let book = host.open(Fixture::BasicUtf8).unwrap();
    assert_eq!(book.toc.len(), 3);
    let mounted = host.mount(&book).unwrap();
    let url = book.toc[1].url.as_deref().unwrap();
    let beacon = host.navigate(mounted.page.binding, url).unwrap();
    assert_eq!(beacon.path, "/beacon.htm");
    host.close(&book);
    let mut bytes = std::fs::read(&file).unwrap();
    bytes[0] ^= 1;
    std::fs::write(&file, bytes).unwrap();
    assert!(matches!(
        host.open(Fixture::BasicUtf8),
        Err(HostError::InvalidFixture)
    ));
    std::fs::remove_file(&file).unwrap();
    assert!(matches!(
        host.open(Fixture::BasicUtf8),
        Err(HostError::InvalidFixture)
    ));
    host.shutdown().join().unwrap();
}
