//! 书库选择、本地页读取与目录节点映射。

use std::collections::{BTreeSet, HashMap};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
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

mod snapshot;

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

pub(crate) fn index_paths(id: &BookId) -> anyhow::Result<(PathBuf, PathBuf)> {
    let dir = env_path("CHIMERA_CACHE_DIR")
        .or_else(|| platform_dir(true))
        .context("Cannot locate the app cache directory. Set CHIMERA_CACHE_DIR.")?;
    fs::create_dir_all(&dir).context("Cannot create the cache root")?;
    let root = dir
        .canonicalize()
        .context("Cannot resolve the cache root")?;
    let indexes = cache_subdirectory(&root, &root, "indexes")?;
    let directory = cache_subdirectory(&root, &indexes, id.as_str())?;
    Ok((root, directory))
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
    original: Arc<FileSource>,
    paths: PathIndex,
    path_encoding: &'static Encoding,
    document_encoding: &'static Encoding,
}

impl Book {
    pub(crate) fn open(selector: &str) -> Result<Self> {
        check_book_path(selector)?;
        let path = Path::new(selector);
        match path.metadata() {
            Ok(_) => Self::from_path(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let store = open_store()?;
                let books = store.books().context("Cannot list library books")?;
                if let Some(book) = select_saved(&books, selector)? {
                    Self::from_saved(book)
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
        Self::from_saved(book)
    }

    fn from_saved(book: &SavedBook) -> Result<Self> {
        let opened = Self::from_path(&book.path)?;
        if opened.id != book.id {
            return Err(Failure::MissingBook(
                "The registered file's BookId has changed".into(),
            ));
        }
        Ok(opened)
    }

    fn from_path(path: &Path) -> Result<Self> {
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
            // 同路径、同长度、同修改时间仍可能换书，只信任解析所用句柄的内容。
            let id = hash_source(source.as_ref())?;
            Self::from_chm(chm, id, file, source)
        };
        open().with_context(context).map_err(Failure::Book)
    }

    fn from_chm(
        chm: Chm,
        id: BookId,
        file: PathBuf,
        original: Arc<FileSource>,
    ) -> anyhow::Result<Self> {
        let document_encoding = chm.default_encoding()?;
        let path_encoding = encoding_for_lcid(chm.container().header_lcid());
        let paths = PathIndex::build(chm.container().as_ref());
        Ok(Self {
            chm,
            id,
            file,
            original,
            paths,
            path_encoding,
            document_encoding,
        })
    }

    // 打开书时解析的目录项、编码和解压缓存可能早于 BookId，全部从校验后的副本重建。
    pub(crate) fn into_index_snapshot(self, root: &Path) -> Result<(Self, Toc)> {
        drop((self.chm, self.paths));
        let snapshot = snapshot::Snapshot::capture(root, self.original.as_ref(), &self.id)
            .context("Cannot copy the index source")
            .map_err(Failure::Index)?;
        let chm = Chm::open(snapshot.clone()).map_err(|e| Failure::Index(e.into()))?;
        let book =
            Self::from_chm(chm, self.id, self.file, self.original).map_err(Failure::Index)?;
        let toc = Toc::load(&book)?;
        // 目录解析允许回退，不能让副本的读错误被当成缺失目录。
        snapshot.check_reads().map_err(Failure::Index)?;
        Ok((book, toc))
    }

    // 发布前继续拒绝持续改写、截短和追加。路径可能已被替换，只复核原句柄。
    pub(crate) fn verify_source(&self) -> anyhow::Result<()> {
        let id = hash_source(self.original.as_ref()).context("Cannot verify the index source")?;
        anyhow::ensure!(id == self.id, "The source changed while building the index");
        // FileSource 的长度固定在打开时。截短会让哈希读取失败，追加需单独确认原末尾。
        match self.original.read_at(self.original.len(), &mut [0]) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(()),
            Err(e) => Err(e).context("Cannot verify the index source length"),
            Ok(()) => anyhow::bail!("The source grew while building the index"),
        }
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

fn hash_source(source: &dyn RandomAccess) -> io::Result<BookId> {
    copy_and_hash(source, io::sink())
}

fn copy_and_hash(source: &dyn RandomAccess, mut output: impl Write) -> io::Result<BookId> {
    let mut sha256 = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let len = source.len();
    let mut offset = 0;
    while offset < len {
        let count = (len - offset).min(buffer.len() as u64) as usize;
        source.read_at(offset, &mut buffer[..count])?;
        output.write_all(&buffer[..count])?;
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
            // 相对链接以实际采用的目录文件为基准；二进制目录与 #TOPICS 回退的路径相对书根。
            let base = sitemap.source.as_deref().unwrap_or("/");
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
    fn snapshot_discards_parser_and_toc_from_before_identification() {
        let root = tempfile::tempdir().unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/chm-built/chmcmd/basic-utf8.chm");
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/chm-src/basic-utf8/expected.json"
        ))
        .unwrap();
        let original = Arc::new(FileSource::open(&source).unwrap());
        let id = hash_source(original.as_ref()).unwrap();
        // 模拟初次解析及其缓存取到了别的版本，计算 BookId 时已经恢复。
        let other = Chm::open(Arc::new(chimera_chm::BytesSource::new(
            include_bytes!("../../../fixtures/chm-built/chmcmd/anchors.chm").as_slice(),
        )))
        .unwrap();
        let stale = Book::from_chm(other, id, source, original).unwrap();
        assert!(Toc::load(&stale).unwrap().scope("Photo notes").is_ok());
        let (book, toc) = stale.into_index_snapshot(root.path()).unwrap();
        let path = expected["search"][0]["expect_paths"][0].as_str().unwrap();
        let page = book.page_text(book.entry(path).unwrap()).unwrap();
        assert!(
            page.text
                .contains(expected["search"][0]["q"].as_str().unwrap())
        );
        let node = toc.scope("/Signal Station/Beacon").unwrap();
        assert!(toc.ancestors(path).contains(&node));
        assert!(toc.scope("Photo notes").is_err());
        assert!(book.entry("/chapter.htm").is_none());
        drop(book);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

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
