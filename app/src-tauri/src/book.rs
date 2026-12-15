//! 本地书籍、目录与内容 URL。序列化字段沿用 CLI 的 info/toc 结构。

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use chimera_chm::encoding::{Encoding, encoding_for_lcid};
use chimera_chm::sitemap::SitemapItem;
use chimera_chm::{Chm, Entry, FileSource, RandomAccess};
use chimera_content::path::{
    LinkTarget, PathIndex, decode_fragment, resolve_link, resolve_other_book_path,
};
use chimera_index::TocNodeId;
use chimera_locator::{BookId, Locator};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Serialize;

use crate::{ApiError, ApiResult, MAX_LINK, SCHEMA_VERSION};

/// 联调包唯一接受的 A 层输入，两个平台用相同的入库字节。
#[cfg(chimera_reading_flow)]
pub(crate) const SAMPLE: &[u8] =
    include_bytes!("../../../fixtures/chm-built/chmcmd/basic-utf8.chm");

const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'~')
    .remove(b'.');
const URL_PATH: &AsciiSet = &COMPONENT.remove(b'/');
const MAX_ALINK_CANDIDATES: usize = 1024;

#[cfg(test)]
mod tests;

pub(crate) struct Book {
    pub id: BookId,
    pub chm: Chm,
    pub file: PathBuf,
    pub document_encoding: &'static Encoding,
    pub path_encoding: &'static Encoding,
    pub title: String,
    metadata: Metadata,
    source: Arc<dyn RandomAccess>,
    paths: PathIndex,
    toc: OnceLock<Toc>,
}

#[derive(Clone, Serialize)]
pub(crate) struct BookInfo {
    pub schema_version: u32,
    pub book: BookId,
    pub file: PathBuf,
    pub title: String,
    pub default_topic: Option<String>,
    pub lcid: Option<u32>,
    pub encoding: &'static str,
    pub entry_count: usize,
    pub keyword_count: usize,
}

#[derive(Clone, Serialize)]
pub(crate) struct Node {
    pub id: TocNodeId,
    pub image_number: Option<u32>,
    pub parent_id: Option<TocNodeId>,
    pub title: String,
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    pub fragment: Option<String>,
    pub href: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct AlinkPage {
    pub title: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    pub fragment: Option<String>,
}

/// 已按书内条目解析的地址。查询串保留 URL 转义，锚点是解码后的文本。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Page {
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

impl Page {
    pub fn url(&self, base: &str) -> ApiResult<String> {
        page_url_with_query(
            base,
            &self.path,
            self.query.as_deref(),
            self.fragment.as_deref(),
        )
    }

    fn topic(self) -> String {
        let mut topic = self.path;
        if let Some(query) = self.query {
            topic.push('?');
            topic.push_str(&query);
        }
        if let Some(fragment) = self.fragment {
            topic.push('#');
            topic.push_str(&fragment);
        }
        topic
    }
}

#[derive(Default)]
pub(crate) struct Toc {
    pub nodes: Vec<Node>,
    by_path: HashMap<String, PageSections>,
}

#[derive(Default)]
struct PageSections {
    first: Option<TocNodeId>,
    ancestors: BTreeSet<TocNodeId>,
}

impl Book {
    #[cfg(target_os = "android")]
    pub fn open(file: &Path) -> ApiResult<Self> {
        crate::android_files::host()?.open(file)
    }

    #[cfg(not(target_os = "android"))]
    pub fn open(file: &Path) -> ApiResult<Self> {
        let file = local_file(file)?;
        let metadata = file.metadata()?;
        let source = Arc::new(FileSource::open(&file)?);
        Self::from_source(file, metadata, source)
    }

