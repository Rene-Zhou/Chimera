//! 临时 .hhc 适配器。WP1.2 合入后替换为 `Chm::toc()`，路径匹配切到 WP1.3。
//! 仅处理评测所需的 UL、text/sitemap、Name、Local，保留重复指向同一页的节点。

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use anyhow::{Result, ensure};
use chimera_chm::ContainerRead;
use chimera_chm::encoding::{Encoding, decode, detect_page_encoding};
use chimera_index::TocNodeId;
use lol_html::{HtmlRewriter, Settings, element, end_tag};

#[derive(Default)]
pub(super) struct Toc {
    scopes: HashMap<String, Option<TocNodeId>>,
    pub pages: HashMap<String, Section>,
}

#[derive(Default)]
pub(super) struct Section {
    pub titles: Vec<String>,
    pub ids: Vec<TocNodeId>,
}

#[derive(Default)]
struct Node {
    depth: usize,
    name: Option<String>,
    links: Vec<String>,
}

impl Toc {
    pub fn scope(&self, scope: &str) -> Result<TocNodeId> {
        self.scopes
            .get(scope)
            .copied()
            .flatten()
            .ok_or_else(|| anyhow::anyhow!("目录范围不存在或不唯一"))
    }

    pub fn read(reader: &dyn ContainerRead, encoding: &'static Encoding) -> Result<Self> {
        let Some(entry) = reader
            .entries()
            .iter()
            .find(|e| e.path.to_ascii_lowercase().ends_with(".hhc"))
        else {
            return Ok(Self::default());
        };
        let bytes = reader
            .read(entry)
            .map_err(|_| anyhow::anyhow!("读取目录失败"))?;
        let html = decode(&bytes, detect_page_encoding(&bytes, encoding));
        let paths = reader
            .entries()
            .iter()
            .map(|e| e.path.to_lowercase())
            .collect();
        Self::parse(&html, &entry.path, &paths, encoding)
    }

    fn parse(
        html: &str,
        sitemap: &str,
        paths: &HashSet<String>,
        encoding: &'static Encoding,
    ) -> Result<Self> {
        let base = sitemap.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut toc = Self::default();
        let depth = Rc::new(Cell::new(0usize));
        let nodes = RefCell::new(Vec::<Node>::new());
        let settings = Settings::new()
            .with_strict(false)
            .append_element_content_handler(element!("ul", |el| {
                let depth = Rc::clone(&depth);
                depth.set(depth.get() + 1);
                el.on_end_tag(end_tag!(move |_| {
                    depth.set(depth.get().saturating_sub(1));
                    Ok(())
                }))?;
                Ok(())
            }))
            .append_element_content_handler(element!("object[type='text/sitemap' i]", |_| {
                nodes.borrow_mut().push(Node {
                    depth: depth.get().saturating_sub(1),
                    ..Node::default()
                });
                Ok(())
            }))
            .append_element_content_handler(element!(
                "object[type='text/sitemap' i] param[name][value]",
                |el| {
                    if let Some(node) = nodes.borrow_mut().last_mut() {
                        let name = el.get_attribute("name").unwrap_or_default();
                        let raw = el.get_attribute("value").unwrap_or_default();
                        let value = html_escape::decode_html_entities(&raw).into_owned();
                        if name.eq_ignore_ascii_case("name") && node.name.is_none() {
                            node.name = Some(value);
                        } else if name.eq_ignore_ascii_case("local") {
                            node.links.push(value);
                        }
                    }
                    Ok(())
                }
            ));
        let mut rewriter = HtmlRewriter::new(settings, |_: &[u8]| {});
        rewriter
            .write(html.as_bytes())
            .map_err(|_| anyhow::anyhow!("解析目录失败"))?;
        rewriter.end().map_err(|_| anyhow::anyhow!("目录不完整"))?;
        let mut trail = Section::default();
        for (i, node) in nodes.into_inner().into_iter().enumerate() {
            ensure!(node.depth < 256, "目录过深");
            trail.titles.truncate(node.depth);
            trail.ids.truncate(node.depth);
            trail.titles.push(node.name.unwrap_or_default());
            let id = TocNodeId::try_from(i)?;
            trail.ids.push(id);
            toc.scopes
                .entry(format!("/{}", trail.titles.join("/")))
                .and_modify(|v| *v = None)
                .or_insert(Some(id));
            for href in node.links {
                if let Some(path) = local(&href, base, paths, encoding) {
                    let page = toc.pages.entry(path).or_default();
                    if page.titles.is_empty() {
                        page.titles.clone_from(&trail.titles);
                    }
                    page.ids.extend_from_slice(&trail.ids);
                }
            }
        }
        for page in toc.pages.values_mut() {
            page.ids.sort_unstable();
            page.ids.dedup();
        }
        Ok(toc)
    }
}

