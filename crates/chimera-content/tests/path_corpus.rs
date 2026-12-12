//! WP1.7 接管前的离线验收。仅输出汇总，错误消息也不能包含书名、路径、链接或正文。
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};

use chimera_chm::{
    ContainerRead,
    encoding::{Encoding, detect_page_encoding, encoding_for_lcid},
};
use chimera_content::path::{LinkTarget, PathIndex, resolve_link, resolve_other_book_path};
use chimera_testkit::ChmlibReader;
use lol_html::{HtmlRewriter, Settings, element, html_content::Element};

#[derive(Default)]
struct Counts {
    pages: usize,
    errors: usize,
    links: usize,
    hits: usize,
    anchors: usize,
    valid: usize,
}

struct Book {
    path: PathBuf,
    reader: ChmlibReader,
    index: PathIndex,
    encoding: &'static Encoding,
}

// WP1.2 并行开发中，仅读取 #SYSTEM 的 LCID 记录。
fn book_lcid(reader: &dyn ContainerRead) -> Option<u32> {
    let system = reader.read_path("/#SYSTEM").ok()?;
    let mut records = system.get(4..)?;
    while let [lo, hi, n, m, rest @ ..] = records {
        let (data, next) = rest.split_at_checked(u16::from_le_bytes([*n, *m]) as usize)?;
        if u16::from_le_bytes([*lo, *hi]) == 4 {
            return Some(u32::from_le_bytes(data.get(..4)?.try_into().ok()?));
        }
        records = next;
    }
    None
}

fn attribute(el: &Element<'_, '_>, name: &str) -> Option<String> {
    el.get_attribute(name)
        .map(|raw| html_escape::decode_html_entities(&raw).into_owned())
}

fn scheme(s: &str) -> bool {
    s.split_once(':').is_some_and(|(p, _)| {
        matches!(
            p.to_ascii_lowercase().as_str(),
            "http" | "https" | "ftp" | "javascript" | "mailto" | "ms-its" | "its" | "mk"
        )
    })
}

// 与 linkcheck 一致，排除控件的数字参数、按钮标题等非路径值。
fn object_links(value: &str, links: &mut Vec<String>) {
    let value = value.trim();
    if scheme(value) || value.starts_with("//") {
        links.push(value.to_owned());
        return;
    }
    for part in value.split(';').map(str::trim) {
        let path = part.split(['?', '#']).next().unwrap_or_default();
        if part.starts_with(['#', '/', '\\']) || scheme(part) {
            links.push(part.into());
        } else if !path.contains(':') {
            let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
            if name.to_ascii_lowercase().ends_with(".chm") {
                links.push(format!("its:{part}"));
            } else if path.starts_with("./")
                || path.starts_with("../")
                || name.rsplit_once('.').is_some_and(|(stem, ext)| {
                    !stem.trim().is_empty()
                        && (1..=8).contains(&ext.len())
                        && ext.bytes().all(|c| c.is_ascii_alphanumeric())
                        && ext.bytes().any(|c| c.is_ascii_alphabetic())
                })
            {
                links.push(part.into());
            }
        }
    }
}

#[derive(Default)]
struct Page {
    links: Vec<String>,
    anchors: Vec<String>,
}

fn parse(text: &str, sitemap: bool) -> Option<Page> {
    let mut page = Page::default();
    let mut objects = Vec::new();
    let mut settings = Settings::new();
    if sitemap {
        settings =
            settings.append_element_content_handler(element!("param[name=Local i][value]", |el| {
                page.links.extend(attribute(el, "value"));
                Ok(())
            }));
    } else {
        settings = settings
            .append_element_content_handler(element!("[href], [src], [id], a[name]", |el| {
                page.links.extend(attribute(el, "href"));
                page.links.extend(attribute(el, "src"));
                page.anchors.extend(attribute(el, "id"));
                if el.tag_name() == "a" {
                    page.anchors.extend(attribute(el, "name"));
                }
                Ok(())
            }))
            .append_element_content_handler(element!("object param[value]", |el| {
                if let Some(value) = attribute(el, "value") {
                    object_links(&value, &mut objects);
                }
                Ok(())
            }));
    }
    let mut parser = HtmlRewriter::new(settings, |_: &[u8]| {});
    parser.write(text.as_bytes()).ok()?;
    parser.end().ok()?;
    page.links.extend(objects);
    Some(page)
}

fn paths(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for item in fs::read_dir(root).expect("无法读取语料目录") {
        let item = item.expect("无法读取目录项");
        let kind = item.file_type().expect("无法读取文件类型");
        let path = item.path();
        if kind.is_dir() {
            files.extend(paths(&path));
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("chm"))
        {
            files.push(path);
        }
    }
    files.sort();
    files
}

