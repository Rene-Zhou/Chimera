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
        ContentService::new(
            Arc::new(self),
            ServeOptions {
                book: BookId::from_content(b"test"),
                book_encoding: GBK,
                path_encoding: GBK,
                origin_base: "http://chm.localhost/book/".into(),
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
        assert_eq!(r.mime, "text/css");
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
fn headless_frames_and_query_escaping() {
    let raw = r##"<!-- <head> --><script>f()</script><frameset><frame src="..\b%23%3F.htm?a=1&amp;b=2#x%20y" name="t"></frameset><a target="t" href="a&amp;b.htm">A</a><a href="its:b.chm::\%81%5C.htm#z">B</a>"##;
    let s = Book::new(&["/dir/a.htm"], raw).service();
    let text = String::from_utf8(s.serve("dir/a.htm", None, None).body).unwrap();
    assert!(
        text.starts_with(r#"<script src="http://chm.localhost/book/_chimera/bridge.js"></script>"#)
    );
    assert!(!text.contains("theme.css"));
    assert!(text.contains("http://chm.localhost/book/b%23%3F.htm?a=1&amp;b=2#x%20y"));
    assert!(text.contains(r#"target="t" href="http://chm.localhost/book/dir/a%26b.htm""#));
    assert!(text.contains("open-book?file=b.chm&amp;path=%5C%2581%255C.htm#z"));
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
