use chimera_chm::{ChmError, ContainerRead, Entry, Result, Section};
use chimera_content::{
    path::PathIndex,
    serve::{ByteRange, ContentService, ServeOptions},
};
use chimera_locator::BookId;
use encoding_rs::GBK;
use std::{ops::Range, sync::Arc};

struct Book {
    entries: Vec<Entry>,
    bytes: Vec<u8>,
}

impl Book {
    fn new(paths: &[&str], text: &str) -> Self {
        Self {
            entries: paths
                .iter()
                .map(|&path| Entry {
                    path: path.into(),
                    raw_path: path.as_bytes().into(),
                    section: Section::Uncompressed,
                    offset: 0,
                    length: text.len() as u64,
                })
                .collect(),
            bytes: text.into(),
        }
    }
    fn service(self) -> ContentService {
        self.service_at("http://chm.localhost/book/")
    }
    fn service_at(self, origin: &str) -> ContentService {
        ContentService::new(
            Arc::new(self),
            ServeOptions {
                book: BookId::from_content(b"test"),
                book_encoding: GBK,
                path_encoding: GBK,
                origin_base: origin.into(),
                inject_theme: false,
                frame_ancestors: vec![],
            },
        )
    }
}

impl ContainerRead for Book {
    fn entries(&self) -> &[Entry] {
        &self.entries
    }
    fn entry(&self, path: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.path == path)
    }
    fn header_lcid(&self) -> u32 {
        2052
    }
    fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        self.read_range(entry, 0..entry.length)
    }
    fn read_range(&self, entry: &Entry, range: Range<u64>) -> Result<Vec<u8>> {
        assert!(range.end - range.start <= self.bytes.len() as u64);
        if entry.path == "/broken.htm" {
            return Err(ChmError::NotChm);
        }
        if entry.path == "/broken.png" {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        if matches!(entry.path.as_str(), "/short.png" | "/short") {
            return Ok(Vec::new());
        }
        Ok(self.bytes[range.start as usize..range.end as usize].to_vec())
    }
}

#[test]
fn exact_then_simple_fold_in_entry_order() {
    let index = PathIndex::build(&Book::new(&["/A", "/a", "/ß", "/Σ", "/Σ"], ""));
    assert_eq!(index.lookup("/a"), Some(1));
    assert_eq!(index.lookup("/Σ"), Some(3));
    assert_eq!(index.lookup("/ς"), Some(3));
    assert_eq!(index.lookup("/ẞ"), Some(2));
    assert_eq!(index.lookup("/ss"), None);
    let index = PathIndex::build(&Book::new(&["/Aa", "/aA"], ""));
    assert_eq!(index.lookup("/AA"), Some(0));
}

#[test]
fn reserved_and_invalid_paths_are_not_served() {
    let service = Book::new(
        &[
            "/_chimera/bridge.js",
            "/file#?.css",
            "/file%23.css",
            "/broken.htm",
        ],
        "body{}",
    )
    .service();
    for raw in [
        "_CHIMERA/bridge.js",
        "%5Fchimera%2Fbridge.js",
        r"a\..\_chimera\bridge.js",
        "../file%23%3F.css",
    ] {
        assert_eq!(service.serve(raw, None, None).status, 404);
    }
    for raw in ["file%23%3F.css", "file%2523.css"] {
        let r = service.serve(raw, Some("foo"), None);
        assert_eq!(r.mime, "text/css; charset=utf-8");
        assert_eq!(r.body, b"body{}");
    }
    let r = service.serve("<script>alert(1)</script>", None, None);
    assert_eq!(r.status, 404);
    let text = String::from_utf8(r.body).unwrap();
    assert!(text.contains("&lt;script&gt;") && !text.contains("<script>"));
    assert_eq!(service.serve("broken.htm", None, None).status, 500);
}

#[test]
fn bounded_reads_and_empty_range() {
    let mut book = Book::new(&["/empty.png", "/huge.htm", "/huge.png"], "");
    book.entries[1].length = u64::MAX;
    book.entries[2].length = u64::MAX;
    let s = book.service();
    for path in ["huge.htm", "huge.png"] {
        assert_eq!(s.serve(path, None, None).status, 500);
    }
    assert_eq!(
        s.serve("empty.png", None, Some(ByteRange::Suffix(1)))
            .status,
        416
    );
}

