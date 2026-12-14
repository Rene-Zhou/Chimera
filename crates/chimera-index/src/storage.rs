use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chimera_locator::BookId;
use serde::{Deserialize, Serialize};
use tantivy::schema::{
    Facet, Field, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions,
};
use tantivy::{Index, ReloadPolicy, TantivyDocument};
use tempfile::{NamedTempFile, TempDir};

use super::analyzer::{Analyzer, Normalized, normalize};
use super::{BookIndex, INDEX_SCHEMA_VERSION, IndexError, PageInput, PageSourceError, Progress};

#[derive(Debug)]
pub(super) struct Fields {
    book: Field,
    pub path: Field,
    pub title: Field,
    pub headings: Field,
    pub display_headings: Field,
    pub section: Field,
    pub ancestors: Field,
    pub body: Field,
    pub singles: Field,
    pub stable: Field,
    pub interior: Field,
    pub stable_expanded: Field,
    pub original: Field,
    pub display: Field,
    pub trail: Field,
}

fn schema() -> (Schema, Fields) {
    let mut builder = Schema::builder();
    let tokens = |name| {
        TextOptions::default().set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(name)
                .set_index_option(IndexRecordOption::WithFreqs),
        )
    };
    let fields = Fields {
        book: builder.add_text_field("book", STRING),
        path: builder.add_text_field("path", STORED),
        title: builder.add_text_field("title", tokens("both")),
        headings: builder.add_text_field("headings", tokens("both")),
        display_headings: builder.add_text_field("display_headings", STORED),
        section: builder.add_text_field("section_title", tokens("both")),
        ancestors: builder.add_facet_field("toc_ancestors", ()),
        body: builder.add_text_field("body", tokens("words") | STORED),
        singles: builder.add_text_field("singles", tokens("singles")),
        stable: builder.add_text_field("stable", tokens("both")),
        interior: builder.add_bytes_field("interior", STORED),
        stable_expanded: builder.add_bool_field("stable_expanded", STORED),
        original: builder.add_text_field("original", STORED),
        display: builder.add_text_field("display_title", STORED),
        trail: builder.add_text_field("section_path", STORED),
    };
    (builder.build(), fields)
}

pub(super) fn facet(id: u32) -> Facet {
    Facet::from_path([id.to_string()])
}

impl Fields {
    /// 构造文档。路径含 `#`（字面文件名，Locator 无法表示）时返回 `Ok(None)`，由调用方跳过；
    /// 不以 `/` 开头说明调用方没有规范化，仍是错误。
    fn document(
        &self,
        book: &BookId,
        page: PageInput,
    ) -> Result<Option<TantivyDocument>, IndexError> {
        if !page.path.starts_with('/') {
            return Err(PageSourceError {
                path: page.path,
                message: "页面路径未规范化".into(),
            }
            .into());
        }
        if page.path.contains('#') {
            return Ok(None);
        }
        let mut doc = TantivyDocument::default();
        doc.add_text(self.book, book.as_str());
        doc.add_text(self.path, page.path);
        doc.add_text(self.title, normalize(&page.title));
        doc.add_text(self.display, page.title);
        for h in page.headings {
            doc.add_text(self.headings, normalize(&h));
            doc.add_text(self.display_headings, h);
        }
        for id in page.toc_ancestors {
            doc.add_facet(self.ancestors, facet(id));
        }
        for title in page.section_path {
            doc.add_text(self.section, normalize(&title));
            doc.add_text(self.trail, title);
        }
        let body = Normalized::new(&page.text, false);
        let stable = Normalized::new(&page.text, true);
        // 字级转换只建补充倒排，不存第二份正文。命中回退时再从原文计算区间。
        if stable.text != body.text || stable.interior != body.interior {
            doc.add_text(self.stable, &stable.text);
            doc.add_bool(self.stable_expanded, !stable.interior.is_empty());
        }
        if !body.interior.is_empty() {
            doc.add_bytes(self.interior, &body.interior);
        }
        if body.text != page.text {
            doc.add_text(self.original, page.text);
        }
        doc.add_text(self.body, &body.text);
        doc.add_text(self.singles, &body.text);
        Ok(Some(doc))
    }
}

