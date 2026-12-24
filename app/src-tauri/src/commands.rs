//! 所有应用 IPC 经过 lib.rs 的主界面校验，再到达这里。

mod agent;
pub(crate) use agent::*;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use chimera_locator::{BookId, Locator};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogResult};
use tauri_plugin_opener::OpenerExt;
use url::Url;

use crate::book::{
    Book, BookInfo, Node, Page, hash_book, local_file, locator_path, validate_file_path,
    validate_locator,
};
use crate::library::{Intent, Prepared, Registration};
use crate::open_requests::OpenRequest;
use crate::protocol::{OpenPermit, Opening, Session, Sessions, random_token, valid_token};
use crate::search::{SearchInput, Status};
use crate::{ApiError, ApiResult, AppState, MAX_LINK, SCHEMA_VERSION};

#[derive(Serialize)]
pub(crate) struct OpenedBook {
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
    nodes: Arc<[Node]>,
}

impl Sitemap {
    fn toc(book: &Book) -> ApiResult<Self> {
        Ok(Self {
            schema_version: SCHEMA_VERSION,
            book: book.id.clone(),
            nodes: Arc::clone(&book.toc()?.nodes),
        })
    }
}

const MAX_BOOKMARK_TITLE: usize = 1024;
const MAX_BOOKMARK_NOTE: usize = 2000;
const MAX_TOC_NODES: usize = 100_000;
const MAX_ALINK_KEYWORDS: usize = 32;
const MAX_ALINK_KEYWORD: usize = 256;
const MAX_ALINK_KEYWORDS_LENGTH: usize = 1024;
const MAX_ALINK_PAGES: usize = 100;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BookmarkPatch {
    #[serde(default, deserialize_with = "present_title")]
    title: Option<String>,
    // 字段缺失时保留原值，显式 null 时清空。
    #[serde(default, deserialize_with = "present_note")]
    note: Option<Option<String>>,
}

fn present_title<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    String::deserialize(input).map(Some)
}

fn present_note<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(input).map(Some)
}

