use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use chimera_chm::encoding::{Encoding, encoding_for_lcid};
use chimera_chm::{Chm, sitemap::Sitemap};
use chimera_content::path::{LinkTarget, PathIndex, decode_fragment, resolve_other_book_path};
use chimera_testkit::{ChmlibReader, Expected};
use clap::ValueEnum;
use serde::Serialize;
use url::Url;

use crate::corpus::{Input, is_chm};
use crate::html::{self, Decoded, ReferenceKind};
use crate::policy::{self, Removed, Usage};
use crate::report::{BookReport, Failure, ReferenceSource, SystemStatus};

#[derive(Clone, Copy, Default, ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reader {
    #[default]
    Rust,
    Chmlib,
}

struct Book {
    path: PathBuf,
    chm: Chm,
    index: PathIndex,
    path_encoding: &'static Encoding,
    book_encoding: &'static Encoding,
    anchors: RefCell<HashMap<usize, Option<HashSet<String>>>>,
}

impl Book {
    fn open(path: &Path, reader: Reader) -> Option<Self> {
        let chm = match reader {
            Reader::Rust => Chm::open_path(path).ok()?,
            Reader::Chmlib => Chm::from_container(Arc::new(ChmlibReader::open(path).ok()?)),
        };
        let container = chm.container();
        let path_encoding = encoding_for_lcid(container.header_lcid());
        Some(Self {
            path: path.to_owned(),
            path_encoding,
            book_encoding: chm.default_encoding().unwrap_or(path_encoding),
            index: PathIndex::build(container.as_ref()),
            chm,
            anchors: RefCell::default(),
        })
    }

    fn lookup(&self, path: &str) -> Option<(usize, bool)> {
        let index = self.index.lookup(path)?;
        Some((index, self.chm.container().entries()[index].path != path))
    }

    fn has_anchor(&self, index: usize, fragment: &str) -> bool {
        let mut cache = self.anchors.borrow_mut();
        let anchors = cache.entry(index).or_insert_with(|| {
            let entry = self.chm.container().entries().get(index)?;
            if !is_html(&entry.path) {
                return None;
            }
            let bytes = self.chm.container().read(entry).ok()?;
            let decoded = Decoded::new(&bytes, self.book_encoding);
            html::parse(&decoded.text, false)
                .ok()
                .map(|page| page.anchors)
        });
        anchors
            .as_ref()
            .is_some_and(|anchors| anchors.contains(fragment))
    }
}

pub(crate) struct Library {
    reader: Reader,
    origin: Url,
    books: HashMap<PathBuf, Option<Rc<Book>>>,
    neighbors: HashMap<PathBuf, Vec<PathBuf>>,
}

struct Hit {
    book: Rc<Book>,
    entry: Option<usize>,
    case_folded: bool,
    fragment: Option<String>,
}

enum Resolution {
    Found(Hit),
    External,
    Embedded,
    Removed(Removed),
    Mailto,
    Script,
    Broken(Failure),
}

struct CheckedLink {
    resolution: Resolution,
    cross_book: bool,
    book_found: bool,
    book_opened: bool,
}

impl CheckedLink {
    fn local(resolution: Resolution) -> Self {
        Self {
            resolution,
            cross_book: false,
            book_found: false,
            book_opened: false,
        }
    }
}

impl Library {
    pub(crate) fn new(reader: Reader) -> Self {
        Self {
            reader,
            // 与 WP1.3 的离线语料测试使用同一 origin。
            origin: Url::parse("http://chm.localhost/book/").expect("固定的语料 origin"),
            books: HashMap::new(),
            neighbors: HashMap::new(),
        }
    }

    fn book(&mut self, path: &Path) -> Option<Rc<Book>> {
        self.books
            .entry(path.to_owned())
            .or_insert_with(|| Book::open(path, self.reader).map(Rc::new))
            .clone()
    }