pub(super) fn corrupt(e: impl std::fmt::Display) -> IndexError {
    IndexError::Corrupt(e.to_string())
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
struct Current {
    // 仅在发布锁内递增。临时目录名随机，不能依赖目录时间或文件名判断新旧。
    #[serde(default)]
    sequence: u64,
    version: u32,
    generation: String,
    book: BookId,
}

// 逐层检查受控路径。Win32 的 junction 等重解析点也不能跟随。
fn checked(path: &Path, directory: bool) -> Result<bool, IndexError> {
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(corrupt("索引路径包含重解析点"));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !directory && metadata.nlink() != 1 {
            return Err(corrupt("索引文件含硬链接"));
        }
    }
    if (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
        return Err(corrupt("索引路径包含链接或类型错误"));
    }
    Ok(true)
}

fn lock_file(dir: &Path, name: &str) -> Result<File, IndexError> {
    let path = dir.join(name);
    checked(&path, false)?;
    Ok(File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?)
}

// 发布锁只保护指针切换。额外的共享锁从首次查找一直覆盖到最后一个查询快照释放，
// 让清理能识别其他进程的在途构建与映射，又不阻止在旧代可读时发布新代。
fn use_index(dir: &Path) -> Result<Arc<File>, IndexError> {
    let path = dir.join("USERS");
    let usage = if checked(&path, false)? {
        File::open(path)?
    } else {
        // 旧版只有 LOCK。调用方此时持有发布锁，清理不会错过首次登记。
        lock_file(dir, "USERS")?
    };
    usage.lock_shared()?;
    Ok(Arc::new(usage))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path, limit: u64) -> Result<T, IndexError> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(corrupt("索引元数据过大"));
    }
    serde_json::from_slice(&bytes).map_err(corrupt)
}

fn read_marker(path: &Path) -> Result<Option<Current>, IndexError> {
    if !checked(path, false)? {
        return Ok(None);
    }
    let meta: Current = read_json(path, 4096)?;
    if !is_generation(&meta.generation) {
        return Err(corrupt("无效的索引目录名"));
    }
    Ok(Some(meta))
}

fn segment_file(name: &str) -> bool {
    name.split_once('.').is_some_and(|(id, extension)| {
        id.len() == 32
            && id.bytes().all(|b| b.is_ascii_hexdigit())
            && matches!(
                extension,
                "fast" | "fieldnorm" | "idx" | "pos" | "store" | "term"
            )
    })
}

struct GenerationFiles {
    path: PathBuf,
    files: Vec<PathBuf>,
    manifest: Option<PathBuf>,
    cleaned: bool,
}

