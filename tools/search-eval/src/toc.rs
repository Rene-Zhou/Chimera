//! 与桌面宿主一样按实际目录的先序编号，重复引用取祖先并集和首条展示路径。

use std::collections::HashMap;

use anyhow::Result;
use chimera_chm::{Chm, encoding::encoding_for_lcid, sitemap::SitemapItem};
use chimera_content::path::{LinkTarget, PathIndex, resolve_link};
use chimera_index::TocNodeId;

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

impl Toc {
    pub fn scope(&self, scope: &str) -> Result<TocNodeId> {
        self.scopes
            .get(scope)
            .copied()
            .flatten()
            .ok_or_else(|| anyhow::anyhow!("目录范围不存在或不唯一"))
    }

    pub fn read(chm: &Chm) -> Result<Self> {
        let sitemap = chm.toc().map_err(|_| anyhow::anyhow!("读取目录失败"))?;
        let base = sitemap.source.as_deref().unwrap_or("/");
        let reader = chm.container();
        let paths = PathIndex::build(reader.as_ref());
        let encoding = encoding_for_lcid(reader.header_lcid());
        Self::from_items(&sitemap.items, |href| {
            [base, "/"].into_iter().find_map(|base| {
                let LinkTarget::Internal { path, .. } = resolve_link(base, href, encoding) else {
                    return None;
                };
                let entry = reader.entries().get(paths.lookup(&path)?)?;
                (!entry.is_system() && !entry.is_dir()).then(|| entry.path.clone())
            })
        })
    }

    fn from_items(items: &[SitemapItem], resolve: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let mut toc = Self::default();
        let mut trail = Section::default();
        let mut stack: Vec<_> = items.iter().rev().map(|item| (item, 0)).collect();
        let mut next = 0usize;
        while let Some((item, depth)) = stack.pop() {
            let id = TocNodeId::try_from(next)?;
            next += 1;
            trail.titles.truncate(depth);
            trail.ids.truncate(depth);
            trail.titles.push(item.name.clone());
            trail.ids.push(id);
            toc.scopes
                .entry(format!("/{}", trail.titles.join("/")))
                .and_modify(|v| *v = None)
                .or_insert(Some(id));
            if let Some(path) = item
                .local
                .iter()
                .chain(&item.url)
                .find(|href| !href.trim().is_empty())
                .and_then(|href| resolve(href))
            {
                let page = toc.pages.entry(path).or_default();
                if page.titles.is_empty() {
                    page.titles.clone_from(&trail.titles);
                }
                page.ids.extend_from_slice(&trail.ids);
            }
            stack.extend(item.children.iter().rev().map(|child| (child, depth + 1)));
        }
        for page in toc.pages.values_mut() {
            page.ids.sort_unstable();
            page.ids.dedup();
        }
        Ok(toc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chimera_chm::{encoding::Encoding, sitemap::parse_sitemap};
    use std::collections::HashSet;

    fn parse(
        html: &str,
        base: &str,
        paths: &HashSet<String>,
        encoding: &'static Encoding,
    ) -> Result<Toc> {
        let sitemap = parse_sitemap(html.as_bytes(), encoding);
        Toc::from_items(&sitemap.items, |href| {
            let LinkTarget::Internal { path, .. } = resolve_link(base, href, encoding) else {
                return None;
            };
            paths.get(&path.to_lowercase()).cloned()
        })
    }
    #[test]
    fn scope_and_multiple_references() {
        let html = r#"<ul><li><object type="text/sitemap"><param name=Name value="A&amp;B"></object>
        <ul><li><object type="text/sitemap"><param name=Name value=C><param name=Local value="a\B%20C.HTM#x"></object></ul>
        <li><object type="text/sitemap"><param name=Name value=D><param name=Local value="/a/b c.htm"></object></ul>"#;
        let paths = HashSet::from(["/a/b c.htm".into()]);
        let toc = parse(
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
            let toc = parse(&html, "/guide/toc.hhc", &paths, encoding).unwrap();
            assert_eq!(toc.pages[expected].ids, [toc.scope("/A").unwrap()]);
        }
    }
}
