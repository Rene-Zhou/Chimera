use chimera_content::path::{
    LinkTarget, decode_fragment, decode_path_bytes, resolve_link, resolve_other_book_path,
};
use encoding_rs::{GBK, UTF_8, WINDOWS_1252};

#[test]
fn split_then_decode_once() {
    for (href, path, fragment) in [
        (r"..\.\星图/%81%5C.htm?x#f%20g", "/星图/乗.htm", Some("f g")),
        ("./%23%3F%2520.htm", "/目录/#?%20.htm", None),
        ("a%2Fb%5C..%5Cz/", "/目录/a/z/", None),
        ("%zz%", "/目录/%zz%", None),
        ("#%D0%C7", "/目录/a%20.htm", Some("星")),
        ("?v=1#?", "/目录/a%20.htm", Some("?")),
        ("ms-its:::/p.htm#x", "/p.htm", Some("x")),
    ] {
        assert_eq!(
            resolve_link("/目录/a%20.htm", href, GBK),
            LinkTarget::Internal {
                path: path.into(),
                fragment: fragment.map(str::to_owned)
            }
        );
    }
    assert_eq!(decode_path_bytes("星".as_bytes(), GBK), "星");
    assert_eq!(decode_path_bytes(&[0x81, 0x5c], GBK), "乗");
}

#[test]
fn defer_other_book_path_decoding() {
    for prefix in ["ms-ITS:", "MK:@mSiTsToRe:", "ItS:"] {
        let href = format!(r"{prefix}C:\书\%D0%C7.CHM::\目录\%81%5C.htm?q#x");
        assert_eq!(
            resolve_link("/a", &href, GBK),
            LinkTarget::OtherBook {
                file: "C:/书/星.CHM".into(),
                raw_path: r"\目录\%81%5C.htm".into(),
                raw_fragment: Some("x".into())
            }
        );
    }
    assert_eq!(
        resolve_other_book_path("/%81%5C.htm", GBK).as_deref(),
        Some("/乗.htm")
    );
    assert_eq!(
        resolve_other_book_path(r"目录\子\..\%81%5C.htm", GBK).as_deref(),
        Some("/目录/乗.htm")
    );
    assert_eq!(resolve_other_book_path("", GBK).as_deref(), Some("/"));
    assert_eq!(
        resolve_link("/a", "its:b.chm", UTF_8),
        LinkTarget::OtherBook {
            file: "b.chm".into(),
            raw_path: String::new(),
            raw_fragment: None
        }
    );
}

#[test]
fn invalid_paths_and_schemes() {
    for href in ["../a", "%2e%2E%2fpage", "/a/../../x", "x%00y"] {
        assert_eq!(resolve_other_book_path(href, GBK), None);
        assert_eq!(
            resolve_link("/x", href, GBK),
            LinkTarget::Unsupported(href.into())
        );
    }
    for href in ["file:///x", "its:x::/a", "mk:invalid", "ms-its:"] {
        assert_eq!(
            resolve_link("/x", href, GBK),
            LinkTarget::Unsupported(href.into())
        );
    }
    for href in ["hTTp://x", "https://x", "//x", "Ftp://x"] {
        assert_eq!(
            resolve_link("/x", href, GBK),
            LinkTarget::External(href.into())
        );
    }
    assert_eq!(
        resolve_link("/x", "MailTO:x", GBK),
        LinkTarget::Mailto("MailTO:x".into())
    );
    assert_eq!(
        resolve_link("/x", "JAVASCRIPT:foo()", GBK),
        LinkTarget::Script
    );
}

#[test]
fn cross_book_fragments_use_the_destination_encoding() {
    for (src, dst, raw, expected) in [
        (WINDOWS_1252, GBK, "%D0%C7", "星"),
        (GBK, WINDOWS_1252, "%E9", "é"),
        (GBK, WINDOWS_1252, "%E6%98%9F", "星"),
    ] {
        let LinkTarget::OtherBook {
            raw_fragment: Some(f),
            ..
        } = resolve_link("/a", &format!("ms-its:b.chm::/p.htm#{raw}"), src)
        else {
            panic!("跨书锚点丢失")
        };
        assert_eq!(f, raw);
        assert_eq!(decode_fragment(&f, dst), expected);
    }
}

#[test]
fn escaped_runs_do_not_reinterpret_literal_unicode() {
    assert_eq!(
        resolve_link("/", "中%D0%C7.htm#中%81%5C", GBK),
        LinkTarget::Internal {
            path: "/中星.htm".into(),
            fragment: Some("中乗".into())
        }
    );
    assert_eq!(decode_fragment("é%25%32%30-%zz-%D0%C7", GBK), "é%20-%zz-星");
}

#[test]
fn literal_ascii_can_complete_legacy_multibyte_sequences() {
    for (enc, lead, expected) in [
        (GBK, "81", "丄"),
        (encoding_rs::BIG5, "A4", "乙"),
        (encoding_rs::SHIFT_JIS, "81", "、"),
    ] {
        for tail in ["A", "%41"] {
            let raw = format!("%{lead}{tail}");
            assert_eq!(decode_fragment(&raw, enc), expected);
            assert_eq!(
                resolve_other_book_path(&format!("中{raw}.htm"), enc),
                Some(format!("/中{expected}.htm"))
            );
        }
    }
}

#[test]
fn mixed_escape_runs_choose_encodings_independently() {
    for (raw, expected) in [
        ("%E4%B8%AD-%D0%C7.htm", "中-星.htm"),
        ("中%E4%B8%AD-x%81A.htm", "中中-x丄.htm"),
        ("%81A%E4%B8%AD%20%41", "丄中 A"),
        ("%D0%C7A%81%5C.htm", "星A乗.htm"),
        ("%81中%E4%B8%AD", "�中中"),
        ("%FF%81A", "�丄"),
        ("%EF%BF%BDA", "�A"),
        ("%81%41%81A%E4%B8%AD", "丄丄中"),
    ] {
        assert_eq!(decode_fragment(raw, GBK), expected);
        assert_eq!(
            resolve_other_book_path(raw, GBK),
            Some(format!("/{expected}"))
        );
        assert_eq!(
            resolve_link("/x", &format!("{raw}#{raw}"), GBK),
            LinkTarget::Internal {
                path: format!("/{expected}"),
                fragment: Some(expected.into()),
            }
        );
    }
}

#[test]
fn legacy_ascii_trails_survive_adjacent_utf8_runs() {
    let mut checked = 0;
    for enc in [GBK, encoding_rs::BIG5, encoding_rs::SHIFT_JIS] {
        for lead in 0x80..=0xff {
            for tail in b'@'..=b'~' {
                let bytes = [lead, tail];
                let (ch, errors) = enc.decode_without_bom_handling(&bytes);
                if errors || tail == b'\\' || ch.chars().count() != 1 {
                    continue;
                }
                checked += 1;
                let raw = format!("%{lead:02X}{}-%E4%B8%AD", char::from(tail));
                assert_eq!(decode_fragment(&raw, enc), format!("{ch}-中"));
                assert_eq!(
                    resolve_other_book_path(&raw, enc),
                    Some(format!("/{ch}-中"))
                );
            }
        }
    }
    assert!(checked >= 375);
}