impl GenerationFiles {
    // COMPLETE 证明这一代属于目标书；Tantivy 清单和文件名格式必须同时匹配。
    // CLEANED 只允许收尾，不能再凭该标记删除任何数据文件。
    fn inspect(
        path: &Path,
        owner: &BookId,
        active: Option<&Current>,
    ) -> Result<Option<Self>, IndexError> {
        if !checked(path, true)? {
            return Ok(None);
        }
        let complete = read_marker(&path.join("COMPLETE"))?;
        let cleaned = read_marker(&path.join("CLEANED"))?;
        let (marker, cleaned) = match (complete, cleaned) {
            (Some(marker), None) => (marker, false),
            (None, _) if active.is_some() => return Err(corrupt("当前代缺少完成标记")),
            (None, Some(marker)) => (marker, true),
            (None, None) => return Ok(None),
            (Some(_), Some(_)) => return Err(corrupt("索引清理标记冲突")),
        };
        if marker.book != *owner
            || path.file_name().and_then(|n| n.to_str()) != Some(&marker.generation)
            || active.is_some_and(|meta| meta != &marker)
        {
            return Err(corrupt("索引归属或完成标记不符"));
        }
        let mut files = Vec::new();
        let mut manifest = None;
        let data = path.join("data");
        if checked(&data, true)? {
            let file = data.join(".managed.json");
            let managed = if checked(&file, false)? {
                let names: BTreeSet<String> = read_json(&file, 8 * 1024 * 1024)?;
                if !names.contains("meta.json") {
                    return Err(corrupt("索引文件清单不完整"));
                }
                manifest = Some(file);
                Some(names)
            } else {
                if active.is_some() {
                    return Err(corrupt("当前代缺少文件清单"));
                }
                None
            };
            for entry in fs::read_dir(&data)? {
                let entry = entry?;
                let file = entry.path();
                checked(&file, false)?;
                let name = entry.file_name();
                let Some(name) = name.to_str() else { continue };
                let lock = matches!(name, ".tantivy-meta.lock" | ".tantivy-writer.lock");
                if cleaned || !(lock || name == "meta.json" || segment_file(name)) {
                    continue;
                }
                // 旧版可能在删除清单后中断。若只剩无关文件，可撤销标记；
                // 仍有疑似索引数据时，不能推测其归属或丢弃重试凭据。
                let names = managed
                    .as_ref()
                    .ok_or_else(|| corrupt("索引缺少文件清单"))?;
                if lock || names.contains(name) {
                    files.push(file);
                }
            }
        }
        Ok(Some(Self {
            path: path.to_owned(),
            files,
            manifest,
            cleaned,
        }))
    }

    fn remove(self) -> Result<(), IndexError> {
        for path in self.files {
            fs::remove_file(path)?;
        }
        let data = self.path.join("data");
        let cleaned = self.path.join("CLEANED");
        // 先留存“自有数据已删完”的凭据，再删清单。即使 data 中有外来的同名
        // 分段，重试也只需处理清单和标记。两者都由 inspect 在删除前核验。
        if !self.cleaned {
            if self.manifest.is_some() {
                sync_dir(&data)?;
            }
            fs::rename(self.path.join("COMPLETE"), &cleaned)?;
            sync_dir(&self.path)?;
        }
        if let Some(manifest) = self.manifest {
            fs::remove_file(manifest)?;
        }
        remove_empty(&data)?;
        fs::remove_file(cleaned)?;
        remove_empty(&self.path)?;
        Ok(())
    }
}

fn remove_empty(path: &Path) -> std::io::Result<()> {
    match fs::remove_dir(path) {
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => Ok(()),
        result => result,
    }
}

fn cache_key(dir: &Path) -> Option<(&Path, BookId)> {
    let indexes = dir.parent()?;
    if !indexes.ends_with("indexes") {
        return None;
    }
    let parent = indexes.parent()?;
    let root = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    Some((root, dir.file_name()?.to_str()?.parse().ok()?))
}

// 只有配置根可经链接定位。先固定到实际目录，再逐层检查或创建受控子目录。
fn cache_directory(
    root: &Path,
    book: &BookId,
    create: bool,
) -> Result<Option<PathBuf>, IndexError> {
    if create {
        fs::create_dir_all(root)?;
    }
    let root = match root.canonicalize() {
        Ok(path) => path,
        // 悬空的配置链接无法确定实际位置，留待重试。只有根本身缺失才视为空缓存。
        Err(e) if e.kind() == ErrorKind::NotFound && !create && !checked(root, true)? => {
            return Ok(None);
        }
        Err(e) => return Err(e.into()),
    };
    checked(&root, true)?;
    let parent = root.join("indexes");
    let dir = parent.join(book.as_str());
    for path in [&parent, &dir] {
        if !checked(path, true)? {
            if !create {
                return Ok(None);
            }
            if let Err(e) = fs::create_dir(path)
                && e.kind() != ErrorKind::AlreadyExists
            {
                return Err(e.into());
            }
            if !checked(path, true)? {
                return Err(corrupt("索引目录已消失"));
            }
        }
        if path.canonicalize()? != *path {
            return Err(corrupt("索引路径越界"));
        }
    }
    Ok(Some(dir))
}