    pub(crate) fn from_source(
        file: PathBuf,
        metadata: Metadata,
        source: Arc<dyn RandomAccess>,
    ) -> ApiResult<Self> {
        // 专用联调包只接受经文件选择器交付的公开样本。逐字节匹配后仅用
        // 这份不可变快照，防止提供方在核对后替换文件内容。
        #[cfg(chimera_reading_flow)]
        let verified: Arc<dyn RandomAccess> = {
            if source.len() != SAMPLE.len() as u64 {
                return Err(ApiError::Forbidden);
            }
            let mut data = vec![0; SAMPLE.len()];
            source.read_at(0, &mut data)?;
            if data != SAMPLE {
                return Err(ApiError::Forbidden);
            }
            Arc::new(chimera_chm::BytesSource::new(data))
        };
        #[cfg(not(chimera_reading_flow))]
        let verified = source.clone();
        // source 继续持有原文件和 SAF 读取租约，登记提交与变更复核仍针对原来源。
        let chm = Chm::open(verified.clone())?;
        let id = hash_source(verified.as_ref())?;
        let title = chm
            .system()?
            .title
            .as_deref()
            .filter(|title| !title.is_empty())
            .or_else(|| file.file_name().and_then(|name| name.to_str()))
            .unwrap_or("Untitled")
            .to_owned();
        let document_encoding = chm.default_encoding()?;
        let path_encoding = encoding_for_lcid(chm.container().header_lcid());
        let paths = PathIndex::build(chm.container().as_ref());
        Ok(Self {
            id,
            chm,
            file,
            document_encoding,
            path_encoding,
            title,
            metadata,
            source,
            paths,
            toc: OnceLock::new(),
        })
    }

    // 文件被原地改写时，之前打开的句柄也会读到新内容。原子改名则不影响旧句柄。
    pub fn source_unchanged(&self) -> bool {
        hash_source(self.source.as_ref()).is_ok_and(|id| id == self.id)
    }

    pub fn info(&self) -> ApiResult<BookInfo> {
        let system = self.chm.system()?;
        let default_topic = system.default_topic.as_deref().map(|raw| {
            self.local("/", raw)
                .map_or_else(|| raw.to_owned(), Page::topic)
        });
        Ok(BookInfo {
            schema_version: SCHEMA_VERSION,
            book: self.id.clone(),
            file: self.file.clone(),
            title: self.title.clone(),
            default_topic,
            lcid: system.lcid,
            encoding: self.document_encoding.name(),
            entry_count: self.chm.container().entries().len(),
            keyword_count: self.chm.index()?.items.len(),
        })
    }

    pub fn saved(&self, opened: bool) -> ApiResult<chimera_store::Book> {
        let now = seconds(SystemTime::now());
        Ok(chimera_store::Book {
            id: self.id.clone(),
            path: self.file.clone(),
            title: self.title.clone(),
            size: self.metadata.len(),
            mtime: seconds(self.metadata.modified()?),
            added_at: now,
            last_opened_at: opened.then_some(now),
        })
    }

    pub fn entry(&self, path: &str) -> Option<&Entry> {
        let entry = self
            .chm
            .container()
            .entries()
            .get(self.paths.lookup(path)?)?;
        (!entry.is_dir() && !entry.is_system()).then_some(entry)
    }

    fn local(&self, base: &str, href: &str) -> Option<Page> {
        let LinkTarget::Internal { path, fragment } = resolve_link(base, href, self.path_encoding)
        else {
            return None;
        };
        let entry = self.entry(&path)?;
        // resolve_link 只解析条目和锚点。与正文链接相同，只截取 # 之前的第一个 ?，
        // 不解码、重排或重复转义查询参数。保留空查询，转义元数据中未编码的字符。
        const QUERY: &AsciiSet = &percent_encoding::CONTROLS
            .add(b' ')
            .add(b'"')
            .add(b'<')
            .add(b'>');
        let query = href
            .trim()
            .split('#')
            .next()?
            .split_once('?')
            .map(|(_, raw)| utf8_percent_encode(raw, QUERY).to_string());
        Some(Page {
            path: entry.path.clone(),
            query,
            fragment,
        })
    }

    pub fn default_page(&self) -> ApiResult<Page> {
        self.chm
            .system()?
            .default_topic
            .as_deref()
            .and_then(|href| self.local("/", href))
            .filter(|page| html_path(&page.path))
            .or_else(|| {
                self.chm
                    .container()
                    .entries()
                    .iter()
                    .find(|entry| is_page(entry))
                    .map(|entry| Page {
                        path: entry.path.clone(),
                        query: None,
                        fragment: None,
                    })
            })
            .ok_or(ApiError::NotFound)
    }

    pub fn alink_pages(
        &self,
        keywords: &[&str],
        limit: usize,
    ) -> ApiResult<Option<Vec<AlinkPage>>> {
        let Some(topics) = self.chm.alink_topics(keywords, MAX_ALINK_CANDIDATES)? else {
            return Ok(None);
        };
        let mut seen = BTreeSet::new();
        let pages = topics
            .into_iter()
            .filter_map(|topic| {
                let page = self.local("/", &topic.local)?;
                if !html_path(&page.path)
                    || page.url("").is_err()
                    || !seen.insert((page.path.clone(), page.query.clone(), page.fragment.clone()))
                {
                    return None;
                }
                Some(AlinkPage {
                    title: topic.title.unwrap_or_else(|| page.path.clone()),
                    path: page.path,
                    query: page.query,
                    fragment: page.fragment,
                })
            })
            .take(limit)
            .collect();
        Ok(Some(pages))
    }

