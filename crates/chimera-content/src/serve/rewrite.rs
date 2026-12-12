//! HTML 属性先还原字符引用，再解析路径；最后分别做 URL 编码和 HTML 转义。
use super::{
    ContentService, HTML, MAX_BODY, ServeOptions,
    controls::Controls,
    urls::{Links, Usage},
};
use crate::path::MAX_LINK;
use chimera_chm::encoding::detect_page_encoding;
use html_escape::encode_double_quoted_attribute as attr;
use lol_html::{HtmlRewriter, MemorySettings, Settings, element, html_content::Element};
use std::{cell::Cell, rc::Rc};

// 单次请求共用预算，计入输入、解码、生成的属性、控件参数和渲染、最终输出。
// lol_html 另限 8 MiB 解析内存。WP2.2 还需限制并发改写数。
pub(super) struct Budget(Cell<usize>);

impl Budget {
    pub fn new(limit: usize) -> Self {
        Self(Cell::new(limit))
    }

    pub fn charge(&self, size: usize) -> Result<(), &'static str> {
        let left = self.0.get().checked_sub(size).ok_or("HTML 改写超过预算")?;
        self.0.set(left);
        Ok(())
    }
}

pub(super) fn attribute(el: &Element<'_, '_>, name: &str) -> Option<String> {
    let raw = el.get_attribute(name)?;
    if raw.len() > MAX_LINK {
        return None;
    }
    decode_attribute(raw)
}

fn injection(opts: &ServeOptions) -> String {
    let mut markup = format!(
        r#"<script src="{}"></script>"#,
        attr(&opts.bridge_script_url())
    );
    if opts.inject_theme {
        markup.push_str(&format!(
            r#"<link rel="stylesheet" href="{}">"#,
            attr(&opts.theme_css_url())
        ));
    }
    markup
}

