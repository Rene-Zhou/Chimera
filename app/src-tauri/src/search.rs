//! 后台检索任务。后台预建和用户搜索各一个工作线程，同一索引仅构建一次，进度可由主界面轮询。

use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, Weak, mpsc};
use std::time::{Duration, Instant};

use chimera_chm::encoding::{decode, detect_page_encoding};
use chimera_content::text::extract_text;
use chimera_index::{
    BookIndex, IndexError, MatchMode, PageInput, PageSourceError, Scope, SearchHit, SearchMatch,
    SearchQuery, Snippet, TocNodeId,
};
use chimera_locator::BookId;
use serde::{Deserialize, Serialize};

use crate::book::{Book, is_page, locator_path, validate_locator};
use crate::library::Library;
use crate::protocol::{Sessions, random_token};
use crate::{ApiError, ApiResult, SCHEMA_VERSION};

const MAX_LIMIT: usize = 200;
const AGENT_PAGE_LIMIT: usize = 8;
const MAX_HTML_BYTES: u64 = 16 * 1024 * 1024;
const MAX_JOBS: usize = 8;
const MAX_REPORT_BYTES: usize = 16 * 1024 * 1024;
const RESULT_TTL: Duration = Duration::from_secs(5 * 60);

#[cfg(debug_assertions)]
mod perf {
    use std::io::Write;
    use std::time::{Duration, Instant};

    pub(super) enum Metric {
        FirstIndex,
        IndexedSearch,
    }

    impl Metric {
        // 不接收书籍、查询、错误文本或自由格式的标签。
        pub(super) fn line(&self, elapsed: Option<Duration>) -> String {
            let label = match self {
                Self::FirstIndex => "first_index",
                Self::IndexedSearch => "indexed_search",
            };
            let value =
                elapsed.map_or_else(|| "failed".to_owned(), |d| d.as_micros().max(1).to_string());
            format!("CHIMERA_PERF {label} {value}")
        }
    }

    pub(super) fn start() -> Option<Instant> {
        (std::env::var("CHIMERA_PERF_LOG").as_deref() == Ok("1")).then(Instant::now)
    }

    // 只在确认样本符合条件后创建。提前返回、取消或工作线程展开均记为失败。
    pub(super) struct Sample {
        metric: Metric,
        started: Instant,
        pub(super) success: bool,
    }

    impl Sample {
        pub(super) fn new(metric: Metric, started: Instant) -> Self {
            Self {
                metric,
                started,
                success: false,
            }
        }
    }

