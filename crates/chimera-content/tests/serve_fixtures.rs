use chimera_chm::{ContainerRead, encoding::encoding_for_lcid};
use chimera_content::{
    path::{LinkTarget, PathIndex, decode_fragment, resolve_link, resolve_other_book_path},
    serve::{ByteRange, ContentService, ServeOptions, csp},
};
use chimera_locator::BookId;
use chimera_testkit::{ChmlibReader, Expected, built_fixtures};
use std::sync::Arc;

fn fixture(name: &str) -> (Arc<dyn ContainerRead>, Expected, ContentService) {
    let case = built_fixtures("chmcmd")
        .unwrap()
        .into_iter()
        .find(|case| case.case() == name)
        .unwrap();
    let reader = Arc::new(ChmlibReader::open(case.chm_path()).unwrap());
    let expected = case.expected().unwrap();
    let opts = ServeOptions {
        book: BookId::from_content(name.as_bytes()),
        book_encoding: encoding_for_lcid(expected.system.lcid),
        path_encoding: encoding_for_lcid(reader.header_lcid()),
        origin_base: "chm://abc/".into(),
        inject_theme: true,
        frame_ancestors: vec!["tauri://localhost".into(), "'self'".into()],
    };
    let service = ContentService::new(reader.clone(), opts);
    (reader, expected, service)
}

fn html(service: &ContentService, path: &str) -> String {
    let response = service.serve(
        path.trim_start_matches('/'),
        None,
        Some(ByteRange::From(u64::MAX)),
    );
    assert_eq!(response.status, 200);
    assert_eq!(response.mime, "text/html; charset=utf-8");
    assert!(response.headers.contains(&(
        "Content-Security-Policy".into(),
        csp(&["tauri://localhost".into(), "'self'".into()])
    )));
    assert!(
        response
            .headers
            .contains(&("X-Content-Type-Options".into(), "nosniff".into()))
    );
    String::from_utf8(response.body).unwrap()
}

#[test]
fn expected_paths_links_and_anchors() {
    for case in [
        "path-tolerance",
        "anchors",
        "cross-book-a",
        "cross-book-b",
        "activex",
    ] {
        let (book, expected, service) = fixture(case);
        let encoding = encoding_for_lcid(book.header_lcid());
        let index = PathIndex::build(book.as_ref());
        for (href, expected) in expected.resolve {
            let LinkTarget::Internal { path, .. } = resolve_link("/", &href, encoding) else {
                panic!("{href}")
            };
            assert_eq!(book.entries()[index.lookup(&path).unwrap()].path, expected);
        }
        for link in expected.links {
            let src = String::from_utf8(book.read_path(&link.from).unwrap()).unwrap();
            assert!(src.contains(&link.href));
            let (path, fragment) = match resolve_link(&link.from, &link.href, encoding) {
                LinkTarget::Internal { path, fragment } => {
                    assert_eq!(link.to.book, None);
                    (
                        book.entries()[index.lookup(&path).unwrap()].path.clone(),
                        fragment,
                    )
                }
                LinkTarget::OtherBook {
                    file,
                    raw_path,
                    raw_fragment,
                } => {
                    let target = link.to.book.unwrap();
                    assert_eq!(file, format!("{target}.chm"));
                    let (other, _, _) = fixture(&target);
                    let path =
                        resolve_other_book_path(&raw_path, encoding_for_lcid(other.header_lcid()))
                            .unwrap();
                    let i = PathIndex::build(other.as_ref()).lookup(&path).unwrap();
                    (
                        other.entries()[i].path.clone(),
                        raw_fragment
                            .map(|f| decode_fragment(&f, encoding_for_lcid(other.header_lcid()))),
                    )
                }
                _ => panic!("未解析到页面"),
            };
            assert_eq!(path, link.to.path);
            assert_eq!(fragment, link.to.fragment);
        }
        for anchor in expected.anchors {
            let page = html(&service, &anchor.path);
            assert_eq!(
                ["id", "name"]
                    .iter()
                    .any(|attr| page.contains(&format!(r#"{attr}="{}""#, anchor.fragment))),
                anchor.exists
            );
        }
        insta::assert_snapshot!(case, html(&service, "index.htm"));
        if case == "anchors" {
            insta::assert_snapshot!("chapter", html(&service, "chapter.htm"));
        }
    }
}

#[test]
fn legacy_charsets_bom_and_conflicts() {
    for case in ["enc-gbk", "enc-big5"] {
        let (_, expected, service) = fixture(case);
        for search in expected.search {
            for path in search.expect_paths {
                let page = html(&service, &path);
                assert!(page.contains(&search.q));
                assert!(!page.contains(['\u{feff}', '\u{fffd}']));
                insta::assert_snapshot!(format!("{case}-{}", path.trim_start_matches('/')), page);
            }
        }
    }
}

#[test]
fn ranges_use_inclusive_end_and_do_not_overflow() {
    let (book, _, service) = fixture("anchors");
    let bytes = book.read_path("/tall.png").unwrap();
    let len = bytes.len();
    let full = service.serve("TALL.png", Some("v=1"), None);
    assert_eq!(full.status, 200);
    assert_eq!(full.body, bytes);
    assert_eq!(full.mime, "image/png");
    for (range, expected) in [
        (ByteRange::From(3), 3..len),
        (ByteRange::Closed(1, 3), 1..4),
        (ByteRange::Closed(1, u64::MAX), 1..len),
        (ByteRange::Suffix(2), len - 2..len),
        (ByteRange::Suffix(u64::MAX), 0..len),
    ] {
        let r = service.serve("tall.png", None, Some(range));
        assert_eq!(r.status, 206);
        let (mut prepared, stream) = service.prepare("TALL.png", None, Some(range));
        let mut stream = stream.unwrap();
        assert!(prepared.body.is_empty());
        while stream.remaining() != 0 {
            prepared.body.extend(stream.read_chunk(13).unwrap());
        }
        assert_eq!(prepared, r);
        assert_eq!(
            r.headers
                .iter()
                .find(|(k, _)| k == "Content-Range")
                .unwrap()
                .1,
            format!("bytes {}-{}/{len}", expected.start, expected.end - 1)
        );
        assert_eq!(r.body, bytes[expected]);
    }
    for range in [
        ByteRange::From(len as u64),
        ByteRange::Closed(3, 2),
        ByteRange::Suffix(0),
        ByteRange::Closed(u64::MAX, u64::MAX),
    ] {
        let r = service.serve("tall.png", None, Some(range));
        assert_eq!(r.status, 416);
        let (prepared, stream) = service.prepare("tall.png", None, Some(range));
        assert!(stream.is_none());
        assert_eq!(prepared, r);
        assert!(
            r.headers
                .contains(&("Content-Range".into(), format!("bytes */{len}")))
        );
    }
}
