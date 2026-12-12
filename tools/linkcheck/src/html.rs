use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use chimera_chm::encoding::{Encoding, detect_page_encoding};
use lol_html::html_content::Element;
use lol_html::{HtmlRewriter, Settings, element};

use crate::objects::Controls;
use crate::policy::{Usage, attribute, usage};

#[derive(Debug)]
pub(crate) struct HtmlError;

#[derive(Default)]
pub(crate) struct Page {
    pub(crate) anchors: HashSet<String>,
    pub(crate) links: Vec<Reference>,
    pub(crate) removed_subtree: usize,
    pub(crate) control_items_without_target: usize,
    declared_gb2312: bool,
}

pub(crate) struct Reference {
    pub(crate) href: Option<String>,
    pub(crate) usage: Usage,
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
    let controls = Controls::default();
    let object_links = Rc::new(RefCell::new((Vec::new(), 0)));
    let settings = Settings::new()
        .append_element_content_handler(element!(
            "object, [href], [src], [id], a[name], meta[charset], meta[http-equiv][content]",
            |el| {
                if el.tag_name() == "object" {
                    let object_links = Rc::clone(&object_links);
                    controls.start(el, move |control, _| {
                        if collect_links {
                            let mut objects = object_links.borrow_mut();
                            let before = objects.0.len();
                            objects
                                .0
                                .extend(control.targets().map(|(href, usage)| Reference {
                                    href: Some(href.to_owned()),
                                    kind: ReferenceKind::ObjectParam,
                                    usage,
                                }));
                            objects.1 += control.items.len() - (objects.0.len() - before);
                        }
                        Ok(())
                    })?;
                }
                // HHCtrl 的整个子树及 meta refresh 均从渲染内容移除。
                if controls.inside_removed()
                    || (el.tag_name() == "meta"
                        && attribute(el, "http-equiv")
                            .is_some_and(|v| v.trim().eq_ignore_ascii_case("refresh")))
                {
                    if collect_links {
                        page.removed_subtree += ["href", "src"]
                            .iter()
                            .filter(|name| el.has_attribute(name))
                            .count();
                    }
                    return Ok(());
                }
                page.anchors.extend(attribute(el, "id"));
                if el.tag_name() == "a" {
                    page.anchors.extend(attribute(el, "name"));
                }
                if collect_links {
                    for name in ["href", "src"] {
                        if el.has_attribute(name) {
                            page.links.push(Reference {
                                href: attribute(el, name),
                                kind: ReferenceKind::Attribute,
                                usage: usage(el, name),
                            });
                        }
                    }
                    if el.tag_name() == "meta" {
                        page.declared_gb2312 |= declares_gb2312(el);
                    }
                }
                Ok(())
            }
        ))
        .append_element_content_handler(element!("param", |el| controls.param(el)));
    let mut reader = HtmlRewriter::new(settings, |_: &[u8]| {});
    reader.write(html.as_bytes()).map_err(|_| HtmlError)?;
    reader.end().map_err(|_| HtmlError)?;
    let mut objects = object_links.borrow_mut();
    page.links.append(&mut objects.0);
    page.control_items_without_target = objects.1;
    Ok(page)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_rendered_attributes_anchors_and_control_targets() {
        let html = r#"<a ID="x&amp;y" href="a.htm?x=1&y=2#x&amp;y">link</a>
            <A NAME=legacy></A><img src=p.png>
            <script>el = '<a href="ignored.htm">';</script>
            <!-- <a href="ignored.htm"> -->
            <param value=outside.htm><object classid="clsid:adb880a6-d8ff-11cf-9377-00aa003b7a11">
            <a id=gone href=gone.htm></a>
            <param name=Item1 value="Title;sub/room.htm;index.htm">
            <param name=Command value="Related Topics">
            <param name=Button value="Text: use help.htm">
            <param name=Item2 value="101;other.htm">
            <param name=Item3 value=ms-its:b.chm::/page.htm#x>
            </object>"#;
        let page = parse(html, true).unwrap();
        assert_eq!(page.anchors, ["x&y".into(), "legacy".into()].into());
        assert_eq!(page.removed_subtree, 1);
        let links: Vec<_> = page
            .links
            .iter()
            .filter_map(|item| item.href.as_deref())
            .collect();
        assert_eq!(
            links,
            [
                "a.htm?x=1&y=2#x&y",
                "p.png",
                "sub/room.htm",
                "other.htm",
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
