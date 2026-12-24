use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chimera_locator::BookId;
use serde::{Deserialize, Serialize};
use tantivy::directory::RamDirectory;
use tantivy::schema::document::{ReferenceValueLeaf, Value};
use tantivy::schema::{
    Facet, Field, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions,
};
use tantivy::tokenizer::TokenizerManager;
use tantivy::{Directory, Index, IndexBuilder, ReloadPolicy, TantivyDocument};
use tempfile::{NamedTempFile, TempDir};

mod cleanup;
use cleanup::GenerationFiles;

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
    // 发布快照独立记录分段，清理时不能只信任可能缺项的 Tantivy 清单。
    // 旧代没有此字段，须从尚在的 meta.json 核对。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    segments: Option<BTreeSet<String>>,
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

// 跨越构建、读锁等待或清理预检时保留目录句柄，避免仅凭路径认定还是同一目录。
// Windows 打开目录时不共享删除权限，Unix 在使用前比对设备和 inode。
struct PinnedDir {
    path: PathBuf,
    handle: File,
}

impl PinnedDir {
    fn open(path: &Path) -> Result<Self, IndexError> {
        if !checked(path, true)? || path.canonicalize()? != path {
            return Err(corrupt("无法确认索引目录位置"));
        }
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT
            options.share_mode(3).custom_flags(0x02000000 | 0x00200000);
        }
        let dir = Self {
            path: path.to_owned(),
            handle: options.open(path)?,
        };
        dir.verify()?;
        Ok(dir)
    }

    fn verify(&self) -> Result<(), IndexError> {
        if !checked(&self.path, true)?
            || self.path.canonicalize()? != self.path
            || !self.handle.metadata()?.is_dir()
        {
            return Err(corrupt("索引目录位置已改变"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let pinned = self.handle.metadata()?;
            let actual = self.path.symlink_metadata()?;
            if (actual.dev(), actual.ino()) != (pinned.dev(), pinned.ino()) {
                return Err(corrupt("索引目录已被替换"));
            }
        }
        Ok(())
    }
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
    let meta: Current = read_json(path, 1024 * 1024)?;
    if !is_generation(&meta.generation) {
        return Err(corrupt("无效的索引目录名"));
    }
    Ok(Some(meta))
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

fn verify_child(parent: &Path, path: &Path) -> Result<(), IndexError> {
    if path.parent() != Some(parent) || path.canonicalize()? != path {
        return Err(corrupt("索引路径越界"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if path.symlink_metadata()?.dev() != parent.symlink_metadata()?.dev() {
            return Err(corrupt("索引目录跨越文件系统"));
        }
    }
    Ok(())
}

// 只有配置根可经链接定位。先固定到实际目录，再逐层检查或创建受控子目录。
fn cache_directory(
    root: &Path,
    book: &BookId,
    create: bool,
) -> Result<Option<PathBuf>, IndexError> {
    if root.as_os_str().is_empty() {
        return Err(corrupt("未指定缓存位置"));
    }
    if create {
        fs::create_dir_all(root)?;
    }
    let root = match root.canonicalize() {
        Ok(path) => path,
        // 悬空的配置链接无法确定实际位置，留待重试。只有根本身缺失才视为空缓存。
        Err(e) if e.kind() == ErrorKind::NotFound && !create => {
            // 区分目录缺失与中间的配置链接不可用。后者不能确认原缓存已经清空。
            for ancestor in root.ancestors().filter(|p| !p.as_os_str().is_empty()) {
                match ancestor.symlink_metadata() {
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(e) => return Err(e.into()),
                    Ok(_) => {
                        ancestor.canonicalize()?;
                        if ancestor == root {
                            return Err(corrupt("缓存位置已改变"));
                        }
                        break;
                    }
                }
            }
            return Ok(None);
        }
        Err(e) => return Err(e.into()),
    };
    if !checked(&root, true)? {
        return Err(corrupt("缓存根目录已消失"));
    }
    let parent = root.join("indexes");
    let dir = parent.join(book.as_str());
    for (base, path) in [(&root, &parent), (&parent, &dir)] {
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
        verify_child(base, path)?;
    }
    Ok(Some(dir))
}

pub(super) fn remove_cached(root: &Path, book: &BookId) -> Result<(), IndexError> {
    cleanup::remove_cached(root, book)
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
    let key = cache_key(dir);
    let pinned = if let Some((root, id)) = &key {
        let Some(path) = cache_directory(root, id, false)? else {
            return Ok(None);
        };
        Some(PinnedDir::open(&path)?)
    } else {
        None
    };
    let dir = pinned.as_ref().map_or(dir, |p| p.path.as_path());
    if !checked(dir, true)? || !checked(&dir.join("LOCK"), false)? {
        return Ok(None);
    }
    let lock = match File::open(dir.join("LOCK")) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    lock.lock_shared()?;
    if let Some(pinned) = &pinned {
        pinned.verify()?;
    }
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
    dir: PinnedDir,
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
            (dir.canonicalize()?, false)
        };
        let pinned = PinnedDir::open(&dir)?;
        let path = dir.join("LOCK");
        let lock = if checked(&path, false)? {
            File::open(path)?
        } else {
            lock_file(&dir, "LOCK")?
        };
        lock.lock_shared()?;
        pinned.verify()?;
        let usage = use_index(&dir)?;
        let observed = if shared { current(&dir)? } else { None };
        if observed.as_ref().is_some_and(|meta| meta.book != book) {
            return Err(corrupt("共享索引指针属于其他书"));
        }
        Ok(Self {
            dir: pinned,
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
        let (_, index) = resolve(&self.dir.path, meta, &self.usage)?;
        Ok(index)
    }

    fn pointer(&self) -> Result<Option<Current>, IndexError> {
        self.dir.verify()?;
        if self.shared {
            // 读取目录和遍历页面时都没有持有发布锁。重新核验固定根下的受控路径。
            let (root, _) =
                cache_key(&self.dir.path).ok_or_else(|| corrupt("共享索引目录已改变"))?;
            if cache_directory(root, &self.book, false)?.as_ref() != Some(&self.dir.path)
                || !checked(&self.dir.path.join("LOCK"), false)?
                || !checked(&self.dir.path.join("USERS"), false)?
            {
                return Err(corrupt("共享索引目录已改变"));
            }
        }
        match current(&self.dir.path) {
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
        let plan = writer_plan(total, cfg!(any(target_os = "android", target_os = "ios")));
        create_with_cleanup(&self, pages, total, progress, plan, |path| {
            if let Some(files) = GenerationFiles::inspect(&self.dir, path, &self.book, None)
                .map_err(std::io::Error::other)?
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

const TINY_MAX_DOCS: usize = 3;
const TINY_DOC_BYTES: usize = 16 * 1024;

struct WriterPlan {
    // 单段暂存超出限制时也使用这个流式写入预算。
    streaming: (usize, usize),
    try_single_segment: bool,
}

// Tantivy 的堆预算由写线程共享。桌面至少每线程两页才并行，避免小书多写一套分段文件。
fn writer_plan(total: usize, mobile: bool) -> WriterPlan {
    WriterPlan {
        streaming: if mobile {
            (1, 24_000_000)
        } else {
            ((total / 2).clamp(1, 2), 64_000_000)
        },
        try_single_segment: !mobile && (1..=TINY_MAX_DOCS).contains(&total),
    }
}

// 单段写入器不会按堆预算自动切段。限制实际文档数和归一后的全部字段，
// 包括重复字段的开销，不能只信任进度用的总页数。
fn tiny_document(doc: &TantivyDocument) -> bool {
    use ReferenceValueLeaf::{Bool, Bytes, Facet, Str};

    doc.field_values()
        .try_fold(TINY_DOC_BYTES, |remaining, (_, value)| {
            let bytes = match value.as_leaf()? {
                Str(s) | Facet(s) => s.len(),
                Bytes(b) => b.len(),
                Bool(_) => 1,
                _ => return None,
            };
            remaining.checked_sub(16)?.checked_sub(bytes)
        })
        .is_some()
}

fn write_tiny_index(
    dir: &Path,
    builder: IndexBuilder,
    documents: Vec<TantivyDocument>,
) -> Result<(), IndexError> {
    // 每次都是全新、独占的空目录，单段无需写线程、合并池或垃圾回收。
    // 在内存中完成 Tantivy 反复原子替换的清单，避免每建一个文件都刷盘。
    let ram = RamDirectory::create();
    // 这里的预算只用于选择初始词表大小，实际输入上限由 tiny_document 保证。
    let mut writer = builder
        .single_segment_index_writer(ram.clone(), 1_000_000)
        .map_err(corrupt)?;
    for document in documents {
        writer.add_document(document).map_err(corrupt)?;
    }
    let index = writer.finalize().map_err(corrupt)?;
    // 从底层目录复制原始字节（含校验尾），只写最终文件。发布前仍由 sync_tree
    // 逐个同步，成功后才能写 COMPLETE 和切换 CURRENT。
    let mut paths = index.directory().list_managed_files();
    paths.insert(".managed.json".into());
    for path in paths {
        let file = ram.open_read(&path).map_err(corrupt)?;
        File::create_new(dir.join(path))?.write_all(&file.read_bytes()?)?;
    }
    Ok(())
}

fn write_index(
    dir: &Path,
    book: &BookId,
    pages: impl IntoIterator<Item = Result<PageInput, PageSourceError>>,
    total: usize,
    progress: Progress<'_>,
    plan: WriterPlan,
) -> Result<(), IndexError> {
    let (schema, fields) = schema();
    let tokenizers = TokenizerManager::default();
    tokenizers.register("words", Analyzer::Words);
    tokenizers.register("singles", Analyzer::Singles);
    tokenizers.register("both", Analyzer::Both);
    // 逐页校验高频词时直接访问映射的文档块，避免反复解压。
    let mut settings = tantivy::IndexSettings {
        docstore_compression: tantivy::store::Compressor::None,
        ..Default::default()
    };
    let builder = Index::builder().schema(schema).tokenizers(tokenizers);
    let mut documents = pages
        .into_iter()
        .map(|page| fields.document(book, page?))
        .enumerate()
        .fuse();
    let mut buffered = Vec::new();
    if plan.try_single_segment {
        // 仍逐页上报并拉取到迭代器结束，最后一页之后可能还有源文件复核错误。
        let mut fits = true;
        for (i, document) in &mut documents {
            let document = document?;
            fits = i < TINY_MAX_DOCS && document.as_ref().is_none_or(tiny_document);
            buffered.extend(document);
            progress(i + 1, total);
            if !fits {
                break;
            }
        }
        if fits && !buffered.is_empty() {
            settings.docstore_compress_dedicated_thread = false;
            return write_tiny_index(dir, builder.settings(settings), buffered);
        }
    }

    let (workers, heap_bytes) = plan.streaming;
    let index = builder
        .settings(settings)
        .create_in_dir(dir)
        .map_err(corrupt)?;
    let mut writer = index
        .writer_with_num_threads(workers, heap_bytes)
        .map_err(corrupt)?;
    for document in buffered {
        writer.add_document(document).map_err(corrupt)?;
    }
    for (i, document) in documents {
        if let Some(document) = document? {
            writer.add_document(document).map_err(corrupt)?;
        }
        progress(i + 1, total);
    }
    writer.commit().map_err(corrupt)?;
    writer.wait_merging_threads().map_err(corrupt)
}

fn create_with_cleanup(
    state: &CacheMiss,
    pages: impl IntoIterator<Item = Result<PageInput, PageSourceError>>,
    total: usize,
    progress: Progress<'_>,
    plan: WriterPlan,
    remove: impl Fn(&Path) -> std::io::Result<()>,
) -> Result<BookIndex, IndexError> {
    let dir = state.dir.path.as_path();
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
    write_index(tmp.path(), &book, pages, total, progress, plan)?;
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
        segments: Some(
            index
                .searcher
                .segment_readers()
                .iter()
                .map(|reader| reader.segment_id().uuid_string())
                .collect(),
        ),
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
    fn writer_budgets_bound_threads_and_heap() {
        for (total, workers) in [
            (0, 1),
            (1, 1),
            (2, 1),
            (3, 1),
            (4, 2),
            (7028, 2),
            (usize::MAX, 2),
        ] {
            let desktop = writer_plan(total, false);
            assert_eq!(desktop.streaming, (workers, 64_000_000));
            assert_eq!(desktop.try_single_segment, (1..=3).contains(&total));
            let mobile = writer_plan(total, true);
            assert_eq!(mobile.streaming, (1, 24_000_000));
            assert!(!mobile.try_single_segment);
        }
    }

    #[test]
    fn writer_budgets_publish_searchable_pages() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/chm-src/basic-utf8");
        let expected: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("expected.json")).unwrap()).unwrap();
        let case = &expected["search"][0];
        let query = crate::SearchQuery {
            text: case["q"].as_str().unwrap().into(),
            mode: crate::MatchMode::ExactPhrase,
            scope: crate::Scope::Book,
            limit: 10,
        };
        for plan in [
            writer_plan(3, true),
            writer_plan(3, false),
            WriterPlan {
                streaming: (1, 32_000_000),
                try_single_segment: false,
            },
            writer_plan(4, false),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path().join("index");
            let state = CacheMiss::begin(&dir, BookId::from_content(b"basic-utf8")).unwrap();
            state.lock.unlock().unwrap();
            let pages = ["index.htm", "beacon.htm", "log.htm"].map(|file| {
                Ok(PageInput {
                    path: format!("/{file}"),
                    text: fs::read_to_string(fixture.join(file)).unwrap(),
                    ..Default::default()
                })
            });
            create_with_cleanup(&state, pages, 3, &|_, _| {}, plan, |_| Ok(())).unwrap();
            drop(state);
            let index = BookIndex::open(&dir).unwrap().unwrap();
            assert_eq!(index.searcher.num_docs(), 3);
            let result = index.search(&query).unwrap();
            assert_eq!(result.total_pages, 1);
            assert_eq!(result.hits[0].path, case["expect_paths"][0]);
        }
    }

    #[test]
    fn tiny_book_stages_one_segment_and_matches_streaming_search() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/chm-src/cross-book-a");
        let expected: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.join("expected.json")).unwrap()).unwrap();
        let case = &expected["search"][0];
        let query = crate::SearchQuery {
            text: case["q"].as_str().unwrap().into(),
            mode: crate::MatchMode::ExactPhrase,
            scope: crate::Scope::Book,
            limit: 2,
        };
        let book = BookId::from_content(b"cross-book-a");
        let build = |mobile| {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tempfile::tempdir_in(tmp.path()).unwrap();
            let pages = ["index.htm", "chapter.htm"].map(|file| {
                Ok(PageInput {
                    path: format!("/{file}"),
                    text: fs::read_to_string(fixture.join(file)).unwrap(),
                    ..Default::default()
                })
            });
            let progress = |_, _| {
                // 桌面小书在读完并复核来源之前不应在临时目录反复落盘。
                assert_eq!(dir.path().join("meta.json").exists(), mobile);
            };
            write_index(
                dir.path(),
                &book,
                pages,
                2,
                &progress,
                writer_plan(2, mobile),
            )
            .unwrap();
            let index = load(dir.path(), book.clone(), &use_index(tmp.path()).unwrap()).unwrap();
            assert_eq!(index.searcher.num_docs(), 2);
            assert_eq!(index.searcher.segment_readers().len(), 1);
            index.search(&query).unwrap()
        };
        let small = build(false);
        assert_eq!(small.total_pages, 2);
        for path in case["expect_paths"].as_array().unwrap() {
            assert!(small.hits.iter().any(|hit| hit.path == *path));
        }
        assert_eq!(small, build(true));
    }

    #[test]
    fn tiny_book_fallback_preserves_buffered_pages_and_unexpected_tail() {
        let book = BookId::from_content(b"port");
        for oversized in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tempfile::tempdir_in(tmp.path()).unwrap();
            let pages = (0..5).map(|i| {
                // 第二页过大或出现第四页时，应在读取下一页前转入流式写入。
                assert_eq!(
                    dir.path().join("meta.json").exists(),
                    i >= if oversized { 2 } else { 4 }
                );
                let mut page = PageInput {
                    path: format!("/{i}.htm"),
                    text: "port".into(),
                    ..Default::default()
                };
                if oversized && i == 1 {
                    page.headings.push("x".repeat(TINY_DOC_BYTES));
                }
                Ok(page)
            });
            let progress = std::sync::Mutex::new(Vec::new());
            write_index(
                dir.path(),
                &book,
                pages,
                2,
                &|done, total| {
                    progress.lock().unwrap().push((done, total));
                },
                writer_plan(2, false),
            )
            .unwrap();
            assert_eq!(
                progress.into_inner().unwrap(),
                [(1, 2), (2, 2), (3, 2), (4, 2), (5, 2)]
            );
            let index = load(dir.path(), book.clone(), &use_index(tmp.path()).unwrap()).unwrap();
            assert_eq!(index.searcher.num_docs(), 5);
        }
    }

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
                &state,
                [Ok(PageInput {
                    path: "/page".into(),
                    text: name.into(),
                    ..Default::default()
                })],
                1,
                &|_, _| {},
                writer_plan(1, false),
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