fn measure(root: &Path, counts: &mut Counts) -> usize {
    let books: Vec<_> = paths(root)
        .into_iter()
        .map(|path| {
            let Ok(reader) = ChmlibReader::open(&path) else {
                panic!("语料打开失败")
            };
            Book {
                path,
                index: PathIndex::build(&reader),
                encoding: encoding_for_lcid(reader.header_lcid()),
                reader,
            }
        })
        .collect();
    let mut pending = Vec::new();
    let mut all_anchors = Vec::new();
    for (id, book) in books.iter().enumerate() {
        let fallback =
            encoding_for_lcid(book_lcid(&book.reader).unwrap_or(book.reader.header_lcid()));
        let mut anchors = HashSet::new();
        for (i, entry) in book.reader.entries().iter().enumerate() {
            let sitemap = match entry
                .path
                .rsplit('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "html" | "htm" | "shtml" | "xhtml" => false,
                "hhc" | "hhk" => true,
                _ => continue,
            };
            counts.pages += usize::from(!sitemap);
            let page = book.reader.read(entry).ok().and_then(|bytes| {
                let enc = detect_page_encoding(&bytes, fallback);
                parse(&enc.decode_with_bom_removal(&bytes).0, sitemap)
            });
            let Some(page) = page else {
                counts.errors += 1;
                continue;
            };
            anchors.extend(page.anchors.into_iter().map(|a| (i, a)));
            for href in page.links {
                let (target, fragment, default) =
                    match resolve_link(&entry.path, &href, book.encoding) {
                        LinkTarget::External(_) | LinkTarget::Mailto(_) | LinkTarget::Script => {
                            continue;
                        }
                        LinkTarget::Internal { path, fragment } => {
                            (book.index.lookup(&path).map(|j| (id, j)), fragment, false)
                        }
                        LinkTarget::OtherBook {
                            file,
                            raw_path,
                            fragment,
                        } => {
                            let name = file.rsplit('/').next().unwrap_or_default();
                            let other = books.iter().enumerate().find(|(_, b)| {
                                b.path.parent() == book.path.parent()
                                    && b.path.file_name().is_some_and(|f| {
                                        f.to_string_lossy().to_lowercase() == name.to_lowercase()
                                    })
                            });
                            let dest = other.and_then(|(k, b)| {
                                Some((k, b, resolve_other_book_path(&raw_path, b.encoding)?))
                            });
                            let default = fragment.is_none()
                                && dest.as_ref().is_some_and(|(_, _, p)| p == "/");
                            (
                                dest.and_then(|(k, b, p)| b.index.lookup(&p).map(|j| (k, j))),
                                fragment,
                                default,
                            )
                        }
                        LinkTarget::Unsupported(_) => (None, None, false),
                    };
                if !sitemap {
                    counts.links += 1;
                    counts.hits += usize::from(default || target.is_some());
                }
                if let Some(f) = fragment {
                    counts.anchors += 1;
                    if let Some((k, j)) = target {
                        pending.push((k, j, f));
                    }
                }
            }
        }
        all_anchors.push(anchors);
    }
    // 跨书和前向引用在所有书扫描完后统一核对，避免重复解码页面。
    counts.valid = pending
        .into_iter()
        .map(|(k, j, f)| all_anchors[k].contains(&(j, f)))
        .filter(|valid| *valid)
        .count();
    books.len()
}

#[test]
#[ignore = "本地 B/C 层汇总，需设置 CHIMERA_CORPUS_B 或 CHIMERA_CORPUS_C"]
fn corpus_rates() {
    for (tier, baseline) in [("B", 99.78), ("C", 97.41)] {
        let Some(root) = env::var_os(format!("CHIMERA_CORPUS_{tier}")).map(PathBuf::from) else {
            continue;
        };
        if !root.is_dir() {
            continue;
        }
        let mut c = Counts::default();
        let n = measure(&root, &mut c);
        if n == 0 {
            continue;
        }
        let percent = |n: usize, total: usize| 100.0 * n as f64 / total.max(1) as f64;
        println!(
            "{tier} {n} 本，{} 页，{} 个读取或解析错误，链接 {}/{} ({:.4}%，基线 {baseline}%)，锚点 {}/{} ({:.4}%)",
            c.pages,
            c.errors,
            c.hits,
            c.links,
            percent(c.hits, c.links),
            c.valid,
            c.anchors,
            percent(c.valid, c.anchors)
        );
        assert!(c.pages > 0 && c.links > 0);
        // 基线针对完整的 9 本 B 层语料，部分下载时只报告统计。
        if tier == "B" && n == 9 {
            assert!(percent(c.hits, c.links) >= baseline);
        }
    }
}