#[test]
fn desktop_limits_the_requested_span_not_the_whole_resource() {
    let mut book = Book::new(&["/large.png"], "012345");
    let length = 64 * 1024 * 1024 + 2;
    book.entries[0].length = length;
    let service = book.service();

    let oversized = service.serve("large.png", None, Some(ByteRange::From(1)));
    assert_eq!(oversized.status, 500);
    let small = service.serve("large.png", None, Some(ByteRange::Closed(1, 4)));
    assert_eq!(small.status, 206);
    assert_eq!(small.body, b"1234");
    assert!(
        small
            .headers
            .contains(&("Content-Range".into(), format!("bytes 1-4/{length}")))
    );
}

#[test]
fn prepared_binary_owns_its_entry_and_stays_inside_the_selected_range() {
    let service = Book::new(&["/broken.png", "/file%23.png"], "0123456789").service();
    let (head, body) = service.prepare("FILE%2523.PNG", Some(""), Some(ByteRange::Closed(2, 7)));
    drop(service);
    assert_eq!(head.status, 206);
    assert_eq!(head.mime, "image/png");
    assert!(head.body.is_empty());
    assert!(
        head.headers
            .contains(&("Content-Length".into(), "6".into()))
    );
    let mut body = body.unwrap();
    for max in [0, 65537, usize::MAX] {
        assert!(body.read_chunk(max).is_err());
        assert_eq!(body.remaining(), 6);
    }
    assert_eq!(body.read_chunk(2).unwrap(), b"23");
    assert_eq!(body.remaining(), 4);
    assert_eq!(body.read_chunk(65536).unwrap(), b"4567");
    assert_eq!(body.remaining(), 0);
    assert!(body.read_chunk(1).unwrap().is_empty());

    let empty = Book::new(&["/empty.png"], "").service();
    let (head, body) = empty.prepare("empty.png", None, None);
    assert_eq!(head.status, 200);
    assert!(body.unwrap().read_chunk(1).unwrap().is_empty());
}

#[test]
fn short_read_and_io_failure_are_not_eof_and_neither_advances() {
    let service = Book::new(&["/broken.png", "/short.png"], "0123456789").service();
    for path in ["short.png", "broken.png"] {
        let (head, body) = service.prepare(path, None, Some(ByteRange::Suffix(4)));
        assert_eq!(head.status, 206);
        let mut body = body.unwrap();
        for _ in 0..2 {
            let error = body.read_chunk(2).unwrap_err();
            if path == "broken.png" {
                assert!(matches!(error, ChmError::Io(_)));
            }
            assert_eq!(body.remaining(), 4);
        }
        assert_eq!(service.serve(path, None, None).status, 500);
    }
}

#[test]
fn incomplete_sniff_does_not_turn_a_document_into_a_binary_stream() {
    let service = Book::new(&["/short"], "<html>text").service();
    let (response, body) = service.prepare("short", None, Some(ByteRange::From(2)));
    assert_eq!(response.status, 500);
    assert!(body.is_none());
}

#[test]
fn prepared_documents_and_errors_use_the_complete_pipeline() {
    let service = Book::new(
        &["/_chimera/bridge.js", "/broken.htm", "/page", "/style.css"],
        "<html><head></head><body>text",
    )
    .service();
    for path in [
        "page",
        "style.css",
        "missing",
        "broken.htm",
        "%5Fchimera/bridge.js",
    ] {
        let range = Some(ByteRange::Suffix(0));
        let (response, stream) = service.prepare(path, None, range);
        assert!(stream.is_none());
        assert_eq!(response, service.serve(path, None, range));
        if path == "page" || path == "style.css" {
            assert_eq!(response.status, 200);
        }
    }
    let service = Book::new(&["/asset"], "GIF89a...").service();
    let (head, body) = service.prepare("asset", None, Some(ByteRange::Suffix(2)));
    assert_eq!(head.mime, "image/gif");
    assert_eq!(body.unwrap().read_chunk(3).unwrap(), b"..");
}

