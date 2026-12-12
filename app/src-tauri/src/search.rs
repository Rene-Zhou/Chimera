//! 后台检索任务。每个进程至多并行构建一个索引，进度可由主界面轮询。

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chimera_chm::encoding::{decode, detect_page_encoding};
use chimera_content::text::extract_text;
use chimera_index::{
    BookIndex, IndexError, MatchMode, PageInput, PageSourceError, Scope, SearchHit, SearchQuery,
    TocNodeId,
};
use chimera_locator::BookId;
use serde::{Deserialize, Serialize};

use crate::book::{Book, is_page};
use crate::protocol::{Sessions, random_token};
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
    Library,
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
    book: Option<BookId>,
    total_pages: usize,
    hits: Vec<SearchHit>,
    unavailable_books: Vec<BookId>,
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
}

struct Job {
    id: String,
    status: Status,
    updated: Instant,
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
    ) -> ApiResult<String> {
        if request.query.trim().is_empty()
            || request.query.len() > 4096
            || request.limit > MAX_LIMIT
        {
            return Err(ApiError::InvalidInput);
        }
        let target = match request.scope {
            SearchScope::Session {
                ref session,
                toc_node,
            } => Target::Session(sessions.get(session)?.book.clone(), toc_node),
            SearchScope::Library => Target::Library(store.books()?),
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
        {
            let mut records = self.0.lock().map_err(|_| ApiError::Internal)?;
            if records
                .iter()
                .any(|job| matches!(job.status, Status::Running { .. }))
            {
                return Err(ApiError::Busy);
            }
            records.retain(|job| job.updated.elapsed() < RESULT_TTL);
            if records.len() >= MAX_JOBS {
                records.pop_front();
            }
            records.push_back(Job {
                id: id.clone(),
                status: Status::Running { progress },
                updated: Instant::now(),
            });
        }

        let jobs = self.clone();
        let job_id = id.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let status = match run_search(&target, request, &index_root, progress, |progress| {
                jobs.update(&job_id, Status::Running { progress });
            }) {
                Ok(result) => Status::Finished {
                    result: Arc::new(result),
                },
                Err(error) => Status::Failed { error },
            };
            jobs.update(&job_id, status);
        });
        Ok(id)
    }

    pub fn status(&self, id: &str) -> ApiResult<Status> {
        self.0
            .lock()
            .map_err(|_| ApiError::Internal)?
            .iter()
            .find(|job| job.id == id)
            .map(|job| job.status.clone())
            .ok_or(ApiError::NotFound)
    }

    fn update(&self, id: &str, status: Status) {
        if let Ok(mut records) = self.0.lock()
            && let Some(job) = records.iter_mut().find(|job| job.id == id)
        {
            job.status = status;
            job.updated = Instant::now();
        }
    }
}

fn run_search(
    target: &Target,
    request: SearchInput,
    index_root: &Path,
    mut progress: Progress,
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
        book: None,
        total_pages: 0,
        hits: Vec::new(),
        unavailable_books: Vec::new(),
    };

    match target {
        Target::Session(book, toc_node) => {
            report.book = Some(book.id.clone());
            if let Some(id) = toc_node {
                if book.toc()?.nodes.get(*id as usize).is_none() {
                    return Err(ApiError::NotFound);
                }
                query.scope = Scope::TocSubtree(*id);
            }
            let result = find(book, index_root, &query, &|done, total| {
                update(Progress {
                    pages_done: done,
                    pages_total: total,
                    ..progress
                });
            })?;
            report.total_pages = result.total_pages;
            report.hits = result.hits;
        }
        Target::Library(books) => {
            for saved in books {
                update(progress);
                let book = match Book::open(&saved.path) {
                    Ok(book) if book.id == saved.id => book,
                    _ => {
                        report.unavailable_books.push(saved.id.clone());
                        progress.books_done += 1;
                        continue;
                    }
                };
                let result = find(&book, index_root, &query, &|done, total| {
                    update(Progress {
                        pages_done: done,
                        pages_total: total,
                        ..progress
                    });
                })?;
                report.total_pages = report.total_pages.saturating_add(result.total_pages);
                report.hits.extend(result.hits);
                report.hits.sort_by(|left, right| {
                    right
                        .score
                        .total_cmp(&left.score)
                        .then_with(|| left.book.as_str().cmp(right.book.as_str()))
                        .then_with(|| left.path.cmp(&right.path))
                });
                report.hits.truncate(query.limit);
                progress.books_done += 1;
            }
        }
    }
    Ok(report)
}

fn find(
    book: &Book,
    index_root: &Path,
    query: &SearchQuery,
    progress: chimera_index::Progress<'_>,
) -> ApiResult<chimera_index::SearchResults> {
    let dir = index_directory(index_root, &book.id)?;
    let index = match BookIndex::open(&dir).map_err(|_| ApiError::Search)? {
        Some(index) if index.book() == &book.id => index,
        _ => build(book, &dir, progress)?,
    };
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

fn build(book: &Book, dir: &Path, progress: chimera_index::Progress<'_>) -> ApiResult<BookIndex> {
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
    BookIndex::create(dir, book.id.clone(), pages, count, progress).map_err(|_| ApiError::Search)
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
}
