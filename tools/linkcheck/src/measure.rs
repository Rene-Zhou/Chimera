use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use chimera_chm::ContainerRead;
use chimera_chm::encoding::{Encoding, encoding_for_lcid};
use chimera_testkit::{ChmlibReader, Expected};

use crate::baseline::{self, LinkTarget, PathIndex, System};
use crate::corpus::{Input, is_chm, name_is_chm};
use crate::html::{self, Decoded, ReferenceKind};
use crate::report::{BookReport, Failure, ReferenceSource, SystemStatus};

struct Book {
    path: PathBuf,
    container: Box<dyn ContainerRead>,
    index: PathIndex,
    path_encoding: &'static Encoding,
    book_encoding: &'static Encoding,
    system: System,
    anchors: RefCell<HashMap<usize, Option<HashSet<String>>>>,
}

fn open_container(path: &Path) -> chimera_chm::Result<Box<dyn ContainerRead>> {
    Ok(Box::new(ChmlibReader::open(path)?))
}

impl Book {
    fn open(path: &Path) -> Option<Self> {
        let container = open_container(path).ok()?;
        let system = baseline::read_system(container.as_ref());
        let header_lcid = container.header_lcid();
        let book_lcid = match system {
            System::Readable { lcid: Some(lcid) } => lcid,
            _ => header_lcid,
        };
        Some(Self {
            path: path.to_owned(),
            path_encoding: encoding_for_lcid(header_lcid),
            book_encoding: encoding_for_lcid(book_lcid),
            index: PathIndex::build(container.as_ref()),
            container,
            system,
            anchors: RefCell::default(),
        })
    }