pub(super) fn remove_cached(root: &Path, book: &BookId) -> Result<(), IndexError> {
    let Some(dir) = cache_directory(root, book, false)? else {
        return Ok(());
    };
    // 不删除锁文件或其父目录，避免排队中的发布者与新进程锁住不同 inode。
    let lock = dir.join("LOCK");
    if !checked(&lock, false)? {
        if checked(&dir.join("CURRENT"), false)? {
            return Err(corrupt("索引缺少发布锁"));
        }
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_name().to_str().is_some_and(is_generation)
                && checked(&entry.path(), true)?
                && (checked(&entry.path().join("COMPLETE"), false)?
                    || checked(&entry.path().join("CLEANED"), false)?)
            {
                return Err(corrupt("残留索引缺少发布锁"));
            }
        }
        return Ok(());
    }
    let lock = File::options().read(true).write(true).open(lock)?;
    lock.try_lock().map_err(std::io::Error::from)?;
    let users = dir.join("USERS");
    let _users = if checked(&users, false)? {
        let file = File::options().read(true).write(true).open(users)?;
        file.try_lock().map_err(std::io::Error::from)?;
        Some(file)
    } else {
        None
    };
    let current = current(&dir)?;
    if current.as_ref().is_some_and(|meta| &meta.book != book) {
        return Err(corrupt("索引指针属于其他书"));
    }
    let mut generations = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|name| is_generation(name)) else {
            continue;
        };
        let active = current.as_ref().filter(|meta| meta.generation == name);
        if let Some(files) = GenerationFiles::inspect(&entry.path(), book, active)? {
            generations.push(files);
        }
    }
    // 先撤销可见性，再删除各代。中途失败后即使 CURRENT 已消失，也会重试余下的完整代。
    if current.is_some() {
        fs::remove_file(dir.join("CURRENT"))?;
    }
    for generation in generations {
        generation.remove()?;
    }
    sync_dir(&dir)?;
    Ok(())
}

fn current(dir: &Path) -> Result<Option<Current>, IndexError> {
    read_marker(&dir.join("CURRENT"))
}

fn load(dir: &Path, book: BookId, usage: &Arc<File>) -> Result<BookIndex, IndexError> {
    // Tantivy 会自行按文件名打开清单、锁和分段，交给它之前先排除链接和重解析点。
    for entry in fs::read_dir(dir)? {
        checked(&entry?.path(), false)?;
    }
    let index = Index::open_in_dir(dir).map_err(corrupt)?;
    let (expected, fields) = schema();
    if index.schema() != expected {
        return Err(corrupt("字段和版本不符"));
    }
    // 固定这一代的段和文档存储。后续重建不会把已有句柄的书和数据混到一起。
    let reader = index
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()
        .map_err(corrupt)?;
    Ok(BookIndex {
        book,
        fields,
        searcher: reader.searcher(),
        _usage: usage.clone(),
    })
}

pub(super) fn open(dir: &Path) -> Result<Option<BookIndex>, IndexError> {
    let pinned;
    let key = cache_key(dir);
    let dir = if let Some((root, id)) = &key {
        let Some(path) = cache_directory(root, id, false)? else {
            return Ok(None);
        };
        pinned = path;
        &pinned
    } else {
        dir
    };
    if !checked(dir, true)? || !checked(&dir.join("LOCK"), false)? {
        return Ok(None);
    }
    let lock = match File::open(dir.join("LOCK")) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    lock.lock_shared()?;
    let Some(meta) = current(dir)? else {
        return Ok(None);
    };
    if key.as_ref().is_some_and(|(_, id)| id != &meta.book) {
        return Err(corrupt("共享索引指针属于其他书"));
    }
    if meta.version != INDEX_SCHEMA_VERSION {
        return Ok(None);
    }
    let usage = use_index(dir)?;
    resolve(dir, meta, &usage).map(|(_, index)| Some(index))
}

