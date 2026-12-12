//! 书库选择、本地页读取与目录节点映射。

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs};

use anyhow::{Context, anyhow};
use chimera_chm::encoding::{Encoding, decode, detect_page_encoding, encoding_for_lcid};
use chimera_chm::sitemap::SitemapItem;
use chimera_chm::{Chm, Entry, FileSource, RandomAccess};
use chimera_content::path::{LinkTarget, PathIndex, resolve_link};
use chimera_content::text::{PageText, extract_text};
use chimera_index::TocNodeId;
use chimera_locator::BookId;
use chimera_store::{Book as SavedBook, Store};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::commands::{Failure, MAX_ARG_CHARS, Result, check_length};

const APP_ID: &str = "io.github.rene.chimera";
const MAX_HTML_BYTES: u64 = 16 * 1024 * 1024;

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn platform_dir(cache: bool) -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        env_path(if cache { "LOCALAPPDATA" } else { "APPDATA" })
    } else if cfg!(target_os = "macos") {
        env::home_dir().map(|home| {
            home.join(if cache {
                "Library/Caches"
            } else {
                "Library/Application Support"
            })
        })
    } else {
        let xdg = if cache {
            "XDG_CACHE_HOME"
        } else {
            "XDG_DATA_HOME"
        };
        env_path(xdg).filter(|path| path.is_absolute()).or_else(|| {
            let default = if cache { ".cache" } else { ".local/share" };
            env::home_dir().map(|home| home.join(default))
        })
    }
    .map(|base| base.join(APP_ID))
}

pub(crate) fn open_store() -> anyhow::Result<Store> {
    let dir = env_path("CHIMERA_STATE_DIR")
        .or_else(|| platform_dir(false))
        .context("Cannot locate the app data directory. Set CHIMERA_STATE_DIR.")?;
    Store::open_read_only(&dir.join("store.sqlite")).context("Cannot read the library")
}

pub(crate) fn index_path(id: &BookId) -> anyhow::Result<PathBuf> {
    let dir = env_path("CHIMERA_CACHE_DIR")
        .or_else(|| platform_dir(true))
        .context("Cannot locate the app cache directory. Set CHIMERA_CACHE_DIR.")?;
    fs::create_dir_all(&dir).context("Cannot create the cache root")?;
    let root = dir
        .canonicalize()
        .context("Cannot resolve the cache root")?;
    let indexes = cache_subdirectory(&root, &root, "indexes")?;
    cache_subdirectory(&root, &indexes, id.as_str())
}

fn cache_subdirectory(root: &Path, parent: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let path = parent.join(name);
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if let Err(error) = fs::create_dir(&path)
                && error.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(error)
                    .with_context(|| format!("Cannot create cache directory {}", path.display()));
            }
            path.symlink_metadata()?
        }
        Err(error) => {
            return Err(error).with_context(|| format!("Cannot inspect {}", path.display()));
        }
    };
    anyhow::ensure!(
        !metadata.file_type().is_symlink() && !is_reparse_point(&metadata),
        "Cache directory must not be a symbolic link or reparse point: {}",
        path.display()
    );
    anyhow::ensure!(
        metadata.is_dir(),
        "Cache path is not a directory: {}",
        path.display()
    );
    let canonical = path.canonicalize()?;
    anyhow::ensure!(
        canonical.starts_with(root),
        "Cache directory escapes the cache root: {}",
        path.display()
    );
    Ok(canonical)
}

#[cfg(windows)]
fn is_reparse_point(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_: &fs::Metadata) -> bool {
    false
}

// 在调用文件系统之前识别 Windows 命名空间，测试不依赖宿主平台。
fn is_windows_network_or_device_path(path: &str) -> bool {
    fn separator(byte: u8) -> bool {
        matches!(byte, b'/' | b'\\')
    }
    let bytes = path.as_bytes();
    // Windows canonicalize 会给本地盘符路径加上扩展前缀。这是唯一允许的双分隔符形式。
    if matches!(bytes, [b'\\', b'\\', b'?', b'\\', drive, b':', b'\\', ..] if drive.is_ascii_alphabetic())
    {
        return false;
    }
    matches!(bytes, [a, b, ..] if separator(*a) && separator(*b))
        || matches!(bytes, [a, b'?', b'?', b, ..] if separator(*a) && separator(*b))
}