    fn has_anchor(&self, index: usize, fragment: &str) -> bool {
        let mut cache = self.anchors.borrow_mut();
        let anchors = cache.entry(index).or_insert_with(|| {
            let entry = self.container.entries().get(index)?;
            if !is_html(&entry.path) {
                return None;
            }
            let bytes = self.container.read(entry).ok()?;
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

#[derive(Default)]
pub(crate) struct Library {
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
    fn book(&mut self, path: &Path) -> Option<Rc<Book>> {
        self.books
            .entry(path.to_owned())
            .or_insert_with(|| Book::open(path).map(Rc::new))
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
        href: &str,
        kind: ReferenceSource,
    ) -> CheckedLink {
        let book_ref;
        let target = if kind == ReferenceSource::Object && name_is_chm(href) {
            book_ref = format!("its:{href}");
            &book_ref
        } else {
            href
        };
        let local = match baseline::resolve_link(from, target, book.path_encoding) {
            LinkTarget::Internal { path, fragment } => match book.index.lookup(&path) {
                Some((index, case_folded)) => Resolution::Found(Hit {
                    book: Rc::clone(book),
                    entry: Some(index),
                    case_folded,
                    fragment,
                }),
                None => Resolution::Broken(missing_path(&path)),
            },
            LinkTarget::OtherBook {
                file,
                raw_path,
                fragment,
            } => {
                return self.resolve_cross(book, &file, &raw_path, fragment);
            }
            LinkTarget::External => Resolution::External,
            LinkTarget::Mailto => Resolution::Mailto,
            LinkTarget::Script => Resolution::Script,
            LinkTarget::Unsupported => Resolution::Broken(Failure::UnsupportedScheme),
            LinkTarget::InvalidPath => Resolution::Broken(Failure::InvalidPath),
        };
        CheckedLink::local(local)
    }

    fn resolve_cross(
        &mut self,
        source: &Book,
        file: &str,
        raw_path: &str,
        fragment: Option<Vec<u8>>,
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
        let Some(path) = baseline::decode_other_book_path(raw_path, book.path_encoding) else {
            link.resolution = Resolution::Broken(Failure::InvalidPath);
            return link;
        };
        let fragment =
            fragment.map(|bytes| baseline::decode_path_bytes(&bytes, book.path_encoding));
        link.resolution = if path == "/" && fragment.is_none() {
            Resolution::Found(Hit {
                book,
                entry: None,
                case_folded: false,
                fragment: None,
            })
        } else if let Some((entry, case_folded)) = book.index.lookup(&path) {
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
        report.system = match book.system {
            System::Readable { .. } => SystemStatus::Readable,
            System::Absent => SystemStatus::Absent,
            System::Invalid => SystemStatus::Invalid,
        };
        report.opened = !matches!(book.system, System::Invalid);
        report.entries = book.container.entries().len();
        for (index, entry) in book.container.entries().iter().enumerate() {
            if is_html(&entry.path) {
                report.html_pages += 1;
                let Ok(bytes) = book.container.read(entry) else {
                    report.html_errors += 1;
                    continue;
                };
                let decoded = Decoded::new(&bytes, book.book_encoding);
                *report
                    .encoding
                    .distribution
                    .entry(decoded.encoding.name())
                    .or_default() += 1;
                report.encoding.replacement_pages += usize::from(decoded.too_many_replacements());
                let Ok(page) = html::parse(&decoded.text, true) else {
                    report.html_errors += 1;
                    continue;
                };
                report.encoding.gb2312_extension_pages +=
                    usize::from(decoded.uses_gb2312_extensions(&page, &bytes));
                book.anchors.borrow_mut().insert(index, Some(page.anchors));
                for reference in page.links {
                    let kind = match reference.kind {
                        ReferenceKind::Attribute => ReferenceSource::Html,
                        ReferenceKind::ObjectParam => ReferenceSource::Object,
                    };
                    let link = self.resolve(&book, &entry.path, &reference.href, kind);
                    record(&mut report, link, kind, &entry.path, &reference.href);
                }
            } else if let Some(kind) = sitemap_kind(&entry.path) {
                let sitemap = match kind {
                    ReferenceSource::Toc => &mut report.toc,
                    _ => &mut report.index,
                };
                sitemap.files += 1;
                let locals = book.container.read(entry).ok().and_then(|bytes| {
                    baseline::locals(&Decoded::new(&bytes, book.book_encoding).text).ok()
                });
                let Some(locals) = locals else {
                    sitemap.errors += 1;
                    continue;
                };
                sitemap.empty_files += usize::from(locals.is_empty());
                for href in locals {
                    let link = if href.trim().is_empty() {
                        CheckedLink::local(Resolution::Broken(Failure::InvalidPath))
                    } else {
                        self.resolve(&book, &entry.path, &href, kind)
                    };
                    record(&mut report, link, kind, &entry.path, &href);
                }
            }
        }
        report
    }

    pub(crate) fn check_expected(&mut self, input: &Input, expected: &Expected) -> Vec<String> {
        let Some(book) = self.book(&input.path) else {
            return vec!["样本无法打开".to_owned()];
        };
        let mut errors = Vec::new();
        let mut pages = HashMap::new();
        for link in &expected.links {
            let href = html::unescape_attribute(link.href.clone());
            let page = pages.entry(link.from.as_str()).or_insert_with(|| {
                let bytes = book.container.read_path(&link.from).ok()?;
                html::parse(&Decoded::new(&bytes, book.book_encoding).text, true).ok()
            });
            let found = page.as_ref().is_some_and(|page| {
                page.links.iter().any(|reference| {
                    reference.href == href && reference.kind == ReferenceKind::Attribute
                })
            });
            if !found {
                errors.push(format!("{} 中缺少预期引用 {}", link.from, link.href));
                continue;
            }
            let checked = self.resolve(&book, &link.from, &href, ReferenceSource::Html);
            let matched = match checked.resolution {
                Resolution::Found(hit) => {
                    let book_name = hit.book.path.file_stem().and_then(|name| name.to_str());
                    let actual_book = checked.cross_book.then_some(book_name).flatten();
                    let actual_path = hit
                        .entry
                        .map(|index| hit.book.container.entries()[index].path.as_str());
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
            let Some((index, _)) = book.index.lookup(&anchor.path) else {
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
    let sitemap = match kind {
        ReferenceSource::Toc => Some(&mut report.toc),
        ReferenceSource::Index => Some(&mut report.index),
        _ => None,
    };
    if let Some(sitemap) = sitemap {
        match &link.resolution {
            Resolution::Found(hit) if hit.entry.is_some() => {
                sitemap.locals.record(true, hit.case_folded);
            }
            outcome => {
                sitemap.locals.record(false, false);
                match outcome {
                    Resolution::Found(_) => {
                        report.failure(kind, from, href, Failure::MissingCrossPage)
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
            Resolution::External => report.external.http_https_ftp += 1,
            Resolution::Mailto => report.external.mailto += 1,
            Resolution::Script => report.external.javascript += 1,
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

fn sitemap_kind(path: &str) -> Option<ReferenceSource> {
    let ext = extension(path);
    if ext.eq_ignore_ascii_case("hhc") {
        Some(ReferenceSource::Toc)
    } else if ext.eq_ignore_ascii_case("hhk") {
        Some(ReferenceSource::Index)
    } else {
        None
    }
}
