//! 编码：LCID → 编码映射与页面编码检测。
//!
//! 由编排者在 WP0.2 中先行实现（WP1.1 与 WP1.3 都依赖它）。**WP1.2** 负责移植 v1 的
//! `CHMTextDecoder`/`CHMCharset` 测试（`Sources/ChimeraCore/CHMTextDecoder.swift`），
//! 补充 `docs/CHM_COMPAT.md` C7 的情形，并在测试暴露问题时修正实现（签名不变）。

pub(crate) mod html;

pub use encoding_rs::Encoding;
use encoding_rs::{
    BIG5, EUC_KR, GB18030, SHIFT_JIS, UTF_8, WINDOWS_874, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
    WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
};

/// 由 Windows LCID 推断 CHM 的默认编码（ANSI 代码页）。
///
/// 例：`0x0804`（zh-CN）→ GB18030（GBK 的超集）；`0x0404`（zh-TW）→ Big5；`0x0411`（ja-JP）→ Shift_JIS；
/// `0x0409`（en-US）→ windows-1252。未知时返回 windows-1252。
pub fn encoding_for_lcid(lcid: u32) -> &'static Encoding {
    // 先处理按子语言区分代码页的语言。
    match lcid & 0xffff {
        0x0804 | 0x1004 => return GB18030,               // zh-CN、zh-SG
        0x0404 | 0x0c04 | 0x1404 => return BIG5,         // zh-TW、zh-HK、zh-MO
        0x0c1a | 0x1c1a | 0x201a => return WINDOWS_1251, // 塞尔维亚语、波斯尼亚语（西里尔）
        0x081a | 0x141a | 0x181a => return WINDOWS_1250, // 塞尔维亚语、波斯尼亚语（拉丁）
        0x082c | 0x0843 => return WINDOWS_1251,          // 阿塞拜疆语、乌兹别克语（西里尔）
        _ => {}
    }
    match lcid & 0x3ff {
        0x04 => GB18030,
        0x11 => SHIFT_JIS,
        0x12 => EUC_KR,
        0x1e => WINDOWS_874,
        0x2a => WINDOWS_1258,
        0x08 => WINDOWS_1253,
        0x0d => WINDOWS_1255,
        0x01 | 0x20 | 0x29 => WINDOWS_1256, // 阿拉伯语、乌尔都语、波斯语
        0x25..=0x27 => WINDOWS_1257,        // 爱沙尼亚语、拉脱维亚语、立陶宛语
        0x1f | 0x2c | 0x43 => WINDOWS_1254, // 土耳其语、阿塞拜疆语、乌兹别克语（拉丁）
        // 俄语、乌克兰语、白俄罗斯语、保加利亚语、马其顿语、哈萨克语、吉尔吉斯语、蒙古语、鞑靼语
        0x19 | 0x22 | 0x23 | 0x02 | 0x2f | 0x3f | 0x40 | 0x50 | 0x44 => WINDOWS_1251,
        // 捷克语、匈牙利语、波兰语、罗马尼亚语、克罗地亚语、斯洛伐克语、斯洛文尼亚语、阿尔巴尼亚语
        0x05 | 0x0e | 0x15 | 0x18 | 0x1a | 0x1b | 0x24 | 0x1c => WINDOWS_1250,
        _ => WINDOWS_1252,
    }
}

/// 检测 HTML 页面的编码。顺序：
///
/// 1. BOM；
/// 2. 前 4KB 内的 `<meta charset=…>` 或 `<meta http-equiv="Content-Type" content="…charset=…">` 声明
///    （UTF-16 系列的声明按 HTML 规范忽略）；
/// 3. 声明与内容冲突时以内容为准：声明 UTF-8 但字节不是合法 UTF-8 → 使用 `book_default`；
///    声明为其他编码但字节是含非 ASCII 字符的合法 UTF-8 → 使用 UTF-8（GBK/Big5 等文本几乎不可能恰好是合法 UTF-8）；
/// 4. 没有声明：字节是含非 ASCII 的合法 UTF-8 → UTF-8，否则 `book_default`。
pub fn detect_page_encoding(bytes: &[u8], book_default: &'static Encoding) -> &'static Encoding {
    if let Some((enc, _)) = Encoding::for_bom(bytes) {
        return enc;
    }
    let looks_utf8 = || !bytes.is_ascii() && std::str::from_utf8(bytes).is_ok();
    match declared_charset(&bytes[..bytes.len().min(4096)]) {
        Some(enc) if enc == UTF_8 => {
            if std::str::from_utf8(bytes).is_ok() {
                UTF_8
            } else {
                book_default
            }
        }
        Some(enc) => {
            if looks_utf8() {
                UTF_8
            } else {
                enc
            }
        }
        None => {
            if looks_utf8() {
                UTF_8
            } else {
                book_default
            }
        }
    }
}

/// 只识别完整的 meta 标签，跳过注释和其他标签中的属性值。
fn declared_charset(head: &[u8]) -> Option<&'static Encoding> {
    html::tags(head)
        .filter(|tag| !tag.closing && tag.name.eq_ignore_ascii_case(b"meta"))
        .find_map(|tag| charset_from_meta(&tag))
}

