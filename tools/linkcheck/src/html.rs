use std::borrow::Cow;
use std::collections::HashSet;

use chimera_chm::encoding::{Encoding, detect_page_encoding};
use lol_html::html_content::Element;
use lol_html::{HtmlRewriter, Settings, element};

#[derive(Debug)]
pub(crate) struct HtmlError;

#[derive(Default)]
pub(crate) struct Page {
    pub(crate) anchors: HashSet<String>,
    pub(crate) links: Vec<Reference>,
    declared_gb2312: bool,
}

pub(crate) struct Reference {
    pub(crate) href: String,
    pub(crate) kind: ReferenceKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReferenceKind {
    Attribute,
    ObjectParam,
}

pub(crate) struct Decoded<'a> {
    pub(crate) text: Cow<'a, str>,
    pub(crate) encoding: &'static Encoding,
}

impl<'a> Decoded<'a> {
    pub(crate) fn new(bytes: &'a [u8], fallback: &'static Encoding) -> Self {
        let encoding = detect_page_encoding(bytes, fallback);
        let text = encoding.decode_with_bom_removal(bytes).0;
        Self { text, encoding }
    }

    pub(crate) fn too_many_replacements(&self) -> bool {
        let replacements = self.text.matches('\u{fffd}').count();
        replacements != 0 && replacements > self.text.chars().count() / 100
    }

    pub(crate) fn uses_gb2312_extensions(&self, page: &Page, bytes: &[u8]) -> bool {
        page.declared_gb2312
            && (self.encoding == encoding_rs::GBK || self.encoding == encoding_rs::GB18030)
            && has_gb2312_extension(bytes)
    }
}

fn has_gb2312_extension(mut bytes: &[u8]) -> bool {
    while let Some((&first, rest)) = bytes.split_first() {
        bytes = rest;
        match (first, rest) {
            (0x80, _) => return true,
            (0x81..=0xfe, [0x30..=0x39, 0x81..=0xfe, 0x30..=0x39, ..]) => return true,
            (0x81..=0xfe, [second @ (0x40..=0x7e | 0x80..=0xfe), tail @ ..]) => {
                if !matches!(first, 0xa1..=0xa9 | 0xb0..=0xf7) || !matches!(second, 0xa1..=0xfe) {
                    return true;
                }
                bytes = tail;
            }
            _ => {}
        }
    }
    false
}

pub(crate) fn parse(html: &str, collect_links: bool) -> Result<Page, HtmlError> {
    let mut page = Page::default();
    let mut attribute_links = Vec::new();
    let mut object_links = Vec::new();
    let mut handlers = vec![element!("[id], a[name]", |el| {
        page.anchors.extend(attribute(el, "id"));
        if el.tag_name().eq_ignore_ascii_case("a") {
            page.anchors.extend(attribute(el, "name"));
        }
        Ok(())
    })];
    if collect_links {
        let declared_gb2312 = &mut page.declared_gb2312;
        handlers.extend([
            element!("[href], [src]", |el| {
                for name in ["href", "src"] {
                    if let Some(href) = attribute(el, name) {
                        attribute_links.push(Reference {
                            href,
                            kind: ReferenceKind::Attribute,
                        });
                    }
                }
                Ok(())
            }),
            element!("object param[value]", |el| {
                if let Some(value) = attribute(el, "value") {
                    add_object_links(&value, &mut object_links);
                }
                Ok(())
            }),
            element!("meta[charset], meta[http-equiv][content]", |el| {
                *declared_gb2312 |= declares_gb2312(el);
                Ok(())
            }),
        ]);
    }
    rewrite(html, handlers)?;
    attribute_links.append(&mut object_links);
    page.links = attribute_links;
    Ok(page)
}

pub(crate) fn rewrite(
    html: &str,
    handlers: Vec<(
        Cow<'_, lol_html::Selector>,
        lol_html::ElementContentHandlers<'_>,
    )>,
) -> Result<(), HtmlError> {
    let settings = handlers
        .into_iter()
        .fold(Settings::new(), Settings::append_element_content_handler);
    let mut reader = HtmlRewriter::new(settings, |_: &[u8]| {});
    reader.write(html.as_bytes()).map_err(|_| HtmlError)?;
    reader.end().map_err(|_| HtmlError)
}

