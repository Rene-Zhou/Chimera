//! WP1.7 接管前的离线验收。仅输出汇总，错误消息也不能包含书名、路径、链接或正文。
use std::{
    cell::OnceCell,
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use chimera_chm::{
    ContainerRead,
    encoding::{Encoding, detect_page_encoding, encoding_for_lcid},
};
use chimera_content::path::{
    LinkTarget, PathIndex, decode_fragment, resolve_link, resolve_other_book_path,
};
use chimera_content::serve::{ContentService, ServeOptions};
use chimera_locator::BookId;
use chimera_testkit::ChmlibReader;
use lol_html::{HtmlRewriter, Settings, element, html_content::Element};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

#[derive(Default)]
struct Counts {
    pages: usize,
    errors: usize,
    links: usize,
    hits: usize,
    anchors: usize,
    valid: usize,
    directory: usize,
    missing: usize,
    unsupported: usize,
    cross_missing: usize,
    serve_error: usize,
}

struct Book {
    path: PathBuf,
    reader: Arc<ChmlibReader>,
    service: ContentService,
    served: Vec<OnceCell<bool>>,
    index: PathIndex,
    encoding: &'static Encoding,
}

impl Book {
    fn open(path: PathBuf) -> Option<Self> {
        let reader = Arc::new(ChmlibReader::open(&path).ok()?);
        let encoding = encoding_for_lcid(reader.header_lcid());
        let opts = ServeOptions {
            book: BookId::from_content(b"corpus"),
            book_encoding: encoding_for_lcid(
                book_lcid(reader.as_ref()).unwrap_or(reader.header_lcid()),
            ),
            path_encoding: encoding,
            origin_base: "http://chm.localhost/book/".into(),
            inject_theme: true,
            frame_ancestors: vec![],
        };
        Some(Self {
            path,
            index: PathIndex::build(reader.as_ref()),
            service: ContentService::new(reader.clone(), opts),
            served: (0..reader.entries().len())
                .map(|_| OnceCell::new())
                .collect(),
            reader,
            encoding,
        })
    }

    // 每个目标只实际请求一次。成功必须能读取、解码和改写，目录与保留地址不能计入。
    fn target(&self, path: &str, counts: &mut Counts) -> Option<usize> {
        let Some(i) = self.index.lookup(path) else {
            if self.reader.entry(path).is_some_and(|e| e.is_dir()) {
                counts.directory += 1;
            } else {
                counts.missing += 1;
            }
            return None;
        };
        if *self.served[i].get_or_init(|| {
            let path = &self.reader.entries()[i].path;
            const PATH: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
                .remove(b'/')
                .remove(b'.')
                .remove(b'-')
                .remove(b'_')
                .remove(b'~');
            let raw = utf8_percent_encode(path.trim_start_matches('/'), PATH).to_string();
            self.service.serve(&raw, None, None).status == 200
        }) {
            Some(i)
        } else {
            counts.serve_error += 1;
            None
        }
    }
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
    if scheme(value.split(';').next().unwrap_or_default()) || value.starts_with("//") {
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

fn measure(books: &[Book], counts: &mut Counts) {
    let mut pending = Vec::new();
    let mut all_anchors = Vec::new();
    for (id, book) in books.iter().enumerate() {
        let fallback =
            encoding_for_lcid(book_lcid(book.reader.as_ref()).unwrap_or(book.reader.header_lcid()));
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
                let mut sitemap_failures = Counts::default();
                let failures = if sitemap {
                    &mut sitemap_failures
                } else {
                    &mut *counts
                };
                let (target, fragment, default) =
                    match resolve_link(&entry.path, &href, book.encoding) {
                        LinkTarget::External(_) | LinkTarget::Mailto(_) | LinkTarget::Script => {
                            continue;
                        }
                        LinkTarget::Internal { path, fragment } => (
                            book.target(&path, failures).map(|j| (id, j)),
                            fragment,
                            false,
                        ),
                        LinkTarget::OtherBook {
                            file,
                            raw_path,
                            raw_fragment,
                        } => {
                            let name = file.rsplit('/').next().unwrap_or_default();
                            let other = books
                                .iter()
                                .enumerate()
                                .filter(|(_, b)| b.path.parent() == book.path.parent())
                                .filter(|(_, b)| {
                                    b.path.file_name().is_some_and(|f| {
                                        f.to_string_lossy().to_lowercase() == name.to_lowercase()
                                    })
                                })
                                .min_by_key(|(_, b)| b.path.file_name().is_none_or(|f| f != name));
                            if let Some((k, b)) = other {
                                let fragment =
                                    raw_fragment.map(|f| decode_fragment(&f, b.encoding));
                                let path = resolve_other_book_path(&raw_path, b.encoding);
                                // 与 linkcheck 的 book_only 一致，纯打开书无页面请求。
                                if path.as_deref() == Some("/") && fragment.is_none() {
                                    (None, None, true)
                                } else {
                                    let target =
                                        path.and_then(|p| b.target(&p, failures)).map(|j| (k, j));
                                    (target, fragment, false)
                                }
                            } else {
                                failures.cross_missing += 1;
                                (None, raw_fragment, false)
                            }
                        }
                        LinkTarget::Unsupported(_) => {
                            failures.unsupported += 1;
                            (None, None, false)
                        }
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
}

fn manifest() -> Vec<String> {
    let doc =
        toml::from_str::<toml::Table>(include_str!("../../../fixtures/corpus-b.toml")).unwrap();
    doc["book"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| format!("{}.chm", item["id"].as_str().unwrap()))
        .collect()
}

#[test]
fn b_requires_every_manifest_entry() {
    let names = manifest();
    assert!(!names.is_empty());
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());
    assert!(names.iter().all(|s| Path::new(s).components().count() == 1));
}

#[test]
#[ignore = "本地 B/C 层汇总，需设置 CHIMERA_CORPUS_B 或 CHIMERA_CORPUS_C"]
fn corpus_rates() {
    for tier in ["B", "C"] {
        let root = env::var_os(format!("CHIMERA_CORPUS_{tier}")).map(PathBuf::from);
        let Some(root) = root.filter(|path| path.is_dir()) else {
            println!("{tier} 层语料目录缺失，跳过比较");
            continue;
        };
        let files = if tier == "B" {
            manifest()
                .iter()
                .map(|name| root.join(name))
                .collect::<Vec<_>>()
        } else {
            paths(&root)
        };
        let expected = files.len();
        let books: Vec<_> = files.into_iter().filter_map(Book::open).collect();
        let n = books.len();
        if n < expected || n == 0 {
            println!(
                "{tier} 层可读 {n}/{expected} 本，缺失或不可读 {} 本，跳过比较",
                expected - n
            );
        }
        if n == 0 {
            continue;
        }
        let mut c = Counts::default();
        measure(&books, &mut c);
        let percent = |n: usize, total: usize| 100.0 * n as f64 / total.max(1) as f64;
        println!(
            "{tier} {n}/{expected} 本，{} 页，{} 个读取或解析错误，链接 {}/{} ({:.4}%)，锚点 {}/{} ({:.4}%)，目录 {}、路径缺失 {}、不支持或无效 {}、跨书缺失 {}、服务错误 {}",
            c.pages,
            c.errors,
            c.hits,
            c.links,
            percent(c.hits, c.links),
            c.valid,
            c.anchors,
            percent(c.valid, c.anchors),
            c.directory,
            c.missing,
            c.unsupported,
            c.cross_missing,
            c.serve_error
        );
        assert!(c.pages > 0 && c.links > 0);
        if tier == "B" && n == expected {
            assert_eq!(c.errors, 0);
            assert!(percent(c.hits, c.links) >= 99.78);
        }
    }
}
