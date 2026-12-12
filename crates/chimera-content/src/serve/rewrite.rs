//! HTML 属性先还原字符引用，再解析路径；最后分别做 URL 编码和 HTML 转义。
use chimera_chm::encoding::detect_page_encoding;
use html_escape::{decode_html_entities, encode_double_quoted_attribute as attr};
use lol_html::{
    HtmlRewriter, MemorySettings, Settings, element,
    html_content::{ContentType, Element},
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use std::{cell::Cell, rc::Rc};

use super::{ContentService, HTML, MAX_BODY, ServeOptions, controls::Controls, reserved};
use crate::path::{LinkTarget, MAX_LINK, resolve_link};

const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'~')
    .remove(b'.');
const PATH: &AsciiSet = &COMPONENT.remove(b'/');

pub(super) fn component(s: &str) -> String {
    utf8_percent_encode(s, COMPONENT).to_string()
}

pub(super) fn attribute(el: &Element<'_, '_>, name: &str) -> Option<String> {
    let raw = el.get_attribute(name)?;
    (raw.len() <= MAX_LINK).then(|| decode_html_entities(&raw).into_owned())
}

pub(super) struct Links {
    pub opts: ServeOptions,
    base: String,
}

impl Links {
    pub fn local_url(&self, href: &str) -> Option<String> {
        let target = resolve_link(&self.base, href, self.opts.path_encoding);
        self.url(href, target, None)
    }

    fn rewrite_attribute(
        &self,
        service: &ContentService,
        el: &mut Element<'_, '_>,
        name: &str,
    ) -> lol_html::HandlerResult {
        let Some(value) = el.get_attribute(name) else {
            return Ok(());
        };
        // 大型内嵌图像无需路径解析。其他超长地址不交回浏览器自行解析。
        if value.len() > MAX_LINK {
            if !value
                .trim_start()
                .get(..5)
                .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
            {
                el.remove_attribute(name);
            }
            return Ok(());
        }
        let raw = decode_html_entities(&value);
        let target = resolve_link(&self.base, &raw, self.opts.path_encoding);
        match target {
            LinkTarget::External(_) | LinkTarget::Mailto(_) | LinkTarget::Script => return Ok(()),
            LinkTarget::Unsupported(_)
                if raw.trim().split_once(':').is_some_and(|(scheme, _)| {
                    scheme.eq_ignore_ascii_case("data") || scheme.eq_ignore_ascii_case("blob")
                }) =>
            {
                return Ok(());
            }
            _ => {}
        }
        if let Some(url) = self.url(&raw, target, Some(service)) {
            el.set_attribute(name, &attr(&url))?;
        } else {
            // 不把越根路径留给浏览器重新解析，共享 origin 上 ../ 会越过 BookId。
            el.remove_attribute(name);
        }
        Ok(())
    }

    fn url(
        &self,
        href: &str,
        target: LinkTarget,
        service: Option<&ContentService>,
    ) -> Option<String> {
        let href = href.trim();
        let (mut url, fragment) = match target {
            LinkTarget::Internal { path, fragment } => {
                let path = service
                    .and_then(|s| s.entry(&path))
                    .map_or(path.as_str(), |entry| entry.path.as_str());
                if reserved(path) {
                    return None;
                }
                let mut url = self.opts.origin_base.clone();
                url.extend(utf8_percent_encode(path.trim_start_matches('/'), PATH));
                // URL 中保留查询串，不能把其中已有的 %xx 再编码。
                if let Some((_, query)) = href.split('#').next()?.split_once('?') {
                    url.push('?');
                    url.push_str(query);
                }
                (url, fragment)
            }
            LinkTarget::OtherBook {
                file,
                raw_path,
                fragment,
            } => (
                format!(
                    "{}?file={}&path={}",
                    self.opts.reserved_url("open-book"),
                    component(&file),
                    component(&raw_path)
                ),
                fragment,
            ),
            _ => return None,
        };
        if let Some(fragment) = fragment {
            url.push('#');
            url.extend(utf8_percent_encode(&fragment, COMPONENT));
        }
        Some(url)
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

pub(super) fn html(service: &ContentService, path: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let opts = &service.opts;
    let encoding = detect_page_encoding(bytes, opts.book_encoding);
    let (text, _) = encoding.decode_with_bom_removal(bytes);
    let links = Rc::new(Links {
        opts: opts.clone(),
        base: path.into(),
    });
    let controls = Controls::default();
    let markup = injection(opts);
    let mut injected = false;
    let mut seen_script = false;
    let mut output = Vec::new();
    let overflow = Cell::new(false);
    let settings = Settings::new()
        .with_memory_settings(MemorySettings::new().with_max_allowed_memory_usage(8 * 1024 * 1024))
        .append_element_content_handler(element!("head, script", |el| {
            if el.tag_name() == "script" {
                seen_script = true;
            } else if !seen_script && !injected {
                el.prepend(&markup, ContentType::Html);
                injected = true;
            }
            Ok(())
        }))
        .append_element_content_handler(element!("meta", |el| {
            if el.has_attribute("charset") {
                el.set_attribute("charset", "utf-8")?;
            }
            if attribute(el, "http-equiv")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("content-type"))
            {
                el.set_attribute("content", HTML)?;
            }
            Ok(())
        }))
        .append_element_content_handler(element!(
            "[href], [src], [background], [poster], object[data]",
            |el| {
                if overflow.get() {
                    return Err("HTML 输出超过上限".into());
                }
                for name in ["href", "src", "background", "poster", "data"] {
                    if name == "data" && el.tag_name() != "object" {
                        continue;
                    }
                    links.rewrite_attribute(service, el, name)?;
                }
                Ok(())
            }
        ))
        .append_element_content_handler(element!("object", |el| controls.start(el, &links)))
        .append_element_content_handler(element!("param", |el| controls.param(el)));
    let mut rewriter = HtmlRewriter::new(settings, |chunk: &[u8]| {
        if chunk.len() > MAX_BODY - output.len() {
            overflow.set(true);
        } else if !overflow.get() {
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
    if !injected {
        if markup.len() > MAX_BODY - output.len() {
            return None;
        }
        output.splice(..0, markup.bytes());
    }
    Some(output)
}