    fn neighbor(&mut self, source: &Path, file: &str) -> Option<PathBuf> {
        let name = file.rsplit('/').next()?;
        let directory = source.parent()?;
        let paths = self
            .neighbors
            .entry(directory.to_owned())
            .or_insert_with(|| {
                let mut paths: Vec<_> = std::fs::read_dir(directory)
                    .into_iter()
                    .flatten()
                    .filter_map(std::io::Result::ok)
                    .map(|entry| entry.path())
                    .filter(|path| is_chm(path) && path.is_file())
                    .collect();
                paths.sort();
                paths
            });
        let name_folded = name.to_lowercase();
        paths
            .iter()
            .find(|path| path.file_name().is_some_and(|candidate| candidate == name))
            .or_else(|| {
                paths.iter().find(|path| {
                    path.file_name()
                        .and_then(|candidate| candidate.to_str())
                        .is_some_and(|candidate| candidate.to_lowercase() == name_folded)
                })
            })
            .cloned()
    }

    fn resolve(
        &mut self,
        book: &Rc<Book>,
        from: &str,
        href: Option<&str>,
        usage: Usage,
        kind: ReferenceSource,
    ) -> CheckedLink {
        let target = href
            .ok_or(Removed::Local)
            .and_then(|href| policy::classify(book.path_encoding, &self.origin, from, href, usage));

        let local = match target {
            Ok(LinkTarget::Internal { path, fragment }) => match book.lookup(&path) {
                Some((index, case_folded))
                    if !policy::reserved(&book.chm.container().entries()[index].path) =>
                {
                    Resolution::Found(Hit {
                        book: Rc::clone(book),
                        entry: Some(index),
                        case_folded,
                        fragment,
                    })
                }
                Some(_) => Resolution::Removed(Removed::Local),
                None => Resolution::Broken(missing_path(&path)),
            },
            Ok(LinkTarget::OtherBook {
                file,
                raw_path,
                raw_fragment,
            }) => {
                return self.resolve_cross(book, &file, &raw_path, raw_fragment);
            }
            Ok(LinkTarget::External(href))
                if href
                    .get(..5)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("data:")) =>
            {
                Resolution::Embedded
            }
            Ok(LinkTarget::External(_)) => Resolution::External,
            Ok(LinkTarget::Mailto(_)) => Resolution::Mailto,
            Ok(LinkTarget::Script) if kind == ReferenceSource::Object => {
                // HHCtrl 调用 Links::url 时不提供 ContentService。
                Resolution::Removed(Removed::External)
            }
            Ok(LinkTarget::Script) => Resolution::Script,
            Ok(LinkTarget::Unsupported(_)) => Resolution::Removed(Removed::Local),
            Err(removed) => Resolution::Removed(removed),
        };
        CheckedLink::local(local)
    }

    fn resolve_cross(
        &mut self,
        source: &Book,
        file: &str,
        raw_path: &str,
        fragment: Option<String>,
    ) -> CheckedLink {
        let mut link = CheckedLink {
            resolution: Resolution::Broken(Failure::MissingCrossBook),
            cross_book: true,
            book_found: false,
            book_opened: false,
        };
        let Some(path) = self.neighbor(&source.path, file) else {
            return link;
        };
        link.book_found = true;
        let Some(book) = self.book(&path) else {
            link.resolution = Resolution::Broken(Failure::UnreadableCrossBook);
            return link;
        };
        link.book_opened = true;
        let Some(path) = resolve_other_book_path(raw_path, book.path_encoding) else {
            link.resolution = Resolution::Broken(Failure::InvalidPath);
            return link;
        };
        let fragment = fragment.map(|raw| decode_fragment(&raw, book.path_encoding));
        link.resolution = if path == "/" && fragment.is_none() {
            Resolution::Found(Hit {
                book,
                entry: None,
                case_folded: false,
                fragment: None,
            })
        } else if let Some((entry, case_folded)) = book.lookup(&path) {
            Resolution::Found(Hit {
                book,
                entry: Some(entry),
                case_folded,
                fragment,
            })
        } else {
            Resolution::Broken(Failure::MissingCrossPage)
        };
        link
    }

    pub(crate) fn measure(&mut self, input: &Input) -> BookReport {
        let mut report = BookReport::new(input.tier, input.id.clone());
        let Some(book) = self.book(&input.path) else {
            return report;
        };
        report.opened = true;
        let container = book.chm.container();
        report.system = match book.chm.system() {
            Ok(_) if container.entry("/#SYSTEM").is_some() => SystemStatus::Readable,
            Ok(_) => SystemStatus::Absent,
            Err(_) => SystemStatus::Invalid,
        };
        report.entries = container.entries().len();
        self.measure_sitemap(&book, book.chm.toc(), &mut report, ReferenceSource::Toc);
        self.measure_sitemap(&book, book.chm.index(), &mut report, ReferenceSource::Index);

        for (index, entry) in container.entries().iter().enumerate() {
            if !is_html(&entry.path) || entry.is_dir() {
                continue;
            }
            report.html_pages += 1;
            let Ok(bytes) = container.read(entry) else {
                report.html_errors += 1;
                report.failure(
                    ReferenceSource::Html,
                    &entry.path,
                    "",
                    Failure::UnreadableHtml,
                );
                continue;
            };
            let decoded = Decoded::new(&bytes, book.book_encoding);
            *report
                .encoding
                .distribution
                .entry(decoded.encoding.name())
                .or_default() += 1;
            if decoded.too_many_replacements() {
                report.encoding.replacement_pages += 1;
                report.failure(
                    ReferenceSource::Html,
                    &entry.path,
                    "",
                    Failure::ReplacementChars,
                );
            }
            let Ok(page) = html::parse(&decoded.text, true) else {
                report.html_errors += 1;
                report.failure(
                    ReferenceSource::Html,
                    &entry.path,
                    "",
                    Failure::UnreadableHtml,
                );
                continue;
            };
            report.encoding.gb2312_extension_pages +=
                usize::from(decoded.uses_gb2312_extensions(&page, &bytes));
            book.anchors.borrow_mut().insert(index, Some(page.anchors));
            report.removed.subtree += page.removed_subtree;
            report.removed.control_items_without_target += page.control_items_without_target;
            for reference in page.links {
                let kind = match reference.kind {
                    ReferenceKind::Attribute => ReferenceSource::Html,
                    ReferenceKind::ObjectParam => ReferenceSource::Object,
                };
                let href = reference.href.as_deref();
                let link = self.resolve(&book, &entry.path, href, reference.usage, kind);
                record(&mut report, link, kind, &entry.path, href.unwrap_or(""));
            }
        }
        report
    }

    fn measure_sitemap(
        &mut self,
        book: &Rc<Book>,
        parsed: chimera_chm::Result<&Sitemap>,
        report: &mut BookReport,
        kind: ReferenceSource,
    ) {
        let Ok(sitemap) = parsed else {
            report.sitemap_mut(kind).errors += 1;
            return;
        };
        let mut pending: Vec<_> = sitemap.items.iter().rev().collect();
        while let Some(item) = pending.pop() {
            pending.extend(item.children.iter().rev());
            let stats = report.sitemap_mut(kind);
            stats.items += 1;
            let Some(href) = item.local.as_deref().or(item.url.as_deref()) else {
                stats.without_target += 1;
                continue;
            };
            // 以实际采用的 .hhc/.hhk 为基准；二进制目录与 #TOPICS 回退的路径相对书根。
            let source = sitemap.source.as_deref().unwrap_or("/");
            let link = if href.trim().is_empty() {
                CheckedLink::local(Resolution::Broken(Failure::InvalidPath))
            } else {
                self.resolve(book, source, Some(href), Usage::Navigation, kind)
            };
            record(report, link, kind, source, href);
        }
    }

    pub(crate) fn check_expected(&mut self, input: &Input, expected: &Expected) -> Vec<String> {
        let Some(book) = self.book(&input.path) else {
            return vec!["样本无法打开".to_owned()];
        };
        let mut errors = Vec::new();
        let mut pages = HashMap::new();
        for link in &expected.links {
            let href = policy::decode_attribute(link.href.clone());
            let page = pages.entry(link.from.as_str()).or_insert_with(|| {
                let bytes = book.chm.container().read_path(&link.from).ok()?;
                html::parse(&Decoded::new(&bytes, book.book_encoding).text, true).ok()
            });
            let reference = page.as_ref().and_then(|page| {
                page.links.iter().find(|reference| {
                    href.is_some()
                        && reference.href == href
                        && reference.kind == ReferenceKind::Attribute
                })
            });
            let Some(reference) = reference else {
                errors.push(format!("{} 中缺少预期引用 {}", link.from, link.href));
                continue;
            };
            let checked = self.resolve(
                &book,
                &link.from,
                href.as_deref(),
                reference.usage,
                ReferenceSource::Html,
            );
            let matched = match checked.resolution {
                Resolution::Found(hit) => {
                    let book_name = hit.book.path.file_stem().and_then(|name| name.to_str());
                    let actual_book = checked.cross_book.then_some(book_name).flatten();
                    let actual_path = hit
                        .entry
                        .map(|index| hit.book.chm.container().entries()[index].path.as_str());
                    actual_book == link.to.book.as_deref()
                        && actual_path == Some(link.to.path.as_str())
                        && hit.fragment == link.to.fragment
                }
                _ => false,
            };
            if !matched {
                errors.push(format!(
                    "{} 中的引用 {} 未解析到预期目标",
                    link.from, link.href
                ));
            }
        }
        for anchor in &expected.anchors {
            let Some(index) = book.index.lookup(&anchor.path) else {
                errors.push(format!("锚点预期的目标页缺失 {}", anchor.path));
                continue;
            };
            if book.has_anchor(index, &anchor.fragment) != anchor.exists {
                errors.push(format!(
                    "锚点 {}#{} 的存在性与预期不符",
                    anchor.path, anchor.fragment
                ));
            }
        }
        errors
    }
}