fn completed(path: &Path) -> Option<Current> {
    if !checked(path, true).ok()? || !checked(&path.join("data"), true).ok()? {
        return None;
    }
    let marker = read_marker(&path.join("COMPLETE")).ok()??;
    (marker.version == INDEX_SCHEMA_VERSION
        && path.file_name()?.to_str()? == marker.generation
        && is_generation(&marker.generation))
    .then_some(marker)
}

// 先信任已发布的指针。只有当前代缺失、标记不一致或数据无法打开时才扫描旧代。
// 排除尚未发布的更高序号，回退时使用被恢复代自己的书标识。
fn resolve(
    dir: &Path,
    meta: Current,
    usage: &Arc<File>,
) -> Result<(Current, BookIndex), IndexError> {
    let path = dir.join(&meta.generation);
    if completed(&path).as_ref() == Some(&meta)
        && let Ok(index) = load(&path.join("data"), meta.book.clone(), usage)
    {
        return Ok((meta, index));
    }
    let mut older = Vec::new();
    let key = cache_key(dir);
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(is_generation)
            && entry.file_type()?.is_dir()
            && let Some(marker) = completed(&entry.path())
            && key.as_ref().is_none_or(|(_, id)| id == &marker.book)
            && marker.sequence <= meta.sequence
            && marker.generation != meta.generation
        {
            older.push(marker);
        }
    }
    older.sort_unstable_by_key(|m| std::cmp::Reverse(m.sequence));
    for marker in older {
        if let Ok(index) = load(
            &dir.join(&marker.generation).join("data"),
            marker.book.clone(),
            usage,
        ) {
            return Ok((marker, index));
        }
    }
    Err(corrupt("没有可用的完整索引代"))
}

fn is_generation(name: &str) -> bool {
    name.strip_prefix("gen-").is_some_and(|suffix| {
        suffix.len() == 16 && suffix.bytes().all(|c| c.is_ascii_alphanumeric())
    })
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(windows)]
fn sync_dir(_: &Path) -> std::io::Result<()> {
    // Windows 没有可移植的目录 fsync。先 FlushFileBuffers 全部数据文件，
    // 再同卷替换 CURRENT。不能假定目录项已持久化，仍需保留上一完整代。
    Ok(())
}

fn sync_tree(dir: &Path) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            sync_tree(&entry.path())?;
        } else if kind.is_file() {
            File::options()
                .read(true)
                .write(cfg!(windows))
                .open(entry.path())?
                .sync_all()?;
        }
    }
    sync_dir(dir)
}

// 只有持独占锁的发布者会创建或删除 gen-*。清理失败（例如 Windows 映射
// 仍在使用）不影响已发布的索引，下一次成功发布会再次尝试。
fn collect_orphans(
    dir: &Path,
    active: &str,
    previous: Option<&str>,
    remove: impl Fn(&Path) -> std::io::Result<()>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str()
            && is_generation(name)
            && name != active
            && Some(name) != previous
            && entry.file_type().is_ok_and(|t| t.is_dir())
        {
            let _ = remove(&entry.path());
        }
    }
}

/// 按书查找共享缓存。命中时持有查询快照，未命中时持有同一份使用凭据。
pub enum CacheEntry {
    /// 已发布的当前版本。
    Hit(BookIndex),
    /// 调用方可先读取目录，再用此凭据构建索引。
    Miss(CacheMiss),
}

/// 共享缓存未命中时的构建凭据。放弃构建时直接释放即可，不持有发布锁。
pub struct CacheMiss {
    dir: PathBuf,
    book: BookId,
    lock: File,
    usage: Arc<File>,
    shared: bool,
    observed: Option<Current>,
}