#[test]
fn headless_frames_and_query_escaping() {
    let raw = r##"<!-- <head> --><script>f()</script><frameset><frame src="..\b%23%3F.htm?a=1&amp;b=2#x%20y" name="t"></frameset><a target="t" href="a&amp;b.htm">A</a><a href="its:b.chm::\%81%5C.htm#z">B</a>"##;
    let s = Book::new(&["/dir/a.htm"], raw).service();
    let text = String::from_utf8(s.serve("dir/a.htm", None, None).body).unwrap();
    assert!(text.starts_with(
        r#"<!-- <head> --><script src="http://chm.localhost/book/_chimera/bridge.js"></script>"#
    ));
    assert!(!text.contains("theme.css"));
    assert!(text.contains("http://chm.localhost/book/b%23%3F.htm?a=1&amp;b=2#x%20y"));
    assert!(text.contains(r#"target="t" href="http://chm.localhost/book/dir/a%26b.htm""#));
    assert!(text.contains("open-book?file=b.chm&amp;path=%5C%2581%255C.htm&amp;fragment=z"));
}

#[test]
fn meta_and_control_strings_are_not_markup() {
    let raw = r#"<head><meta http-equiv="CONTENT-type" content="text/html;charset=gbk"><meta name=x content="charset=gbk"></head><object classid="CLSID:ADB880A6-D8FF-11CF-9377-00AA003B7A11"><param NAME=command VALUE="Related Topics"><param name=item1 value="&lt;img&gt;;a.htm"></object><object classid="other">fallback</object>"#;
    let text = String::from_utf8(
        Book::new(&["/x.htm"], raw)
            .service()
            .serve("x.htm", None, None)
            .body,
    )
    .unwrap();
    assert!(text.contains("text/html; charset=utf-8"));
    assert!(text.contains("name=x content=\"charset=gbk\""));
    assert!(text.contains("&lt;img&gt;") && !text.contains("<img>"));
    assert!(text.contains("fallback"));
}

#[test]
fn sniff_unknown_extensions_before_applying_range() {
    let html = Book::new(&["/page"], " <!DOCTYPE html><body>text</body>").service();
    let r = html.serve("page", None, Some(ByteRange::From(10)));
    assert_eq!(r.status, 200);
    assert!(String::from_utf8(r.body).unwrap().contains("bridge.js"));
    let image = Book::new(&["/asset"], "GIF89a...").service();
    let r = image.serve("asset", None, Some(ByteRange::From(3)));
    assert_eq!(r.status, 206);
    assert_eq!(r.mime, "image/gif");
    assert_eq!(r.body, b"89a...");
}

#[test]
fn malformed_and_reserved_relative_links_cannot_escape_the_book() {
    let page = r#"<a href="../other/page.htm">a</a><img src="%2E%2e/a.png"><a href="/_chimera/open-book?file=x">b</a><a href="https://example.test/">c</a><a href="javascript:f()">d</a><img src="data:image/png;base64,AA==">"#;
    let s = Book::new(&["/a.htm"], page).service();
    let html = String::from_utf8(s.serve("a.htm", None, None).body).unwrap();
    for invalid in ["../other", "%2E%2e", "open-book"] {
        assert!(!html.contains(invalid));
    }
    for unchanged in [
        "https://example.test/",
        "javascript:f()",
        "data:image/png;base64,AA==",
    ] {
        assert!(html.contains(unchanged));
    }
}

#[test]
fn inject_once_before_scripts_and_rewrite_across_chunks() {
    let page = format!(
        "{}<head><script>f()</script></head><head></head><a href='x.htm'>x</a>",
        " ".repeat(32766)
    );
    let s = Book::new(&["/a.htm"], &page).service();
    let html = String::from_utf8(s.serve("a.htm", None, None).body).unwrap();
    assert_eq!(html.matches("bridge.js").count(), 1);
    assert!(html.find("bridge.js").unwrap() < html.find("f()").unwrap());
    assert!(html.contains("http://chm.localhost/book/x.htm"));
}

#[test]
fn bound_large_attributes_and_nested_objects() {
    let oversized = format!("{}../b.png", "a".repeat(65536));
    let raw = format!(r#"<img src="{oversized}">"#);
    let r = Book::new(&["/x.htm"], &raw)
        .service()
        .serve("x.htm", None, None);
    assert_eq!(r.status, 200);
    assert!(!String::from_utf8(r.body).unwrap().contains(&oversized));
    let s = Book::new(&["/x.htm"], &"<object>".repeat(130)).service();
    assert_eq!(s.serve("x.htm", None, None).status, 500);
}

fn rewrite(page: &str) -> String {
    let r = Book::new(&["/a.htm", "/Asset.js"], page)
        .service()
        .serve("a.htm", None, None);
    assert_eq!(r.status, 200);
    String::from_utf8(r.body).unwrap()
}

#[test]
fn only_document_head_can_receive_bridge() {
    let prefix = " \n<!--lead--><!doctype html>\n<html lang='en'>\n";
    for (before, rest) in [
        ("", "<body><script>run()</script>"),
        ("<HEAD id='h'>", "<script>run()</script></head>"),
        (
            "",
            "<template><head></head></template><script>run()</script>",
        ),
        (
            "",
            "<object classid=adb880a6-d8ff-11cf-9377-00aa003b7a11><head></head></object><script>run()</script>",
        ),
        (
            "",
            "<noscript><head></head></noscript><script>run()</script>",
        ),
        ("", "<plaintext><head>"),
        ("", "<!-- unfinished <head>"),
        ("", "text<head></head>"),
        ("", "<script>run()</script><head>"),
        ("", ""),
    ] {
        let html = rewrite(&format!("{prefix}{before}{rest}"));
        assert!(html.starts_with(&format!("{prefix}{before}<script src=\"http://chm.localhost/book/_chimera/bridge.js\"></script>")), "{html}");
        assert_eq!(html.matches("bridge.js").count(), 1);
    }
}

#[test]
fn absolute_references_enforce_book_boundaries() {
    for url in [
        "http://chm.localhost/other/v",
        "//chm.localhost/other/v",
        "chm://other/v",
        "HTTP://CHM.LOCALHOST:80/book2/v",
        "http://chm.localhost/book/%2e%2e/other/v",
        "http://user@chm.localhost/other/v",
        "http://%63hm.localhost/other/v",
        "http://chm.localhost/book/_ChImErA/v",
        "http://chm.localhost/book/%2e%2e%2fother/v",
        r"http:\\chm.localhost\other\v",
    ] {
        let html = rewrite(&format!(
            r#"<script src="{url}"></script><iframe src="{url}"></iframe><img src="{url}"><link rel=stylesheet href="{url}"><a href="{url}">go</a><svg><use xlink:href="{url}"/></svg>"#
        ));
        assert_eq!(html.matches("src=").count(), 1, "{html}");
        assert!(!html.contains("href="), "{html}");
    }
    for url in [
        "http://chm.localhost/book/asset.js",
        "//chm.localhost/book/asset.js",
        "chm://book/asset.js",
    ] {
        let html = rewrite(&format!("<script src='{url}?a=1#f'></script>"));
        assert!(
            html.contains("http://chm.localhost/book/Asset.js?a=1#f"),
            "{html}"
        );
    }
}

#[test]
fn navigation_resource_and_refresh_policy() {
    for url in [
        "data:text/html,abc",
        "blob:https://example.test/id",
        "ftp://host/x",
    ] {
        let html = rewrite(&format!(
            "<a href='{url}'><area href='{url}'><form action='{url}'><button formaction='{url}'><iframe src='{url}'></iframe><frame src='{url}'><meta http-equiv=Refresh content='0;url={url}'>"
        ));
        assert!(!html.contains(url), "{html}");
    }
    let html = rewrite(
        r#"<meta http-equiv="refr&#101sh" content="0;url=https://example.test/"><iframe src="https://example.test/"></iframe><img src="data:image/png,abc"><video poster="poster.png"></video><form action='next.htm'><img src="its:x.chm::/a.png"><img src="https://example.test/x">"#,
    );
    assert!(
        !html.contains("example.test") && !html.contains("open-book"),
        "{html}"
    );
    for value in ["data:image/png,abc", "/book/poster.png", "/book/next.htm"] {
        assert!(html.contains(value));
    }
    assert!(
        !rewrite(&format!("<img src='data:img,{}'>", "a".repeat(1024 * 1024))).contains("data:")
    );
}

#[test]
fn srcset_candidates_include_data_commas() {
    let html = rewrite(
        r#"<source srcset="a.png 1x, //chm.localhost/other/v 2x, data:image/png;base64,AA== 3x, b.png 4x"><img srcset='x.png, y.png 200w'>"#,
    );
    assert!(html.contains("http://chm.localhost/book/a.png 1x, data:image/png;base64,AA== 3x, http://chm.localhost/book/b.png 4x"), "{html}");
    assert!(html.contains("http://chm.localhost/book/x.png, http://chm.localhost/book/y.png 200w"));
}

#[test]
fn decode_attribute_references_once_before_url_parsing() {
    let html = rewrite(
        r#"<a href='a&#38-b.htm'><img src=a&#x26-b.htm><a href="a&amp;#38-b.htm"><a href='b&copy-c.htm'><a href='b&copy=x'><a href="its:b.chm::/%D0%C7.htm#%D0%C7">"#,
    );
    assert_eq!(html.matches("a%26-b.htm").count(), 2, "{html}");
    assert!(html.contains("a%26#38-b.htm"));
    assert!(html.contains("b%C2%A9-c.htm") && html.contains("b%26copy%3Dx"));
    assert!(
        html.contains("open-book?file=b.chm&amp;path=%2F%25D0%25C7.htm&amp;fragment=%25D0%25C7"),
        "{html}"
    );
}

#[test]
fn klink_only_exposes_bounded_keywords() {
    for words in ["k;".repeat(40), "星".repeat(1100)] {
        let html = rewrite(&format!(
            "<object classid=adb880a6-d8ff-11cf-9377-00aa003b7a11><param name=Command value=KLink><param name=Item1 value=secret.chm><param name=Item2 value='{words}'><param name=DefaultTopic value=secret.htm></object>"
        ));
        let value = html
            .split("klink?type=klink&amp;keywords=")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        assert!(!value.contains('&') && !html.contains("secret"));
        let words = percent_encoding::percent_decode_str(value)
            .decode_utf8()
            .unwrap();
        assert!(
            !words.is_empty() && words.chars().count() <= 1024 && words.split(';').count() <= 32
        );
    }
}

#[test]
fn all_status_codes_have_security_headers() {
    let s = Book::new(&["/ok.png", "/broken.htm", "/_cHiMeRa/v", "/guide/"], "abc").service();
    for (path, range, expected) in [
        ("ok.png", None, 200),
        ("ok.png", Some(ByteRange::From(1)), 206),
        ("_cHiMeRa/v", None, 404),
        ("%255Fchimera/v", None, 404),
        ("guide/", None, 404),
        ("ok.png", Some(ByteRange::From(4)), 416),
        ("broken.htm", None, 500),
    ] {
        let r = s.serve(path, None, range);
        assert_eq!(r.status, expected);
        assert!(r.headers.contains(&(
            "Content-Security-Policy".into(),
            chimera_content::serve::csp(&[])
        )));
        assert!(
            r.headers
                .contains(&("X-Content-Type-Options".into(), "nosniff".into()))
        );
    }
    let r = Book::new(&["/empty.png"], "")
        .service()
        .serve("empty.png", None, None);
    assert_eq!(r.status, 200);
    assert!(r.body.is_empty() && r.headers.contains(&("Content-Length".into(), "0".into())));
}

#[test]
fn sniff_bom_before_unknown_mime() {
    let page = "\u{feff} <!doctype html><body>星";
    for bytes in [
        page.as_bytes().to_vec(),
        page.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        page.encode_utf16().flat_map(u16::to_be_bytes).collect(),
    ] {
        let mut book = Book::new(&["/p"], "");
        book.entries[0].length = bytes.len() as u64;
        book.bytes = bytes;
        let r = book.service().serve("p", None, None);
        assert_eq!(r.mime, "text/html; charset=utf-8");
        let html = String::from_utf8(r.body).unwrap();
        assert!(html.contains("bridge.js") && html.contains('星'));
    }
}

#[test]
fn prologue_survives_declarations_and_line_endings() {
    for prefix in [
        "<?xml version='1.0'?>\r\n<!doctype html><html>",
        "<!--intro\r\npage-->\r\n<!doctype html><html>",
        "<!doctype html><html lang='en'\r\n dir='ltr'><head>",
        "<!doctype html><html><head title='a&#38-b'>",
    ] {
        let html = rewrite(&format!("{prefix}<body>ok"));
        assert!(html.starts_with(&format!("{prefix}<script src=")), "{html}");
    }
}

#[test]
fn native_and_custom_origins_only_accept_the_current_book() {
    for origin in ["chm://book/", "https://reader.test/library/book/"] {
        let page = format!(
            "<a href='{origin}asset.js'><a href='//chm.localhost/book/asset.js'><a href='chm://other/x'><a href='//chm.localhost/other/x'><a href='https://reader.test/library/other/x'>"
        );
        let s = Book::new(&["/a.htm", "/Asset.js"], &page).service_at(origin);
        let html = String::from_utf8(s.serve("a.htm", None, None).body).unwrap();
        assert_eq!(
            html.matches(&format!("{origin}Asset.js")).count(),
            2,
            "{html}"
        );
        assert!(!html.contains("chm://other") && !html.contains("localhost/other"));
        if origin.starts_with("https") {
            assert!(!html.contains("library/other"));
        }
    }
}

#[test]
fn dropping_a_url_does_not_expose_duplicate_attributes() {
    let html = rewrite(
        r#"<img src="http://chm.localhost/other/a" SRC="http://chm.localhost/other/b"><a href="data:x" href="data:y">"#,
    );
    assert!(
        !html.contains("other/") && !html.contains("data:"),
        "{html}"
    );
}

#[test]
fn expanded_srcset_stops_at_the_rewrite_budget() {
    let path = format!("/{}/a.htm", "x".repeat(8192));
    let page = format!("<img srcset='{}'>", "p 1x, ".repeat(512));
    let s = Book::new(&[&path], &page).service();
    assert_eq!(s.serve(&path, None, None).status, 500);
}

#[test]
fn data_only_survives_on_resource_attributes() {
    let html = rewrite(
        "<base href='data:a'><link rel=canonical href='data:b'><link rel=stylesheet href='data:text/css,body{}'><video poster='data:image/png,abc'></video>",
    );
    assert!(
        !html.contains("data:a") && !html.contains("data:b"),
        "{html}"
    );
    assert!(html.contains("data:text/css") && html.contains("data:image/png"));
}

#[test]
fn mixed_encoding_survives_html_and_browser_serialization() {
    use chimera_content::path::{decode_fragment, resolve_other_book_path};
    for prefix in [
        "http://chm.localhost/book/",
        "//chm.localhost/book/",
        "chm://book/",
    ] {
        let html = rewrite(&format!(
            "\u{feff}<a href='{prefix}a/../中%D0%C7.htm?q#中%D0%C7'>"
        ));
        let href = html
            .split("href=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        let url = url::Url::parse(href).unwrap();
        assert_eq!(
            resolve_other_book_path(url.path(), GBK).as_deref(),
            Some("/book/中星.htm")
        );
        assert_eq!(decode_fragment(url.fragment().unwrap(), GBK), "中星");
        assert_eq!(url.query(), Some("q"));
    }
    let html = rewrite("\u{feff}<a href='its:b.chm::/中%D0%C7.htm#中%D0%C7+%2520&amp;#'>");
    let href = html
        .split("href=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let url = url::Url::parse(&href.replace("&amp;", "&")).unwrap();
    assert!(url.fragment().is_none());
    let args: std::collections::HashMap<_, _> = url.query_pairs().collect();
    assert_eq!(args["path"], "/中%D0%C7.htm");
    assert_eq!(args["fragment"], "中%D0%C7+%2520&#");
    assert_eq!(
        resolve_other_book_path(&args["path"], GBK).as_deref(),
        Some("/中星.htm")
    );
    assert_eq!(decode_fragment(&args["fragment"], GBK), "中星+%20&#");
}

fn stylesheet(bytes: Vec<u8>, origin: &str) -> String {
    let mut book = Book::new(&["/a.css"], "");
    book.entries[0].length = bytes.len() as u64;
    book.bytes = bytes;
    let r = book
        .service_at(origin)
        .serve("a.css", None, Some(ByteRange::From(3)));
    assert_eq!(r.status, 200);
    assert_eq!(r.mime, "text/css; charset=utf-8");
    assert!(!r.headers.iter().any(|(name, _)| name.contains("Range")));
    String::from_utf8(r.body).unwrap()
}

#[test]
fn static_css_uses_one_url_policy_in_all_three_locations() {
    let css = r#"@import /**/ "http://chm.localhost/other/a.css";
@im\70 ort url(//chm.localhost/other/b.css);
@import "chm://other/c.css" screen;
p{background:URL(  http://chm.localhost/other/bg );
mask:url("//chm.localhost/other/m");
mask:url("\a0 http://chm.localhost/other/space");
src:url(chm://other/font);
border-image:url(../other/out);
cursor:u\72l(\2f\2f chm.localhost/oth\65 r/escape);
list-style:url("chm:\2f /other/quoted");
background-image:image-set("chm://other/set" 1x,url(chm://other/set2) 2x);
content:"url(chm://fake/string)"; /* url(chm://fake/comment) */
color:red;background:url(https://example.test/ok);mask:url(chm://book/ok.svg)}"#;
    let attr = rewrite(&format!("<p style='{}'>", css));
    let style = rewrite(&format!("<style>{css}</style>"));
    let file = stylesheet(css.into(), "http://chm.localhost/book/");
    for s in [attr, style, file] {
        assert!(!s.contains("other/") && !s.contains("escape"), "{s}");
        for preserved in [
            "url(chm://fake/string)",
            "url(chm://fake/comment)",
            "https://example.test/ok",
            "ok.svg",
            "color:red",
        ] {
            assert!(s.contains(preserved), "{s}");
        }
    }
}

#[test]
fn css_custom_origin_chunking_entities_and_raw_text() {
    let prefix = " ".repeat(32768 - "<style>a{mask:ur".len());
    let html = rewrite(&format!(
        "{prefix}<style>a{{mask:url(//chm.localhost/other/m)}}</style><style>b{{src:url(x?a=\\3c /style>)}}</style><p style='mask:url(&#47;&#47;chm.localhost/other/x)'>"
    ));
    assert!(!html.contains("other/"));
    assert_eq!(html.matches("</style>").count(), 2);
    assert!(html.contains("b{src:"));
    let css = "a{mask:url(https://reader.test/library/other/m);src:url(../other/font);background:url(https://reader.test/library/book/p)}";
    let output = stylesheet(css.into(), "https://reader.test/library/book/");
    assert!(!output.contains("other/"));
    assert!(output.contains("library/book/p"));
}

#[test]
fn css_encoding_bom_then_charset_then_book() {
    let rule = "a{content:'中星'}";
    for bytes in [
        GBK.encode(rule).0.into_owned(),
        encoding_rs::BIG5
            .encode(&format!("@charset \"big5\";{rule}"))
            .0
            .into_owned(),
        format!("\u{feff}@charset \"gbk\";{rule}").into_bytes(),
        format!("\u{feff}{rule}")
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect(),
    ] {
        assert_eq!(stylesheet(bytes, "chm://book/"), rule);
    }
}

#[test]
fn large_prologue_page_and_dense_attributes_have_bounded_output() {
    let prefix = format!("<!--{}-->", "x".repeat(1024 * 1024));
    let page = format!(
        "{prefix}<head></head>{}{}",
        "t".repeat(4 * 1024 * 1024),
        "<img src=x style='mask:url(x)'>".repeat(4096)
    );
    let out = rewrite(&page);
    assert!(out.starts_with(&format!("{prefix}<head><script")));
    assert_eq!(out.matches("<img ").count(), 4096);
    assert!(out.len() < page.len() + 1024 * 1024);
}

#[test]
fn css_limits_depth_expansion_and_malformed_input() {
    let deep = "a{background:".to_owned() + &"f(".repeat(4096);
    let mut book = Book::new(&["/deep.css", "/huge.css"], &deep);
    book.entries[1].length = u64::MAX;
    let service = book.service();
    for path in ["deep.css", "huge.css"] {
        assert_eq!(service.serve(path, None, None).status, 500);
    }

    let path = format!("/{}/a.htm", "d".repeat(8192));
    let page = format!("<img style='background:{}'>", "url(x),".repeat(512));
    let service = Book::new(&[&path], &page).service();
    assert_eq!(service.serve(&path, None, None).status, 500);

    let malformed = r#"a{mask:url("chm://other/z"#;
    let out = stylesheet(malformed.into(), "chm://book/");
    assert!(!out.contains("other/z"));
}

#[test]
fn css_relative_urls_use_the_stylesheet_directory() {
    let css = r#"@import "base.css";a{src:url(../f.woff);mask:url(#one);background:url(../../other/x);cursor:url("")}"#;
    let r = Book::new(&["/styles/a.css"], css)
        .service()
        .serve("styles/a.css", None, None);
    let out = String::from_utf8(r.body).unwrap();
    assert!(out.contains("/book/styles/base.css"));
    assert!(out.contains("/book/f.woff"));
    assert!(out.contains("url(#one)"));
    assert!(out.contains(r#"cursor:url("")"#));
    assert!(!out.contains("other/x"));
}

#[test]
fn foreign_styles_decode_references_only_in_ordinary_text() {
    for tag in ["svg", "math"] {
        let page = format!(
            r#"<{tag}><style>.bg{{background-image:&#117;rl(//chm.localhost/other/bg.png);mask:url(a&amp;b);content:"&lt;/style&gt;&amp;copy;"}}</style></{tag}>"#
        );
        let html = rewrite(&page);
        assert!(!html.contains("other/"), "{html}");
        assert!(html.contains("/book/a%26b"), "{html}");
        assert!(html.contains("&lt;/style&gt;&amp;copy;"), "{html}");
    }
    let raw = "a{content:'&copy;';mask:&#117;rl(a)}";
    let html = rewrite(&format!(
        "<style>{raw}</style><svg><style><![CDATA[{raw}b{{fill:url(x&amp;y);stroke:url(//chm.localhost/other/y)}}]]></style></svg>"
    ));
    assert!(html.contains(&format!("<style>{raw}</style>")), "{html}");
    assert!(!html.contains("other/"), "{html}");
    assert!(html.contains("/book/x%26amp%3By"), "{html}");
}

#[test]
fn svg_presentation_attributes_use_css_urls() {
    for name in [
        "fill",
        "stroke",
        "filter",
        "clip-path",
        "mask",
        "marker-start",
        "marker-mid",
        "marker-end",
        "cursor",
    ] {
        let html = rewrite(&format!(
            "<svg><path {name}='&#117;rl(//chm.localhost/other/a)'/><path {name}='url(local.svg#x)'/><path {name}='url(#inside)'/></svg>"
        ));
        assert!(!html.contains("other/"), "{html}");
        assert!(
            html.contains("/book/local.svg#x") && html.contains("url(#inside)"),
            "{html}"
        );
    }
    assert!(rewrite("<p fill='url(local)'>").contains("fill='url(local)'"));
}

#[test]
fn css_image_only_rewrites_the_source_string() {
    let css = r#"a{background:image( /**/ "a.png",red),image(rtl 'b.png',blue),image("//chm.localhost/other/x", red);content:image(red, "text")}"#;
    let out = stylesheet(css.into(), "chm://book/");
    assert!(
        out.contains("chm://book/a.png") && out.contains("chm://book/b.png"),
        "{out}"
    );
    assert!(
        !out.contains("other/") && out.contains(r#"image(red, "text")"#),
        "{out}"
    );
}

#[test]
fn css_namespace_is_an_identifier() {
    let ns = r#"@namespace x url(urn:example); @namespace url("urn:default"); @namespace p "urn:other";"#;
    let out = stylesheet(format!("{ns}p{{mask:url(a)}}").into(), "chm://book/");
    assert!(out.starts_with(ns) && out.contains("chm://book/a"), "{out}");
}

#[test]
fn css_utf16_declarations_require_a_bom() {
    let rule = "a{content:'中星'}";
    for label in ["utf-16", "utf-16le", "UTF-16BE"] {
        let css = format!("@charset \"{label}\";{rule}");
        assert_eq!(stylesheet(css.into_bytes(), "chm://book/"), rule);
    }
    let bytes = format!("\u{feff}@charset \"utf-16le\";{rule}")
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    assert_eq!(stylesheet(bytes, "chm://book/"), rule);
}

#[test]
fn css_deep_base_resolution_is_budgeted() {
    let path = format!("/{}a.css", "d/".repeat(32765));
    // 每个目标展开后都超过路径上限，只产生空 URL，不能靠输出大小限制提前终止。
    let css = format!("a{{background:{}}}", "url(pic.png),".repeat(4096));
    let service = Book::new(&[&path], &css).service();
    let start = std::time::Instant::now();
    let response = service.serve(&path, None, None);
    let elapsed = start.elapsed();
    assert_eq!(response.status, 500);
    if !cfg!(debug_assertions) {
        assert!(
            elapsed < std::time::Duration::from_millis(100),
            "{elapsed:?}"
        );
    }
}

#[test]
fn strip_network_hints_before_the_preload_scanner() {
    let html = r#"<link rel="preconnect" href="a">
        <link rel="dns&#x2d;prefetch" href="b">
        <link rel="Prefetch" href="c">
        <link rel="prerender" href="d">
        <link rel="stylesheet PRECONNECT" href="keep.css">
        <meta http-equiv="x-dns-prefetch-control" content="on">
        <a href="a" ping="log">go</a>
        <script type="speculationrules">{"prefetch":[]}</script>
        <script>eval("1")</script><iframe src="child.htm"></iframe>"#;
    let response = Book::new(&["/x.htm", "/keep.css", "/child.htm"], html)
        .service()
        .serve("x.htm", None, None);
    let text = String::from_utf8(response.body).unwrap();
    assert_eq!(text.matches("<link").count(), 1);
    assert!(text.contains("rel=\"stylesheet\"") && text.contains("keep.css"));
    assert!(
        !text.contains("prefetch") && !text.contains("ping=") && !text.contains("speculationrules")
    );
    assert!(text.contains("eval(\"1\")") && text.contains("child.htm"));
}
