//! HTML 文本节点的字符引用。数字只保留饱和值，命名引用最多保留 31 个 ASCII 字符。
//! 解析块边界可落在引用中间，文本节点边界则必须结束引用。

use super::Extractor;

#[derive(Default)]
pub(super) enum Reference {
    #[default]
    None,
    Name(String),
    Number {
        prefix: Option<char>,
        value: Option<u32>,
    },
}

// HTML 允许省略分号的旧式名称。文本上下文里后接字母或等号也能匹配。
fn legacy(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "AElig", "AMP", "Aacute", "Acirc", "Agrave", "Aring", "Atilde", "Auml", "COPY", "Ccedil",
        "ETH", "Eacute", "Ecirc", "Egrave", "Euml", "GT", "Iacute", "Icirc", "Igrave", "Iuml",
        "LT", "Ntilde", "Oacute", "Ocirc", "Ograve", "Oslash", "Otilde", "Ouml", "QUOT", "REG",
        "THORN", "Uacute", "Ucirc", "Ugrave", "Uuml", "Yacute", "aacute", "acirc", "acute",
        "aelig", "agrave", "amp", "aring", "atilde", "auml", "brvbar", "ccedil", "cedil", "cent",
        "copy", "curren", "deg", "divide", "eacute", "ecirc", "egrave", "eth", "euml", "frac12",
        "frac14", "frac34", "gt", "iacute", "icirc", "iexcl", "igrave", "iquest", "iuml", "laquo",
        "lt", "macr", "micro", "middot", "nbsp", "not", "ntilde", "oacute", "ocirc", "ograve",
        "ordf", "ordm", "oslash", "otilde", "ouml", "para", "plusmn", "pound", "quot", "raquo",
        "reg", "sect", "shy", "sup1", "sup2", "sup3", "szlig", "thorn", "times", "uacute", "ucirc",
        "ugrave", "uml", "uuml", "yacute", "yen", "yuml",
    ];
    NAMES.binary_search(&name).is_ok()
}

fn numeric(value: u32) -> char {
    // HTML 数字字符引用对 C1 范围采用 Windows-1252 映射。
    const C1: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";
    match value {
        0 => char::REPLACEMENT_CHARACTER,
        0x80..=0x9f => C1.chars().nth((value - 0x80) as usize).unwrap_or_default(),
        _ => char::from_u32(value).unwrap_or(char::REPLACEMENT_CHARACTER),
    }
}

impl Extractor {
    pub(super) fn decoded(&mut self, mut text: &str, last: bool) {
        while !text.is_empty() {
            match &mut self.reference {
                Reference::None => {
                    let Some((plain, tail)) = text.split_once('&') else {
                        self.push(text);
                        break;
                    };
                    self.push(plain);
                    self.reference = Reference::Name(String::new());
                    text = tail;
                }
                Reference::Name(name) => {
                    let byte = text.as_bytes()[0];
                    if name.is_empty() && byte == b'#' {
                        self.reference = Reference::Number {
                            prefix: None,
                            value: None,
                        };
                        text = &text[1..];
                    } else if byte.is_ascii_alphanumeric() && name.len() < 31 {
                        name.push(byte as char);
                        text = &text[1..];
                    } else if self.finish_reference(byte == b';') {
                        text = &text[1..];
                    }
                }
                Reference::Number { prefix, value } => {
                    let c = text.as_bytes()[0] as char;
                    let radix = if prefix.is_some() { 16 } else { 10 };
                    if value.is_none() && prefix.is_none() && matches!(c, 'x' | 'X') {
                        // 保留大小写，以便无数字时原样输出。
                        *prefix = Some(c);
                        text = &text[1..];
                    } else if let Some(digit) = c.to_digit(radix) {
                        *value = Some(
                            value
                                .unwrap_or(0)
                                .saturating_mul(radix)
                                .saturating_add(digit),
                        );
                        text = &text[1..];
                    } else if self.finish_reference(c == ';') {
                        text = &text[1..];
                    }
                }
            }
        }
        if last {
            self.finish_reference(false);
        }
    }

    // 返回是否消耗了末尾的分号。没有命中时由调用方继续处理当前字符。
    fn finish_reference(&mut self, semicolon: bool) -> bool {
        match std::mem::take(&mut self.reference) {
            Reference::None => {}
            Reference::Number { value: Some(v), .. } => {
                self.push(numeric(v).encode_utf8(&mut [0; 4]));
                return semicolon;
            }
            Reference::Number { prefix, .. } => {
                self.push("&#");
                if let Some(c) = prefix {
                    self.push(c.encode_utf8(&mut [0; 4]));
                }
            }
            Reference::Name(name) => {
                if semicolon {
                    let encoded = format!("&{name};");
                    let decoded = html_escape::decode_html_entities(&encoded);
                    if decoded != encoded {
                        self.push(&decoded);
                        return true;
                    }
                }
                if let Some(n) = (2..=name.len().min(6)).rev().find(|&n| legacy(&name[..n])) {
                    self.push(&html_escape::decode_html_entities(&format!(
                        "&{};",
                        &name[..n]
                    )));
                    self.push(&name[n..]);
                } else {
                    self.push("&");
                    self.push(&name);
                }
            }
        }
        false
    }
}