fn declares_gb2312(el: &Element<'_, '_>) -> bool {
    let is_label = |value: &str| value.trim().eq_ignore_ascii_case("gb2312");
    if let Some(label) = el.get_attribute("charset") {
        return is_label(&label);
    }
    el.get_attribute("http-equiv")
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("content-type"))
        && el.get_attribute("content").is_some_and(|value| {
            value.split(';').any(|part| {
                part.split_once('=').is_some_and(|(name, label)| {
                    name.trim().eq_ignore_ascii_case("charset")
                        && is_label(label.trim().trim_matches(['\'', '"']))
                })
            })
        })
}

fn add_object_links(value: &str, links: &mut Vec<Reference>) {
    let value = value.trim();
    let first_field = value.split(';').next().unwrap_or_default();
    // URL 与脚本的分号属于值本身。
    let mut add = |piece: &str| {
        let piece = piece.trim();
        if looks_like_path(piece) {
            links.push(Reference {
                href: piece.to_owned(),
                kind: ReferenceKind::ObjectParam,
            });
        }
    };
    if has_link_scheme(first_field) || value.starts_with("//") {
        add(value);
    } else {
        value.split(';').for_each(add);
    }
}

fn has_link_scheme(value: &str) -> bool {
    value.split_once(':').is_some_and(|(prefix, _)| {
        [
            "http",
            "https",
            "ftp",
            "mailto",
            "javascript",
            "ms-its",
            "mk",
            "its",
        ]
        .iter()
        .any(|scheme| prefix.eq_ignore_ascii_case(scheme))
    })
}

fn looks_like_path(value: &str) -> bool {
    if value.starts_with(['#', '/', '\\']) || has_link_scheme(value) {
        return true;
    }
    let path = value.split(['?', '#']).next().unwrap_or_default();
    if path.contains(':') {
        return false;
    }
    path.starts_with("./")
        || path.starts_with("../")
        || path
            .rsplit(['/', '\\'])
            .next()
            .and_then(|name| name.rsplit_once('.'))
            .is_some_and(|(stem, ext)| {
                !stem.trim().is_empty()
                    && (1..=8).contains(&ext.len())
                    && ext.bytes().all(|ch| ch.is_ascii_alphanumeric())
                    && ext.bytes().any(|ch| ch.is_ascii_alphabetic())
            })
}

pub(crate) fn attribute(el: &Element<'_, '_>, name: &str) -> Option<String> {
    el.get_attribute(name).map(unescape_attribute)
}

pub(crate) fn unescape_attribute(value: String) -> String {
    let mut parts = value.split('&');
    let Some(first) = parts.next() else {
        return value;
    };
    if first.len() == value.len() {
        return value;
    }
    let mut decoded = String::with_capacity(value.len());
    decoded.push_str(first);
    for part in parts {
        if let Some((reference, trailing)) = part.split_once(';')
            && reference.len() <= 32
            && let Ok(entity) = htmlescape::decode_html(&format!("&{reference};"))
        {
            decoded.push_str(&entity);
            decoded.push_str(trailing);
        } else {
            decoded.push('&');
            decoded.push_str(part);
        }
    }
    decoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_attributes_anchors_and_path_like_object_parameters() {
        let html = r#"<a ID="x&amp;y" href="a.htm?x=1&y=2#x&amp;y">link</a>
            <A NAME=legacy></A><img src=p.png>
            <script>el = '<a href="ignored.htm">';</script>
            <!-- <a href="ignored.htm"> -->
            <param value=outside.htm><object>
            <param name=Item1 value="Title;sub/room.htm;index.htm">
            <param name=Command value="Related Topics">
            <param name=Button value="Text: use help.htm">
            <param name=Item2 value=101>
            <param name=Item3 value=ms-its:b.chm::/page.htm#x>
            </object>"#;
        let page = parse(html, true).unwrap();
        assert_eq!(page.anchors, ["x&y".into(), "legacy".into()].into());
        let links: Vec<_> = page.links.iter().map(|item| item.href.as_str()).collect();
        assert_eq!(
            links,
            [
                "a.htm?x=1&y=2#x&y",
                "p.png",
                "sub/room.htm",
                "index.htm",
                "ms-its:b.chm::/page.htm#x"
            ]
        );
    }

    #[test]
    fn checks_replacement_ratio_in_characters() {
        let page = |text| Decoded {
            text: Cow::Borrowed(text),
            encoding: encoding_rs::UTF_8,
        };
        assert!(page("坏\u{fffd}").too_many_replacements());
        assert!(!page(&format!("{}\u{fffd}", "好".repeat(99))).too_many_replacements());
    }
}
