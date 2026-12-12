//! WP1.7 接管前的离线验收。仅输出汇总，错误消息也不能包含书名、路径、链接或正文。
use std::{
    cell::{OnceCell, RefCell},
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use chimera_chm::{
    ContainerRead,
    encoding::{Encoding, detect_page_encoding, encoding_for_lcid},
};
// 集成测试直接编译生产模块，避免为离线验收增加公开 API。
#[path = "../src/serve/objects.rs"]
mod objects;
#[path = "../src/path/mod.rs"]
mod path;
#[path = "../src/serve/policy.rs"]
mod policy;
use chimera_content::serve::{ContentService, ServeOptions};
use chimera_locator::BookId;
use chimera_testkit::ChmlibReader;
use lol_html::{HtmlRewriter, Settings, element};
use path::{LinkTarget, PathIndex, decode_fragment, resolve_other_book_path};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use policy::{Removed, Usage, attribute, classify, usage};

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
    removed: usize,
    removed_external: usize,
    cross_missing: usize,
    serve_error: usize,
}

struct Book {
    path: PathBuf,
    reader: Arc<ChmlibReader>,
    service: ContentService,
    opts: ServeOptions,
    origin: url::Url,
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
            service: ContentService::new(reader.clone(), opts.clone()),
            origin: url::Url::parse(&opts.origin_base).ok()?,
            opts,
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

#[derive(Default)]
struct Page {
    links: Vec<Link>,
    anchors: Vec<String>,
}

struct Link {
    href: Option<String>,
    usage: Usage,
}

impl Link {
    fn target(
        &self,
        opts: &ServeOptions,
        origin: &url::Url,
        base: &str,
    ) -> Result<LinkTarget, Removed> {
        let href = self.href.as_deref().ok_or(Removed::Local)?;
        classify(opts, origin, base, href, self.usage).map(|(_, target)| target)
    }
}

fn parse(text: &str, sitemap: bool) -> Option<Page> {
    let mut page = Page::default();
    let controls = objects::Controls::default();
    let objects = Rc::new(RefCell::new(Vec::new()));
    let mut settings = Settings::new();
    if sitemap {
        settings =
            settings.append_element_content_handler(element!("param[name=Local i][value]", |el| {
                page.links.push(Link {
                    href: attribute(el, "value"),
                    usage: Usage::Navigation,
                });
                Ok(())
            }));
    } else {
        settings = settings
            .append_element_content_handler(element!(
                "object, [href], [src], [id], a[name]",
                |el| {
                    if el.tag_name() == "object" {
                        let objects = Rc::clone(&objects);
                        controls.start(el, move |control, _| {
                            objects.borrow_mut().extend(control.targets().map(
                                |(_, href, usage)| Link {
                                    href: Some(href.to_owned()),
                                    usage,
                                },
                            ));
                            Ok(())
                        })?;
                    }
                    if controls.inside_removed() {
                        return Ok(());
                    }
                    for name in ["href", "src"] {
                        if el.has_attribute(name) {
                            page.links.push(Link {
                                href: attribute(el, name),
                                usage: usage(el, name),
                            });
                        }
                    }
                    page.anchors.extend(attribute(el, "id"));
                    if el.tag_name() == "a" {
                        page.anchors.extend(attribute(el, "name"));
                    }
                    Ok(())
                }
            ))
            .append_element_content_handler(element!("param", |el| controls.param(el, |_| Ok(()))));
    }
    let mut parser = HtmlRewriter::new(settings, |_: &[u8]| {});
    parser.write(text.as_bytes()).ok()?;
    parser.end().ok()?;
    page.links.append(&mut objects.borrow_mut());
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
            for link in page.links {
                let mut sitemap_failures = Counts::default();
                let failures = if sitemap {
                    &mut sitemap_failures
                } else {
                    &mut *counts
                };
                let (target, fragment, default) =
                    match link.target(&book.opts, &book.origin, &entry.path) {
                        Ok(target) => match target {
                            LinkTarget::External(_)
                            | LinkTarget::Mailto(_)
                            | LinkTarget::Script => {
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
                                            f.to_string_lossy().to_lowercase()
                                                == name.to_lowercase()
                                        })
                                    })
                                    .min_by_key(|(_, b)| {
                                        b.path.file_name().is_none_or(|f| f != name)
                                    });
                                if let Some((k, b)) = other {
                                    let fragment =
                                        raw_fragment.map(|f| decode_fragment(&f, b.encoding));
                                    let path = resolve_other_book_path(&raw_path, b.encoding);
                                    // 与 linkcheck 的 book_only 一致，纯打开书无页面请求。
                                    if path.as_deref() == Some("/") && fragment.is_none() {
                                        (None, None, true)
                                    } else {
                                        let target = path
                                            .and_then(|p| b.target(&p, failures))
                                            .map(|j| (k, j));
                                        (target, fragment, false)
                                    }
                                } else {
                                    failures.cross_missing += 1;
                                    (None, raw_fragment, false)
                                }
                            }
                            LinkTarget::Unsupported(_) => unreachable!("分类应删除无效链接"),
                        },
                        Err(Removed::External) => {
                            failures.removed_external += 1;
                            continue;
                        }
                        Err(Removed::Local) => {
                            failures.removed += 1;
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
            "{tier} {n}/{expected} 本，{} 页，{} 个读取或解析错误，链接 {}/{} ({:.4}%)，锚点 {}/{} ({:.4}%)，目录 {}、路径缺失 {}、已删除 {}（另有站外删除 {}，不计入分母）、跨书缺失 {}、服务错误 {}",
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
            c.removed,
            c.removed_external,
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

#[test]
fn corpus_uses_html_attribute_and_resource_policy() {
    let page = parse(
        r#"<a href="its:b.chm::/x"><img src="its:b.chm::/x"><iframe src='its:b.chm::/x'></iframe><a href='a&#38-b.htm#b&copy=x'><img src='//chm.localhost/other/i'><img src='https://example.test/i'>"#,
        false,
    ).unwrap();
    let opts = ServeOptions {
        book: BookId::from_content(b"test"),
        book_encoding: encoding_rs::GBK,
        path_encoding: encoding_rs::GBK,
        origin_base: "http://chm.localhost/book/".into(),
        inject_theme: false,
        frame_ancestors: vec![],
    };
    let origin = url::Url::parse(&opts.origin_base).unwrap();
    let mut results = page
        .links
        .into_iter()
        .map(|link| link.target(&opts, &origin, "/a.htm"));
    assert!(matches!(
        results.next(),
        Some(Ok(LinkTarget::OtherBook { .. }))
    ));
    assert_eq!(results.next(), Some(Err(Removed::Local)));
    assert_eq!(results.next(), Some(Err(Removed::Local)));
    assert_eq!(
        results.next(),
        Some(Ok(LinkTarget::Internal {
            path: "/a&-b.htm".into(),
            fragment: Some("b&copy=x".into())
        }))
    );
    assert_eq!(results.next(), Some(Err(Removed::Local)));
    assert_eq!(results.next(), Some(Err(Removed::External)));
    assert!(results.next().is_none());
    assert_eq!(
        classify(&opts, &origin, "/a.css", "its:b.chm::/x", Usage::Css),
        Err(Removed::Local)
    );
}

#[test]
fn corpus_counts_only_rendered_control_targets() {
    let page = parse(
        r#"
        <object classid="clsid:adb880a6-d8ff-11cf-9377-00aa003b7a11">
          <param name="Item1" value="caption.htm;its:b.chm::/x">
          <param name="Command" value="Related Topics">
        </object>
        <object classid="adb880a6-d8ff-11cf-9377-00aa003b7a11">
          <param name="Command" value="Splash">
          <param name="Item1" value="its:b.chm::/i">
        </object>
        <object classid="adb880a6-d8ff-11cf-9377-00aa003b7a11">
          <param name="Command" value="KLink">
          <param name="Item1" value="b.chm">
        </object>"#,
        false,
    )
    .unwrap();
    assert_eq!(page.links.len(), 2);
    assert_eq!(page.links[0].href.as_deref(), Some("its:b.chm::/x"));
    assert!(page.links[0].usage == Usage::Control);
    assert!(page.links[1].usage == Usage::LocalOnly);
}

#[test]
fn corpus_omits_removed_control_subtrees() {
    let page = parse(
        r#"
        <object id="gone" classid="clsid:adb880a6-d8ff-11cf-9377-00aa003b7a11">
            <param name="Command" value="Related Topics">
            <param name="Item1" value="name;actual.htm">
            <a name="fallback" href="fallback.htm"><img src="gone.png"></a>
            <object><a id="nested" href="nested.htm"></a></object>
            <object classid="adb880a6-d8ff-11cf-9377-00aa003b7a11">
                <param name="Command" value="Splash"><param name="Item1" value="nested.png">
            </object>
        </object>
        <object id="kept"><a name="outside" href="visible.htm"></a></object>"#,
        false,
    )
    .unwrap();
    assert_eq!(page.anchors, ["kept", "outside"]);
    assert_eq!(
        page.links
            .iter()
            .filter_map(|l| l.href.as_deref())
            .collect::<Vec<_>>(),
        ["visible.htm", "actual.htm"]
    );
}
