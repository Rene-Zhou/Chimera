//! 只读工具在读取和返回时都复核标签或可见书库。绝不接受文件名或临时打开请求。
use super::*;
use crate::book::{Book, is_page, locator_path, validate_locator};
use chimera_chm::encoding::{decode, detect_page_encoding};
use chimera_content::text::extract_text_at;
use chimera_locator::{BookId, Locator, TextQuote};
use chimera_store::BookLocation;

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum AgentScope {
    Session { session: String },
    Library,
}

pub(super) fn scoped<T>(
    state: &AppState,
    scope: &AgentScope,
    id: &BookId,
    work: impl FnOnce(&Book) -> ApiResult<T>,
) -> ApiResult<T> {
    let generation = state.sessions.generation()?;
    let result = match scope {
        AgentScope::Session { session } => {
            let current = state.sessions.get(session)?;
            if current.book.id != *id {
                return Err(ApiError::Forbidden);
            }
            let value = work(&current.book)?;
            if !current.book.source_unchanged()
                || !Arc::ptr_eq(&current, &state.sessions.get(session)?)
            {
                return Err(ApiError::SessionClosed);
            }
            value
        }
        AgentScope::Library => {
            let (books, usage) = state.library.snapshot()?;
            let saved = books
                .iter()
                .find(|b| b.id == *id)
                .ok_or(ApiError::Forbidden)?;
            let book = usage.open(saved)?;
            if book.id != *id {
                return Err(ApiError::Forbidden);
            }
            let value = work(&book)?;
            if !book.source_unchanged()
                || state.store.book_location(id)? != BookLocation::Visible(saved.path.clone())
            {
                return Err(ApiError::Forbidden);
            }
            value
        }
    };
    if state.sessions.generation()? != generation {
        return Err(ApiError::SessionClosed);
    }
    Ok(result)
}