// 让 HTML 分词器在属性上下文恰好解码一次，包括无分号引用和命名引用的后继字符规则。
fn decode_attribute(raw: String) -> Option<String> {
    if !raw.contains('&') {
        return Some(raw);
    }
    let tag = format!(r#"<x a="{}">"#, raw.replace('"', "&#34;"));
    for token in html5gum::Tokenizer::new(tag.as_str()) {
        if let html5gum::Token::StartTag(tag) = token.ok()? {
            return String::from_utf8(tag.attributes.get(b"a".as_slice())?.to_vec()).ok();
        }
    }
    None
}

// 只越过文档前导 token 和 html 开始标签。遇到其他内容时浏览器将隐式创建 head。
// 在最终输出上找位置，避免在已删除的 OBJECT、template 等元素里误认 head。
// 不跳过未闭合的注释或不完整的标签，否则注入内容也会变成注释或属性。
fn head_position(text: &str) -> usize {
    use html5gum::{DefaultEmitter, Token, Tokenizer};
    let mut pos = 0;
    loop {
        let rest = text[pos..].trim_start_matches([' ', '\t', '\x0c', '\n', '\r']);
        pos = text.len() - rest.len();
        if !["<!", "<?", "<html", "<head"].iter().any(|prefix| {
            rest.get(..prefix.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        }) {
            return pos;
        }
        let mut parser =
            Tokenizer::new_with_emitter(rest, DefaultEmitter::<usize>::new_with_span());
        let token = loop {
            match parser.next() {
                Some(Ok(Token::Error(error))) => {
                    if matches!(
                        error.value,
                        html5gum::Error::EofInComment
                            | html5gum::Error::EofInDoctype
                            | html5gum::Error::EofInTag
                    ) {
                        return pos;
                    }
                }
                Some(Ok(token)) => break token,
                _ => return pos,
            }
        };
        let (end, head) = match token {
            Token::StartTag(tag) if tag.name.as_slice() == b"head" => (tag.span.end, true),
            Token::StartTag(tag) if tag.name.as_slice() == b"html" => (tag.span.end, false),
            Token::Doctype(d) => (d.span.end, false),
            Token::Comment(c) => (c.span.end, false),
            _ => return pos,
        };
        if !rest.get(..end).is_some_and(|s| s.ends_with('>')) {
            return pos;
        }
        pos += end;
        if head {
            return pos;
        }
    }
}

fn rewrite_urls(
    el: &mut Element<'_, '_>,
    links: &Links,
    service: &ContentService,
) -> lol_html::HandlerResult {
    let tag = el.tag_name();
    // ping/archive 是地址列表，srcdoc 会引入未经改写的嵌套文档。
    for name in ["ping", "archive", "srcdoc"] {
        el.remove_attribute(name);
    }
    for name in [
        "href",
        "xlink:href",
        "src",
        "background",
        "poster",
        "data",
        "action",
        "formaction",
        "srcset",
        "imagesrcset",
        "cite",
        "longdesc",
        "usemap",
        "profile",
        "icon",
        "codebase",
        "manifest",
        "lowsrc",
        "dynsrc",
    ] {
        if (name == "data" && tag != "object") || !el.has_attribute(name) {
            continue;
        }
        let usage = match (tag.as_str(), name) {
            ("frame" | "iframe", "src") => Usage::LocalOnly,
            ("a" | "area", "href" | "xlink:href")
            | (_, "action" | "formaction" | "cite" | "longdesc") => Usage::Navigation,
            ("link", "href")
                if attribute(el, "rel").is_some_and(|rel| {
                    rel.split_ascii_whitespace().any(|v| {
                        matches!(
                            v.to_ascii_lowercase().as_str(),
                            "stylesheet" | "icon" | "preload" | "modulepreload"
                        )
                    })
                }) =>
            {
                Usage::Resource
            }
            ("base" | "link", "href") | (_, "usemap" | "profile") => Usage::LocalOnly,
            _ => Usage::Resource,
        };
        let url = match attribute(el, name) {
            Some(value) if matches!(name, "srcset" | "imagesrcset") => {
                links.srcset(&value, service)?
            }
            Some(value) => links.url(&value, usage, Some(service)),
            None => None,
        };
        if let Some(url) = url {
            let escaped = attr(&url);
            links.budget.charge(escaped.len())?;
            el.set_attribute(name, &escaped)?;
        } else {
            el.remove_attribute(name);
        }
    }
    Ok(())
}

pub(super) fn html(service: &ContentService, path: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let opts = &service.opts;
    if path.len() > MAX_LINK || opts.origin_base.len() > MAX_LINK {
        return None;
    }
    let encoding = detect_page_encoding(bytes, opts.book_encoding);
    let (text, _) = encoding.decode_with_bom_removal(bytes);
    let links = Rc::new(Links {
        opts: opts.clone(),
        base: path.into(),
        origin: url::Url::parse(&opts.origin_base).ok()?,
        budget: Budget::new(2 * MAX_BODY),
    });
    links.budget.charge(bytes.len() + text.len()).ok()?;
    let controls = Controls::default();
    let mut output = Vec::new();
    let overflow = Cell::new(false);
    let settings = Settings::new()
        .with_memory_settings(MemorySettings::new().with_max_allowed_memory_usage(8 * 1024 * 1024))
        .append_element_content_handler(element!("*", |el| {
            if overflow.get() {
                return Err("HTML 输出超过上限".into());
            }
            if el.tag_name() == "meta" {
                if el.has_attribute("charset") {
                    el.set_attribute("charset", "utf-8")?;
                }
                if el.has_attribute("http-equiv") {
                    let equiv = attribute(el, "http-equiv");
                    match equiv.as_deref().map(str::trim) {
                        Some(v) if v.eq_ignore_ascii_case("content-type") => {
                            el.set_attribute("content", HTML)?
                        }
                        Some(v) if !v.eq_ignore_ascii_case("refresh") => (),
                        _ => el.remove(),
                    }
                }
            }
            rewrite_urls(el, &links, service)
        }))
        .append_element_content_handler(element!("object", |el| controls.start(el, &links)))
        .append_element_content_handler(element!("param", |el| controls.param(el, &links)));
    let mut rewriter = HtmlRewriter::new(settings, |chunk: &[u8]| {
        if overflow.get()
            || chunk.len() > MAX_BODY - output.len()
            || links.budget.charge(chunk.len()).is_err()
        {
            overflow.set(true);
        } else {
            output.extend_from_slice(chunk);
        }
    });
    for chunk in text.as_bytes().chunks(32 * 1024) {
        rewriter.write(chunk).ok()?;
        if overflow.get() {
            return None;
        }
    }
    rewriter.end().ok()?;
    if overflow.get() {
        return None;
    }
    let markup = injection(opts);
    if markup.len() > MAX_BODY - output.len() {
        return None;
    }
    links.budget.charge(markup.len()).ok()?;
    let pos = head_position(std::str::from_utf8(&output).ok()?);
    output.splice(pos..pos, markup.bytes());
    Some(output)
}