#[derive(Serialize)]
pub(crate) struct AlinkResult {
    available: bool,
    pages: Vec<crate::book::AlinkPage>,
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
    #[cfg(target_os = "android")]
    return blocking(move || crate::android_files::pick(app)).await;
    #[cfg(not(target_os = "android"))]
    blocking(move || {
        let picker = app.dialog().file();
        // 调试版不注册 CHM 类型，部分文件提供者无法按动态 UTI 过滤。导入时校验扩展名和内容。
        #[cfg(not(target_os = "ios"))]
        let picker = picker.add_filter("CHM", &["chm"]);
        #[cfg(target_os = "ios")]
        let _guard = crate::ios::begin_picker()?;
        #[cfg(target_os = "ios")]
        let picker = picker.set_file_access_mode(tauri_plugin_dialog::FileAccessMode::Copy);
        let selected = picker
            .blocking_pick_file()
            .map(|file| file.into_path().map_err(|_| ApiError::InvalidInput))
            .transpose()?;
        #[cfg(target_os = "ios")]
        let selected = selected
            .map(|path| crate::ios::import(&app, path))
            .transpose()?;
        Ok(selected)
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenOptions {
    locator: Option<Locator>,
    expected_book: Option<BookId>,
    record_open: Option<bool>,
}

fn open_input(
    body: &tauri::ipc::InvokeBody,
    select: impl FnOnce(PathBuf) -> SelectedFile,
) -> ApiResult<(SelectedFile, OpenOptions)> {
    let tauri::ipc::InvokeBody::Json(value @ Value::Object(_)) = body else {
        return Err(ApiError::InvalidInput);
    };
    let path = PathBuf::deserialize(value.get("path").ok_or(ApiError::InvalidInput)?)
        .map_err(|_| ApiError::InvalidInput)?;
    // 若让 Tauri 逐个解码可选参数，错误会早于函数体，Android 的临时句柄无人回收。
    let file = select(path);
    let options = OpenOptions::deserialize(value).map_err(|_| ApiError::InvalidInput)?;
    Ok((file, options))
}

#[tauri::command]
pub(crate) async fn open_book(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> ApiResult<OpenedBook> {
    let (file, options) = open_input(request.body(), SelectedFile::new)?;
    let (pending, work) = begin_open(
        state.inner(),
        file,
        options.locator,
        options.expected_book,
        options.record_open,
    )?;
    let result = blocking(work).await;
    drop(pending);
    result
}

type PendingFile = Arc<Mutex<Option<SelectedFile>>>;

// 文件服务只丢弃尚未领取的本次选择。进入 Host::open 后由读取租约接管。
struct SelectedFile {
    path: PathBuf,
    #[cfg(any(target_os = "android", all(test, unix)))]
    files: Option<crate::android_files::Host>,
}

impl SelectedFile {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            #[cfg(target_os = "android")]
            files: crate::android_files::host().ok(),
            #[cfg(all(test, unix, not(target_os = "android")))]
            files: None,
        }
    }

    fn claim(&mut self) -> ApiResult<Book> {
        #[cfg(any(target_os = "android", all(test, unix)))]
        if let Some(files) = self.files.take() {
            return files.open(&self.path);
        }
        Book::open(&self.path)
    }
}

#[cfg(any(target_os = "android", all(test, unix)))]
impl Drop for SelectedFile {
    fn drop(&mut self) {
        if let Some(files) = &self.files {
            files.abandon(&self.path);
        }
    }
}

// 先核对阅读后端，再读书库版本。两者均在排入阻塞线程池前捕获。
fn begin_open(
    state: &AppState,
    file: SelectedFile,
    locator: Option<Locator>,
    expected_book: Option<BookId>,
    record_open: Option<bool>,
) -> ApiResult<(PendingFile, impl FnOnce() -> ApiResult<OpenedBook> + use<>)> {
    let permit = state.sessions.open_permit()?;
    let request = state
        .library
        .begin(open_intent(expected_book, record_open)?)?;
    let state = state.clone();
    // 等待端取消不会撤掉 spawn_blocking 已排队的闭包。排队、定位校验和
    // 许可复核期间后台只持弱引用；真正领取前取消就立即释放本次名额。
    let pending = Arc::new(Mutex::new(Some(file)));
    let queued = Arc::downgrade(&pending);
    let claim = move || {
        let mut file = queued
            .upgrade()
            .ok_or(ApiError::Cancelled)?
            .lock()
            .map_err(|_| ApiError::Internal)?
            .take()
            .ok_or(ApiError::Cancelled)?;
        file.claim()
    };
    Ok((pending, move || {
        open_selected(&state, claim, request, locator, permit)
    }))
}

fn open_intent(expected: Option<BookId>, record_open: Option<bool>) -> ApiResult<Intent> {
    if record_open == Some(false) {
        Ok(Intent::Preview(expected.ok_or(ApiError::InvalidInput)?))
    } else {
        Ok(Intent::Open(expected))
    }
}

fn checked_book(path: &Path, expected_book: Option<&BookId>) -> ApiResult<Book> {
    verify_book(Book::open(path)?, expected_book)
}

fn verify_book(book: Book, expected_book: Option<&BookId>) -> ApiResult<Book> {
    // 比对本次打开的文件句柄计算出的哈希，验证后继续使用同一个 Book。
    if expected_book.is_some_and(|id| id != &book.id) {
        return Err(ApiError::InvalidInput);
    }
    Ok(book)
}

#[cfg(any(test, feature = "smoke"))]
fn open_requested_file(
    state: &AppState,
    path: &Path,
    request: Registration,
    locator: Option<Locator>,
    generation: u64,
) -> ApiResult<OpenedBook> {
    open_selected(
        state,
        || Book::open(path),
        request,
        locator,
        generation.into(),
    )
}

fn open_selected(
    state: &AppState,
    claim: impl FnOnce() -> ApiResult<Book>,
    request: Registration,
    locator: Option<Locator>,
    permit: OpenPermit,
) -> ApiResult<OpenedBook> {
    let expected_book = request.expected();
    if let Some(locator) = &locator {
        validate_locator(locator)?;
        if expected_book.is_some_and(|id| id != &locator.book) {
            return Err(ApiError::InvalidInput);
        }
    }
    state.sessions.check_permit(&permit, None)?;
    let book = verify_book(claim()?, expected_book)?;
    let page = match &locator {
        Some(locator) => book.locator_page(locator)?,
        None => book.default_page()?,
    };
    activate(state, book, page, locator, permit, None, request)
}

fn activate(
    state: &AppState,
    book: Book,
    page: Page,
    locator: Option<Locator>,
    permit: impl Into<OpenPermit>,
    source: Option<&Session>,
    request: Registration,
) -> ApiResult<OpenedBook> {
    let info = book.info()?;
    // 预检失败不创建会话。准备会话期间仍可能发生变更，写入时再在事务内复核。
    let saved = book.saved(!request.is_preview())?;
    let prepared = state.library.prepare(request, saved)?;
    let permit = permit.into();
    let session = state
        .sessions
        .open(Arc::new(book), permit.clone(), source)?;
    let opening = Opening {
        session: &session,
        permit,
        source,
    };
    finish_open(state, opening, info, page, locator, prepared)
}

// 登记成功才把临时会话交给调用方。任一步失败都只撤销本次会话。
fn finish_open(
    state: &AppState,
    opening: Opening<'_>,
    info: BookInfo,
    page: Page,
    locator: Option<Locator>,
    prepared: Prepared,
) -> ApiResult<OpenedBook> {
    let session = opening.session;
    let opened = (|| {
        let url = page.url(&session.base)?;
        // 换算不持有写锁。将旧目录与登记一同提交，避免迁移失败时已隐藏旧书。
        let expanded = state.store.prepare_v1_toc(&info.book, |paths| {
            let toc = session.book.toc().ok()?;
            Some(legacy_expansion(
                toc.nodes.iter().map(|n| n.parent_id),
                paths,
            ))
        })?;
        state.sessions.check_open(&opening)?;
        state
            .library
            .commit_open(prepared, expanded.as_deref(), &opening)?;
        // 已获准的事务可能已完成，仍不能把失效会话交给调用方。
        state.sessions.check_open(&opening)?;
        Ok(OpenedBook {
            info,
            session: session.token.clone(),
            content_base: session.base.clone(),
            url,
            locator: locator.map(|locator| Locator {
                path: locator_path(&page.path).into_owned(),
                ..locator
            }),
        })
    })();
    if opened.is_err() {
        let _ = state.sessions.close(&session.token);
        state.library.retry();
    } else if let Some(warmup) = &state.warmup {
        warmup.enqueue(&session.book);
    }
    opened
}

fn close(state: &AppState, session: &str) -> ApiResult<()> {
    state.sessions.close(session)?;
    state.jobs.cancel_session(session);
    state.library.retry();
    Ok(())
}

#[cfg(not(all(feature = "mobile-reader-runtime", any(mobile, test))))]
#[tauri::command]
pub(crate) fn close_session(state: State<'_, AppState>, session: String) -> ApiResult<()> {
    close(&state, &session)
}

#[cfg(all(feature = "mobile-reader-runtime", any(mobile, test)))]
#[tauri::command]
pub(crate) async fn close_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session: String,
) -> ApiResult<()> {
    use tauri::Manager;
    if let Some(reader) = app.try_state::<crate::reader_commands::Dispatch>()
        && reader.owns(&state.sessions)
    {
        let state = state.inner().clone();
        return reader.close(move || close(&state, &session)).await;
    }
    close(&state, &session)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForkInput {
    session: String,
}

fn fork_input(body: &tauri::ipc::InvokeBody) -> ApiResult<ForkInput> {
    let tauri::ipc::InvokeBody::Json(value @ Value::Object(_)) = body else {
        return Err(ApiError::InvalidInput);
    };
    let input = ForkInput::deserialize(value).map_err(|_| ApiError::InvalidInput)?;
    if !valid_token(&input.session) {
        return Err(ApiError::InvalidInput);
    }
    Ok(input)
}

/// 仅供主界面处理通过授权检查的同书 navigate（newTab）。
#[tauri::command]
pub(crate) async fn fork_session(
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
) -> ApiResult<OpenedBook> {
    let input = fork_input(request.body())?;
    let permit = state.sessions.open_permit()?;
    let source = state.sessions.get(&input.session)?;
    let sessions = state.sessions.clone();
    blocking(move || fork_book(&sessions, &source, permit)).await
}

fn fork_book(
    sessions: &Sessions,
    source: &Session,
    permit: impl Into<OpenPermit>,
) -> ApiResult<OpenedBook> {
    let permit = permit.into();
    sessions.while_current(permit.generation, Some(source), || Ok(()))?;
    let book = &source.book;
    let info = book.info()?;
    let page = book.default_page()?;
    let session = sessions.open(book.clone(), permit, Some(source))?;
    let url = page.url(&session.base).inspect_err(|_| {
        let _ = sessions.close(&session.token);
    })?;
    Ok(OpenedBook {
        info,
        url,
        session: session.token.clone(),
        content_base: session.base.clone(),
        locator: None,
    })
}

#[tauri::command]
pub(crate) async fn library_list(state: State<'_, AppState>) -> ApiResult<Library> {
    let store = state.store.clone();
    let library = state.library.clone();
    blocking(move || {
        let books = store.books()?;
        library.retry();
        Ok(Library {
            schema_version: SCHEMA_VERSION,
            books: books.into_iter().map(LibraryBook::from).collect(),
        })
    })
    .await
}

#[tauri::command]
pub(crate) async fn library_add(
    state: State<'_, AppState>,
    path: PathBuf,
    expected_book: Option<BookId>,
) -> ApiResult<LibraryBook> {
    let state = state.inner().clone();
    let request = state.library.begin(Intent::Add(expected_book));
    #[cfg(target_os = "android")]
    if request.is_err()
        && let Ok(files) = crate::android_files::host()
    {
        files.abandon(&path);
    }
    let request = request?;
    blocking(move || add_requested_file(&state, &path, request)).await
}

fn add_requested_file(
    state: &AppState,
    path: &Path,
    request: Registration,
) -> ApiResult<LibraryBook> {
    let book = checked_book(path, request.expected())?;
    let prepared = state.library.prepare(request, book.saved(false)?)?;
    Ok(state.library.commit(prepared)?.into())
}

#[tauri::command]
pub(crate) async fn library_remove(state: State<'_, AppState>, book: BookId) -> ApiResult<()> {
    let state = state.inner().clone();
    blocking(move || state.library.remove(&book)).await
}

#[tauri::command]
pub(crate) async fn book_toc(state: State<'_, AppState>, session: String) -> ApiResult<Sitemap> {
    let session = state.sessions.get(&session)?;
    blocking(move || Sitemap::toc(&session.book)).await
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

/// 仅由主界面在用户选择 ALink 控件时调用。
#[tauri::command]
pub(crate) async fn alink_lookup(
    state: State<'_, AppState>,
    book: BookId,
    keywords: Vec<String>,
) -> ApiResult<AlinkResult> {
    validate_alink_keywords(&keywords)?;
    let state = state.inner().clone();
    blocking(move || {
        let opened = match state.sessions.book(&book)? {
            Some(opened) => opened,
            None => {
                let saved = state
                    .store
                    .books()?
                    .into_iter()
                    .find(|entry| entry.id == book)
                    .ok_or(ApiError::NotFound)?;
                let opened = Book::open(&saved.path)?;
                if opened.id != book {
                    return Err(ApiError::NotFound);
                }
                Arc::new(opened)
            }
        };
        let keywords: Vec<_> = keywords.iter().map(|word| word.trim()).collect();
        let pages = opened.alink_pages(&keywords, MAX_ALINK_PAGES)?;
        Ok(AlinkResult {
            available: pages.is_some(),
            pages: pages.unwrap_or_default(),
        })
    })
    .await
}

fn validate_alink_keywords(keywords: &[String]) -> ApiResult<()> {
    if keywords.is_empty()
        || keywords.len() > MAX_ALINK_KEYWORDS
        || keywords.iter().any(|word| {
            word.chars().take(MAX_ALINK_KEYWORD + 1).count() > MAX_ALINK_KEYWORD
                || word.contains('\0')
                || word.trim().is_empty()
        })
    {
        return Err(ApiError::InvalidInput);
    }
    // 与主界面校验分号分隔的关键词原文使用同一 UTF-16 长度预算。
    let length = keywords
        .iter()
        .map(|word| word.encode_utf16().count())
        .sum::<usize>();
    if length + keywords.len() - 1 > MAX_ALINK_KEYWORDS_LENGTH {
        return Err(ApiError::InvalidInput);
    }
    Ok(())
}

/// 仅由主界面解析已经授权的同书页面地址。
#[tauri::command]
pub(crate) fn resolve_page_target(
    state: State<'_, AppState>,
    session: String,
    href: String,
) -> ApiResult<crate::protocol::PageTarget> {
    let generation = state.sessions.generation()?;
    let session = state.sessions.get(&session)?;
    state
        .sessions
        .while_current(generation, Some(&session), || {
            session.resolve_page_target(&href)
        })
}

#[tauri::command]
pub(crate) async fn search_start(
    state: State<'_, AppState>,
    request: SearchInput,
) -> ApiResult<String> {
    let state = state.inner().clone();
    let generation = state.sessions.generation()?;
    blocking(move || {
        state
            .jobs
            .start(request, &state.sessions, &state.library, generation)
    })
    .await
}

#[tauri::command]
pub(crate) fn search_status(state: State<'_, AppState>, job: String) -> ApiResult<Status> {
    let generation = state.sessions.generation()?;
    state
        .sessions
        .while_current(generation, None, || state.jobs.status(&job, generation))
}

#[tauri::command]
pub(crate) fn search_cancel(state: State<'_, AppState>, job: String) -> ApiResult<()> {
    let generation = state.sessions.generation()?;
    state
        .sessions
        .while_current(generation, None, || state.jobs.cancel(&job, generation))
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
    note: Option<String>,
    query: Option<String>,
) -> ApiResult<i64> {
    validate_locator(&locator)?;
    validate_bookmark_fields(Some(&title), note.as_deref())?;
    if let Some(query) = &query {
        validate_bookmark_query(&state.sessions, &locator, query)?;
    }
    let store = state.store.clone();
    blocking(move || {
        Ok(store.add_bookmark_target(&locator, &title, note.as_deref(), query.as_deref())?)
    })
    .await
}

fn validate_bookmark_query(
    sessions: &crate::Sessions,
    locator: &Locator,
    query: &str,
) -> ApiResult<()> {
    if query.len() >= MAX_LINK
        || query.bytes().any(|b| !b.is_ascii_graphic() || b == b'#')
        || sessions.query_has_token(query)?
    {
        return Err(ApiError::InvalidInput);
    }
    crate::book::page_url_with_query(
        "",
        &crate::book::entry_path(&locator.path),
        Some(query),
        locator.fragment.as_deref(),
    )?;
    Ok(())
}

/// 仅由主界面在用户编辑书签时调用。
#[tauri::command]
pub(crate) async fn bookmark_update(
    state: State<'_, AppState>,
    id: i64,
    patch: BookmarkPatch,
) -> ApiResult<()> {
    if !(1..=(1 << 53) - 1).contains(&id) || (patch.title.is_none() && patch.note.is_none()) {
        return Err(ApiError::InvalidInput);
    }
    validate_bookmark_fields(
        patch.title.as_deref(),
        patch.note.as_ref().and_then(Option::as_deref),
    )?;
    let store = state.store.clone();
    blocking(move || {
        if !store.update_bookmark(
            id,
            patch.title.as_deref(),
            patch.note.as_ref().map(Option::as_deref),
        )? {
            return Err(ApiError::NotFound);
        }
        Ok(())
    })
    .await
}

fn validate_bookmark_fields(title: Option<&str>, note: Option<&str>) -> ApiResult<()> {
    for (value, max) in [(title, MAX_BOOKMARK_TITLE), (note, MAX_BOOKMARK_NOTE)] {
        if value.is_some_and(|s| s.chars().take(max + 1).count() > max || s.contains('\0')) {
            return Err(ApiError::InvalidInput);
        }
    }
    Ok(())
}

/// 仅由主界面为用户打开的目录恢复展开状态。
#[tauri::command]
pub(crate) async fn toc_expansion_get(
    state: State<'_, AppState>,
    book: BookId,
) -> ApiResult<Vec<u32>> {
    let store = state.store.clone();
    blocking(move || Ok(store.toc_expansion(&book)?)).await
}

/// 仅由主界面在用户展开或合上目录时调用。
#[tauri::command]
pub(crate) async fn toc_expansion_set(
    state: State<'_, AppState>,
    book: BookId,
    ids: Vec<u32>,
) -> ApiResult<()> {
    validate_expansion(&ids)?;
    let store = state.store.clone();
    blocking(move || Ok(store.set_toc_expansion(&book, &ids)?)).await
}

// v1 的 "1.3.0" 是从根开始的各级兄弟序号。按先序建子节点表，避免为深树拼接所有路径。
fn legacy_expansion(parents: impl IntoIterator<Item = Option<u32>>, paths: &[String]) -> Vec<u32> {
    let mut children = HashMap::<Option<u32>, Vec<u32>>::new();
    for (id, parent) in parents.into_iter().take(MAX_TOC_NODES).enumerate() {
        children.entry(parent).or_default().push(id as u32);
    }
    let mut ids: Vec<_> = paths
        .iter()
        .filter_map(|path| {
            let mut parent = None;
            for part in path.split('.') {
                if !part.bytes().all(|b| b.is_ascii_digit())
                    || (part.len() > 1 && part.starts_with('0'))
                {
                    return None;
                }
                parent = Some(*children.get(&parent)?.get(part.parse::<usize>().ok()?)?);
            }
            parent.filter(|id| children.contains_key(&Some(*id)))
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn validate_expansion(ids: &[u32]) -> ApiResult<()> {
    if ids.len() > MAX_TOC_NODES || ids.iter().any(|&id| id as usize >= MAX_TOC_NODES) {
        return Err(ApiError::InvalidInput);
    }
    Ok(())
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
pub(crate) async fn position_set(
    state: State<'_, AppState>,
    locator: Locator,
    first_read_session: Option<String>,
) -> ApiResult<()> {
    blocking(position_write(&state, locator, first_read_session)?).await
}

// 排队前就纳入退出等待，执行时再核对会话和书库版本。
fn position_write(
    state: &AppState,
    locator: Locator,
    first_read_session: Option<String>,
) -> ApiResult<impl FnOnce() -> ApiResult<()> + Send + 'static> {
    validate_locator(&locator)?;
    let store = state.store.clone();
    let library = state.library.clone();
    let writing = state.session_writes.begin();
    Ok(move || {
        let _writing = writing;
        let Some(session) = first_read_session else {
            return Ok(store.set_position(&locator)?);
        };
        library.consume_preview(&session, &locator.book, |revision, path| {
            if !store.set_first_read_position(revision, path, &locator)? {
                return Err(ApiError::NotFound);
            }
            Ok(())
        })
    })
}

#[tauri::command]
pub(crate) async fn desktop_window(window: tauri::WebviewWindow, action: String) -> ApiResult<()> {
    #[cfg(target_os = "macos")]
    return crate::desktop::action(&window, &action);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, action);
        Err(ApiError::Forbidden)
    }
}

#[tauri::command]
pub(crate) async fn settings_get(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> ApiResult<Value> {
    let store = state.store.clone();
    let settings = blocking(move || Ok(store.settings()?)).await?;
    #[cfg(target_os = "macos")]
    if window.label() == "preferences" {
        let mut visible = settings;
        if let Some(obj) = visible.as_object_mut() {
            obj.retain(|k, _| {
                crate::desktop::preference_key(k)
                    || matches!(
                        k.as_str(),
                        "appearance"
                            | "language"
                            | "fontFamily"
                            | "lineHeight"
                            | "fontSize"
                            | "contentMaxWidth"
                    )
            });
        }
        return Ok(visible);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = window;
    Ok(settings)
}

#[tauri::command]
pub(crate) async fn settings_merge(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    request: tauri::ipc::Request<'_>,
    patch: Value,
) -> ApiResult<()> {
    if !patch.is_object() {
        return Err(ApiError::InvalidInput);
    }
    #[cfg(target_os = "macos")]
    let notify = {
        let keys = patch.as_object().ok_or(ApiError::InvalidInput)?.keys();
        if window.label() == "preferences"
            && keys.clone().any(|key| !crate::desktop::preference_key(key))
        {
            return Err(ApiError::Forbidden);
        }
        keys.into_iter()
            .any(|key| crate::desktop::preference_key(key))
    };
    #[cfg(not(target_os = "macos"))]
    let _ = window;
    let store = state.store.clone();
    let writing = patch
        .get("session.tabs")
        .map(|_| state.session_writes.begin());
    let order = request
        .headers()
        .get(crate::session_writes::ORDER_HEADER)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
        .map(|number| {
            state
                .sessions
                .generation()
                .map(|generation| (generation, number))
        })
        .transpose()?;
    blocking(move || {
        let merge = |patch: Value| -> ApiResult<()> {
            #[cfg(target_os = "macos")]
            return crate::desktop::merge_preferences(&store, patch);
            #[cfg(not(target_os = "macos"))]
            Ok(store.merge_settings(&patch)?)
        };
        match writing {
            Some(write) => write.merge_tabs(order, patch, merge),
            None => merge(patch),
        }
    })
    .await?;
    #[cfg(target_os = "macos")]
    if notify {
        crate::desktop::notify_change(&window);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn import_v1(
    state: State<'_, AppState>,
    directory: Option<PathBuf>,
) -> ApiResult<chimera_store::V1ImportReport> {
    import_v1_from(&state, directory).await
}

async fn import_v1_from(
    state: &AppState,
    directory: Option<PathBuf>,
) -> ApiResult<chimera_store::V1ImportReport> {
    let directory = directory
        .or_else(|| state.v1_dir.clone())
        .ok_or(ApiError::InvalidInput)?;
    validate_file_path(&directory)?;
    let store = state.store.clone();
    let revision = store.library_revision()?;
    let library = state.library.clone();
    let network = state.sessions.network.clone();
    blocking(move || {
        if !directory.is_dir() {
            return Err(ApiError::NotFound);
        }
        let reservations = std::cell::RefCell::new(Vec::new());
        let (report, revoked) =
            store.import_v1_with_revocations(revision, &directory, &|path| {
                let id = hash_book(path)?;
                let usage = library.importing(&id).map_err(std::io::Error::other)?;
                reservations.borrow_mut().push(usage);
                Ok(id)
            })?;
        network.cancel_books(&revoked);
        library.retry();
        Ok(report)
    })
    .await
}

const LINK_CONFIRMATION_TTL: Duration = Duration::from_secs(120);
const MAX_CONFIRMATIONS: usize = 32;

struct PendingLink {
    url: Url,
    generation: u64,
    session: String,
    created: Instant,
}

#[derive(Default)]
pub(crate) struct ExternalLinks(Mutex<HashMap<String, PendingLink>>);

impl ExternalLinks {
    fn prepare(
        &self,
        url: Url,
        generation: u64,
        session: String,
    ) -> ApiResult<ExternalConfirmation> {
        let mut records = self.0.lock().map_err(|_| ApiError::Internal)?;
        records.retain(|_, link| link.created.elapsed() < LINK_CONFIRMATION_TTL);
        if records.len() >= MAX_CONFIRMATIONS {
            return Err(ApiError::Busy);
        }
        let token = random_token()?;
        let confirmation = ExternalConfirmation {
            url: url.to_string(),
            token: token.clone(),
        };
        records.insert(
            token,
            PendingLink {
                url,
                generation,
                session,
                created: Instant::now(),
            },
        );
        Ok(confirmation)
    }

    fn consume(&self, token: &str) -> ApiResult<PendingLink> {
        self.0
            .lock()
            .map_err(|_| ApiError::Internal)?
            .remove(token)
            .ok_or(ApiError::Forbidden)
    }

    fn open(
        &self,
        sessions: &Sessions,
        token: &str,
        confirm: impl FnOnce(&Url, Duration) -> ApiResult<bool>,
        opener: impl FnOnce(&Url) -> ApiResult<()>,
    ) -> bool {
        let Ok(link) = self.consume(token) else {
            return false;
        };
        let Ok(source) = sessions.get(&link.session) else {
            return false;
        };
        if sessions
            .while_current(link.generation, Some(&source), || Ok(()))
            .is_err()
        {
            return false;
        }
        let Some(remaining) = LINK_CONFIRMATION_TTL.checked_sub(link.created.elapsed()) else {
            return false;
        };
        if !matches!(confirm(&link.url, remaining), Ok(true)) {
            return false;
        }
        sessions
            .while_current(link.generation, Some(&source), || {
                if link.created.elapsed() >= LINK_CONFIRMATION_TTL {
                    return Err(ApiError::Forbidden);
                }
                opener(&link.url)
            })
            .is_ok()
    }

    pub fn clear(&self, generation: u64) {
        if let Ok(mut records) = self.0.lock() {
            records.retain(|_, link| link.generation != generation);
        }
    }
}

#[derive(Serialize)]
pub(crate) struct ExternalConfirmation {
    url: String,
    token: String,
}

#[tauri::command]
pub(crate) fn prepare_external_link(
    state: State<'_, AppState>,
    session: String,
    url: String,
) -> ApiResult<ExternalConfirmation> {
    let url = external_url(&url)?;
    let generation = state.sessions.generation()?;
    let source = state.sessions.get(&session)?;
    state.sessions.while_current(generation, Some(&source), || {
        state.external.prepare(url, generation, session)
    })
}

#[derive(Serialize)]
pub(crate) struct ExternalOpen {
    opened: bool,
}

#[tauri::command]
pub(crate) async fn open_external_link(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    token: String,
) -> ApiResult<ExternalOpen> {
    let (pending, sessions) = (state.external.clone(), state.sessions.clone());
    blocking(move || {
        let opened = pending.open(
            &sessions,
            &token,
            |url, remaining| confirm_external(&window, url, remaining),
            |url| {
                window
                    .opener()
                    .open_url(url.as_str(), None::<String>)
                    .map_err(|_| ApiError::Io)
            },
        );
        Ok(ExternalOpen { opened })
    })
    .await
}

fn confirm_external(
    window: &tauri::WebviewWindow,
    url: &Url,
    remaining: Duration,
) -> ApiResult<bool> {
    const OPEN: &str = "打开";
    let dialog = window
        .dialog()
        .message(format!("在系统中打开此地址？\n\n{url}"))
        .title("打开外部链接")
        .buttons(MessageDialogButtons::OkCancelCustom(
            OPEN.into(),
            "取消".into(),
        ));
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let dialog = dialog.parent(window);
    let (send, receive) = mpsc::sync_channel(1);
    dialog.show_with_result(move |response| {
        let _ = send.send(response);
    });
    let result = receive.recv_timeout(remaining).map_err(|_| ApiError::Io)?;
    Ok(matches!(result, MessageDialogResult::Custom(label) if label == OPEN))
}

fn external_url(value: &str) -> ApiResult<Url> {
    if value.len() > MAX_LINK || value.chars().any(char::is_control) {
        return Err(ApiError::InvalidInput);
    }
    let url = Url::parse(value).map_err(|_| ApiError::InvalidInput)?;
    if url.as_str().len() > MAX_LINK {
        return Err(ApiError::InvalidInput);
    }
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
    let permit = state.sessions.open_permit()?;
    let request = state.library.begin(Intent::CrossBook)?;
    let source = state.sessions.get(&session)?;
    let state = state.inner().clone();
    blocking(move || {
        state.sessions.check_permit(&permit, Some(&source))?;
        let cross = parse_cross_link(&source, &href)?;
        let book = find_other_book(&source.book, &state.store.books()?, &cross.file)?;
        let page = book.cross_book_page(&cross.path, cross.fragment.as_deref())?;
        activate(&state, book, page, None, permit, Some(&source), request)
    })
    .await
}

struct CrossLink {
    file: String,
    path: String,
    fragment: Option<String>,
}

fn parse_cross_link(session: &Session, href: &str) -> ApiResult<CrossLink> {
    if href.len().saturating_sub(session.base.len()) > MAX_LINK {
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

#[cfg(feature = "smoke")]
pub(crate) use smoke_commands::*;

#[cfg(feature = "smoke")]
mod smoke_commands {
    use super::*;
    use crate::smoke::{ChildIpc, ProbeEvidence, SmokeStage, Snapshot};

    #[derive(Serialize)]
    pub(crate) struct SmokeBooks {
        a: OpenedBook,
        b: OpenedBook,
        benchmark: Option<OpenedBook>,
        reloaded: bool,
    }

    #[tauri::command]
    pub(crate) async fn smoke_setup(state: State<'_, AppState>) -> ApiResult<SmokeBooks> {
        let state = state.inner().clone();
        let generation = state.sessions.generation()?;
        blocking(move || {
            let smoke = state.smoke.as_ref().ok_or(ApiError::Forbidden)?;
            let reloaded = smoke.check_reload(&state.sessions, generation)?;
            let mut open = |path: &Path| {
                let request = state.library.begin(Intent::Open(None))?;
                open_requested_file(&state, path, request, None, generation)
            };
            let a = open(&smoke.a)?;
            let b = open(&smoke.b)?;
            smoke.remember_setup(generation, &a.session, &b.session)?;
            Ok(SmokeBooks {
                a,
                b,
                benchmark: if reloaded {
                    None
                } else {
                    smoke.benchmark.as_deref().map(&mut open).transpose()?
                },
                reloaded,
            })
        })
        .await
    }

    #[tauri::command]
    pub(crate) fn smoke_snapshot(state: State<'_, AppState>) -> ApiResult<Snapshot> {
        state.smoke.as_ref().ok_or(ApiError::Forbidden)?.snapshot()
    }

    #[tauri::command]
    pub(crate) fn smoke_finish(
        app: AppHandle,
        state: State<'_, AppState>,
        code: Option<SmokeStage>,
        probe: Option<ProbeEvidence>,
        benchmark: Option<bool>,
        child_ipc: Option<ChildIpc>,
    ) -> ApiResult<()> {
        let smoke = state.smoke.as_ref().ok_or(ApiError::Forbidden)?;
        let passed = smoke.finish(code, probe, benchmark.unwrap_or_default(), child_ipc);
        app.exit(i32::from(!passed));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "mobile-reader-runtime")]
    mod mobile_sessions;
    mod preview;
    mod registration;

    #[test]
    fn toc_response_shares_nodes_and_serializes_as_an_array() {
        let book = crate::tests::sample("basic-utf8.chm");
        let toc = book.toc().unwrap();
        let response = Sitemap::toc(&book).unwrap();
        assert!(!response.nodes.is_empty());
        assert!(Arc::ptr_eq(&response.nodes, &toc.nodes));
        assert_eq!(
            serde_json::to_value(response).unwrap()["nodes"],
            serde_json::to_value(&toc.nodes[..]).unwrap()
        );
    }

    fn open_file(
        state: &AppState,
        path: &Path,
        expected_book: Option<&BookId>,
        locator: Option<Locator>,
        generation: u64,
    ) -> ApiResult<OpenedBook> {
        let request = state.library.begin(Intent::Open(expected_book.cloned()))?;
        open_requested_file(state, path, request, locator, generation)
    }

    fn add_file(
        state: &AppState,
        path: &Path,
        expected_book: Option<&BookId>,
    ) -> ApiResult<LibraryBook> {
        let request = state.library.begin(Intent::Add(expected_book.cloned()))?;
        add_requested_file(state, path, request)
    }

    pub(super) fn library_state() -> AppState {
        state_at(Path::new(":memory:"), PathBuf::new())
    }

    fn state_at(db: &Path, cache: PathBuf) -> AppState {
        let store = Arc::new(chimera_store::Store::open(db).unwrap());
        let sessions = Arc::new(Sessions::default());
        AppState {
            library: crate::library::Library::new(store.clone(), sessions.clone(), cache),
            store,
            session_writes: Default::default(),
            agent: Default::default(),
            history: Default::default(),
            warmup: None,
            v1_dir: None,
            sessions,
            jobs: Default::default(),
            pending: Default::default(),
            external: Default::default(),
            #[cfg(feature = "smoke")]
            smoke: None,
        }
    }

    #[test]
    fn delayed_known_open_cannot_undo_removal_relocation_or_readdition() {
        let original = crate::tests::sample("basic-utf8.chm");
        let temp = tempfile::tempdir().unwrap();
        let moved = temp.path().join("moved.chm");
        std::fs::copy(&original.file, &moved).unwrap();

        for change in ["remove", "relocate", "readd", "replace"] {
            let state = library_state();
            let id = &original.id;
            add_file(&state, &original.file, None).unwrap();
            // 在文件与页面都已核验、即将创建会话的边界暂停旧请求。
            let pending = state.library.begin(Intent::Open(Some(id.clone()))).unwrap();
            let book = checked_book(&original.file, Some(id)).unwrap();
            let page = book.default_page().unwrap();
            match change {
                "remove" => state.library.remove(id).unwrap(),
                "relocate" => {
                    add_file(&state, &moved, Some(id)).unwrap();
                }
                "readd" => {
                    state.library.remove(id).unwrap();
                    add_file(&state, &original.file, None).unwrap();
                }
                _ => {
                    let other = crate::tests::sample("anchors.chm");
                    state
                        .library
                        .register(chimera_store::Book {
                            path: original.file.clone(),
                            ..other.saved(false).unwrap()
                        })
                        .unwrap();
                }
            }
            let before = state.store.books().unwrap();
            let cleanup = state.store.pending_index_cleanup().unwrap();
            assert!(
                matches!(
                    activate(&state, book, page, None, 0, None, pending),
                    Err(ApiError::NotFound)
                ),
                "{change}"
            );
            assert!(state.sessions.book(id).unwrap().is_none());
            assert_eq!(state.store.books().unwrap(), before);
            assert_eq!(state.store.pending_index_cleanup().unwrap(), cleanup);
            if change == "readd" {
                assert!(open_file(&state, &original.file, Some(id), None, 0).is_ok());
            } else {
                assert!(matches!(
                    open_file(&state, &original.file, Some(id), None, 0),
                    Err(ApiError::NotFound)
                ));
                assert!(open_file(&state, &original.file, None, None, 0).is_ok());
            }
        }
    }

    #[test]
    fn opening_an_unregistered_expected_book_and_parallel_tabs_is_allowed() {
        let state = library_state();
        let a = crate::tests::sample("basic-utf8.chm");
        let first = state
            .library
            .begin(Intent::Open(Some(a.id.clone())))
            .unwrap();
        let second = state
            .library
            .begin(Intent::Open(Some(a.id.clone())))
            .unwrap();
        let other = crate::tests::sample("anchors.chm");
        add_file(&state, &other.file, None).unwrap();
        for request in [first, second] {
            let opened = open_requested_file(&state, &a.file, request, None, 0).unwrap();
            assert_eq!(opened.info.book, a.id);
            assert!(state.sessions.get(&opened.session).is_ok());
        }
    }

    #[test]
    fn expected_book_relocates_without_opening_and_guards_default_page_retry() {
        let state = library_state();
        let original = crate::tests::sample("basic-utf8.chm");
        let dir = tempfile::tempdir().unwrap();
        let moved = dir.path().join("moved.chm");
        std::fs::copy(&original.file, &moved).unwrap();
        let first = add_file(&state, &original.file, None).unwrap();
        let relocated = add_file(&state, &moved, Some(&first.book)).unwrap();
        assert_eq!(relocated.book, first.book);
        assert_eq!(relocated.added_at, first.added_at);
        assert_eq!(relocated.last_opened_at, None);
        let saved = state.store.books().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].path, moved.canonicalize().unwrap());
        assert!(state.sessions.book(&first.book).unwrap().is_none());

        let missing = Locator::page(first.book.clone(), "/missing.htm");
        let open = |locator| open_file(&state, &moved, Some(&first.book), locator, 0);
        assert!(matches!(open(Some(missing)), Err(ApiError::NotFound)));
        // 位置失效后到重试前，原路径可能已换成另一本书。
        let other = crate::tests::sample("cross-book-b.chm");
        std::fs::copy(&other.file, &moved).unwrap();
        assert!(matches!(open(None), Err(ApiError::InvalidInput)));
        assert_eq!(state.store.books().unwrap(), saved);
        assert!(state.sessions.book(&other.id).unwrap().is_none());
        std::fs::copy(&original.file, &moved).unwrap();
        let opened = open(None).unwrap();
        assert_eq!(opened.info.book, first.book);
        assert!(state.sessions.get(&opened.session).is_ok());
        assert!(state.store.books().unwrap()[0].last_opened_at.is_some());
    }

    #[test]
    fn relocation_preserves_opened_history_and_same_metadata_cannot_evade_expected_book() {
        use std::fs;
        let state = library_state();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("copy.chm");
        let original = crate::tests::sample("basic-utf8.chm");
        fs::copy(&original.file, &file).unwrap();
        let saved = chimera_store::Book {
            added_at: 12,
            last_opened_at: Some(34),
            ..original.saved(false).unwrap()
        };
        state.store.upsert_book(&saved).unwrap();
        let position = Locator::page(saved.id.clone(), "/beacon.htm");
        state.store.set_position(&position).unwrap();
        state
            .store
            .add_bookmark_with_note(&position, "saved", Some("note"))
            .unwrap();
        let relocated = add_file(&state, &file, Some(&saved.id)).unwrap();
        assert_eq!(
            (relocated.added_at, relocated.last_opened_at),
            (12, Some(34))
        );
        assert!(state.sessions.book(&saved.id).unwrap().is_none());
        let before = state.store.books().unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        let mut bytes = fs::read(crate::tests::sample("cross-book-b.chm").file.clone()).unwrap();
        bytes.resize(saved.size as usize, 0);
        bytes[104..112].copy_from_slice(&saved.size.to_le_bytes());
        fs::write(&file, &bytes).unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(file.metadata().unwrap().modified().unwrap(), modified);
        assert!(matches!(
            add_file(&state, &file, Some(&saved.id)),
            Err(ApiError::InvalidInput)
        ));
        assert!(matches!(
            open_file(&state, &file, Some(&saved.id), None, 0),
            Err(ApiError::InvalidInput)
        ));
        assert_eq!(state.store.books().unwrap(), before);
        assert!(state.store.pending_index_cleanup().unwrap().is_empty());
        let new_id = BookId::from_content(&bytes);
        assert!(state.sessions.book(&new_id).unwrap().is_none());
        let replacement = add_file(&state, &file, None).unwrap();
        assert_eq!(replacement.book, new_id);
        let visible = state.store.books().unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, new_id);
        assert!(state.store.position(&new_id).unwrap().is_none());
        assert!(state.store.bookmarks(&new_id).unwrap().is_empty());
        state.library.remove(&new_id).unwrap();
        assert_eq!(fs::read(&file).unwrap(), bytes);
        let restored = add_file(&state, &original.file, Some(&saved.id)).unwrap();
        assert_eq!((restored.added_at, restored.last_opened_at), (12, Some(34)));
        assert_eq!(state.store.position(&saved.id).unwrap(), Some(position));
        assert_eq!(
            state.store.bookmarks(&saved.id).unwrap()[0].note.as_deref(),
            Some("note")
        );
    }

    #[test]
    fn expected_book_mismatch_never_registers_or_creates_a_session() {
        let state = library_state();
        let a = crate::tests::sample("cross-book-a.chm");
        let b = crate::tests::sample("cross-book-b.chm");
        add_file(&state, &a.file, None).unwrap();
        let before = state.store.books().unwrap();
        assert!(matches!(
            add_file(&state, &b.file, Some(&a.id)),
            Err(ApiError::InvalidInput)
        ));
        let locator = Locator::page(b.id.clone(), "/index.htm");
        for (file, position) in [
            (&b.file, None),
            (&b.file, Some(locator.clone())),
            (&a.file, Some(locator)),
        ] {
            assert!(matches!(
                open_file(&state, file, Some(&a.id), position, 0),
                Err(ApiError::InvalidInput)
            ));
        }
        assert_eq!(state.store.books().unwrap(), before);
        assert!(state.sessions.book(&a.id).unwrap().is_none());
        assert!(state.sessions.book(&b.id).unwrap().is_none());
        // 旧调用仍可按路径打开，并保留原有的 Locator 身份检查。
        let wrong_book = Locator::page(a.id.clone(), "/index.htm");
        assert!(matches!(
            open_file(&state, &b.file, None, Some(wrong_book), 0),
            Err(ApiError::NotFound)
        ));
        assert_eq!(
            open_file(&state, &b.file, None, None, 0).unwrap().info.book,
            b.id
        );
    }

    #[test]
    fn legacy_expansion_maps_sibling_paths_to_preorder_parents() {
        // 根 0 的子项 0.1 有一个子项。根 1 是叶子，根 2 的序号为 5。
        let parents = [None, Some(0), Some(0), Some(2), None, None, Some(5)];
        let paths = [
            "2",
            "0.1",
            "0.1",
            "0",
            "0.0",
            "1",
            "0.1.0",
            "7",
            "0..1",
            "0.01",
            "+2",
            "999999999999999999999",
        ];
        assert_eq!(
            legacy_expansion(parents, &paths.map(str::to_owned)),
            [0, 2, 5]
        );
    }

    #[test]
    fn bookmark_queries_reject_credentials_fragments_and_overlong_urls() {
        let sessions = crate::Sessions::new(false);
        let source = sessions
            .open(crate::tests::sample("basic-utf8.chm"), 0, None)
            .unwrap();
        let locator = Locator::page(source.book.id.clone(), "/index.htm");
        let check = |query: &str| validate_bookmark_query(&sessions, &locator, query);
        assert!(check("").is_ok());
        assert!(check("view=2&source=a%23b&x=1&x=2").is_ok());
        assert!(check("x=2#a").is_err());
        assert!(check("x=\n").is_err());
        assert!(check(&"x".repeat(MAX_LINK - 1)).is_err());
        assert!(check(&format!("x={}", source.token)).is_err());
        assert!(
            check(&format!(
                "x=%{:02X}{}",
                source.token.as_bytes()[0],
                &source.token[1..]
            ))
            .is_err()
        );
    }

    #[test]
    fn cross_book_query_keeps_target_encoding_and_checks_the_session() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/chm-built/chmcmd");
        let first = Book::open(&dir.join("cross-book-a.chm")).unwrap();
        let sessions = crate::Sessions::new(false);
        let session = sessions
            .open(Arc::new(first), sessions.generation().unwrap(), None)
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
            Page {
                path: "/index.htm".into(),
                query: None,
                fragment: Some("A".into())
            },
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

    #[test]
    fn external_confirmation_requires_explicit_approval_and_consumes_every_token() {
        use std::cell::Cell;

        let sessions = Sessions::new(false);
        let generation = sessions.generation().unwrap();
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/chm-built/chmcmd/cross-book-a.chm");
        let source = sessions
            .open(Arc::new(Book::open(&file).unwrap()), generation, None)
            .unwrap();
        let pending = ExternalLinks::default();
        let canonical = "https://example.invalid/";
        let prepare = || {
            pending
                .prepare(
                    external_url("HTTPS://Example.Invalid:443").unwrap(),
                    generation,
                    source.token.clone(),
                )
                .unwrap()
        };
        let opens = Cell::new(0);
        let opener = |url: &Url| {
            assert_eq!(url.as_str(), canonical);
            opens.set(opens.get() + 1);
            Ok(())
        };
        for (answer, expected_opens) in [(Ok(false), 0), (Err(ApiError::Io), 0), (Ok(true), 1)] {
            let confirmation = prepare();
            assert_eq!(confirmation.url, canonical);
            assert_eq!(
                pending.open(
                    &sessions,
                    &confirmation.token,
                    |url, _| {
                        assert_eq!(url.as_str(), canonical);
                        answer
                    },
                    opener
                ),
                expected_opens == 1
            );
            assert!(!pending.open(
                &sessions,
                &confirmation.token,
                |_, _| panic!("used"),
                opener
            ));
            assert_eq!(opens.get(), expected_opens);
        }

        let expired = prepare();
        pending
            .0
            .lock()
            .unwrap()
            .get_mut(&expired.token)
            .unwrap()
            .created -= LINK_CONFIRMATION_TTL;
        assert!(!pending.open(&sessions, &expired.token, |_, _| panic!("expired"), opener));

        let closed = prepare();
        assert!(!pending.open(
            &sessions,
            &closed.token,
            |_, _| {
                sessions.close(&source.token)?;
                Ok(true)
            },
            opener
        ));
        assert!(!pending.open(&sessions, &prepare().token, |_, _| panic!("closed"), opener));

        let source = sessions
            .open(Arc::new(Book::open(&file).unwrap()), generation, None)
            .unwrap();
        let reload = pending
            .prepare(
                external_url(canonical).unwrap(),
                generation,
                source.token.clone(),
            )
            .unwrap();
        assert!(!pending.open(
            &sessions,
            &reload.token,
            |_, _| {
                sessions.clear();
                Ok(true)
            },
            opener
        ));
        assert_eq!(opens.get(), 1);
    }

    #[test]
    fn rust_serialization_matches_checked_typescript_samples() {
        use serde_json::json;

        let book: BookId = "00".repeat(32).parse().unwrap();
        let opened = OpenedBook {
            info: BookInfo {
                schema_version: SCHEMA_VERSION,
                book: book.clone(),
                file: "sample.chm".into(),
                title: "Sample".into(),
                default_topic: None,
                lcid: None,
                entry_count: 4,
                keyword_count: 2,
                encoding: "UTF-8",
            },
            session: "sample-session".into(),
            content_base: "chm://localhost/sample/".into(),
            url: "chm://localhost/sample/index.htm".into(),
            locator: None,
        };
        let external = ExternalConfirmation {
            url: "https://example.invalid/".into(),
            token: "sample-confirmation".into(),
        };
        let errors = [
            ApiError::InvalidInput,
            ApiError::NotFound,
            ApiError::Ambiguous,
            ApiError::SessionClosed,
            ApiError::ContentUnavailable,
            ApiError::Cancelled,
            ApiError::Forbidden,
            ApiError::Book,
            ApiError::Storage,
            ApiError::Search,
            ApiError::Busy,
            ApiError::Io,
            ApiError::Internal,
        ];
        let locator: Locator = serde_json::from_value(json!({
            "book": book, "path": "/index.htm", "quote": {"exact": "word"}
        }))
        .unwrap();
        let bookmarks = [
            chimera_store::Bookmark {
                id: 4,
                locator: locator.clone(),
                title: "Sample".into(),
                query: None,
                created_at: 1,
                note: Some("记下".into()),
            },
            chimera_store::Bookmark {
                id: 5,
                locator: locator.clone(),
                title: "Plain".into(),
                query: None,
                created_at: 2,
                note: None,
            },
        ];
        let forked = OpenedBook {
            info: opened.info.clone(),
            session: "sample-fork".into(),
            content_base: "chm://localhost/fork/".into(),
            url: "chm://localhost/fork/index.htm".into(),
            locator: None,
        };
        let alink = [
            AlinkResult {
                available: true,
                pages: vec![crate::book::AlinkPage {
                    query: None,
                    title: "Sample".into(),
                    path: "/index.htm".into(),
                    fragment: Some("part".into()),
                }],
            },
            AlinkResult {
                available: false,
                pages: vec![],
            },
        ];
        let actual = json!({
            "library_add": [
                { "path": "sample.chm" },
                { "path": "moved.chm", "expectedBook": book },
            ],
            "open_book": [
                { "path": "sample.chm" },
                { "path": "sample.chm", "locator": locator },
                { "path": "moved.chm", "expectedBook": book, "locator": locator },
                { "path": "moved.chm", "expectedBook": book },
                { "path": "sample.chm", "recordOpen": true },
                { "path": "moved.chm", "expectedBook": book, "recordOpen": false, "locator": locator },
                { "path": "moved.chm", "expectedBook": book, "recordOpen": false },
            ],
            "position_set": [
                { "locator": locator },
                { "locator": locator, "firstReadSession": opened.session },
            ],
            "opened": opened,
            "forked": forked,
            "page_target": crate::protocol::PageTarget {
                path: "/A.htm".into(),
                query: Some("mode=one+two".into()),
                fragment: Some("part".into()),
                url: "chm://localhost/sample/A.htm?mode=one+two#part".into(),
                exists: true,
            },
            "bookmarks": bookmarks,
            "toc_expansion": [0u32, 29],
            "alink": alink,
            "search": crate::search::wire_sample(&book),
            "errors": errors,
            "external": external,
            "external_open": ExternalOpen { opened: false },
            "rejected": OpenRequest::Rejected { error: ApiError::InvalidInput },
        });
        let expected: Value =
            serde_json::from_str(include_str!("../../ipc/wire-samples.json")).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn added_commands_reject_out_of_bounds_input() {
        let no_note: BookmarkPatch =
            serde_json::from_value(serde_json::json!({"title": "a"})).unwrap();
        let clear_note: BookmarkPatch =
            serde_json::from_value(serde_json::json!({"note": null})).unwrap();
        assert_eq!(no_note.note, None);
        assert_eq!(clear_note.note, Some(None));
        assert!(
            serde_json::from_value::<BookmarkPatch>(serde_json::json!({"title": null})).is_err()
        );
        assert!(
            validate_bookmark_fields(Some(&"a".repeat(1024)), Some(&"🎲".repeat(2000))).is_ok()
        );
        assert_eq!(
            validate_bookmark_fields(Some(&"a".repeat(1025)), None),
            Err(ApiError::InvalidInput)
        );
        assert_eq!(
            validate_bookmark_fields(None, Some(&"🎲".repeat(2001))),
            Err(ApiError::InvalidInput)
        );
        assert!(validate_expansion(&[0, 99_999]).is_ok());
        assert_eq!(validate_expansion(&[100_000]), Err(ApiError::InvalidInput));
        assert_eq!(
            validate_expansion(&vec![0; 100_001]),
            Err(ApiError::InvalidInput)
        );
        assert!(validate_alink_keywords(&["甲".repeat(256)]).is_ok());
        assert!(
            validate_alink_keywords(&[format!("{}a", "🎲".repeat(255)), "🎲".repeat(256)]).is_ok()
        );
        for keywords in [
            vec![],
            vec![" ".into()],
            vec!["a\0".into()],
            vec!["甲".repeat(257)],
            vec!["甲".into(); 33],
            vec!["甲".repeat(256); 4],
            vec!["🎲".repeat(256); 2],
        ] {
            assert_eq!(
                validate_alink_keywords(&keywords),
                Err(ApiError::InvalidInput)
            );
        }
        let token = random_token().unwrap();
        let input = |json| tauri::ipc::InvokeBody::Json(json);
        assert!(fork_input(&input(serde_json::json!({"session": token}))).is_ok());
        assert!(matches!(
            fork_input(&input(
                serde_json::json!({"session": token, "path": "extra.chm"})
            )),
            Err(ApiError::InvalidInput)
        ));
        assert!(matches!(
            fork_input(&input(serde_json::json!({"session": "a".repeat(44)}))),
            Err(ApiError::InvalidInput)
        ));
    }

    #[test]
    fn forked_book_sessions_are_independently_revoked_and_book_bound() {
        use tauri::http::{Request, StatusCode};
        for mapped in [false, true] {
            let sessions = Sessions::new(mapped);
            let generation = sessions.generation().unwrap();
            let a = sessions
                .open(crate::tests::sample("cross-book-a.chm"), generation, None)
                .unwrap();
            let b = sessions
                .open(crate::tests::sample("cross-book-b.chm"), generation, None)
                .unwrap();
            let a_page = a.book.default_page().unwrap().path;
            let a_url = format!("{}{}", a.base, a_page.trim_start_matches('/'));
            let get = |url: &str| {
                let request = Request::builder().uri(url).body(Vec::new()).unwrap();
                sessions.serve(crate::MAIN, &request, false).status()
            };
            let first = fork_book(&sessions, &a, generation).unwrap();
            assert_ne!(a.base, first.content_base);
            assert_ne!(a.token, first.session);
            assert_eq!(get(&first.url), StatusCode::OK);
            sessions.close(&first.session).unwrap();
            assert_eq!(get(&first.url), StatusCode::FORBIDDEN);
            assert_eq!(get(&a_url), StatusCode::OK);

            let second = fork_book(&sessions, &a, generation).unwrap();
            let b_page = b.book.default_page().unwrap().path;
            let b_wrong_base = b.base.replace(&b.token, &second.session);
            assert_eq!(
                get(&format!("{b_wrong_base}{}", b_page.trim_start_matches('/'))),
                StatusCode::FORBIDDEN
            );
            sessions.close(&a.token).unwrap();
            assert_eq!(get(&a_url), StatusCode::FORBIDDEN);
            assert_eq!(get(&second.url), StatusCode::OK);
            assert!(matches!(
                fork_book(&sessions, &a, generation),
                Err(ApiError::SessionClosed)
            ));
            assert!(matches!(
                sessions.get(&a.token),
                Err(ApiError::SessionClosed)
            ));

            let registered = sessions.get(&second.session).unwrap();
            for _ in 2..crate::protocol::MAX_SESSIONS {
                fork_book(&sessions, &registered, generation).unwrap();
            }
            assert!(matches!(
                fork_book(&sessions, &registered, generation),
                Err(ApiError::Busy)
            ));
            sessions.clear();
            assert!(matches!(
                fork_book(&sessions, &registered, generation),
                Err(ApiError::SessionClosed)
            ));
        }
    }
}