fn charset_from_meta(tag: &html::Tag<'_>) -> Option<&'static Encoding> {
    let get = |name: &[u8]| tag.attribute(name);
    let label = if let Some(cs) = get(b"charset") {
        cs.to_vec()
    } else if get(b"http-equiv")
        .is_some_and(|v| v.trim_ascii().eq_ignore_ascii_case(b"content-type"))
    {
        let content = get(b"content")?.to_ascii_lowercase();
        let pos = find(&content, b"charset")?;
        let rest = trim_start(&content[pos + b"charset".len()..]);
        let rest = trim_start(rest.strip_prefix(b"=")?);
        let rest = rest
            .strip_prefix(b"\"")
            .or_else(|| rest.strip_prefix(b"'"))
            .unwrap_or(rest);
        let end = rest
            .iter()
            .position(|&b| matches!(b, b'"' | b'\'' | b';') || b.is_ascii_whitespace())
            .unwrap_or(rest.len());
        rest[..end].to_vec()
    } else {
        return None;
    };
    let enc = Encoding::for_label(label.trim_ascii())?;
    if enc.name() == "UTF-16LE" || enc.name() == "UTF-16BE" {
        return Some(UTF_8);
    }
    Some(enc)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn trim_start(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s {
        if first.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    s
}

/// 用指定编码解码，去掉 BOM，非法序列做有损替换（U+FFFD）。
pub fn decode(bytes: &[u8], encoding: &'static Encoding) -> String {
    let (text, _, _) = encoding.decode(bytes);
    text.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lcid_mapping() {
        assert_eq!(encoding_for_lcid(0x0804), GB18030);
        assert_eq!(encoding_for_lcid(0x0404), BIG5);
        assert_eq!(encoding_for_lcid(0x0c04), BIG5);
        assert_eq!(encoding_for_lcid(0x0411), SHIFT_JIS);
        assert_eq!(encoding_for_lcid(0x0419), WINDOWS_1251);
        assert_eq!(encoding_for_lcid(0x0415), WINDOWS_1250);
        assert_eq!(encoding_for_lcid(0x0409), WINDOWS_1252);
        assert_eq!(encoding_for_lcid(0xdead), WINDOWS_1252);
    }

    #[test]
    fn meta_declaration_wins_for_legacy_bytes() {
        let (gbk, _, _) = GB18030.encode("<html><head><meta http-equiv=\"Content-Type\" content=\"text/html; charset=gb2312\"></head>法术</html>");
        assert_eq!(detect_page_encoding(&gbk, WINDOWS_1252).name(), "GBK");
        let html = b"<META CHARSET='big5'><p>abc</p>";
        assert_eq!(detect_page_encoding(html, GB18030), BIG5);
    }

    #[test]
    fn content_overrides_conflicting_declaration() {
        // 声明 GBK，实际是 UTF-8。
        let html = "<meta charset=gbk><p>法术</p>".as_bytes();
        assert_eq!(detect_page_encoding(html, GB18030), UTF_8);
        // 声明 UTF-8，实际是 GBK。
        let (gbk, _, _) = GB18030.encode("<meta charset=utf-8><p>法术</p>");
        assert_eq!(detect_page_encoding(&gbk, GB18030), GB18030);
    }

    #[test]
    fn bom_and_fallback() {
        assert_eq!(
            detect_page_encoding(b"\xEF\xBB\xBF<p>x</p>", GB18030),
            UTF_8
        );
        assert_eq!(detect_page_encoding(b"<p>plain ascii</p>", BIG5), BIG5);
        assert_eq!(
            detect_page_encoding(b"<meta charset=utf-16><p>x</p>", BIG5),
            UTF_8
        );
        assert_eq!(detect_page_encoding(b"", BIG5), BIG5);
        assert_eq!(detect_page_encoding(b"<meta charset", BIG5), BIG5);
    }

    #[test]
    fn only_real_meta_declarations_count() {
        // 注释中的 meta、其他属性名、没有 http-equiv 的 content 都不算声明。
        assert_eq!(
            detect_page_encoding(b"<!-- <meta charset=big5> --><p>x</p>", GB18030),
            GB18030
        );
        assert_eq!(
            detect_page_encoding(b"<meta data-charset=big5><p>x</p>", GB18030),
            GB18030
        );
        assert_eq!(
            detect_page_encoding(b"<meta name=x content=\"charset=big5\">", GB18030),
            GB18030
        );
        assert_eq!(
            detect_page_encoding(b"<metadata charset=big5>", GB18030),
            GB18030
        );
        // 注释之后的真实声明仍然生效；未闭合的注释直接放弃。
        assert_eq!(
            detect_page_encoding(
                b"<!-- x --><META HTTP-EQUIV='Content-Type' CONTENT='text/html; Charset = big5'>",
                GB18030
            ),
            BIG5
        );
        assert_eq!(
            detect_page_encoding(b"<!-- <meta charset=big5>", GB18030),
            GB18030
        );
    }

    #[test]
    fn attribute_values_do_not_fool_the_scanner() {
        // 属性值里的 <meta> 不是声明（误报）。
        assert_eq!(
            detect_page_encoding(
                b"<div title=\"<meta charset=big5>\"></div><p>x</p>",
                GB18030
            ),
            GB18030
        );
        // 属性值里的 <!-- 不是注释开始，后面的真实声明必须被识别（漏报）。
        assert_eq!(
            detect_page_encoding(b"<div title=\"<!--\"></div><meta charset=big5>", GB18030),
            BIG5
        );
        assert_eq!(
            detect_page_encoding(b"<a title='x>y'><meta charset='big5'>", GB18030),
            BIG5
        );
        // 结束标签、文档类型声明、处理指令不影响扫描。
        assert_eq!(
            detect_page_encoding(
                b"<?xml version=\"1.0\"?><!DOCTYPE html></b><meta charset=big5>",
                GB18030
            ),
            BIG5
        );
    }
}

#[cfg(test)]
mod v1_tests {
    use super::*;

    fn decode_page(bytes: &[u8], lcid: u32) -> String {
        decode(bytes, detect_page_encoding(bytes, encoding_for_lcid(lcid)))
    }

    #[test]
    fn legacy_lcid_mapping_and_text_decoding() {
        assert_eq!(encoding_for_lcid(0x1004), GB18030);
        assert_eq!(encoding_for_lcid(0x0412), EUC_KR);
        assert_eq!(decode_page(b"\xb7\xa8\xca\xf5", 0x0804), "法术");
        assert_eq!(decode_page(b"\xaa\x6b\xb3\x4e", 0x0404), "法術");
        assert_eq!(
            decode_page(b"<!DOCTYPE HTML PUBLIC>", 0x0804),
            "<!DOCTYPE HTML PUBLIC>"
        );
        assert_eq!(decode_page("\u{feff}法术".as_bytes(), 0), "法术");
    }

    #[test]
    fn decodes_declared_and_conflicting_page_encodings() {
        assert!(decode_page("<meta charset=utf-8>法术".as_bytes(), 0x0409).ends_with("法术"));
        assert!(decode_page(b"<meta charset=utf-8>\xb7\xa8\xca\xf5", 0x0804).ends_with("法术"));
        assert!(decode_page(b"<meta charset=Big5>\xaa\x6b\xb3\x4e", 0x0804).ends_with("法術"));
        assert!(
            decode_page("\u{feff}<meta charset=Big5>法术".as_bytes(), 0x0404).ends_with("法术")
        );
    }

    #[test]
    fn detects_charset_quoting_and_case_variants() {
        for (html, encoding) in [
            (br#"<meta charset="utf-8">"#.as_slice(), UTF_8),
            (b"<meta charset='GBK'>", encoding_rs::GBK),
            (b"<meta charset=Big5>", BIG5),
            (b"<meta charset=gbk >", encoding_rs::GBK),
            (
                br#"<meta http-equiv="Content-Type" content="text/html; charset=windows-1251;">"#,
                WINDOWS_1251,
            ),
            (br#"<META CHARSET="Shift_JIS">"#, SHIFT_JIS),
            (b"<meta CharSet=euc-jp>", encoding_rs::EUC_JP),
        ] {
            assert_eq!(detect_page_encoding(html, WINDOWS_1252), encoding);
        }
    }

    #[test]
    fn ignores_absent_truncated_and_late_charset_declarations() {
        for html in [
            b"<html><body>ASCII</body></html>".as_slice(),
            b"",
            br#"<meta charset="utf-8"#,
            br#"<meta charset="utf-8""#,
        ] {
            assert_eq!(detect_page_encoding(html, BIG5), BIG5);
        }
        let mut late = vec![b' '; 5000];
        late.extend(b"<meta charset=utf-8>");
        assert_eq!(detect_page_encoding(&late, BIG5), BIG5);
    }

    #[test]
    fn unmarked_legacy_pages_use_the_v2_default_without_an_lcid() {
        let bytes = b"\xb7\xa8\xca\xf5";
        assert_eq!(
            detect_page_encoding(bytes, encoding_for_lcid(0)),
            WINDOWS_1252
        );
    }

    #[test]
    fn gb2312_and_gbk_labels_decode_gbk_and_four_byte_gb18030_extensions() {
        // GBK-only 龘 and supplementary U+20000 (encoded as four bytes by GB18030).
        let extension = &b"\xfd\x93\x95\x32\x82\x36"[..];
        for label in ["GB2312", "GBK"] {
            let mut page = format!("<meta charset={label}>").into_bytes();
            page.extend(extension);
            assert!(decode_page(&page, 0x0409).ends_with("龘𠀀"));
        }
    }
}