    impl Drop for Sample {
        fn drop(&mut self) {
            let line = self
                .metric
                .line(self.success.then(|| self.started.elapsed()));
            let _ = writeln!(std::io::stderr().lock(), "{line}");
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum SearchScope {
    Session {
        session: String,
        toc_node: Option<TocNodeId>,
    },
    Library {
        session: Option<String>,
    },
}

#[derive(Deserialize)]
pub(crate) struct SearchInput {
    scope: SearchScope,
    query: String,
    exact: bool,
    limit: usize,
}

enum Target {
    Session {
        book: Arc<Book>,
        toc_node: Option<TocNodeId>,
        #[cfg(debug_assertions)]
        started: Option<Instant>,
    },
    Library(Vec<chimera_store::Book>),
}

#[derive(Clone, Serialize)]
pub(crate) struct SearchReport {
    schema_version: u32,
    groups: Vec<BookHits>,
    unavailable_books: Vec<BookId>,
}

#[derive(Clone, Serialize)]
struct BookHits {
    book: BookId,
    total_pages: usize,
    hits: Vec<PageHit>,
}

#[derive(Clone, Serialize)]
struct PageHit {
    #[serde(flatten)]
    summary: SearchHit,
    matches: Vec<SearchMatch>,
    matches_total: u32,
}

impl BookHits {
    fn new(book: &BookId, result: chimera_index::SearchResults) -> ApiResult<Self> {
        let hits = result
            .hits
            .into_iter()
            .map(|mut hit| {
                if let std::borrow::Cow::Owned(path) = locator_path(&hit.locator.path) {
                    hit.locator.path.clone_from(&path);
                    for item in &mut hit.matches {
                        item.locator.path.clone_from(&path);
                    }
                }
                hit
            })
            .filter(|hit| validate_locator(&hit.locator).is_ok())
            .map(|mut hit| {
                utf16_highlights(&mut hit.snippet)?;
                let mut matches = std::mem::take(&mut hit.matches);
                for item in &mut matches {
                    utf16_highlights(&mut item.snippet)?;
                }
                Ok(PageHit {
                    matches,
                    matches_total: hit.matches_total,
                    summary: hit,
                })
            })
            .collect::<ApiResult<_>>()?;
        Ok(Self {
            book: book.clone(),
            total_pages: result.total_pages,
            hits,
        })
    }
}

struct JsonSize(usize);

impl Write for JsonSize {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct ReportBudget(usize);

impl ReportBudget {
    fn take(&mut self, value: &impl Serialize) -> ApiResult<bool> {
        let mut size = JsonSize(1); // 预留数组分隔符。
        serde_json::to_writer(&mut size, value).map_err(|_| ApiError::Internal)?;
        let Some(remaining) = self.0.checked_sub(size.0) else {
            return Ok(false);
        };
        self.0 = remaining;
        Ok(true)
    }

    fn push_group(&mut self, report: &mut SearchReport, mut group: BookHits) -> ApiResult<bool> {
        let hits = std::mem::take(&mut group.hits);
        if !self.take(&group)? {
            return Ok(false);
        }
        for hit in hits {
            if !self.take(&hit)? {
                break;
            }
            group.hits.push(hit);
        }
        report.groups.push(group);
        Ok(true)
    }
}

fn utf16_highlights(snippet: &mut Snippet) -> ApiResult<()> {
    for (start, end) in &mut snippet.highlights {
        *start = utf16_offset(&snippet.text, *start)?;
        *end = utf16_offset(&snippet.text, *end)?;
    }
    Ok(())
}

fn utf16_offset(text: &str, byte_offset: usize) -> ApiResult<usize> {
    text.get(..byte_offset)
        .map(|prefix| prefix.encode_utf16().count())
        .ok_or(ApiError::Internal)
}

#[derive(Clone, Copy, Serialize)]
pub(crate) struct Progress {
    books_done: usize,
    books_total: usize,
    pages_done: usize,
    pages_total: usize,
}

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum Status {
    Running { progress: Progress },
    Finished { result: Arc<SearchReport> },
    Failed { error: ApiError },
    Cancelled,
}

impl Status {
    pub(crate) fn hit_books(&self) -> Vec<BookId> {
        match self {
            Self::Finished { result } => result
                .groups
                .iter()
                .filter(|g| !g.hits.is_empty())
                .map(|g| g.book.clone())
                .collect(),
            _ => vec![],
        }
    }

    pub(crate) fn for_books(&self, allowed: &std::collections::HashSet<BookId>) -> Self {
        let Self::Finished { result } = self else {
            return self.clone();
        };
        // 各书分数不可比较。先按报告顺序筛出首轮能入选的书，再逐轮分配剩余名额。
        let mut slots: Vec<_> = result
            .groups
            .iter()
            .filter(|group| !group.hits.is_empty() && allowed.contains(&group.book))
            .take(AGENT_PAGE_LIMIT)
            .map(|group| (group, 1))
            .collect();
        let mut remaining = AGENT_PAGE_LIMIT - slots.len();
        while remaining > 0 {
            let before = remaining;
            for (group, count) in &mut slots {
                if *count == group.hits.len() {
                    continue;
                }
                *count += 1;
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
            if remaining == before {
                break;
            }
        }
        let groups = slots
            .into_iter()
            .map(|(group, count)| BookHits {
                book: group.book.clone(),
                total_pages: group.total_pages,
                hits: group.hits[..count].to_vec(),
            })
            .collect();
        Self::Finished {
            result: Arc::new(SearchReport {
                schema_version: result.schema_version,
                groups,
                unavailable_books: Vec::new(),
            }),
        }
    }
}

struct Job {
    id: String,
    generation: u64,
    session: Option<String>,
    library_revision: Option<chimera_store::LibraryRevision>,
    status: Status,
    updated: Instant,
    cancelled: Arc<AtomicBool>,
    active: bool,
}

impl Job {
    fn cancel(&mut self) {
        if matches!(self.status, Status::Running { .. }) {
            self.cancelled.store(true, Ordering::Relaxed);
            self.status = Status::Cancelled;
            self.updated = Instant::now();
        }
    }

    fn visible(&self, generation: u64) -> bool {
        self.generation == generation
            && (matches!(self.status, Status::Running { .. })
                || self.updated.elapsed() < RESULT_TTL)
    }
}

#[derive(Default)]
pub(crate) struct Jobs(Mutex<VecDeque<Job>>);

impl Jobs {
    pub fn start(
        self: &Arc<Self>,
        request: SearchInput,
        sessions: &Sessions,
        library: &Library,
        generation: u64,
    ) -> ApiResult<String> {
        if request.query.trim().is_empty()
            || request.query.len() > 4096
            || request.query.chars().count() > 2000
            || request.limit > MAX_LIMIT
        {
            return Err(ApiError::InvalidInput);
        }
        let library_revision = matches!(request.scope, SearchScope::Library { .. })
            .then(|| library.search_revision())
            .transpose()?;
        let (target, owner, usage) = match &request.scope {
            SearchScope::Session { session, toc_node } => {
                #[cfg(debug_assertions)]
                let started = perf::start();
                let (source, usage) = library.session(session)?;
                (
                    Target::Session {
                        book: source.book.clone(),
                        toc_node: *toc_node,
                        #[cfg(debug_assertions)]
                        started,
                    },
                    Some(source),
                    usage,
                )
            }
            SearchScope::Library { session } => {
                let (books, usage) = library.snapshot()?;
                (
                    Target::Library(books),
                    session
                        .as_deref()
                        .map(|token| sessions.get(token))
                        .transpose()?,
                    usage,
                )
            }
        };
        let index_root = library.root().to_owned();
        let progress = Progress {
            books_done: 0,
            books_total: match &target {
                Target::Session { .. } => 1,
                Target::Library(books) => books.len(),
            },
            pages_done: 0,
            pages_total: 0,
        };
        let id = random_token()?;
        let cancelled = Arc::new(AtomicBool::new(false));
        sessions.while_current(generation, owner.as_deref(), || {
            let mut records = self.0.lock().map_err(|_| ApiError::Internal)?;
            if records.iter().any(|job| job.active) {
                return Err(ApiError::Busy);
            }
            records.retain(|job| job.visible(generation));
            if records.len() >= MAX_JOBS {
                records.pop_front();
            }
            records.push_back(Job {
                id: id.clone(),
                generation,
                library_revision,
                session: owner.as_ref().map(|source| source.token.clone()),
                status: Status::Running { progress },
                updated: Instant::now(),
                cancelled: cancelled.clone(),
                active: true,
            });
            Ok(())
        })?;

        let jobs = self.clone();
        let job_id = id.clone();
        let worker = {
            let jobs = jobs.clone();
            let job_id = job_id.clone();
            tauri::async_runtime::spawn_blocking(move || {
                run_search(
                    &target,
                    &usage,
                    request,
                    &index_root,
                    progress,
                    &cancelled,
                    |progress| {
                        jobs.update(&job_id, |job| {
                            if matches!(job.status, Status::Running { .. }) {
                                job.status = Status::Running { progress };
                            }
                        });
                    },
                )
            })
        };
        tauri::async_runtime::spawn(async move {
            let status = match worker.await {
                Ok(Ok(result)) => Status::Finished {
                    result: Arc::new(result),
                },
                Ok(Err(error)) => Status::Failed { error },
                Err(_) => Status::Failed {
                    error: ApiError::Internal,
                },
            };
            jobs.finish(&job_id, status);
        });
        Ok(id)
    }

    pub fn status(&self, id: &str, generation: u64) -> ApiResult<Status> {
        self.with_job(id, generation, |job| job.status.clone())
    }

    // 只从任务锁内复制快照。文件核验在锁外完成，普通搜索始终保留原结果。
    pub(crate) fn for_agent(
        &self,
        id: &str,
        generation: u64,
        session: Option<&str>,
    ) -> ApiResult<(Status, Option<chimera_store::LibraryRevision>)> {
        self.with_job(id, generation, |job| {
            if job.session.as_deref() != session
                || job.library_revision.is_some() != session.is_none()
            {
                return Err(ApiError::NotFound);
            }
            Ok((job.status.clone(), job.library_revision))
        })?
    }

    pub fn cancel(&self, id: &str, generation: u64) -> ApiResult<()> {
        self.with_job(id, generation, Job::cancel)
    }

    pub fn cancel_session(&self, token: &str) {
        self.cancel_matching(|job| job.session.as_deref() == Some(token));
    }

    pub fn cancel_window(&self, generation: u64) {
        self.cancel_matching(|job| job.generation == generation);
    }

    fn cancel_matching(&self, matches: impl Fn(&Job) -> bool) {
        if let Ok(mut records) = self.0.lock() {
            for job in records.iter_mut().filter(|job| matches(job)) {
                job.cancel();
            }
        }
    }

    fn with_job<T>(
        &self,
        id: &str,
        generation: u64,
        work: impl FnOnce(&mut Job) -> T,
    ) -> ApiResult<T> {
        let mut records = self.0.lock().map_err(|_| ApiError::Internal)?;
        records.retain(|job| job.active || job.visible(generation));
        records
            .iter_mut()
            .find(|job| job.id == id && job.visible(generation))
            .map(work)
            .ok_or(ApiError::NotFound)
    }

    fn finish(&self, id: &str, status: Status) {
        self.update(id, |job| {
            job.active = false;
            if matches!(job.status, Status::Running { .. }) {
                job.status = status;
                job.updated = Instant::now();
            }
        });
    }

    fn update(&self, id: &str, work: impl FnOnce(&mut Job)) {
        if let Ok(mut records) = self.0.lock()
            && let Some(job) = records.iter_mut().find(|job| job.id == id)
        {
            work(job);
        }
    }
}

fn check_cancelled(cancelled: &AtomicBool) -> ApiResult<()> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(ApiError::Cancelled);
    }
    Ok(())
}

fn run_search(
    target: &Target,
    usage: &crate::library::IndexUse,
    request: SearchInput,
    index_root: &Path,
    mut progress: Progress,
    cancelled: &AtomicBool,
    update: impl Fn(Progress) + Sync,
) -> ApiResult<SearchReport> {
    let mut query = SearchQuery {
        text: request.query,
        mode: if request.exact {
            MatchMode::ExactPhrase
        } else {
            MatchMode::Relevance
        },
        scope: Scope::Book,
        limit: request.limit,
    };
    let mut report = SearchReport {
        schema_version: SCHEMA_VERSION,
        groups: Vec::new(),
        unavailable_books: Vec::new(),
    };
    let mut budget = ReportBudget(MAX_REPORT_BYTES - 128); // 报告、状态与空数组的外层字段。

    #[cfg(debug_assertions)]
    let mut sample = None;
    check_cancelled(cancelled)?;
    match target {
        Target::Session {
            book,
            toc_node,
            #[cfg(debug_assertions)]
            started,
        } => {
            if let Some(id) = toc_node {
                if book.toc()?.nodes.get(*id as usize).is_none() {
                    return Err(ApiError::NotFound);
                }
                query.scope = Scope::TocSubtree(*id);
            }
            let ready = index_for(book, index_root, cancelled, &|done, total| {
                update(Progress {
                    pages_done: done,
                    pages_total: total,
                    ..progress
                });
            })?;
            #[cfg(debug_assertions)]
            if ready.cache_hit
                && let Some(started) = started
            {
                sample = Some(perf::Sample::new(perf::Metric::IndexedSearch, *started));
            }
            let result = find(ready.index, &query, cancelled)?;
            budget.push_group(&mut report, BookHits::new(&book.id, result)?)?;
        }
        Target::Library(books) => {
            for saved in books {
                check_cancelled(cancelled)?;
                update(progress);
                let result = match usage.open(saved) {
                    Ok(book) if book.id == saved.id => {
                        index_for(&book, index_root, cancelled, &|done, total| {
                            update(Progress {
                                pages_done: done,
                                pages_total: total,
                                ..progress
                            });
                        })
                        .and_then(|ready| find(ready.index, &query, cancelled))
                        .and_then(|result| BookHits::new(&book.id, result))
                    }
                    _ => Err(ApiError::NotFound),
                };
                match result {
                    Ok(group) => {
                        if !budget.push_group(&mut report, group)? {
                            break;
                        }
                    }
                    Err(ApiError::NotFound | ApiError::Book | ApiError::Io | ApiError::Search) => {
                        if !budget.take(&saved.id)? {
                            break;
                        }
                        report.unavailable_books.push(saved.id.clone());
                    }
                    Err(error) => return Err(error),
                }
                progress.books_done += 1;
            }
        }
    }
    check_cancelled(cancelled)?;
    #[cfg(debug_assertions)]
    if let Some(mut sample) = sample {
        sample.success = true;
    }
    Ok(report)
}

// 单独的队列不占用用户搜索任务。队列只保留弱引用，关闭后不再为排队的书读盘。
#[derive(Clone)]
pub(crate) struct Warmup(mpsc::SyncSender<WarmRequest>);

enum WarmRequest {
    Book(Weak<Book>),
    #[cfg(test)]
    Barrier(mpsc::Sender<()>),
}

impl Warmup {
    pub fn new(library: Library) -> io::Result<Self> {
        let (tx, rx) = mpsc::sync_channel(64);
        std::thread::Builder::new()
            .name("chimera-index".into())
            .spawn(move || {
                for request in rx {
                    match request {
                        WarmRequest::Book(weak) => {
                            if let Some(book) = weak.upgrade()
                                && let Ok(Some(_usage)) = library.warming(&book.id)
                            {
                                // 预建失败不妨碍阅读，实际搜索时重试并显示错误。
                                let cancelled = AtomicBool::new(false);
                                let _ = index_for(&book, library.root(), &cancelled, &|_, _| {
                                    // 预建线程是最后一个持有者时，该打开实例的全部标签都已关闭。
                                    if Arc::strong_count(&book) == 1 {
                                        cancelled.store(true, Ordering::Relaxed);
                                    }
                                });
                            }
                        }
                        #[cfg(test)]
                        WarmRequest::Barrier(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })?;
        Ok(Self(tx))
    }

    pub fn enqueue(&self, book: &Arc<Book>) {
        let _ = self.0.try_send(WarmRequest::Book(Arc::downgrade(book)));
    }
}

// 只在登记和更新进度时持锁。不同书可同时预建与检索，取消不依赖构建线程退出。
type Builds = HashMap<PathBuf, (usize, usize)>;
static BUILDS: LazyLock<Mutex<Builds>> = LazyLock::new(Mutex::default);
static FINISHED: Condvar = Condvar::new();

struct BuildGuard<'a>(&'a Path);

impl<'a> BuildGuard<'a> {
    fn acquire(
        dir: &'a Path,
        cancelled: &AtomicBool,
        progress: chimera_index::Progress<'_>,
    ) -> ApiResult<Self> {
        let mut last = (0, 0);
        loop {
            check_cancelled(cancelled)?;
            let mut builds = BUILDS.lock().map_err(|_| ApiError::Internal)?;
            let Some(&current) = builds.get(dir) else {
                builds.insert(dir.to_owned(), (0, 0));
                return Ok(Self(dir));
            };
            if current != last {
                drop(builds);
                progress(current.0, current.1);
                last = current;
            } else {
                drop(
                    FINISHED
                        .wait_timeout(builds, Duration::from_millis(32))
                        .map_err(|_| ApiError::Internal)?,
                );
            }
        }
    }

    fn report(&self, done: usize, total: usize) {
        if let Ok(mut builds) = BUILDS.lock()
            && let Some(current) = builds.get_mut(self.0)
        {
            *current = (done, total);
        }
    }
}

impl Drop for BuildGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut builds) = BUILDS.lock() {
            builds.remove(self.0);
        }
        FINISHED.notify_all();
    }
}

struct ReadyIndex {
    index: BookIndex,
    #[cfg(debug_assertions)]
    cache_hit: bool,
}

fn index_for(
    book: &Book,
    index_root: &Path,
    cancelled: &AtomicBool,
    progress: chimera_index::Progress<'_>,
) -> ApiResult<ReadyIndex> {
    check_cancelled(cancelled)?;
    let dir = index_directory(index_root, &book.id)?;
    let cached = || {
        BookIndex::open(&dir)
            .map(|index| index.filter(|i| i.book() == &book.id))
            .map_err(|_| ApiError::Search)
    };
    if let Some(index) = cached()? {
        return Ok(ReadyIndex {
            index,
            #[cfg(debug_assertions)]
            cache_hit: true,
        });
    }
    let guard = BuildGuard::acquire(&dir, cancelled, progress)?;
    check_cancelled(cancelled)?;
    // 等待其他构建后才命中的查询同样不属于热索引样本。
    let index = if let Some(index) = cached()? {
        index
    } else {
        #[cfg(debug_assertions)]
        let mut sample = perf::start().map(|t| perf::Sample::new(perf::Metric::FirstIndex, t));
        let index = build(book, &dir, cancelled, &|done, total| {
            guard.report(done, total);
            progress(done, total);
        })?;
        #[cfg(debug_assertions)]
        if let Some(sample) = &mut sample {
            sample.success = true;
        }
        index
    };
    Ok(ReadyIndex {
        index,
        #[cfg(debug_assertions)]
        cache_hit: false,
    })
}

fn find(
    index: BookIndex,
    query: &SearchQuery,
    cancelled: &AtomicBool,
) -> ApiResult<chimera_index::SearchResults> {
    check_cancelled(cancelled)?;
    index.search(query).map_err(|error| match error {
        IndexError::InvalidQuery(_) => ApiError::InvalidInput,
        _ => ApiError::Search,
    })
}

fn index_directory(root: &Path, book: &BookId) -> ApiResult<PathBuf> {
    std::fs::create_dir_all(root)?;
    let root = root.canonicalize()?;
    let parent = root.join("indexes");
    let dir = parent.join(book.as_str());
    for path in [&parent, &dir] {
        match std::fs::create_dir(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        if !path.symlink_metadata()?.file_type().is_dir() || path.canonicalize()? != *path {
            return Err(ApiError::InvalidInput);
        }
    }
    Ok(dir)
}

fn build(
    book: &Book,
    dir: &Path,
    cancelled: &AtomicBool,
    progress: chimera_index::Progress<'_>,
) -> ApiResult<BookIndex> {
    let toc = book.toc()?;
    let mut entries: Vec<_> = book
        .chm
        .container()
        .entries()
        .iter()
        .filter(|entry| is_page(entry))
        .collect();
    entries.sort_unstable_by_key(|entry| (entry.offset, &entry.path));
    let count = entries.len();
    progress(0, count);
    let pages = entries.into_iter().map(|entry| {
        if cancelled.load(Ordering::Relaxed) {
            return Err(PageSourceError {
                path: String::new(),
                message: "cancelled".into(),
            });
        }
        let bytes = book
            .chm
            .container()
            .read_range(entry, 0..entry.length.min(MAX_HTML_BYTES))
            .map_err(|error| PageSourceError {
                path: entry.path.clone(),
                message: error.to_string(),
            })?;
        let encoding = detect_page_encoding(&bytes, book.document_encoding);
        let page = extract_text(&decode(&bytes, encoding));
        let (toc_ancestors, section_path) = toc.sections(&entry.path);
        let title = section_path
            .last()
            .filter(|title| !title.is_empty())
            .cloned()
            .or(page.title)
            .unwrap_or_else(|| entry.path.rsplit('/').next().unwrap_or(&entry.path).into());
        Ok(PageInput {
            path: entry.path.clone(),
            title,
            headings: page.headings,
            text: page.text,
            toc_ancestors,
            section_path,
        })
    });
    // 在最后一次读取之后复核原句柄。用来源错误中止临时构建，不覆盖已发布的快照。
    let verify = std::iter::once_with(|| {
        (cancelled.load(Ordering::Relaxed) || !book.source_unchanged()).then(|| {
            Err(PageSourceError {
                path: String::new(),
                message: "构建已取消或源文件已更改".into(),
            })
        })
    });
    let result = BookIndex::create(
        dir,
        book.id.clone(),
        pages.chain(verify.flatten()),
        count,
        progress,
    );
    check_cancelled(cancelled)?;
    result.map_err(|_| ApiError::Search)
}

#[cfg(test)]
pub(crate) fn wire_sample(book: &BookId) -> [Status; 4] {
    let mut hit = SearchHit {
        book: book.clone(),
        path: "/index.htm".into(),
        title: "Sample".into(),
        section_path: vec!["Chapter".into()],
        snippet: chimera_index::Snippet {
            text: "中😀word".into(),
            highlights: vec![(7, 11)],
        },
        locator: chimera_locator::Locator {
            quote: Some(chimera_locator::TextQuote {
                exact: "word".into(),
                prefix: String::new(),
                suffix: String::new(),
            }),
            ..chimera_locator::Locator::page(book.clone(), "/index.htm")
        },
        match_count: 2,
        matches: vec![],
        matches_total: 2,
        score: 2.5,
    };
    hit.matches = vec![
        SearchMatch {
            snippet: hit.snippet.clone(),
            locator: chimera_locator::Locator {
                quote: Some(chimera_locator::TextQuote {
                    exact: "word".into(),
                    prefix: "中😀".into(),
                    suffix: "甲🦀word".into(),
                }),
                ..hit.locator.clone()
            },
        },
        SearchMatch {
            snippet: Snippet {
                text: "甲🦀word".into(),
                highlights: vec![(7, 11)],
            },
            locator: chimera_locator::Locator {
                quote: Some(chimera_locator::TextQuote {
                    exact: "word".into(),
                    prefix: "中😀word甲🦀".into(),
                    suffix: String::new(),
                }),
                ..hit.locator.clone()
            },
        },
    ];
    [
        Status::Running {
            progress: Progress {
                books_done: 0,
                books_total: 2,
                pages_done: 1,
                pages_total: 3,
            },
        },
        Status::Finished {
            result: Arc::new(SearchReport {
                schema_version: SCHEMA_VERSION,
                groups: vec![
                    BookHits::new(
                        book,
                        chimera_index::SearchResults {
                            total_pages: 2,
                            hits: vec![hit],
                        },
                    )
                    .unwrap(),
                ],
                unavailable_books: vec!["11".repeat(32).parse().unwrap()],
            }),
        },
        Status::Failed {
            error: ApiError::Internal,
        },
        Status::Cancelled,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // 用 A 层跨书样本的匹配页模拟多卷书，每卷沿用相同的页名。
    fn agent_report(counts: &[usize]) -> Arc<SearchReport> {
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/chm-src/cross-book-b/expected.json"
        ))
        .unwrap();
        let paths = expected["search"][0]["expect_paths"].as_array().unwrap();
        let groups = counts
            .iter()
            .enumerate()
            .map(|(i, &count)| {
                let book = BookId::from_content(format!("volume-{i}").as_bytes());
                let [_, Status::Finished { result }, ..] = wire_sample(&book) else {
                    unreachable!()
                };
                let hits = paths
                    .iter()
                    .cycle()
                    .take(count)
                    .enumerate()
                    .map(|(rank, path)| {
                        let mut hit = result.groups[0].hits[0].clone();
                        let path = format!("/{}{}", rank / paths.len(), path.as_str().unwrap());
                        hit.summary.path.clone_from(&path);
                        for item in &mut hit.matches {
                            item.locator.path.clone_from(&path);
                        }
                        hit.summary.locator.path = path;
                        hit
                    })
                    .collect();
                BookHits {
                    book,
                    total_pages: count,
                    hits,
                }
            })
            .collect();
        Arc::new(SearchReport {
            schema_version: SCHEMA_VERSION,
            groups,
            unavailable_books: vec![BookId::from_content(b"missing")],
        })
    }

    #[test]
    fn agent_search_shares_slots_after_authorization_and_keeps_ranked_prefixes() {
        let original = agent_report(&[8, 8, 0, 1, 8]);
        let status = Status::Finished {
            result: original.clone(),
        };
        let mut allowed = status
            .hit_books()
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        allowed.remove(&original.groups[1].book);
        allowed.insert(original.groups[2].book.clone());
        let Status::Finished { result } = status.for_books(&allowed) else {
            unreachable!()
        };
        assert!(result.unavailable_books.is_empty());
        assert_eq!(result.groups.len(), 3);
        for (group, (index, count)) in result.groups.iter().zip([(0, 4), (3, 1), (4, 3)]) {
            let source = &original.groups[index];
            assert_eq!(group.book, source.book);
            assert_eq!(group.total_pages, source.total_pages);
            assert_eq!(
                serde_json::json!(group.hits),
                serde_json::json!(source.hits[..count])
            );
        }
        assert_eq!(original.groups[0].hits.len(), 8);
    }

    #[test]
    fn agent_search_caps_books_in_report_order_and_handles_sparse_results() {
        for (counts, expected) in [
            (&[2; 9][..], &[1; 8][..]),
            (&[8][..], &[8][..]),
            (&[2, 1][..], &[2, 1][..]),
            (&[0][..], &[][..]),
        ] {
            let status = Status::Finished {
                result: agent_report(counts),
            };
            let books = status.hit_books();
            let selected = status.for_books(&books.iter().cloned().collect());
            assert_eq!(selected.hit_books(), &books[..expected.len()]);
            let Status::Finished { result } = selected else {
                unreachable!()
            };
            let sizes: Vec<_> = result.groups.iter().map(|group| group.hits.len()).collect();
            assert_eq!(sizes, expected);
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    fn perf_lines_only_contain_fixed_labels_and_positive_microseconds_or_failure() {
        use perf::Metric::{FirstIndex, IndexedSearch};
        assert_eq!(
            FirstIndex.line(Some(Duration::ZERO)),
            "CHIMERA_PERF first_index 1"
        );
        assert_eq!(
            IndexedSearch.line(Some(Duration::from_nanos(999))),
            "CHIMERA_PERF indexed_search 1"
        );
        assert_eq!(
            IndexedSearch.line(Some(Duration::from_micros(1234))),
            "CHIMERA_PERF indexed_search 1234"
        );
        assert_eq!(FirstIndex.line(None), "CHIMERA_PERF first_index failed");
        assert_eq!(
            IndexedSearch.line(None),
            "CHIMERA_PERF indexed_search failed"
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn only_an_initial_cache_hit_qualifies_for_indexed_search() {
        let root = tempfile::tempdir().unwrap();
        let book = crate::tests::sample("basic-utf8.chm");
        let cancelled = AtomicBool::new(false);
        let load = || index_for(&book, root.path(), &cancelled, &|_, _| {}).unwrap();
        assert!(!load().cache_hit);
        assert!(load().cache_hit);
    }

    #[test]
    fn session_search_retries_cancelled_build_then_uses_the_published_index() {
        let root = tempfile::tempdir().unwrap();
        let book = crate::tests::sample("basic-utf8.chm");
        let cancelled = AtomicBool::new(false);
        let interrupted = index_for(&book, root.path(), &cancelled, &|_, _| {
            cancelled.store(true, Ordering::Relaxed);
        });
        assert!(matches!(interrupted, Err(ApiError::Cancelled)));
        let sessions = Arc::new(Sessions::default());
        let session = sessions.open(book, 0, None).unwrap();
        let store = Arc::new(chimera_store::Store::open(Path::new(":memory:")).unwrap());
        let library = Library::new(store, sessions.clone(), root.path().to_owned());
        let jobs = Arc::new(Jobs::default());
        let search = |query: String| {
            let request = SearchInput {
                scope: SearchScope::Session {
                    session: session.token.clone(),
                    toc_node: None,
                },
                query,
                exact: true,
                limit: 1,
            };
            let id = jobs.start(request, &sessions, &library, 0).unwrap();
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                match jobs.status(&id, 0).unwrap() {
                    Status::Running { .. } => {
                        assert!(Instant::now() < deadline, "本书检索超时");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    status => break status,
                }
            }
        };
        for _ in 0..2 {
            let Status::Finished { result } = search("brass shutter".into()) else {
                panic!("本书检索失败");
            };
            assert_eq!(result.groups[0].hits[0].summary.path, "/beacon.htm");
        }
        assert!(matches!(
            search("x".repeat(513)),
            Status::Failed {
                error: ApiError::InvalidInput
            }
        ));
    }

    #[test]
    fn report_budget_keeps_counts_and_ranked_prefix() {
        let book = BookId::from_content(b"budget");
        let mut report = SearchReport {
            schema_version: SCHEMA_VERSION,
            groups: Vec::new(),
            unavailable_books: Vec::new(),
        };
        let [_, Status::Finished { result }, ..] = wire_sample(&book) else {
            panic!("missing search report");
        };
        let mut group = result.groups[0].clone();
        let mut tail = group.hits[0].clone();
        tail.summary.title = "很长".repeat(1_024);
        group.hits.push(tail);
        let limit = serde_json::to_vec(&*result).unwrap().len() + 128;
        let mut budget = ReportBudget(limit - 128);
        assert!(budget.push_group(&mut report, group).unwrap());
        assert_eq!(report.groups[0].total_pages, result.groups[0].total_pages);
        assert_eq!(report.groups[0].hits.len(), 1);
        assert!(serde_json::to_vec(&report).unwrap().len() <= limit);
    }
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn build_waits_only_for_the_same_book_and_can_be_cancelled() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        let flag = AtomicBool::new(false);
        let guard = BuildGuard::acquire(&a, &flag, &|_, _| {}).unwrap();
        guard.report(2, 3);
        let _independent = BuildGuard::acquire(&b, &flag, &|_, _| {}).unwrap();
        let waiting = BuildGuard::acquire(&a, &flag, &|done, total| {
            assert_eq!((done, total), (2, 3));
            flag.store(true, Ordering::Relaxed);
        });
        assert!(waiting.is_err());
        drop(guard);
        flag.store(false, Ordering::Relaxed);
        assert!(BuildGuard::acquire(&a, &flag, &|_, _| {}).is_ok());
    }

    #[test]
    fn opening_a_book_builds_the_index_before_the_first_query() {
        let cache = tempfile::tempdir().unwrap();
        let book = crate::tests::sample("basic-utf8.chm");
        let sessions = Arc::new(Sessions::default());
        sessions.open(book.clone(), 0, None).unwrap();
        let store = Arc::new(chimera_store::Store::open(Path::new(":memory:")).unwrap());
        let library = Library::new(store, sessions, cache.path().to_owned());
        library.register(book.saved(true).unwrap()).unwrap();
        let warmup = Warmup::new(library).unwrap();
        warmup.enqueue(&book);
        warmup.enqueue(&book);
        let (tx, rx) = std::sync::mpsc::channel();
        warmup.0.send(WarmRequest::Barrier(tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(20)).unwrap();
        let dir = index_directory(cache.path(), &book.id).unwrap();
        assert_eq!(BookIndex::open(&dir).unwrap().unwrap().book(), &book.id);
        index_for(&book, cache.path(), &AtomicBool::new(false), &|_, _| {
            panic!("重复建索引")
        })
        .unwrap();
    }

    #[test]
    fn builds_and_reuses_index_with_toc_scope() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/chm-built/chmcmd/basic-utf8.chm");
        let book = Book::open(&file).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let chapter = book
            .toc()
            .unwrap()
            .nodes
            .iter()
            .find(|node| node.path.as_deref() == Some("/beacon.htm"))
            .unwrap()
            .id;
        let progress = AtomicUsize::new(0);
        let cancelled = AtomicBool::new(false);
        let ready = index_for(&book, cache.path(), &cancelled, &|done, _| {
            progress.store(done, Ordering::Relaxed);
        })
        .unwrap();
        let result = find(
            ready.index,
            &SearchQuery {
                text: "brass shutter".into(),
                mode: MatchMode::ExactPhrase,
                scope: Scope::TocSubtree(chapter),
                limit: 10,
            },
            &cancelled,
        )
        .unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), 3);
        assert_eq!(result.total_pages, 1);
        assert_eq!(result.hits[0].path, "/beacon.htm");
        let index = BookIndex::open(&index_directory(cache.path(), &book.id).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(index.book(), &book.id);
    }

    #[test]
    fn search_results_only_return_valid_ipc_locators() {
        use crate::book::validate_locator;

        let cache = tempfile::tempdir().unwrap();
        let book = BookId::from_content(b"bounded-search");
        let text = format!("🎲a{marks}a{marks}a", marks = "\u{301}".repeat(5_000));
        let pages: Vec<_> = [
            "/index.htm".to_owned(),
            "/_CHIMERA/hidden.htm".to_owned(),
            format!("/{}.htm", "甲".repeat(2_000)),
        ]
        .into_iter()
        .map(|path| PageInput {
            path,
            text: text.clone(),
            ..Default::default()
        })
        .collect();
        let index = BookIndex::create(
            &cache.path().join("index"),
            book.clone(),
            pages.into_iter().map(Ok),
            3,
            &|_, _| {},
        )
        .unwrap();
        let results = index
            .search(&SearchQuery {
                text: "aa".into(),
                mode: MatchMode::ExactPhrase,
                scope: Scope::Book,
                limit: 3,
            })
            .unwrap();
        let group = BookHits::new(&book, results).unwrap();
        assert_eq!(group.total_pages, 3);
        assert_eq!(group.hits.len(), 1);
        let hit = &group.hits[0];
        assert_eq!(hit.summary.path, "/index.htm");
        validate_locator(&hit.summary.locator).unwrap();
        assert_eq!(hit.matches.len(), 2);
        for occurrence in &hit.matches {
            validate_locator(&occurrence.locator).unwrap();
            let (start, end) = occurrence.snippet.highlights[0];
            let highlight = String::from_utf16(
                &occurrence.snippet.text.encode_utf16().collect::<Vec<_>>()[start..end],
            )
            .unwrap();
            assert!(highlight.starts_with("a\u{301}"));
        }
    }

    #[test]
    fn library_search_groups_real_books_and_limits_each_group() {
        let fixtures =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/chm-built/chmcmd");
        let store = chimera_store::Store::open(Path::new(":memory:")).unwrap();
        let cache = tempfile::tempdir().unwrap();
        let mut ids = Vec::new();
        for sample in ["cross-book-a.chm", "cross-book-b.chm"] {
            let book = Book::open(&fixtures.join(sample)).unwrap();
            store.upsert_book(&book.saved(false).unwrap()).unwrap();
            ids.push(book.id);
        }

        let sessions = Arc::new(Sessions::new(false));
        let library = Library::new(Arc::new(store), sessions.clone(), cache.path().to_owned());
        let generation = sessions.generation().unwrap();
        let jobs = Arc::new(Jobs::default());
        let search = |limit, timeout: Duration| {
            let id = jobs
                .start(
                    SearchInput {
                        scope: SearchScope::Library { session: None },
                        query: "port".into(),
                        exact: true,
                        limit,
                    },
                    &sessions,
                    &library,
                    generation,
                )
                .unwrap();
            let deadline = Instant::now() + timeout;
            loop {
                match jobs.status(&id, generation).unwrap() {
                    Status::Finished { result } => break result,
                    Status::Running { progress } => {
                        assert!(
                            Instant::now() < deadline,
                            "书库检索超时（limit={limit}），已完成 {}/{} 本，当前书 {}/{} 页",
                            progress.books_done,
                            progress.books_total,
                            progress.pages_done,
                            progress.pages_total
                        );
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Status::Failed { error } => panic!("书库检索失败（limit={limit}）{error:?}"),
                    Status::Cancelled => panic!("书库检索被取消（limit={limit}）"),
                }
            }
        };

        // 冷启动要串行发布两本书，慢盘上逐文件同步可能跨过 10 秒。复用缓存仍用原上限。
        let all = search(2, Duration::from_secs(20));
        let capped = search(1, Duration::from_secs(10));
        for report in [&all, &capped] {
            assert!(report.unavailable_books.is_empty());
            assert_eq!(report.groups.len(), 2);
        }
        for id in ids {
            let full = all.groups.iter().find(|group| group.book == id).unwrap();
            let limited = capped.groups.iter().find(|group| group.book == id).unwrap();
            assert_eq!(full.total_pages, 2);
            assert_eq!(limited.total_pages, 2);
            assert_eq!(limited.hits.len(), 1);
            assert_eq!(limited.hits[0].summary.path, full.hits[0].summary.path);
            let mut paths: Vec<_> = full
                .hits
                .iter()
                .map(|hit| {
                    assert_eq!(hit.summary.book, id);
                    assert_eq!(hit.summary.locator.book, id);
                    hit.summary.path.as_str()
                })
                .collect();
            paths.sort_unstable();
            assert_eq!(paths, ["/chapter.htm", "/index.htm"]);
        }
    }

    #[test]
    fn cancelled_jobs_stay_terminal_and_expire_for_the_owning_window() {
        let jobs = Jobs::default();
        let flag = Arc::new(AtomicBool::new(false));
        jobs.0.lock().unwrap().push_back(Job {
            id: "job".into(),
            generation: 7,
            session: Some("owner".into()),
            library_revision: None,
            status: Status::Running {
                progress: Progress {
                    books_done: 0,
                    books_total: 1,
                    pages_done: 0,
                    pages_total: 0,
                },
            },
            updated: Instant::now(),
            cancelled: flag.clone(),
            active: true,
        });
        assert!(matches!(jobs.status("job", 8), Err(ApiError::NotFound)));
        jobs.cancel_session("other");
        assert!(matches!(jobs.status("job", 7), Ok(Status::Running { .. })));
        jobs.cancel_session("owner");
        assert!(flag.load(Ordering::Relaxed));
        assert!(matches!(jobs.status("job", 7), Ok(Status::Cancelled)));
        jobs.finish(
            "job",
            Status::Failed {
                error: ApiError::Internal,
            },
        );
        assert!(matches!(jobs.status("job", 7), Ok(Status::Cancelled)));
        jobs.update("job", |job| job.updated -= RESULT_TTL);
        assert!(matches!(jobs.status("job", 7), Err(ApiError::NotFound)));
        assert!(jobs.0.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;

    #[test]
    fn in_place_edits_during_build_cannot_publish_under_the_previous_hash() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.chm");
        let original = crate::tests::sample("basic-utf8.chm");
        std::fs::copy(&original.file, &source).unwrap();
        let book = Book::open(&source).unwrap();
        let dir = index_directory(temp.path(), &book.id).unwrap();
        let result = build(&book, &dir, &AtomicBool::new(false), &|done, total| {
            if done == total {
                // 页已读完，原地修改 ITSF 时间戳，文件长度不变。
                let mut bytes = std::fs::read(&source).unwrap();
                bytes[16] ^= 1;
                std::fs::write(&source, bytes).unwrap();
            }
        });
        assert!(result.is_err());
        assert!(BookIndex::open(&dir).unwrap().is_none());
    }

    #[test]
    fn pending_search_and_queued_warmup_cannot_resurrect_removed_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Arc::new(chimera_store::Store::open(Path::new(":memory:")).unwrap());
        let sessions = Arc::new(Sessions::default());
        let library =
            Library::start(store.clone(), sessions.clone(), tmp.path().to_owned()).unwrap();
        let book = crate::tests::sample("basic-utf8.chm");
        let session = sessions.open(book.clone(), 0, None).unwrap();
        library.register(book.saved(true).unwrap()).unwrap();
        let dir = index_directory(tmp.path(), &book.id).unwrap();
        let guard = BuildGuard::acquire(&dir, &AtomicBool::new(false), &|_, _| {}).unwrap();
        let jobs = Arc::new(Jobs::default());
        let id = jobs
            .start(
                SearchInput {
                    scope: SearchScope::Library { session: None },
                    query: "brass shutter".into(),
                    exact: true,
                    limit: 1,
                },
                &sessions,
                &library,
                0,
            )
            .unwrap();
        let warmup = Warmup::new(library.clone()).unwrap();
        warmup.enqueue(&book);
        library.remove(&book.id).unwrap();
        sessions.close(&session.token).unwrap();
        library.retry();
        assert_eq!(
            store.pending_index_cleanup().unwrap(),
            [book.id.clone()].into()
        );
        drop(guard);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            match jobs.status(&id, 0).unwrap() {
                Status::Finished { result } => {
                    assert_eq!(result.groups[0].book, book.id);
                    assert_eq!(result.groups[0].total_pages, 1);
                    break;
                }
                Status::Running { .. } if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => panic!("书库快照检索未完成"),
            }
        }
        while !store.pending_index_cleanup().unwrap().is_empty() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        // 此时旧会话仍有强引用，预建线程不能只凭 Weak::upgrade 复活已删索引。
        warmup.enqueue(&book);
        let (tx, rx) = mpsc::channel();
        warmup.0.send(WarmRequest::Barrier(tx)).unwrap();
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(BookIndex::open(&dir).unwrap().is_none());
    }
}