fn record(
    report: &mut BookReport,
    link: CheckedLink,
    kind: ReferenceSource,
    from: &str,
    href: &str,
) {
    if matches!(kind, ReferenceSource::Toc | ReferenceSource::Index) {
        let sitemap = report.sitemap_mut(kind);
        match &link.resolution {
            Resolution::Found(hit) if hit.entry.is_some() => {
                sitemap.locals.record(true, hit.case_folded);
            }
            Resolution::External | Resolution::Mailto | Resolution::Removed(Removed::External) => {
                sitemap.external += 1;
            }
            outcome => {
                sitemap.locals.record(false, false);
                match outcome {
                    Resolution::Found(_) => {
                        report.failure(kind, from, href, Failure::MissingCrossPage);
                    }
                    Resolution::Broken(_) => {}
                    _ => report.failure(kind, from, href, Failure::UnsupportedScheme),
                }
            }
        }
    } else {
        if link.cross_book {
            report.cross_book.total += 1;
            report.cross_book.book_found += usize::from(link.book_found);
            report.cross_book.book_opened += usize::from(link.book_opened);
        }
        match &link.resolution {
            Resolution::External => report.external.http_https += 1,
            Resolution::Embedded => report.external.data += 1,
            Resolution::Mailto => report.external.mailto += 1,
            Resolution::Script => report.external.javascript += 1,
            Resolution::Removed(Removed::Local) => report.removed.local += 1,
            Resolution::Removed(Removed::External) => report.removed.external += 1,
            Resolution::Found(hit) => {
                report.links.record(true, hit.case_folded);
                if link.cross_book {
                    report.cross_book.page_found += usize::from(hit.entry.is_some());
                    report.cross_book.book_only += usize::from(hit.entry.is_none());
                }
            }
            Resolution::Broken(_) => report.links.record(false, false),
        }
    }
    record_anchor_or_failure(report, link.resolution, kind, from, href);
}