    pub fn locator_page(&self, locator: &Locator) -> ApiResult<Page> {
        validate_locator(locator)?;
        if locator.book != self.id {
            return Err(ApiError::NotFound);
        }
        let path = entry_path(&locator.path);
        let entry = self
            .entry(&path)
            .or_else(|| self.entry(&locator.path))
            .ok_or(ApiError::NotFound)?;
        Ok(Page {
            path: entry.path.clone(),
            query: None,
            fragment: locator.fragment.clone(),
        })
    }

    pub fn cross_book_page(&self, raw_path: &str, raw_fragment: Option<&str>) -> ApiResult<Page> {
        if raw_path.trim().is_empty() || raw_path == "/" {
            let mut page = self.default_page()?;
            if let Some(raw) = raw_fragment {
                page.fragment = Some(decode_fragment(raw, self.path_encoding));
            }
            return Ok(page);
        }
        let path =
            resolve_other_book_path(raw_path, self.path_encoding).ok_or(ApiError::InvalidInput)?;
        let entry = self.entry(&path).ok_or(ApiError::NotFound)?;
        let fragment = raw_fragment.map(|value| decode_fragment(value, self.path_encoding));
        Ok(Page {
            path: entry.path.clone(),
            query: None,
            fragment,
        })
    }

    pub fn toc(&self) -> ApiResult<&Toc> {
        let sitemap = self.chm.toc()?;
        Ok(self.toc.get_or_init(|| self.sitemap(sitemap)))
    }

    pub fn keyword_index(&self) -> ApiResult<Toc> {
        Ok(self.sitemap(self.chm.index()?))
    }

    fn sitemap(&self, sitemap: &chimera_chm::sitemap::Sitemap) -> Toc {
        let mut toc = Toc::default();
        let base = sitemap.source.as_deref().unwrap_or("/");
        toc.collect(self, base, &sitemap.items, &mut Vec::new());
        toc
    }
}

impl Toc {
    fn collect(
        &mut self,
        book: &Book,
        base: &str,
        items: &[SitemapItem],
        trail: &mut Vec<TocNodeId>,
    ) {
        for item in items {
            let id = self.nodes.len() as TocNodeId;
            let parent_id = trail.last().copied();
            // 目录分组常带空 Local。将它当成相对链接会误打开 .hhc 文件本身。
            let href = item
                .local
                .iter()
                .chain(&item.url)
                .find(|href| !href.trim().is_empty());
            let local =
                href.and_then(|href| book.local(base, href).or_else(|| book.local("/", href)));
            trail.push(id);
            let (path, query, fragment) = match local {
                Some(page) => {
                    let sections = self.by_path.entry(page.path.clone()).or_default();
                    sections.first.get_or_insert(id);
                    sections.ancestors.extend(trail.iter().copied());
                    (Some(page.path), page.query, page.fragment)
                }
                None => (None, None, None),
            };
            self.nodes.push(Node {
                id,
                image_number: item.image_number,
                parent_id,
                title: item.name.clone(),
                path,
                query,
                fragment,
                href: href.cloned(),
            });
            self.collect(book, base, &item.children, trail);
            trail.pop();
        }
    }