fn local(
    raw: &str,
    base: &str,
    paths: &HashSet<String>,
    encoding: &'static Encoding,
) -> Option<String> {
    let href = raw.split(['#', '?']).next()?.trim().replace('\\', "/");
    if href.is_empty() || href.starts_with("//") || href.split('/').next()?.contains(':') {
        return None;
    }
    let resolve = |s: &str| {
        let mut parts = Vec::new();
        let prefix = if s.starts_with('/') { "" } else { base };
        for part in prefix.split('/').chain(s.split('/')) {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                _ => parts.push(part),
            }
        }
        let key = format!("/{}", parts.join("/").to_lowercase());
        paths.contains(&key).then_some(key)
    };
    if let Some(path) = resolve(&href) {
        return Some(path);
    }
    if !href.contains('%') {
        return None;
    }
    let mut bytes = href.as_bytes();
    let mut decoded = Vec::new();
    while let Some((&b, rest)) = bytes.split_first() {
        if b == b'%'
            && let Some((hex, tail)) = rest.split_at_checked(2)
            && let Ok(hex) = std::str::from_utf8(hex)
            && let Ok(value) = u8::from_str_radix(hex, 16)
        {
            decoded.push(value);
            bytes = tail;
        } else {
            decoded.push(b);
            bytes = rest;
        }
    }
    std::str::from_utf8(&decoded)
        .ok()
        .and_then(resolve)
        .or_else(|| resolve(&decode(&decoded, encoding)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_and_multiple_references() {
        let html = r#"<ul><li><object type="text/sitemap"><param name=Name value="A&amp;B"></object>
        <ul><li><object type="text/sitemap"><param name=Name value=C><param name=Local value="a\B%20C.HTM#x"></object></ul>
        <li><object type="text/sitemap"><param name=Name value=D><param name=Local value="/a/b c.htm"></object></ul>"#;
        let paths = HashSet::from(["/a/b c.htm".into()]);
        let toc = Toc::parse(
            html,
            "/toc.hhc",
            &paths,
            chimera_chm::encoding::encoding_for_lcid(2052),
        )
        .unwrap();
        assert_eq!(toc.scope("/A&B/C").unwrap(), 1);
        assert_eq!(toc.scope("/D").unwrap(), 2);
        assert_eq!(toc.pages["/a/b c.htm"].ids, [0, 1, 2]);
    }

    #[test]
    fn resolve_relative_to_sitemap() {
        let paths = HashSet::from(["/guide/topic.htm".into(), "/topic.htm".into()]);
        let encoding = chimera_chm::encoding::encoding_for_lcid(2052);
        for (href, expected) in [
            ("topic.htm", "/guide/topic.htm"),
            ("./TOPIC.htm#x", "/guide/topic.htm"),
            ("/topic.htm", "/topic.htm"),
            ("../topic.htm", "/topic.htm"),
            ("top%69c.htm", "/guide/topic.htm"),
        ] {
            let html = format!(
                r#"<ul><object type="text/sitemap"><param name=Name value=A><param name=Local value="{href}"></object></ul>"#
            );
            let toc = Toc::parse(&html, "/guide/toc.hhc", &paths, encoding).unwrap();
            assert_eq!(toc.pages[expected].ids, [toc.scope("/A").unwrap()]);
        }
    }
}