#[tauri::command]
pub(crate) async fn agent_toc(
    state: State<'_, AppState>,
    scope: AgentScope,
    book: BookId,
) -> ApiResult<Sitemap> {
    let state = state.inner().clone();
    blocking(move || scoped(&state, &scope, &book, Sitemap::toc)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReadInput {
    scope: AgentScope,
    book: BookId,
    path: String,
    fragment: Option<String>,
    offset: Option<usize>,
    max_chars: Option<usize>,
}
#[derive(Serialize)]
pub(crate) struct Page {
    pub(super) schema_version: u32,
    pub(super) book: BookId,
    pub(super) path: String,
    pub(super) title: String,
    pub(super) section_path: Vec<String>,
    pub(super) text: String,
    pub(super) offset: usize,
    pub(super) total_chars: usize,
    pub(super) next_offset: Option<usize>,
}

fn page(book: &Book, path: &str, fragment: Option<&str>) -> ApiResult<Page> {
    if path.len() > crate::MAX_LINK
        || !path.starts_with('/')
        || path.contains('#')
        || fragment.is_some_and(|f| f.is_empty() || f.chars().count() > 1024)
    {
        return Err(ApiError::InvalidInput);
    }
    let entry = book
        .entry(path)
        .filter(|e| is_page(e) && e.path == path)
        .ok_or(ApiError::NotFound)?;
    let bytes = book
        .chm
        .container()
        .read_range(entry, 0..entry.length.min(16 * 1024 * 1024))?;
    let text = decode(&bytes, detect_page_encoding(&bytes, book.document_encoding));
    let (page, anchor) = extract_text_at(&text, fragment);
    let offset = if fragment.is_some() {
        anchor.ok_or(ApiError::NotFound)?
    } else {
        0
    };
    let toc = book.toc()?;
    let mut candidates = toc.nodes.iter().filter(|n| n.path.as_deref() == Some(path));
    let mut node = candidates
        .clone()
        .find(|n| n.fragment.as_deref() == fragment)
        .or_else(|| candidates.next());
    let mut section_path = vec![];
    while let Some(n) = node {
        section_path.push(n.title.clone());
        node = n.parent_id.and_then(|i| toc.nodes.get(i as usize));
    }
    section_path.reverse();
    Ok(Page {
        schema_version: SCHEMA_VERSION,
        book: book.id.clone(),
        path: path.to_owned(),
        title: page.title.unwrap_or_else(|| path.to_owned()),
        section_path,
        offset,
        total_chars: page.text.chars().count(),
        text: page.text,
        next_offset: None,
    })
}

pub(super) fn read(state: &AppState, request: ReadInput) -> ApiResult<Page> {
    let limit = request.max_chars.unwrap_or(4000);
    if !(1..=8000).contains(&limit) {
        return Err(ApiError::InvalidInput);
    }
    scoped(state, &request.scope, &request.book, |book| {
        let mut page = page(book, &request.path, request.fragment.as_deref())?;
        page.offset = page
            .offset
            .checked_add(request.offset.unwrap_or_default())
            .filter(|n| *n <= page.total_chars)
            .ok_or(ApiError::InvalidInput)?;
        page.text = page.text.chars().skip(page.offset).take(limit).collect();
        let next = page.offset + limit;
        page.next_offset = (next < page.total_chars).then_some(next);
        Ok(page)
    })
}

#[tauri::command]
pub(crate) async fn agent_read(state: State<'_, AppState>, request: ReadInput) -> ApiResult<Page> {
    let state = state.inner().clone();
    blocking(move || read(&state, request)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CiteInput {
    scope: AgentScope,
    book: BookId,
    path: String,
    exact: String,
    near: Option<usize>,
}
#[derive(Serialize)]
pub(crate) struct Citation {
    pub(super) locator: Locator,
    pub(super) title: String,
    pub(super) section_path: Vec<String>,
}

// 正文已折叠空白。逐字符匹配允许重叠引文，near 按标量而非字节度量。
fn quote(page: &Page, exact: &str, near: usize) -> ApiResult<Locator> {
    let text = &page.text;
    let (start, first) = text
        .char_indices()
        .enumerate()
        .filter_map(|(n, (i, _))| text[i..].starts_with(exact).then_some((n, i)))
        .min_by_key(|(n, _)| n.abs_diff(near))
        .ok_or(ApiError::NotFound)?;
    let prefix = text[..first]
        .char_indices()
        .rev()
        .nth(31)
        .map_or(0, |(i, _)| i);
    let mut locator = Locator::page(page.book.clone(), locator_path(&page.path));
    locator.progress = Some(start as f32 / page.total_chars as f32);
    locator.quote = Some(TextQuote {
        prefix: text[prefix..first].to_owned(),
        exact: exact.into(),
        suffix: text[first + exact.len()..].chars().take(32).collect(),
    });
    validate_locator(&locator)?;
    Ok(locator)
}

pub(super) fn cite(state: &AppState, request: CiteInput) -> ApiResult<Citation> {
    if request.exact.trim().is_empty() || request.exact.chars().count() > 500 {
        return Err(ApiError::InvalidInput);
    }
    let exact = request
        .exact
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    scoped(state, &request.scope, &request.book, |book| {
        let page = page(book, &request.path, None)?;
        Ok(Citation {
            locator: quote(&page, &exact, request.near.unwrap_or_default())?,
            title: page.title,
            section_path: page.section_path,
        })
    })
}
#[tauri::command]
pub(crate) async fn agent_cite(
    state: State<'_, AppState>,
    request: CiteInput,
) -> ApiResult<Citation> {
    let state = state.inner().clone();
    blocking(move || cite(&state, request)).await
}

use crate::search::Status;
use std::collections::HashSet;

// 会话按对象复核。全库按搜索开始时的登记版本排除移出后重新加入的旧命中。
// 重新打开并哈希候选来源，最后再统一核对登记，避免核验后一本书时前一本书被移出。
pub(super) fn allowed_books(
    state: &AppState,
    scope: &AgentScope,
    ids: &[BookId],
    revision: Option<chimera_store::LibraryRevision>,
) -> ApiResult<HashSet<BookId>> {
    let wanted = ids.iter().collect::<HashSet<_>>();
    let mut allowed = HashSet::new();
    match scope {
        AgentScope::Session { session } => {
            let current = state.sessions.get(session)?;
            let id = &current.book.id;
            if !current.book.source_unchanged()
                || !Arc::ptr_eq(&current, &state.sessions.get(session)?)
            {
                return Err(ApiError::SessionClosed);
            }
            if matches!(state.store.book_location(id)?, BookLocation::Hidden) {
                return Err(ApiError::NotFound);
            }
            if wanted.contains(id) {
                allowed.insert(id.clone());
            }
        }
        AgentScope::Library if !wanted.is_empty() => {
            let revision = match revision {
                Some(rev) => rev,
                None => state.store.library_revision()?,
            };
            let (books, usage) = state.library.snapshot()?;
            let mut verified = Vec::new();
            for saved in &books {
                if wanted.contains(&saved.id)
                    && state.store.registration_current(revision, saved)?
                    && usage.open(saved).is_ok_and(|book| book.id == saved.id)
                {
                    verified.push(saved);
                }
            }
            for saved in verified {
                if state.store.registration_current(revision, saved)?
                    && state.store.book_location(&saved.id)?
                        == BookLocation::Visible(saved.path.clone())
                {
                    allowed.insert(saved.id.clone());
                }
            }
        }
        AgentScope::Library => {}
    }
    Ok(allowed)
}

pub(super) fn check_scope(state: &AppState, scope: &AgentScope, ids: &[BookId]) -> ApiResult<()> {
    if ids.len() > MAX_BOOKS {
        return Err(ApiError::InvalidInput);
    }
    let generation = state.sessions.generation()?;
    let allowed = allowed_books(state, scope, ids, None)?;
    if generation != state.sessions.generation()? {
        return Err(ApiError::SessionClosed);
    }
    if ids.iter().all(|id| allowed.contains(id)) {
        Ok(())
    } else {
        Err(ApiError::NotFound)
    }
}

pub(super) fn search_delivery(state: &AppState, scope: &AgentScope, id: &str) -> ApiResult<Status> {
    let generation = state.sessions.generation()?;
    let token = match scope {
        AgentScope::Session { session } => Some(session.as_str()),
        AgentScope::Library => None,
    };
    let (status, revision) = state.jobs.for_agent(id, generation, token)?;
    if let Some(session) = token {
        state.sessions.get(session)?;
    }
    let result = if matches!(status, Status::Finished { .. }) {
        let allowed = allowed_books(state, scope, &status.hit_books(), revision)?;
        status.for_books(&allowed)
    } else {
        status
    };
    let owner = token.map(|token| state.sessions.get(token)).transpose()?;
    state
        .sessions
        .while_current(generation, owner.as_deref(), || Ok(result))
}

#[tauri::command]
pub(crate) async fn agent_search_status(
    state: State<'_, AppState>,
    scope: AgentScope,
    job: String,
) -> ApiResult<Status> {
    let state = state.inner().clone();
    blocking(move || search_delivery(&state, &scope, &job)).await
}

#[tauri::command]
pub(crate) async fn agent_scope_check(
    state: State<'_, AppState>,
    scope: AgentScope,
    books: SourceBooks,
) -> ApiResult<()> {
    let state = state.inner().clone();
    blocking(move || check_scope(&state, &scope, &books.0)).await
}