fn record_anchor_or_failure(
    report: &mut BookReport,
    resolution: Resolution,
    kind: ReferenceSource,
    from: &str,
    href: &str,
) {
    match resolution {
        Resolution::Found(hit) => {
            if let Some(fragment) = hit.fragment {
                let valid = hit
                    .entry
                    .is_some_and(|index| hit.book.has_anchor(index, &fragment));
                report.anchors.record(valid, false);
                if !valid {
                    report.failure(kind, from, href, Failure::MissingAnchor);
                }
            }
        }
        Resolution::Broken(failure) => {
            if failure != Failure::UnsupportedScheme
                && href
                    .trim()
                    .split_once('#')
                    .is_some_and(|(_, fragment)| !fragment.is_empty())
            {
                report.anchors.record(false, false);
            }
            report.failure(kind, from, href, failure);
        }
        _ => {}
    }
}

fn missing_path(path: &str) -> Failure {
    let basename = path
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if basename.starts_with("$$unsavedpage") && basename.ends_with(".htm") {
        Failure::UnsavedPlaceholder
    } else {
        Failure::MissingPath
    }
}

fn extension(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once('.'))
        .map_or("", |(_, extension)| extension)
}

fn is_html(path: &str) -> bool {
    ["htm", "html", "xhtml", "shtml"]
        .iter()
        .any(|ext| extension(path).eq_ignore_ascii_case(ext))
}
