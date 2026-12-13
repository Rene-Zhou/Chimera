//! 后台检索任务。每个进程至多并行构建一个索引，进度可由主界面轮询。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chimera_chm::encoding::{decode, detect_page_encoding};
use chimera_content::text::extract_text;
use chimera_index::{
    BookIndex, IndexError, MatchMode, PageInput, PageSourceError, Scope, SearchHit, SearchMatch,
    SearchQuery, Snippet, TocNodeId,
};
use chimera_locator::BookId;
use serde::{Deserialize, Serialize};

use crate::book::{Book, is_page};
use crate::protocol::{Session, Sessions, random_token};
use crate::{ApiError, ApiResult, SCHEMA_VERSION};

const MAX_LIMIT: usize = 200;
const MAX_HTML_BYTES: u64 = 16 * 1024 * 1024;
const MAX_JOBS: usize = 8;
const RESULT_TTL: Duration = Duration::from_secs(5 * 60);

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
    Session(Arc<Book>, Option<TocNodeId>),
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

struct Job {
    id: String,
    generation: u64,
    session: Option<String>,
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
        store: &chimera_store::Store,
        index_root: PathBuf,
        generation: u64,
    ) -> ApiResult<String> {
        if request.query.trim().is_empty()
            || request.query.len() > 4096
            || request.query.chars().count() > 2000
            || request.limit > MAX_LIMIT
        {
            return Err(ApiError::InvalidInput);
        }
        let (target, owner): (Target, Option<Arc<Session>>) = match &request.scope {
            SearchScope::Session { session, toc_node } => {
                let source = sessions.get(session)?;
                (
                    Target::Session(source.book.clone(), *toc_node),
                    Some(source),
                )
            }
            SearchScope::Library { session } => (
                Target::Library(store.books()?),
                session
                    .as_deref()
                    .map(|token| sessions.get(token))
                    .transpose()?,
            ),
        };
        let progress = Progress {
            books_done: 0,
            books_total: match &target {
                Target::Session(..) => 1,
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

    check_cancelled(cancelled)?;
    match target {
        Target::Session(book, toc_node) => {
            if let Some(id) = toc_node {
                if book.toc()?.nodes.get(*id as usize).is_none() {
                    return Err(ApiError::NotFound);
                }
                query.scope = Scope::TocSubtree(*id);
            }
            let result = find(book, index_root, &query, cancelled, &|done, total| {
                update(Progress {
                    pages_done: done,
                    pages_total: total,
                    ..progress
                });
            })?;
            report.groups.push(BookHits::new(&book.id, result)?);
        }
        Target::Library(books) => {
            for saved in books {
                check_cancelled(cancelled)?;
                update(progress);
                let result = match Book::open(&saved.path) {
                    Ok(book) if book.id == saved.id => {
                        find(&book, index_root, &query, cancelled, &|done, total| {
                            update(Progress {
                                pages_done: done,
                                pages_total: total,
                                ..progress
                            });
                        })
                        .and_then(|result| BookHits::new(&book.id, result))
                    }
                    _ => Err(ApiError::NotFound),
                };
                match result {
                    Ok(group) => report.groups.push(group),
                    Err(ApiError::NotFound | ApiError::Book | ApiError::Io | ApiError::Search) => {
                        report.unavailable_books.push(saved.id.clone());
                    }
                    Err(error) => return Err(error),
                }
                progress.books_done += 1;
            }
        }
    }
    check_cancelled(cancelled)?;
    Ok(report)
}

fn find(
    book: &Book,
    index_root: &Path,
    query: &SearchQuery,
    cancelled: &AtomicBool,
    progress: chimera_index::Progress<'_>,
) -> ApiResult<chimera_index::SearchResults> {
    check_cancelled(cancelled)?;
    let dir = index_directory(index_root, &book.id)?;
    let index = match BookIndex::open(&dir).map_err(|_| ApiError::Search)? {
        Some(index) if index.book() == &book.id => index,
        _ => build(book, &dir, cancelled, progress)?,
    };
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
    let result = BookIndex::create(dir, book.id.clone(), pages, count, progress);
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
    use std::sync::atomic::{AtomicUsize, Ordering};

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
        let result = find(
            &book,
            cache.path(),
            &SearchQuery {
                text: "brass shutter".into(),
                mode: MatchMode::ExactPhrase,
                scope: Scope::TocSubtree(chapter),
                limit: 10,
            },
            &AtomicBool::new(false),
            &|done, _| {
                progress.store(done, Ordering::Relaxed);
            },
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

        let sessions = Sessions::new(false);
        let generation = sessions.generation().unwrap();
        let jobs = Arc::new(Jobs::default());
        let search = |limit| {
            let id = jobs
                .start(
                    SearchInput {
                        scope: SearchScope::Library { session: None },
                        query: "port".into(),
                        exact: true,
                        limit,
                    },
                    &sessions,
                    &store,
                    cache.path().to_owned(),
                    generation,
                )
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match jobs.status(&id, generation).unwrap() {
                    Status::Finished { result } => break result,
                    Status::Running { .. } if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    _ => panic!("合成样本的书库检索未完成"),
                }
            }
        };

        let all = search(2);
        let capped = search(1);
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