fn has_dos_device_name(path: &str) -> bool {
    let path = match path.as_bytes() {
        [drive, b':', ..] if drive.is_ascii_alphabetic() => &path[2..],
        _ => path,
    };
    path.split(['/', '\\']).any(|component| {
        let name = component
            .split(['.', ':'])
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ');
        ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
            .iter()
            .any(|device| name.eq_ignore_ascii_case(device))
            || name.get(..3).is_some_and(|prefix| {
                (prefix.eq_ignore_ascii_case("COM") || prefix.eq_ignore_ascii_case("LPT"))
                    && matches!(
                        &name[3..],
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
            })
    })
}

fn check_book_path(path: &str) -> Result<()> {
    check_length("book", path, MAX_ARG_CHARS)?;
    if is_windows_network_or_device_path(path) || (cfg!(windows) && has_dos_device_name(path)) {
        return Err(Failure::Usage(
            "The book must be local. Windows network or device paths are unsupported.".into(),
        ));
    }
    Ok(())
}

pub(crate) struct Book {
    pub(crate) chm: Chm,
    pub(crate) id: BookId,
    pub(crate) file: PathBuf,
    paths: PathIndex,
    path_encoding: &'static Encoding,
    document_encoding: &'static Encoding,
}

impl Book {
    pub(crate) fn open(selector: &str) -> Result<Self> {
        check_book_path(selector)?;
        let path = Path::new(selector);
        match path.metadata() {
            Ok(_) => Self::from_path(path, open_store().ok().as_ref()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let store = open_store()?;
                let books = store.books().context("Cannot list library books")?;
                if let Some(book) = select_saved(&books, selector)? {
                    Self::from_saved(book, &store)
                } else if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("chm"))
                    || selector.contains(['/', '\\'])
                {
                    Err(Failure::Book(
                        anyhow!(error).context(format!("Cannot open {selector}")),
                    ))
                } else {
                    Err(Failure::MissingBook(format!(
                        "No library book matches {selector:?}"
                    )))
                }
            }
            Err(error) => Err(Failure::Book(
                anyhow!(error).context(format!("Cannot open {selector}")),
            )),
        }
    }

    pub(crate) fn open_registered(id: &BookId) -> Result<Self> {
        let store = open_store()?;
        let books = store.books().context("Cannot list library books")?;
        let book = books
            .iter()
            .find(|book| &book.id == id)
            .ok_or_else(|| Failure::MissingBook(format!("No library book has BookId {id}")))?;
        Self::from_saved(book, &store)
    }

    fn from_saved(book: &SavedBook, store: &Store) -> Result<Self> {
        let opened = Self::from_path(&book.path, Some(store))?;
        if opened.id != book.id {
            return Err(Failure::MissingBook(
                "The registered file's BookId has changed".into(),
            ));
        }
        Ok(opened)
    }

    fn from_path(path: &Path, store: Option<&Store>) -> Result<Self> {
        check_book_path(&path.to_string_lossy())?;
        let context = || format!("Cannot open {}", path.display());
        let file = path
            .canonicalize()
            .with_context(context)
            .map_err(Failure::Book)?;
        check_book_path(&file.to_string_lossy())?;
        let open = || -> anyhow::Result<Self> {
            let metadata = file.metadata()?;
            anyhow::ensure!(metadata.is_file(), "The book path must be a regular file");
            let source = Arc::new(FileSource::open(&file)?);
            let chm = Chm::open(source.clone())?;
            let document_encoding = chm.default_encoding()?;
            let path_encoding = encoding_for_lcid(chm.container().header_lcid());
            let cached = cached_id(store, &file, &metadata).or_else(|| {
                (file != path)
                    .then(|| cached_id(store, path, &metadata))
                    .flatten()
            });
            let id = cached.map_or_else(|| hash_source(source.as_ref()), Ok)?;
            let paths = PathIndex::build(chm.container().as_ref());
            Ok(Self {
                chm,
                id,
                file,
                paths,
                path_encoding,
                document_encoding,
            })
        };
        open().with_context(context).map_err(Failure::Book)
    }

    pub(crate) fn entry(&self, path: &str) -> Option<&Entry> {
        let index = self.paths.lookup(path)?;
        self.chm.container().entries().get(index)
    }

    pub(crate) fn link(&self, base: &str, href: &str) -> LinkTarget {
        resolve_link(base, href, self.path_encoding)
    }

    pub(crate) fn local(&self, base: &str, href: &str) -> Option<(&Entry, Option<String>)> {
        let LinkTarget::Internal { path, fragment } = self.link(base, href) else {
            return None;
        };
        Some((self.entry(&path)?, fragment))
    }

    pub(crate) fn link_base(&self, href: &str) -> Result<&str> {
        if href.trim_start().starts_with('#') {
            Ok(self
                .chm
                .system()
                .map_err(|e| Failure::Book(e.into()))?
                .default_topic
                .as_deref()
                .unwrap_or("/"))
        } else {
            Ok("/")
        }
    }

    pub(crate) fn target(&self, href: &str) -> Result<(&Entry, Option<String>)> {
        self.local(self.link_base(href)?, href)
            .ok_or_else(|| Failure::Missing(format!("No page matches {href:?}")))
    }

    pub(crate) fn page_text(&self, entry: &Entry) -> anyhow::Result<PageText> {
        anyhow::ensure!(is_page(entry), "The target is not an HTML page");
        let bytes = self
            .chm
            .container()
            .read_range(entry, 0..entry.length.min(MAX_HTML_BYTES))?;
        let encoding = detect_page_encoding(&bytes, self.document_encoding);
        Ok(extract_text(&decode(&bytes, encoding)))
    }
}