impl CacheMiss {
    // 固定目录后按 LOCK → USERS 顺序登记。读指针和取得凭据之间不释放 LOCK。
    fn begin(dir: &Path, book: BookId) -> Result<Self, IndexError> {
        let (dir, shared) = if let Some((root, id)) = cache_key(dir) {
            if id != book {
                return Err(corrupt("共享索引目录属于其他书"));
            }
            let path =
                cache_directory(root, &book, true)?.ok_or_else(|| corrupt("索引目录已消失"))?;
            (path, true)
        } else {
            fs::create_dir_all(dir)?;
            checked(dir, true)?;
            (dir.to_owned(), false)
        };
        let path = dir.join("LOCK");
        let lock = if checked(&path, false)? {
            File::open(path)?
        } else {
            lock_file(&dir, "LOCK")?
        };
        lock.lock_shared()?;
        let usage = use_index(&dir)?;
        let observed = if shared { current(&dir)? } else { None };
        if observed.as_ref().is_some_and(|meta| meta.book != book) {
            return Err(corrupt("共享索引指针属于其他书"));
        }
        Ok(Self {
            dir,
            book,
            lock,
            usage,
            shared,
            observed,
        })
    }

    fn reuse(&self, meta: Current) -> Result<BookIndex, IndexError> {
        if meta.book != self.book || meta.version != INDEX_SCHEMA_VERSION {
            return Err(corrupt("共享索引已改变"));
        }
        let (_, index) = resolve(&self.dir, meta, &self.usage)?;
        Ok(index)
    }

    fn pointer(&self) -> Result<Option<Current>, IndexError> {
        if self.shared {
            // 读取目录和遍历页面时都没有持有发布锁。重新核验固定根下的受控路径。
            let (root, _) = cache_key(&self.dir).ok_or_else(|| corrupt("共享索引目录已改变"))?;
            if cache_directory(root, &self.book, false)?.as_ref() != Some(&self.dir)
                || !checked(&self.dir.join("LOCK"), false)?
                || !checked(&self.dir.join("USERS"), false)?
            {
                return Err(corrupt("共享索引目录已改变"));
            }
        }
        match current(&self.dir) {
            Err(IndexError::Corrupt(_)) if !self.shared => Ok(None),
            result => result,
        }
    }

    /// 在读取目录后继续构建。期间若已有其他进程发布，则复用其有效快照。
    pub fn create(
        self,
        pages: impl IntoIterator<Item = Result<PageInput, PageSourceError>>,
        total: usize,
        progress: Progress<'_>,
    ) -> Result<BookIndex, IndexError> {
        let book = self.book.clone();
        create_with_cleanup(self, pages, total, progress, |path| {
            if let Some(files) =
                GenerationFiles::inspect(path, &book, None).map_err(std::io::Error::other)?
            {
                files.remove().map_err(std::io::Error::other)?;
            }
            Ok(())
        })
    }
}

pub(super) fn lookup_cached(dir: &Path, book: BookId) -> Result<CacheEntry, IndexError> {
    if cache_key(dir).is_none() {
        return Err(corrupt("无效的共享索引目录"));
    }
    let state = CacheMiss::begin(dir, book)?;
    if let Some(meta) = &state.observed
        && meta.version == INDEX_SCHEMA_VERSION
    {
        return state.reuse(meta.clone()).map(CacheEntry::Hit);
    }
    state.lock.unlock()?;
    Ok(CacheEntry::Miss(state))
}

pub(super) fn create(
    dir: &Path,
    book: BookId,
    pages: impl IntoIterator<Item = Result<PageInput, PageSourceError>>,
    total: usize,
    progress: Progress<'_>,
) -> Result<BookIndex, IndexError> {
    let state = CacheMiss::begin(dir, book)?;
    state.lock.unlock()?;
    state.create(pages, total, progress)
}

