//! 所有应用 IPC 经过 lib.rs 的主界面校验，再到达这里。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use chimera_locator::{BookId, Locator};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::book::{Book, BookInfo, Node, hash_book, local_file, page_url};
use crate::open_requests::OpenRequest;
use crate::protocol::Session;
use crate::search::{SearchInput, Status};
use crate::{ApiError, ApiResult, AppState, MAX_LINK, SCHEMA_VERSION};

#[derive(Serialize)]
pub(crate) struct OpenedBook {
    schema_version: u32,
    #[serde(flatten)]
    info: BookInfo,
    session: String,
    content_base: String,
    url: String,
    locator: Option<Locator>,
}

#[derive(Serialize)]
pub(crate) struct LibraryBook {
    book: BookId,
    file: String,
    title: String,
    size: u64,
    mtime: i64,
    added_at: i64,
    last_opened_at: Option<i64>,
}

impl From<chimera_store::Book> for LibraryBook {
    fn from(book: chimera_store::Book) -> Self {
        Self {
            book: book.id,
            file: book.path.to_string_lossy().into_owned(),
            title: book.title,
            size: book.size,
            mtime: book.mtime,
            added_at: book.added_at,
            last_opened_at: book.last_opened_at,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Library {
    schema_version: u32,
    books: Vec<LibraryBook>,
}

#[derive(Serialize)]
pub(crate) struct Sitemap {
    schema_version: u32,
    book: BookId,
    nodes: Vec<Node>,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| ApiError::Internal)?
}

#[tauri::command]
pub(crate) async fn pick_book(app: AppHandle) -> ApiResult<Option<PathBuf>> {
    blocking(move || {
        app.dialog()
            .file()
            .add_filter("CHM", &["chm"])
            .blocking_pick_file()
            .map(|file| file.into_path().map_err(|_| ApiError::InvalidInput))
            .transpose()
    })
    .await
}

#[tauri::command]
pub(crate) async fn open_book(
    state: State<'_, AppState>,
    path: PathBuf,
    locator: Option<Locator>,
) -> ApiResult<OpenedBook> {
    let state = state.inner().clone();
    let generation = state.sessions.generation()?;
    blocking(move || {
        let book = Book::open(&path)?;
        let page = match &locator {
            Some(locator) => book.locator_page(locator)?,
            None => book.default_page()?,
        };
        activate(&state, book, page, locator, generation)
    })
    .await
}

fn activate(
    state: &AppState,
    book: Book,
    (path, fragment): (String, Option<String>),
    locator: Option<Locator>,
    generation: u64,
) -> ApiResult<OpenedBook> {
    let info = book.info()?;
    let saved = book.saved(true)?;
    let session = state.sessions.open(Arc::new(book), generation)?;
    let opened = (|| {
        let url = page_url(&session.base, &path, fragment.as_deref())?;
        state.save_book(saved)?;
        Ok(OpenedBook {
            schema_version: SCHEMA_VERSION,
            info,
            session: session.token.clone(),
            content_base: session.base.clone(),
            url,
            locator,
        })
    })();
    if opened.is_err() {
        let _ = state.sessions.close(&session.token);
    }
    opened
}

#[tauri::command]
pub(crate) fn close_session(state: State<'_, AppState>, session: String) -> ApiResult<()> {
    state.sessions.close(&session)
}

#[tauri::command]
pub(crate) async fn library_list(state: State<'_, AppState>) -> ApiResult<Library> {
    let store = state.store.clone();
    blocking(move || {
        Ok(Library {
            schema_version: SCHEMA_VERSION,
            books: store.books()?.into_iter().map(LibraryBook::from).collect(),
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_add(
    state: State<'_, AppState>,
    path: PathBuf,
) -> ApiResult<LibraryBook> {
    let state = state.inner().clone();
    blocking(move || {
        let book = Book::open(&path)?;
        Ok(state.save_book(book.saved(false)?)?.into())
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_remove(state: State<'_, AppState>, book: BookId) -> ApiResult<()> {
    let state = state.inner().clone();
    blocking(move || state.remove_book(&book)).await
}

#[tauri::command]
pub(crate) async fn book_toc(state: State<'_, AppState>, session: String) -> ApiResult<Sitemap> {
    let session = state.sessions.get(&session)?;
    blocking(move || {
        Ok(Sitemap {
            schema_version: SCHEMA_VERSION,
            book: session.book.id.clone(),
            nodes: session.book.toc()?.nodes.clone(),
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn book_index(state: State<'_, AppState>, session: String) -> ApiResult<Sitemap> {
    let session = state.sessions.get(&session)?;
    blocking(move || {
        Ok(Sitemap {
            schema_version: SCHEMA_VERSION,
            book: session.book.id.clone(),
            nodes: session.book.keyword_index()?.nodes,
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn search_start(
    state: State<'_, AppState>,
    request: SearchInput,
) -> ApiResult<String> {
    let state = state.inner().clone();
    blocking(move || {
        state.jobs.start(
            request,
            &state.sessions,
            &state.store,
            state.index_root.clone(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) fn search_status(state: State<'_, AppState>, job: String) -> ApiResult<Status> {
    state.jobs.status(&job)
}

#[tauri::command]
pub(crate) async fn bookmarks_list(
    state: State<'_, AppState>,
    book: BookId,
) -> ApiResult<Vec<chimera_store::Bookmark>> {
    let store = state.store.clone();
    blocking(move || Ok(store.bookmarks(&book)?)).await
}

#[tauri::command]
pub(crate) async fn bookmark_add(
    state: State<'_, AppState>,
    locator: Locator,
    title: String,
) -> ApiResult<i64> {
    let store = state.store.clone();
    blocking(move || Ok(store.add_bookmark(&locator, &title)?)).await
}

#[tauri::command]
pub(crate) async fn bookmark_remove(state: State<'_, AppState>, id: i64) -> ApiResult<()> {
    let store = state.store.clone();
    blocking(move || Ok(store.remove_bookmark(id)?)).await
}

#[tauri::command]
pub(crate) async fn position_get(
    state: State<'_, AppState>,
    book: BookId,
) -> ApiResult<Option<Locator>> {
    let store = state.store.clone();
    blocking(move || Ok(store.position(&book)?)).await
}

#[tauri::command]
pub(crate) async fn position_set(state: State<'_, AppState>, locator: Locator) -> ApiResult<()> {
    let store = state.store.clone();
    blocking(move || Ok(store.set_position(&locator)?)).await
}

#[tauri::command]
pub(crate) async fn settings_get(state: State<'_, AppState>) -> ApiResult<Value> {
    let store = state.store.clone();
    blocking(move || Ok(store.settings()?)).await
}

#[tauri::command]
pub(crate) async fn settings_merge(state: State<'_, AppState>, patch: Value) -> ApiResult<()> {
    if !patch.is_object() {
        return Err(ApiError::InvalidInput);
    }
    let store = state.store.clone();
    blocking(move || Ok(store.merge_settings(&patch)?)).await
}

#[tauri::command]
pub(crate) async fn import_v1(
    state: State<'_, AppState>,
    directory: Option<PathBuf>,
) -> ApiResult<chimera_store::V1ImportReport> {
    let directory = directory
        .or_else(|| state.v1_dir.clone())
        .ok_or(ApiError::InvalidInput)?;
    let store = state.store.clone();
    blocking(move || {
        if !directory.is_dir() {
            return Err(ApiError::NotFound);
        }
        Ok(store.import_v1(&directory, &hash_book)?)
    })
    .await
}

#[tauri::command]
pub(crate) async fn open_external(app: AppHandle, url: String, confirmed: bool) -> ApiResult<()> {
    if !confirmed {
        return Err(ApiError::Forbidden);
    }
    let url = external_url(&url)?;
    blocking(move || {
        app.opener()
            .open_url(url.as_str(), None::<String>)
            .map_err(|_| ApiError::Io)
    })
    .await
}

fn external_url(value: &str) -> ApiResult<Url> {
    if value.len() > MAX_LINK || value.chars().any(char::is_control) {
        return Err(ApiError::InvalidInput);
    }
    let url = Url::parse(value).map_err(|_| ApiError::InvalidInput)?;
    match url.scheme() {
        "http" | "https"
            if url.has_host() && url.username().is_empty() && url.password().is_none() =>
        {
            Ok(url)
        }
        "mailto" if !url.path().is_empty() => Ok(url),
        _ => Err(ApiError::InvalidInput),
    }
}

#[tauri::command]
pub(crate) async fn resolve_open_book(
    state: State<'_, AppState>,
    session: String,
    href: String,
) -> ApiResult<OpenedBook> {
    let generation = state.sessions.generation()?;
    let source = state.sessions.get(&session)?;
    let state = state.inner().clone();
    blocking(move || {
        let cross = parse_cross_link(&source, &href)?;
        let book = find_other_book(&source.book, &state.store.books()?, &cross.file)?;
        let page = book.cross_book_page(&cross.path, cross.fragment.as_deref())?;
        // 解析期间用户有可能关闭来源标签。
        state.sessions.get(&session)?;
        activate(&state, book, page, None, generation)
    })
    .await
}

struct CrossLink {
    file: String,
    path: String,
    fragment: Option<String>,
}

fn parse_cross_link(session: &Session, href: &str) -> ApiResult<CrossLink> {
    if href.len() > MAX_LINK * 8 {
        return Err(ApiError::InvalidInput);
    }
    let query = href
        .strip_prefix(&session.base)
        .and_then(|relative| relative.strip_prefix("_chimera/open-book?"))
        .filter(|query| !query.contains('#'))
        .ok_or(ApiError::InvalidInput)?;
    let (mut file, mut path, mut fragment) = (None, None, None);
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let slot = match key.as_ref() {
            "file" => &mut file,
            "path" => &mut path,
            "fragment" => &mut fragment,
            _ => continue,
        };
        if value.len() > MAX_LINK || slot.replace(value.into_owned()).is_some() {
            return Err(ApiError::InvalidInput);
        }
    }
    Ok(CrossLink {
        file: file.ok_or(ApiError::InvalidInput)?,
        path: path.ok_or(ApiError::InvalidInput)?,
        fragment,
    })
}

fn find_other_book(current: &Book, saved: &[chimera_store::Book], name: &str) -> ApiResult<Book> {
    if let Ok(id) = name.parse::<BookId>() {
        let saved = saved
            .iter()
            .find(|book| book.id == id)
            .ok_or(ApiError::NotFound)?;
        return open_saved(saved);
    }
    if name.is_empty() || name.contains(['/', '\\', ':', '\0']) || name == "." || name == ".." {
        return Err(ApiError::InvalidInput);
    }
    let parent = current.file.parent().ok_or(ApiError::InvalidInput)?;
    let matches = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|file| {
                file.eq_ignore_ascii_case(name)
                    || path
                        .file_stem()
                        .and_then(|stem| stem.to_str())
                        .is_some_and(|stem| stem.eq_ignore_ascii_case(name))
            })
    };
    let mut neighbors = std::fs::read_dir(parent)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| crate::book::has_chm_extension(path) && matches(path))
        .filter_map(|path| local_file(&path).ok())
        .filter(|path| path.parent() == Some(parent));
    if let Some(path) = neighbors.next() {
        if neighbors.any(|other| other != path) {
            return Err(ApiError::Ambiguous);
        }
        return Book::open(&path);
    }
    let mut candidates = saved.iter().filter(|book| matches(&book.path));
    let saved = candidates.next().ok_or(ApiError::NotFound)?;
    if candidates.next().is_some() {
        return Err(ApiError::Ambiguous);
    }
    open_saved(saved)
}

fn open_saved(saved: &chimera_store::Book) -> ApiResult<Book> {
    let book = Book::open(&saved.path)?;
    if book.id != saved.id {
        return Err(ApiError::NotFound);
    }
    Ok(book)
}

#[tauri::command]
pub(crate) fn take_open_requests(state: State<'_, AppState>) -> Vec<OpenRequest> {
    state.pending.drain()
}

#[derive(Serialize)]
pub(crate) struct SmokeBooks {
    a: OpenedBook,
    b: OpenedBook,
    benchmark: Option<OpenedBook>,
}

#[tauri::command]
pub(crate) async fn smoke_setup(state: State<'_, AppState>) -> ApiResult<SmokeBooks> {
    let state = state.inner().clone();
    let generation = state.sessions.generation()?;
    blocking(move || {
        let smoke = state.smoke.as_ref().ok_or(ApiError::Forbidden)?;
        let open = |path: &Path| {
            let book = Book::open(path)?;
            let page = book.default_page()?;
            activate(&state, book, page, None, generation)
        };
        Ok(SmokeBooks {
            a: open(&smoke.a)?,
            b: open(&smoke.b)?,
            benchmark: smoke.benchmark.as_deref().map(open).transpose()?,
        })
    })
    .await
}

#[tauri::command]
pub(crate) fn smoke_finish(
    app: AppHandle,
    state: State<'_, AppState>,
    code: Option<String>,
    benchmark: Option<bool>,
) -> ApiResult<()> {
    let smoke = state.smoke.as_ref().ok_or(ApiError::Forbidden)?;
    let stage = code.as_deref().map(|code| {
        if !code.is_empty()
            && code.len() <= 48
            && code
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        {
            code
        } else {
            "invalid-stage"
        }
    });
    if let Some(stage) = stage {
        println!("CHIMERA_SMOKE FAIL {stage}");
        app.exit(1);
    } else if smoke.benchmark.is_some() != benchmark.unwrap_or_default() {
        println!("CHIMERA_SMOKE FAIL benchmark-not-verified");
        app.exit(1);
    } else {
        println!("CHIMERA_SMOKE PASS ipc=denied cross_book=denied");
        if smoke.benchmark.is_some() {
            println!("CHIMERA_SMOKE PASS benchmark=toc-and-two-pages");
        } else {
            println!("CHIMERA_SMOKE SKIP benchmark");
        }
        app.exit(0);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cross_book_query_keeps_target_encoding_and_checks_the_session() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/chm-built/chmcmd");
        let first = Book::open(&dir.join("cross-book-a.chm")).unwrap();
        let sessions = crate::Sessions::new(false);
        let session = sessions
            .open(Arc::new(first), sessions.generation().unwrap())
            .unwrap();
        let query = "_chimera/open-book?file=cross-book-b.chm&path=%2Findex.htm&fragment=%2541";
        let link = parse_cross_link(&session, &format!("{}{query}", session.base)).unwrap();
        assert_eq!(link.fragment.as_deref(), Some("%41"));
        let other = find_other_book(&session.book, &[], &link.file).unwrap();
        assert_ne!(other.id, session.book.id);
        assert_eq!(
            other
                .cross_book_page(&link.path, link.fragment.as_deref())
                .unwrap(),
            ("/index.htm".into(), Some("A".into())),
        );
        assert!(matches!(
            parse_cross_link(&session, query),
            Err(ApiError::InvalidInput)
        ));
        assert!(matches!(
            find_other_book(&session.book, &[], "../cross-book-b.chm"),
            Err(ApiError::InvalidInput)
        ));
    }
}