pub(crate) fn is_page(entry: &Entry) -> bool {
    !entry.is_system()
        && !entry.is_dir()
        && entry.path.rsplit_once('.').is_some_and(|(_, ext)| {
            ["htm", "html", "xhtml"]
                .iter()
                .any(|html| ext.eq_ignore_ascii_case(html))
        })
}

fn select_saved<'a>(books: &'a [SavedBook], selector: &str) -> Result<Option<&'a SavedBook>> {
    if let Ok(id) = selector.parse::<BookId>()
        && let Some(book) = books.iter().find(|book| book.id == id)
    {
        return Ok(Some(book));
    }
    let mut titles = books.iter().filter(|book| book.title == selector);
    let matched = titles.next();
    if titles.next().is_some() {
        return Err(Failure::Usage(
            "Several library books have that title. Use a BookId.".into(),
        ));
    }
    Ok(matched)
}

fn cached_id(store: Option<&Store>, path: &Path, metadata: &std::fs::Metadata) -> Option<BookId> {
    let mtime = unix_seconds(metadata.modified().ok()?);
    store?
        .cached_book_id(path, metadata.len(), mtime)
        .ok()
        .flatten()
}

fn unix_seconds(time: SystemTime) -> i64 {
    let seconds = match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i128::from(duration.as_secs()),
        Err(error) => {
            let duration = error.duration();
            -i128::from(duration.as_secs()) - i128::from(duration.subsec_nanos() != 0)
        }
    };
    seconds.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

fn hash_source(source: &dyn RandomAccess) -> io::Result<BookId> {
    let mut sha256 = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut offset = 0;
    while offset < source.len() {
        let count = (source.len() - offset).min(buffer.len() as u64) as usize;
        source.read_at(offset, &mut buffer[..count])?;
        sha256.update(&buffer[..count]);
        offset += count as u64;
    }
    Ok(BookId::from_digest(sha256.finalize().into()))
}

#[derive(Serialize)]
pub(crate) struct TocNode {
    pub(crate) id: TocNodeId,
    parent_id: Option<TocNodeId>,
    pub(crate) title: String,
    pub(crate) path: Option<String>,
    pub(crate) fragment: Option<String>,
    href: Option<String>,
    #[serde(skip)]
    pub(crate) depth: usize,
}

#[derive(Default)]
pub(crate) struct Toc {
    pub(crate) nodes: Vec<TocNode>,
    pages: HashMap<String, PageSections>,
}

#[derive(Default)]
struct PageSections {
    nodes: Vec<TocNodeId>,
    ancestors: BTreeSet<TocNodeId>,
}