fn create_with_cleanup(
    state: CacheMiss,
    pages: impl IntoIterator<Item = Result<PageInput, PageSourceError>>,
    total: usize,
    progress: Progress<'_>,
    remove: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<BookIndex, IndexError> {
    let dir = state.dir.as_path();
    let book = state.book.clone();
    let lock = &state.lock;
    let usage = &state.usage;
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // 目录读取期间可能已发布。先复核，再决定是否需要读取页面；发布前仍需再次复核。
    if state.shared {
        lock.lock_shared()?;
        let pointer = state.pointer()?;
        if pointer != state.observed {
            return state.reuse(pointer.ok_or_else(|| corrupt("索引已被清理"))?);
        }
        lock.unlock()?;
    }
    let tmp = TempDir::with_prefix_in(".chimera-", parent)?;
    let (schema, fields) = schema();
    {
        // 逐页校验高频词时直接访问映射的文档块，避免反复解压。
        let settings = tantivy::IndexSettings {
            docstore_compression: tantivy::store::Compressor::None,
            ..Default::default()
        };
        let index = Index::builder()
            .schema(schema)
            .settings(settings)
            .create_in_dir(tmp.path())
            .map_err(corrupt)?;
        index.tokenizers().register("words", Analyzer::Words);
        index.tokenizers().register("singles", Analyzer::Singles);
        index.tokenizers().register("both", Analyzer::Both);
        let mut writer = index
            .writer_with_num_threads(2, 64_000_000)
            .map_err(corrupt)?;
        for (i, page) in pages.into_iter().enumerate() {
            let page = page?;
            // Locator 的 path 不允许含 `#`（与 fragment 区分）。CHM 中极少数字面带 `#` 的文件名
            // 暂时无法表示为 Locator，跳过该页而不是让整本书的索引失败。
            if let Some(document) = fields.document(&book, page)? {
                writer.add_document(document).map_err(corrupt)?;
            }
            progress(i + 1, total);
        }
        writer.commit().map_err(corrupt)?;
        writer.wait_merging_threads().map_err(corrupt)?;
    }
    // 各平台均不能用 rename 覆盖非空目录。以 CURRENT 的原子替换作为唯一发布点，
    // 读者持共享锁直到取得完整快照。新一代在发布前的任何错误都由 TempDir 回收。
    lock.lock()?;
    // 若上次发布中断，保留实际可打开的那一代，不保留损坏的指针目标。
    let pointer = state.pointer()?;
    if state.shared && pointer != state.observed {
        return state.reuse(pointer.ok_or_else(|| corrupt("索引已被清理"))?);
    }
    let previous = match pointer {
        Some(meta) if meta.version == INDEX_SCHEMA_VERSION => match resolve(dir, meta, usage) {
            Ok((marker, _)) => Some(marker),
            Err(IndexError::Corrupt(_)) => None,
            Err(e) => return Err(e),
        },
        // 即使升级索引版本，首次发布时也保留旧版本指针所引用的目录。
        meta => meta,
    };
    let generation = tempfile::Builder::new()
        .prefix("gen-")
        .rand_bytes(16)
        .tempdir_in(dir)?;
    let dest = generation.path().join("data");
    fs::rename(tmp.path(), &dest)?;
    let _ = tmp.keep();
    let index = load(&dest, book.clone(), usage)?;
    let meta = Current {
        sequence: previous
            .as_ref()
            .map_or(0, |p| p.sequence)
            .checked_add(1)
            .ok_or_else(|| corrupt("代序号溢出"))?,
        version: INDEX_SCHEMA_VERSION,
        book,
        generation: generation
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| corrupt("无效目录名"))?
            .to_owned(),
    };
    // 自下而上落盘。跨目录 rename 还改变了临时目录所在的父目录。
    sync_tree(&dest)?;
    let bytes = serde_json::to_vec(&meta).map_err(corrupt)?;
    let mut marker = File::create(generation.path().join("COMPLETE"))?;
    marker.write_all(&bytes)?;
    marker.sync_all()?;
    drop(marker);
    sync_dir(generation.path())?;
    sync_dir(dir)?;
    sync_dir(parent)?;
    let mut pointer = NamedTempFile::new_in(dir)?;
    pointer.write_all(&bytes)?;
    pointer.as_file().sync_all()?;
    let published = pointer.persist(dir.join("CURRENT")).map_err(|e| e.error)?;
    // 替换后即使刷盘失败也不能再由 TempDir 删除新代，旧代同样保留。
    let _ = generation.keep();
    #[cfg(windows)]
    published.sync_all()?;
    drop(published);
    sync_dir(dir)?;
    collect_orphans(
        dir,
        &meta.generation,
        previous.as_ref().map(|p| p.generation.as_str()),
        remove,
    );
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_mismatch_requests_rebuild() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("index");
        BookIndex::create(&dir, BookId::from_content(b""), [], 0, &|_, _| {}).unwrap();
        let mut meta = current(&dir).unwrap().unwrap();
        meta.version += 1;
        fs::write(dir.join("CURRENT"), serde_json::to_vec(&meta).unwrap()).unwrap();
        assert!(BookIndex::open(&dir).unwrap().is_none());
    }

    #[test]
    fn interrupted_publication_preserves_snapshot_and_retries_cleanup() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("index");
        let publish = |name: &str, fail_cleanup: bool| {
            let state = CacheMiss::begin(&dir, BookId::from_content(name.as_bytes())).unwrap();
            state.lock.unlock().unwrap();
            create_with_cleanup(
                state,
                [Ok(PageInput {
                    path: "/page".into(),
                    text: name.into(),
                    ..Default::default()
                })],
                1,
                &|_, _| {},
                |path| {
                    if fail_cleanup {
                        Err(ErrorKind::PermissionDenied.into())
                    } else {
                        fs::remove_dir_all(path)
                    }
                },
            )
            .unwrap();
            dir.join(current(&dir).unwrap().unwrap().generation)
        };
        let check = |name: &str| {
            let index = BookIndex::open(&dir).unwrap().unwrap();
            assert_eq!(index.book(), &BookId::from_content(name.as_bytes()));
            let query = crate::SearchQuery {
                text: name.into(),
                mode: Default::default(),
                scope: Default::default(),
                limit: 1,
            };
            assert_eq!(index.search(&query).unwrap().total_pages, 1);
        };
        let old = publish("old", false);
        // 发布前中断，留下不完整的新一代。
        let incomplete = dir.join("gen-0000000000000000");
        fs::create_dir(&incomplete).unwrap();
        check("old");
        let unrelated = dir.join("gen-user");
        fs::create_dir(&unrelated).unwrap();
        // 模拟替换后旧代未删除，下一次构建重试。
        let active = publish("new", true);
        assert!(old.exists() && incomplete.exists());
        check("new");
        publish("last", false);
        assert!(!incomplete.exists());
        check("last");
        assert!(!old.exists() && active.exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn open_recovers_previous_generation_when_current_is_missing_or_incomplete() {
        for fault in ["missing", "unfinished", "broken-data"] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("index");
            let publish = |text: &str| {
                BookIndex::create(
                    &dir,
                    BookId::from_content(text.as_bytes()),
                    [Ok(PageInput {
                        path: "/entry".into(),
                        text: text.into(),
                        ..Default::default()
                    })],
                    1,
                    &|_, _| {},
                )
                .unwrap();
                dir.join(current(&dir).unwrap().unwrap().generation)
            };
            publish("first");
            let previous = publish("previous");
            let active = publish("active");
            match fault {
                "missing" => fs::remove_dir_all(&active).unwrap(),
                "unfinished" => fs::remove_file(active.join("COMPLETE")).unwrap(),
                _ => fs::remove_dir_all(active.join("data")).unwrap(),
            }
            let recovered = BookIndex::open(&dir).unwrap().unwrap();
            assert_eq!(recovered.book(), &BookId::from_content(b"previous"));
            let query = crate::SearchQuery {
                text: "previous".into(),
                mode: Default::default(),
                scope: Default::default(),
                limit: 1,
            };
            assert_eq!(recovered.search(&query).unwrap().total_pages, 1);
            drop(recovered);
            publish("next");
            assert!(previous.exists());
        }
    }
}
