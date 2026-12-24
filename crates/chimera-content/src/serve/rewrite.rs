//! HTML 属性先还原字符引用，再解析路径；最后分别做 URL 编码和 HTML 转义。
use super::{
    ContentService, HTML, MAX_BODY, ServeOptions, css,
    objects::Controls,
    policy::{attribute, usage},
    urls::Links,
};
use chimera_chm::encoding::detect_page_encoding;
use html_escape::encode_double_quoted_attribute as attr;
use lol_html::{
    HtmlRewriter, MemorySettings, Settings, element,
    html_content::{ContentType, Element, TextType},
    text,
};
use std::{cell::Cell, rc::Rc};

// 单次请求共用预算，计入输入、解码、生成的属性、控件参数和渲染、最终输出。
// lol_html 另限 8 MiB 解析内存。WP2.2 还需限制并发改写数。
pub(super) struct Budget(Cell<usize>);

impl Budget {
    pub fn new(limit: usize) -> Self {
        Self(Cell::new(limit))
    }

    pub fn charge(&self, size: usize) -> Result<(), &'static str> {
        let left = self.0.get().checked_sub(size).ok_or("内容改写超过预算")?;
        self.0.set(left);
        Ok(())
    }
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

// 在 WebView 预加载扫描前处理。字符引用必须先按浏览器属性规则解码。
// 混合 rel 保留普通用途，如同书 CSS。动态创建的节点另由原生策略约束。
fn strip_network_hints(el: &mut Element<'_, '_>) -> lol_html::HandlerResult {
    match el.tag_name().as_str() {
        "a" | "area" => el.remove_attribute("ping"),
        "link" if el.has_attribute("rel") => {
            let Some(rel) = attribute(el, "rel") else {
                el.remove();
                return Ok(());
            };
            let mut filtered = false;
            let keep = rel
                .split_ascii_whitespace()
                .filter(|token| {
                    let hint = [
                        "preconnect",
                        "dns-prefetch",
                        "prefetch",
                        "prerender",
                        "preload",
                        "modulepreload",
                    ]
                    .iter()
                    .any(|hint| token.eq_ignore_ascii_case(hint));
                    filtered |= hint;
                    !hint
                })
                .collect::<Vec<_>>()
                .join(" ");
            if filtered {
                if keep.is_empty() {
                    el.remove();
                } else {
                    el.set_attribute("rel", &attr(&keep))?;
                }
            }
        }
        "script"
            if attribute(el, "type")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("speculationrules")) =>
        {
            el.remove()
        }
        _ => {}
    }
    Ok(())
}

fn rewrite_urls(
    el: &mut Element<'_, '_>,
    links: &Links,
    service: &ContentService,
) -> lol_html::HandlerResult {
    let tag = el.tag_name();
    const SVG_ATTRS: &[&str] = &[
        "fill",
        "stroke",
        "filter",
        "clip-path",
        "mask",
        "marker-start",
        "marker-mid",
        "marker-end",
        "cursor",
    ];
    let extra = if el.namespace_uri() == "http://www.w3.org/2000/svg" {
        SVG_ATTRS
    } else {
        &[]
    };
    for name in std::iter::once("style").chain(extra.iter().copied()) {
        if !el.has_attribute(name) {
            continue;
        }
        if let Some(value) = attribute(el, name) {
            links.budget.charge(value.len())?;
            // 与 srcset 一样，限制单属性中短 URL 重复展开产生的临时缓冲。
            let style = css::rewrite(&value, links, service, 2 * 1024 * 1024)?;
            let escaped = attr(&style);
            links.budget.charge(escaped.len())?;
            el.set_attribute(name, &escaped)?;
        } else {
            el.remove_attribute(name);
        }
    }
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
        let url = match attribute(el, name) {
            Some(value) if matches!(name, "srcset" | "imagesrcset") => {
                links.srcset(&value, service)?
            }
            Some(value) => links.url(&value, usage(el, name), Some(service)),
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

// 外来内容的普通文本按 HTML 的 Data 状态还原字符引用。字面 < 不能重启标签解析。
fn decode_style_text(raw: &str) -> Result<String, &'static str> {
    let text = raw.replace('<', "&lt;");
    let mut decoded = Vec::with_capacity(raw.len());
    for token in html5gum::Tokenizer::new(text.as_str()) {
        if let html5gum::Token::String(s) = token.map_err(|_| "样式文本分词失败")? {
            decoded.extend_from_slice(&s);
        }
    }
    String::from_utf8(decoded).map_err(|_| "样式文本解码失败")
}

pub(super) fn html(service: &ContentService, path: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let opts = &service.opts;
    let links = Rc::new(Links::new(opts, path)?);
    let encoding = detect_page_encoding(bytes, opts.book_encoding);
    let (text, _) = encoding.decode_with_bom_removal(bytes);
    links.budget.charge(bytes.len() + text.len()).ok()?;
    let controls = Controls::default();
    let mut output = Vec::new();
    let overflow = Cell::new(false);
    let mut style = String::new();
    let settings = Settings::new()
        .with_memory_settings(MemorySettings::new().with_max_allowed_memory_usage(8 * 1024 * 1024))
        .append_element_content_handler(element!("*", |el| {
            if overflow.get() {
                return Err("HTML 输出超过上限".into());
            }
            strip_network_hints(el)?;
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
                        Some(v)
                            if !v.eq_ignore_ascii_case("refresh")
                                && !v.eq_ignore_ascii_case("x-dns-prefetch-control")
                                && !v.eq_ignore_ascii_case("link") =>
                        {
                            ()
                        }
                        _ => el.remove(),
                    }
                }
            }
            rewrite_urls(el, &links, service)
        }))
        .append_element_content_handler(text!("style", |chunk| {
            // 分片边界可能落在 URL 或转义内部，直到文本节点结束才统一分词。
            links.budget.charge(chunk.as_str().len())?;
            style.push_str(chunk.as_str());
            if chunk.last_in_text_node() {
                let data = chunk.text_type() == TextType::Data;
                if data && style.contains('&') {
                    style = decode_style_text(&style)?;
                }
                let rewritten = css::rewrite(&style, &links, service, MAX_BODY)?;
                if data {
                    chunk.replace(&rewritten, ContentType::Text);
                } else {
                    // HTML RAWTEXT 和外来内容的 CDATA 均保留字面字符。
                    chunk.replace(&rewritten, ContentType::Html);
                }
                style.clear();
            } else {
                chunk.remove();
            }
            Ok(())
        }))
        .append_element_content_handler(element!("object", |el| {
            let links = Rc::clone(&links);
            controls.start(el, move |control, end| {
                let rendered = control.render(&links)?;
                links.budget.charge(rendered.len())?;
                end.after(&rendered, ContentType::Html);
                Ok(())
            })
        }))
        .append_element_content_handler(
            element!("param", |el| controls.param(el, |n| links.budget.charge(n)))
        );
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