impl Toc {
    pub(crate) fn load(book: &Book) -> Result<Self> {
        let read = || -> anyhow::Result<Self> {
            let mut toc = Self::default();
            let sitemap = book.chm.toc()?;
            // Sitemap 当前不带来源路径，优先尝试 #SYSTEM 指定的目录文件。
            let configured = book
                .chm
                .system()?
                .toc_file
                .as_deref()
                .and_then(|path| book.local("/", path).map(|(entry, _)| entry.path.as_str()))
                .or_else(|| {
                    book.chm
                        .container()
                        .entries()
                        .iter()
                        .map(|entry| entry.path.as_str())
                        .find(|path| {
                            path.rsplit_once('.')
                                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("hhc"))
                        })
                });
            let base = configured.unwrap_or("/");
            toc.collect(book, base, &sitemap.items, &mut Vec::new())?;
            Ok(toc)
        };
        read()
            .context("Cannot load the table of contents")
            .map_err(Failure::Book)
    }

    fn collect(
        &mut self,
        book: &Book,
        base: &str,
        items: &[SitemapItem],
        trail: &mut Vec<TocNodeId>,
    ) -> anyhow::Result<()> {
        for item in items {
            let id = TocNodeId::try_from(self.nodes.len())?;
            let parent_id = trail.last().copied();
            let href = item.local.as_ref().or(item.url.as_ref());
            let local =
                href.and_then(|href| book.local(base, href).or_else(|| book.local("/", href)));
            let depth = trail.len();
            trail.push(id);
            let (path, fragment) = match local {
                Some((entry, fragment)) => {
                    let section = self.pages.entry(entry.path.clone()).or_default();
                    section.nodes.push(id);
                    section.ancestors.extend(trail.iter().copied());
                    (Some(entry.path.clone()), fragment)
                }
                None => (None, None),
            };
            self.nodes.push(TocNode {
                id,
                parent_id,
                title: item.name.clone(),
                path,
                fragment,
                href: href.cloned(),
                depth,
            });
            self.collect(book, base, &item.children, trail)?;
            trail.pop();
        }
        Ok(())
    }

    pub(crate) fn ancestors(&self, path: &str) -> Vec<TocNodeId> {
        self.pages
            .get(path)
            .map_or_else(Vec::new, |page| page.ancestors.iter().copied().collect())
    }

    pub(crate) fn section_path(&self, path: &str, fragment: Option<&str>) -> Vec<String> {
        let Some(page) = self.pages.get(path) else {
            return Vec::new();
        };
        let mut nodes = page
            .nodes
            .iter()
            .copied()
            .map(|id| &self.nodes[id as usize]);
        let best = nodes
            .clone()
            .find(|node| node.fragment.as_deref() == fragment)
            .or_else(|| nodes.next());
        best.map_or_else(Vec::new, |node| {
            self.breadcrumb(node.id)
                .into_iter()
                .map(str::to_owned)
                .collect()
        })
    }

    fn breadcrumb(&self, id: TocNodeId) -> Vec<&str> {
        let mut titles = Vec::new();
        let mut current = Some(id);
        while let Some(id) = current {
            let node = &self.nodes[id as usize];
            titles.push(node.title.as_str());
            current = node.parent_id;
        }
        titles.reverse();
        titles
    }

    pub(crate) fn scope(&self, scope: &str) -> Result<TocNodeId> {
        if let Ok(id) = scope.parse::<TocNodeId>() {
            return self
                .nodes
                .get(id as usize)
                .map(|node| node.id)
                .ok_or_else(|| Failure::Missing(format!("No TOC node has ID {id}")));
        }
        let mut candidates = self.nodes.iter().filter(|node| {
            if let Some(path) = scope.strip_prefix('/') {
                self.breadcrumb(node.id).join("/") == path
            } else {
                node.title == scope
            }
        });
        let id = candidates.next().map(|node| node.id);
        if candidates.next().is_some() {
            return Err(Failure::Usage(
                "Several TOC nodes match. Use a node ID from toc.".into(),
            ));
        }
        id.ok_or_else(|| Failure::Missing(format!("No TOC node matches {scope:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_path_namespaces_are_classified_without_io() {
        for path in [
            r"\\server\share\book.chm",
            r"//server/share/book.chm",
            r"\/server/share/book.chm",
            r"\\?\uNc\server\share\book.chm",
            r"\\.\PhysicalDrive0",
            r"\\.\pipe\name",
            r"\\?\GLOBALROOT\Device\name",
            r"\??\C:\books\book.chm",
            r"\\?\C:book.chm",
        ] {
            assert!(is_windows_network_or_device_path(path), "{path}");
        }
        for path in [
            "My Book",
            "/local/book.chm",
            r"books\book.chm",
            r"C:\books\book.chm",
            r"\\?\C:\books\book.chm",
        ] {
            assert!(!is_windows_network_or_device_path(path), "{path}");
        }
    }

    #[test]
    fn windows_reserved_device_names_are_classified_without_io() {
        for path in [
            r"C:\books\NUL.chm",
            "COM¹.chm",
            "LPT9",
            "C:ConOut$",
            "aux .chm",
        ] {
            assert!(has_dos_device_name(path), "{path}");
        }
        for path in ["books.chm", "NUL-guide.chm", "COM12.chm", "COMP.chm"] {
            assert!(!has_dos_device_name(path), "{path}");
        }
    }
}