    pub fn sections(&self, path: &str) -> (Vec<TocNodeId>, Vec<String>) {
        let Some(sections) = self.by_path.get(path) else {
            return (Vec::new(), Vec::new());
        };
        let mut current = sections.first;
        let mut titles = Vec::new();
        while let Some(id) = current {
            let node = &self.nodes[id as usize];
            titles.push(node.title.clone());
            current = node.parent_id;
        }
        titles.reverse();
        (sections.ancestors.iter().copied().collect(), titles)
    }
}

pub(crate) fn page_url(base: &str, path: &str, fragment: Option<&str>) -> ApiResult<String> {
    page_url_with_query(base, path, None, fragment)
}

pub(crate) fn page_url_with_query(
    base: &str,
    path: &str,
    query: Option<&str>,
    fragment: Option<&str>,
) -> ApiResult<String> {
    if !page_length_fits(path, fragment)
        || !path.starts_with('/')
        || path
            .strip_prefix('/')
            .and_then(|path| path.split('/').next())
            .is_some_and(|first| first.eq_ignore_ascii_case("_chimera"))
    {
        return Err(ApiError::InvalidInput);
    }
    let encoded_path = utf8_percent_encode(path.trim_start_matches('/'), URL_PATH);
    let mut url = format!("{base}{encoded_path}");
    if let Some(query) = query {
        url.push('?');
        url.push_str(query);
    }
    if let Some(fragment) = fragment {
        url.push('#');
        url.extend(utf8_percent_encode(fragment, COMPONENT));
    }
    if url.len().saturating_sub(base.len()) > MAX_LINK {
        return Err(ApiError::InvalidInput);
    }
    Ok(url)
}

fn page_length_fits(path: &str, fragment: Option<&str>) -> bool {
    path.len() <= MAX_LINK && fragment.is_none_or(|fragment| fragment.chars().count() <= 1024)
}

// Locator 禁止字面 #。同时转义与该表示冲突的 %23 / %25，避免两个条目共用位置。
pub(crate) fn locator_path(path: &str) -> Cow<'_, str> {
    if !path.contains(['#', '%']) {
        return Cow::Borrowed(path);
    }
    Cow::Owned(
        path.replace("%25", "%2525")
            .replace("%23", "%2523")
            .replace('#', "%23"),
    )
}

pub(crate) fn entry_path(locator_path: &str) -> Cow<'_, str> {
    if !locator_path.contains('%') {
        return Cow::Borrowed(locator_path);
    }
    Cow::Owned(locator_path.replace("%23", "#").replace("%25", "%"))
}

pub(crate) fn validate_locator(locator: &Locator) -> ApiResult<()> {
    let fragment = locator.fragment.as_deref();
    let path = entry_path(&locator.path);
    if !page_length_fits(&path, fragment)
        || locator
            .css
            .as_ref()
            .is_some_and(|css| css.chars().count() > 1024)
        || locator.quote.as_ref().is_some_and(|quote| {
            quote.exact.chars().count() > 2000
                || quote.prefix.chars().count() > 256
                || quote.suffix.chars().count() > 256
        })
        || locator.validate().is_err()
    {
        return Err(ApiError::InvalidInput);
    }
    // 包括百分号转义的扩张，与 page_url 使用同一预算。
    page_url("", &path, fragment)?;
    Ok(())
}

pub(crate) fn validate_file_path(path: &Path) -> ApiResult<()> {
    if path
        .to_str()
        .is_none_or(|path| path.is_empty() || path.len() > MAX_LINK || path.contains('\0'))
    {
        return Err(ApiError::InvalidInput);
    }
    Ok(())
}

pub(crate) fn has_chm_extension(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("chm"))
}

fn reject_windows_namespace(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        ) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a local disk path",
            ));
        }
    }
    let _ = path;
    Ok(())
}

pub(crate) fn local_file(file: &Path) -> io::Result<PathBuf> {
    let check_length = |path: &Path| {
        validate_file_path(path)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid file path"))
    };
    check_length(file)?;
    if !has_chm_extension(file) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected .chm"));
    }
    reject_windows_namespace(file)?;
    let file = file.canonicalize()?;
    check_length(&file)?;
    reject_windows_namespace(&file)?;
    if !file.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a regular file",
        ));
    }
    Ok(file)
}

pub(crate) fn is_page(entry: &Entry) -> bool {
    !entry.is_system() && !entry.is_dir() && html_path(&entry.path)
}

fn html_path(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| {
        ["htm", "html", "xhtml", "shtml", "xht"]
            .iter()
            .any(|html| ext.eq_ignore_ascii_case(html))
    })
}

fn seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

pub(crate) fn hash_book(file: &Path) -> io::Result<BookId> {
    let source = FileSource::open(&local_file(file)?)?;
    hash_source(&source)
}

fn hash_source(source: &dyn RandomAccess) -> io::Result<BookId> {
    use sha2::{Digest, Sha256};

    let mut hash = Sha256::new();
    let mut buf = vec![0; 64 * 1024];
    let mut offset = 0;
    while offset < source.len() {
        let read = (source.len() - offset).min(buf.len() as u64) as usize;
        source.read_at(offset, &mut buf[..read])?;
        hash.update(&buf[..read]);
        offset += read as u64;
    }
    Ok(BookId::from_digest(hash.finalize().into()))
}
