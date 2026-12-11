//! 编码：LCID → 编码映射与页面编码检测。
//!
//! 由编排者在 WP0.2 中先行实现（WP1.1 与 WP1.3 都依赖它）。**WP1.2** 负责移植 v1 的
//! `CHMTextDecoder`/`CHMCharset` 测试（`Sources/ChimeraCore/CHMTextDecoder.swift`），
//! 补充 `docs/CHM_COMPAT.md` C7 的情形，并在测试暴露问题时修正实现（签名不变）。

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

/// 在 HTML 头部查找 charset 声明。按标签与引号边界推进扫描：
/// 注释（`<!-- -->`）、`<!…>`/`<?…>` 整体跳过；每个开始或结束标签都完整解析属性（尊重引号），
/// 因此属性值中出现的 `<meta …>`、`<!--` 都不会被误认。只在 `<meta>` 标签上识别
/// `charset` 属性，或 `http-equiv="content-type"` 加 `content` 中的 `charset=`。
fn declared_charset(head: &[u8]) -> Option<&'static Encoding> {
    let mut i = 0;
    while i < head.len() {
        if head[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &head[i + 1..];
        if rest.starts_with(b"!--") {
            i = find(&rest[3..], b"-->").map(|e| i + 4 + e + 3)?;
        } else if matches!(rest.first(), Some(b'!' | b'?')) {
            i = rest
                .iter()
                .position(|&b| b == b'>')
                .map(|e| i + 1 + e + 1)?;
        } else if rest
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'/')
        {
            // 结束标签 `</name …>` 的名称从第 2 个字节开始。
            let closing = usize::from(rest[0] == b'/');
            let name_len = closing
                + rest[closing..]
                    .iter()
                    .position(|b| b.is_ascii_whitespace() || matches!(b, b'>' | b'/'))
                    .unwrap_or(rest.len() - closing);
            let (attrs, end) = parse_attributes(head, i + 1 + name_len);
            if closing == 0
                && rest[..name_len].eq_ignore_ascii_case(b"meta")
                && let Some(enc) = charset_from_meta(&attrs)
            {
                return Some(enc);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    None
}

/// `(小写属性名, 原始值)`。
type Attribute = (Vec<u8>, Vec<u8>);

/// 解析标签属性，返回 `(小写属性名, 原始值)` 列表与标签结束后的位置。
fn parse_attributes(s: &[u8], mut i: usize) -> (Vec<Attribute>, usize) {
    let mut attrs = Vec::new();
    loop {
        while i < s.len() && (s[i].is_ascii_whitespace() || s[i] == b'/') {
            i += 1;
        }
        if i >= s.len() {
            return (attrs, i);
        }
        if s[i] == b'>' {
            return (attrs, i + 1);
        }
        let name_start = i;
        while i < s.len() && !s[i].is_ascii_whitespace() && !matches!(s[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let name = s[name_start..i].to_ascii_lowercase();
        while i < s.len() && s[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = Vec::new();
        if i < s.len() && s[i] == b'=' {
            i += 1;
            while i < s.len() && s[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < s.len() && (s[i] == b'"' || s[i] == b'\'') {
                let quote = s[i];
                let v_start = i + 1;
                let v_end = s[v_start..]
                    .iter()
                    .position(|&b| b == quote)
                    .map_or(s.len(), |p| v_start + p);
                value = s[v_start..v_end].to_vec();
                i = (v_end + 1).min(s.len());
            } else {
                let v_start = i;
                while i < s.len() && !s[i].is_ascii_whitespace() && s[i] != b'>' {
                    i += 1;
                }
                value = s[v_start..i].to_vec();
            }
        }
        if !name.is_empty() {
            attrs.push((name, value));
        }
    }
}

fn charset_from_meta(attrs: &[Attribute]) -> Option<&'static Encoding> {
    let get = |n: &[u8]| {
        attrs
            .iter()
            .find(|(k, _)| k == n)
            .map(|(_, v)| v.as_slice())
    };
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
