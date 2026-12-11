use super::*;
use encoding_rs::{GB18030, UTF_8};

fn internal(path: &str, fragment: Option<&str>) -> LinkTarget {
    LinkTarget::Internal {
        path: path.into(),
        fragment: fragment.map(str::to_owned),
    }
}

#[test]
fn normalizes_relative_absolute_and_fragment_links() {
    let base = "/Guide/child/page.htm";
    for (href, path, fragment) in [
        (
            r"..\./Mixed%20Case.HTM#part%202",
            "/Guide/Mixed Case.HTM",
            Some("part 2"),
        ),
        (r"\index.htm?x=1#top", "/index.htm", Some("top")),
        ("/x/%2e%2e/hello%23world.htm", "/hello#world.htm", None),
        ("dir%2Fpage.htm", "/Guide/child/dir/page.htm", None),
        ("dir/", "/Guide/child/dir/", None),
        ("#part", base, Some("part")),
        ("?from=guide", base, None),
        ("#?", base, Some("?")),
        ("", base, None),
        ("a%ZZ.htm#", "/Guide/child/a%ZZ.htm", None),
        ("a%2520.htm", "/Guide/child/a%20.htm", None),
    ] {
        assert_eq!(
            resolve_link(base, href, UTF_8),
            internal(path, fragment),
            "{href}"
        );
    }
    assert_eq!(
        resolve_link("/a.htm", "../outside.htm", UTF_8),
        LinkTarget::InvalidPath
    );
}

#[test]
fn decodes_legacy_path_bytes_without_corrupting_unicode() {
    for href in ["星图.htm", "%E6%98%9F%E5%9B%BE.htm", "%D0%C7%CD%BC.htm"] {
        assert_eq!(
            resolve_link("/index.htm", href, GB18030),
            internal("/星图.htm", None)
        );
    }
    assert_eq!(
        resolve_link("/星图/index.htm", "%D0%C7%CD%BC.htm", GB18030),
        internal("/星图/星图.htm", None)
    );
    assert_eq!(
        resolve_link("/index.htm", "目录/%D0%C7%CD%BC.htm", GB18030),
        internal("/目录/星图.htm", None)
    );
}

#[test]
fn recognizes_cross_book_schemes_and_preserves_target_bytes() {
    for prefix in ["ms-its:", "MK:@MSITStore:", "ITS:"] {
        let href = format!(r"{prefix}C:\Books\Other%20Book.CHM::\%D0%C7%CD%BC.htm#x");
        assert_eq!(
            resolve_link("/index.htm", &href, UTF_8),
            LinkTarget::OtherBook {
                file: "C:/Books/Other Book.CHM".into(),
                raw_path: r"\%D0%C7%CD%BC.htm".into(),
                fragment: Some(b"x".to_vec()),
            }
        );
    }
    assert_eq!(
        resolve_link("/sub/index.htm", "ms-its:::/other.htm", UTF_8),
        internal("/other.htm", None)
    );
    assert_eq!(
        resolve_link("/index.htm", "its:other.chm", UTF_8),
        LinkTarget::OtherBook {
            file: "other.chm".into(),
            raw_path: String::new(),
            fragment: None
        }
    );
}

#[test]
fn distinguishes_network_mail_script_and_other_schemes() {
    for href in [
        "hTtPs://example.test/a",
        "http://example.test",
        "//example.test/a",
        "ftp://example.test",
    ] {
        assert_eq!(
            resolve_link("/index.htm", href, UTF_8),
            LinkTarget::External
        );
    }
    assert_eq!(
        resolve_link("/a.htm", "MAILTO:a@b", UTF_8),
        LinkTarget::Mailto
    );
    assert_eq!(
        resolve_link("/a.htm", "JavaScript:history.back()", UTF_8),
        LinkTarget::Script
    );
    assert_eq!(
        resolve_link("/a.htm", "file:///a.htm", UTF_8),
        LinkTarget::Unsupported
    );
}

/// PR #7 Codex 评审：GBK 尾字节 0x5C 不得被当作路径分隔符。
#[test]
fn cross_book_paths_decode_before_normalizing_separators() {
    // 「乗」在 GBK 中是 0x81 0x5C。
    assert_eq!(
        decode_other_book_path("/%81%5C.htm", GB18030).as_deref(),
        Some("/乗.htm")
    );
    assert_eq!(
        decode_other_book_path(r"\sub\..\%D0%C7%CD%BC.htm", GB18030).as_deref(),
        Some("/星图.htm")
    );
    assert_eq!(decode_other_book_path("", UTF_8).as_deref(), Some("/"));
    assert_eq!(decode_other_book_path("/../x.htm", UTF_8), None);
}
