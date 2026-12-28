//! 在调用内容管线之前校验地址，并限制并行读取和改写数。

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, RwLock, mpsc};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chimera_content::path::decode_fragment;
use chimera_content::serve::{ByteRange, ContentResponse, ContentService, ServeOptions, csp};
use chimera_locator::BookId;
use serde::Serialize;
use tauri::http::{Method, Request, Response, StatusCode, Uri, header};

use crate::smoke::Smoke;
use crate::{
    APP_ORIGIN, ApiError, ApiResult, CONTENT_ENABLED, MAIN, MAX_LINK,
    book::{Book, locator_path, page_url_with_query},
};

pub(crate) const MAX_SESSIONS: usize = 64;
const WORKERS: usize = 2;
const QUEUE_CAPACITY: usize = 64;
const HTTP_MAPPING: bool = cfg!(any(windows, target_os = "android"));

// 移动端的独立阅读视图须另行评审，不能通过开启 main 的内容协议接入。
#[cfg(any(target_os = "android", target_os = "ios"))]
const _: () = assert!(!CONTENT_ENABLED, "移动端主窗口必须禁用书页协议");

pub(crate) fn random_token() -> ApiResult<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| ApiError::Internal)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

pub(crate) fn valid_token(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn base_url(book: &BookId, token: &str, mapped: bool) -> String {
    if mapped {
        format!("http://chm.localhost/{book}/{token}/")
    } else {
        format!("chm://localhost/{book}/{token}/")
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Address<'a> {
    book: &'a str,
    token: &'a str,
    path: &'a str,
}

fn address(uri: &Uri, mapped: bool) -> Option<Address<'_>> {
    let authority = uri.authority()?.as_str();
    match (mapped, uri.scheme_str()?, authority) {
        (true, "http", "chm.localhost") | (_, "chm", "localhost") => {}
        _ => return None,
    }
    let (book, path) = uri.path().strip_prefix('/')?.split_once('/')?;
    let (token, path) = path.split_once('/')?;
    if book.len() != 64
        || !book
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        || !valid_token(token)
        || path
            .len()
            .saturating_add(uri.query().map_or(0, |query| query.len() + 1))
            > MAX_LINK
    {
        return None;
    }
    Some(Address { book, token, path })
}

// 只保留当前会话已经改写的 HTML。64 个会话合计正文上限移动端 16 MiB、桌面端 64 MiB。
const PAGE_CACHE_BYTES: usize = if cfg!(any(target_os = "android", target_os = "ios")) {
    256 * 1024
} else {
    1024 * 1024
};
type RecentPages = VecDeque<(String, Option<String>, ContentResponse)>;

pub(crate) struct Session {
    pub token: String,
    pub base: String,
    pub book: Arc<Book>,
    service: ContentService,
    pages: Mutex<RecentPages>,
}

#[derive(Debug, Serialize)]
pub(crate) struct PageTarget {
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
    pub url: String,
    pub exists: bool,
}

impl Session {
    fn new(
        book: Arc<Book>,
        mapped: bool,
        ancestors: impl FnOnce(&str) -> Vec<String>,
    ) -> ApiResult<Arc<Self>> {
        let token = random_token()?;
        let base = base_url(&book.id, &token, mapped);
        let service = ContentService::with_paths(
            book.chm.container().clone(),
            book.path_index(),
            ServeOptions {
                book: book.id.clone(),
                book_encoding: book.document_encoding,
                path_encoding: book.path_encoding,
                origin_base: base.clone(),
                inject_theme: false,
                frame_ancestors: ancestors(&base),
            },
        );
        Ok(Arc::new(Self {
            token,
            base,
            book,
            service,
            pages: Mutex::default(),
        }))
    }

    fn content(
        &self,
        path: &str,
        query: Option<&str>,
        range: Option<ByteRange>,
    ) -> ContentResponse {
        if range.is_some() || path.len().saturating_add(query.map_or(0, str::len)) > MAX_LINK {
            return self.service.serve(path, query, range);
        }
        let matches =
            |p: &(String, Option<String>, ContentResponse)| p.0 == path && p.1.as_deref() == query;
        if let Ok(mut pages) = self.pages.lock()
            && let Some(i) = pages.iter().position(matches)
            && let Some(hit) = pages.remove(i)
        {
            let response = hit.2.clone();
            pages.push_front(hit);
            return response;
        }
        let response = self.service.serve(path, query, None);
        if response.status == 200
            && response.mime.starts_with("text/html")
            && response.body.len() <= PAGE_CACHE_BYTES
            && let Ok(mut pages) = self.pages.lock()
        {
            pages.retain(|p| !matches(p));
            let mut bytes =
                response.body.len() + pages.iter().map(|p| p.2.body.len()).sum::<usize>();
            while pages.len() >= 4 || bytes > PAGE_CACHE_BYTES {
                let Some(old) = pages.pop_back() else { break };
                bytes -= old.2.body.len();
            }
            pages.push_front((path.to_owned(), query.map(str::to_owned), response.clone()));
        }
        response
    }

    pub fn resolve_page_target(&self, href: &str) -> ApiResult<PageTarget> {
        let relative = href
            .strip_prefix(&self.base)
            .ok_or(ApiError::InvalidInput)?;
        if relative.len() > MAX_LINK || relative.chars().any(char::is_control) {
            return Err(ApiError::InvalidInput);
        }
        let (request, raw_fragment) = href
            .split_once('#')
            .map_or((href, None), |(request, fragment)| {
                (request, Some(fragment))
            });
        let uri = request.parse::<Uri>().map_err(|_| ApiError::InvalidInput)?;
        let raw_path = address(&uri, self.base.starts_with("http://"))
            .ok_or(ApiError::InvalidInput)?
            .path;
        let (path, entry) = self
            .service
            .resolve_request_path(raw_path)
            .ok_or(ApiError::InvalidInput)?;
        let actual = entry.map_or(path.as_str(), |entry| entry.path.as_str());
        let fragment = raw_fragment.map(|raw| decode_fragment(raw, self.book.path_encoding));
        let query = uri.query();
        let url = page_url_with_query(&self.base, actual, query, fragment.as_deref())?;
        Ok(PageTarget {
            path: locator_path(actual).into_owned(),
            query: query.map(str::to_owned),
            fragment,
            url,
            exists: entry.is_some(),
        })
    }
}

#[derive(Default)]
struct Registry {
    generation: u64,
    records: HashMap<String, Arc<Session>>,
    #[cfg(feature = "mobile-reader-runtime")]
    backend: Option<mobile::sessions::Backend>,
}

/// 排入文件工作线程前捕获。只有桌面可以单凭窗口代次打开。
#[derive(Clone)]
pub(crate) struct OpenPermit {
    pub generation: u64,
    #[cfg(feature = "mobile-reader-runtime")]
    native: Option<Arc<mobile::sessions::Grant>>,
}

/// 等待书库和文件服务期间，保留请求发起时的许可与来源。
pub(crate) struct Opening<'a> {
    pub session: &'a Arc<Session>,
    pub permit: OpenPermit,
    pub source: Option<&'a Session>,
}

impl From<u64> for OpenPermit {
    fn from(generation: u64) -> Self {
        Self {
            generation,
            #[cfg(feature = "mobile-reader-runtime")]
            native: None,
        }
    }
}

#[derive(Clone, Copy)]
enum TauriContent {
    Disabled,
    Desktop { mapped: bool },
}

// 独立阅读视图与会话共用注册表写锁。桌面和默认移动构建均不创建阅读服务。
#[derive(Default)]
struct Host {
    sessions: Registry,
    #[cfg(any(
        test,
        feature = "mobile-reader-test-host",
        feature = "mobile-reader-runtime"
    ))]
    view: Option<mobile::View>,
    #[cfg(feature = "mobile-reader-runtime")]
    reader: std::sync::Weak<mobile::Resources>,
}

pub(crate) struct Sessions {
    // 与会话共用窗口生命周期。授权只弱引用会话，关闭时在同一临界区撤销请求。
    pub(crate) network: crate::commands::Network,
    #[cfg(feature = "mobile-reader-runtime")]
    platform: Option<mobile::Platform>,
    // 首次写入和书库登记都在取得书库活动锁后才取此锁。撤销不用活动锁。
    // 视图和资源线程只取注册表锁。
    #[cfg(feature = "mobile-reader-runtime")]
    operations: RwLock<()>,
    registry: Arc<RwLock<Host>>,
    content: TauriContent,
    dev_origin: Option<String>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self::new(HTTP_MAPPING)
    }
}

impl Sessions {
    pub fn new(mapped: bool) -> Self {
        Self::for_platform(std::env::consts::OS, mapped)
    }

    fn for_platform(os: &str, mapped: bool) -> Self {
        // 映射只决定桌面地址的形式。即使桌面测试进程允许内容，也能走完整的移动端关闭路径。
        let content = if CONTENT_ENABLED && !matches!(os, "ios" | "android") {
            TauriContent::Desktop { mapped }
        } else {
            TauriContent::Disabled
        };
        Self {
            #[cfg(feature = "mobile-reader-runtime")]
            platform: match os {
                "ios" => Some(mobile::Platform::Ios),
                "android" => Some(mobile::Platform::Android),
                _ => None,
            },
            #[cfg(feature = "mobile-reader-runtime")]
            operations: RwLock::new(()),
            network: Default::default(),
            registry: Arc::default(),
            content,
            dev_origin: None,
        }
    }

    pub fn with_dev_origin(dev_origin: Option<String>) -> Self {
        Self {
            dev_origin,
            ..Self::default()
        }
    }

    /// 内存压力下释放会话的 HTML 和 LZX 缓存。等待缓存锁、释放缓冲区时不持有注册表锁。
    #[cfg_attr(not(test), allow(dead_code))] // 移动端原生内存通知在集成时接入。
    pub(crate) fn trim_memory(&self) {
        let sessions: Vec<_> = {
            let Ok(host) = self.registry.read() else {
                return;
            };
            host.sessions.records.values().cloned().collect()
        };
        for session in sessions {
            if let Ok(mut pages) = session.pages.lock() {
                pages.clear();
            }
            session.book.chm.clear_cache();
        }
    }

    pub fn generation(&self) -> ApiResult<u64> {
        Ok(self
            .registry
            .read()
            .map_err(|_| ApiError::Internal)?
            .sessions
            .generation)
    }

    /// 在解析文件和读取书库之前，原子获取窗口与后端身份。
    pub fn open_permit(&self) -> ApiResult<OpenPermit> {
        let host = self.registry.read().map_err(|_| ApiError::Internal)?;
        let generation = host.sessions.generation;
        match self.content {
            TauriContent::Desktop { .. } => Ok(generation.into()),
            #[cfg(feature = "mobile-reader-runtime")]
            TauriContent::Disabled => Ok(OpenPermit {
                generation,
                native: Some(host.sessions.native_grant()?.clone()),
            }),
            #[cfg(not(feature = "mobile-reader-runtime"))]
            TauriContent::Disabled => Err(ApiError::ContentUnavailable),
        }
    }

    pub fn open(
        &self,
        book: Arc<Book>,
        permit: impl Into<OpenPermit>,
        source: Option<&Session>,
    ) -> ApiResult<Arc<Session>> {
        let permit = permit.into();
        #[cfg(feature = "mobile-reader-runtime")]
        if let Some(grant) = permit.native {
            return self.open_native(book, permit.generation, source, &grant);
        }
        let TauriContent::Desktop { mapped } = self.content else {
            return Err(ApiError::ContentUnavailable);
        };
        let session = Session::new(book, mapped, |base| {
            frame_ancestors(base, self.dev_origin.as_deref())
        })?;
        self.registry
            .write()
            .map_err(|_| ApiError::Internal)?
            .sessions
            .register(permit.generation, source, &session)?;
        Ok(session)
    }

    /// 文件领取前及登记时复核原始许可，不能从同代重建的适配器补领。
    pub fn check_permit(&self, permit: &OpenPermit, source: Option<&Session>) -> ApiResult<()> {
        self.check_request(permit, source, None)
    }

    pub fn check_open(&self, opening: &Opening<'_>) -> ApiResult<()> {
        self.check_request(&opening.permit, opening.source, Some(opening.session))
    }

    fn check_request(
        &self,
        permit: &OpenPermit,
        source: Option<&Session>,
        target: Option<&Session>,
    ) -> ApiResult<()> {
        #[cfg(feature = "mobile-reader-runtime")]
        if matches!(self.content, TauriContent::Disabled) {
            let host = self.registry.read().map_err(|_| ApiError::Internal)?;
            let registry = &host.sessions;
            let grant = registry.native_grant()?;
            if !permit
                .native
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, grant))
            {
                return Err(ApiError::ContentUnavailable);
            }
            registry.check(permit.generation, source)?;
            registry.check(permit.generation, target)?;
        }
        let _ = (permit, source, target);
        Ok(())
    }

    /// 最终复核通过即授权一次不可撤销的书库事务。只在活动锁内调用，
    /// 与首次写入一样，SQLite 执行期间不持注册表锁。
    pub fn commit_open<T>(
        &self,
        opening: Option<&Opening<'_>>,
        work: impl FnOnce() -> ApiResult<T>,
    ) -> ApiResult<T> {
        #[cfg(feature = "mobile-reader-runtime")]
        if let Some(opening) = opening
            && matches!(self.content, TauriContent::Disabled)
        {
            let _commit = self.operations.read().map_err(|_| ApiError::Internal)?;
            self.check_open(opening)?;
            return work();
        }
        let _ = opening;
        work()
    }

    pub fn while_current<T>(
        &self,
        generation: u64,
        source: Option<&Session>,
        work: impl FnOnce() -> ApiResult<T>,
    ) -> ApiResult<T> {
        #[cfg(feature = "mobile-reader-runtime")]
        {
            let _operation = self.operations.read().map_err(|_| ApiError::Internal)?;
            self.while_registered(generation, source, || Ok(()))?;
            work()
        }
        #[cfg(not(feature = "mobile-reader-runtime"))]
        self.while_registered(generation, source, work)
    }

    // 视图只在此锁内做身份检查或非阻塞交接。后台慢操作用 while_current，
    // 撤销在其结束后取得注册表写锁，仍与每一次实际交付互斥。
    pub(crate) fn while_registered<T>(
        &self,
        generation: u64,
        source: Option<&Session>,
        work: impl FnOnce() -> ApiResult<T>,
    ) -> ApiResult<T> {
        let registry = self.registry.read().map_err(|_| ApiError::Internal)?;
        registry.sessions.check(generation, source)?;
        work()
    }

    pub fn get(&self, token: &str) -> ApiResult<Arc<Session>> {
        let host = self.registry.read().map_err(|_| ApiError::Internal)?;
        host.sessions
            .records
            .get(token)
            .filter(|_| host.sessions.accessible())
            .cloned()
            .ok_or(ApiError::SessionClosed)
    }

    /// 查询中不得夹带任一活动内容会话的原始或百分号转义凭证。
    pub fn query_has_token(&self, query: &str) -> ApiResult<bool> {
        let keys = self.active_tokens()?;
        let decoded = percent_encoding::percent_decode_str(query).decode_utf8_lossy();
        Ok(keys
            .iter()
            .any(|key| query.contains(key) || decoded.contains(key)))
    }

    /// 只复制活动凭证，避免在会话锁内扫描大段文本。
    pub(crate) fn active_tokens(&self) -> ApiResult<Vec<String>> {
        Ok(self
            .registry
            .read()
            .map_err(|_| ApiError::Internal)?
            .sessions
            .records
            .keys()
            .cloned()
            .collect())
    }

    pub fn book(&self, id: &BookId) -> ApiResult<Option<Arc<Book>>> {
        let registry = self.registry.read().map_err(|_| ApiError::Internal)?;
        if !registry.sessions.accessible() {
            return Ok(None);
        }
        Ok(registry
            .sessions
            .records
            .values()
            .find(|session| &session.book.id == id)
            .map(|session| session.book.clone()))
    }

    #[cfg(feature = "mobile-reader-runtime")]
    fn revocation(&self) -> ApiResult<std::sync::RwLockWriteGuard<'_, ()>> {
        self.operations.write().map_err(|_| ApiError::Internal)
    }

    pub fn close(&self, token: &str) -> ApiResult<()> {
        #[cfg(feature = "mobile-reader-runtime")]
        let _revoke = self.revocation()?;
        let mut host = self.registry.write().map_err(|_| ApiError::Internal)?;
        #[cfg(any(
            test,
            feature = "mobile-reader-test-host",
            feature = "mobile-reader-runtime"
        ))]
        host.revoke(token);
        let removed = host.sessions.records.remove(token);
        if let Some(session) = &removed {
            self.network.cancel_book(&session.book.id);
        }
        drop(host);
        drop(removed);
        Ok(())
    }

    pub fn clear(&self) -> Option<u64> {
        #[cfg(feature = "mobile-reader-runtime")]
        let _revoke = self.revocation().ok()?;
        let mut host = self.registry.write().ok()?;
        let previous = host.sessions.generation;
        self.network.cancel_all();
        #[cfg(any(
            test,
            feature = "mobile-reader-test-host",
            feature = "mobile-reader-runtime"
        ))]
        {
            host.view = None;
        }
        #[cfg(feature = "mobile-reader-runtime")]
        let backend = host.sessions.backend.take();
        let records = std::mem::take(&mut host.sessions.records);
        host.sessions.generation = previous.checked_add(1)?;
        drop(host);
        drop(records);
        #[cfg(feature = "mobile-reader-runtime")]
        drop(backend);
        Some(previous)
    }

    fn authorize<'a>(
        &self,
        webview: &str,
        uri: &'a Uri,
    ) -> Result<(Arc<Session>, &'a str), Verdict> {
        let TauriContent::Desktop { mapped } = self.content else {
            return Err(Verdict::Disabled);
        };
        if webview != MAIN {
            return Err(Verdict::WrongWebview);
        }
        let address = address(uri, mapped).ok_or(Verdict::Malformed)?;
        let session = self.get(address.token).map_err(|_| Verdict::Closed)?;
        if session.book.id.as_str() != address.book {
            return Err(Verdict::WrongBook);
        }
        Ok((session, address.path))
    }

    pub fn allows_navigation(&self, url: &str) -> bool {
        let TauriContent::Desktop { mapped } = self.content else {
            return false;
        };
        url.split('#')
            .next()
            .and_then(|url| url.parse().ok())
            .is_some_and(|uri| address(&uri, mapped).is_some())
    }

    fn prepare(&self, webview: &str, request: &Request<Vec<u8>>, smoke: bool) -> Prepared {
        let (session, path) = match self.authorize(webview, request.uri()) {
            Ok(authorized) => authorized,
            Err(verdict) => {
                return Prepared {
                    session: None,
                    verdict,
                    response: empty(match verdict {
                        Verdict::Disabled => StatusCode::NOT_IMPLEMENTED,
                        _ => StatusCode::FORBIDDEN,
                    }),
                };
            }
        };
        let response = match read_resource(request, path, smoke, |query, range| {
            session.content(path, query, range)
        }) {
            Ok(content) => respond(
                content,
                &session.base,
                self.dev_origin.as_deref(),
                request.method() == Method::HEAD,
                smoke.then_some(path),
            ),
            Err(status) => empty(status),
        };
        Prepared {
            session: Some(session),
            response,
            verdict: Verdict::Allowed,
        }
    }

    fn complete<T>(
        &self,
        prepared: Prepared,
        deliver: impl FnOnce(Verdict, Response<Vec<u8>>) -> T,
    ) -> T {
        let Some(session) = prepared.session else {
            return deliver(prepared.verdict, prepared.response);
        };
        let registry = self.registry.read();
        if registry
            .as_ref()
            .is_ok_and(|guard| guard.sessions.contains(&session))
        {
            // 保持读锁直到调用 responder。撤销在获得同一把锁的写锁后生效。
            deliver(prepared.verdict, prepared.response)
        } else {
            deliver(Verdict::Revoked, empty(StatusCode::FORBIDDEN))
        }
    }

    #[cfg(test)]
    pub(crate) fn serve(
        &self,
        webview: &str,
        request: &Request<Vec<u8>>,
        smoke: bool,
    ) -> Response<Vec<u8>> {
        self.complete(self.prepare(webview, request, smoke), |_, response| {
            response
        })
    }
}

impl Registry {
    // 失去适配器后，后台仍可能在等已提交的首次写入，旧记录不得再授权。
    fn accessible(&self) -> bool {
        #[cfg(feature = "mobile-reader-runtime")]
        if let Some(backend) = &self.backend {
            return backend.active();
        }
        true
    }

    fn register(
        &mut self,
        generation: u64,
        source: Option<&Session>,
        session: &Arc<Session>,
    ) -> ApiResult<()> {
        self.check(generation, source)?;
        if self.records.len() >= MAX_SESSIONS {
            return Err(ApiError::Busy);
        }
        if self.records.contains_key(&session.token) {
            return Err(ApiError::Internal);
        }
        self.records.insert(session.token.clone(), session.clone());
        Ok(())
    }

    fn contains(&self, session: &Session) -> bool {
        self.accessible()
            && self
                .records
                .get(&session.token)
                .is_some_and(|current| std::ptr::eq(current.as_ref(), session))
    }

    fn check(&self, generation: u64, source: Option<&Session>) -> ApiResult<()> {
        if self.generation != generation || source.is_some_and(|source| !self.contains(source)) {
            return Err(ApiError::SessionClosed);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Verdict {
    Allowed,
    WrongBook,
    WrongWebview,
    Malformed,
    Closed,
    Revoked,
    Disabled,
}

struct Prepared {
    session: Option<Arc<Session>>,
    response: Response<Vec<u8>>,
    verdict: Verdict,
}

fn read_resource(
    request: &Request<Vec<u8>>,
    path: &str,
    smoke: bool,
    read: impl FnOnce(Option<&str>, Option<ByteRange>) -> ContentResponse,
) -> Result<ContentResponse, StatusCode> {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }
    if path == "_chimera/bridge.js" {
        return Ok(bridge(smoke));
    }
    #[cfg(feature = "reader-network-smoke")]
    crate::smoke::network::observe(path, request.uri().query());
    let (range, invalid) = request_range(request);
    let range = if invalid {
        Some(ByteRange::Suffix(0))
    } else {
        range
    };
    Ok(crate::smoke::resource(path, smoke).unwrap_or_else(|| read(request.uri().query(), range)))
}

fn bridge(smoke: bool) -> ContentResponse {
    #[cfg(feature = "smoke")]
    if smoke {
        return crate::smoke::bridge();
    }
    let _ = smoke;
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/bridge.js"));
    ContentResponse {
        mime: "text/javascript; charset=utf-8".into(),
        body: bytes.to_vec(),
        status: if bytes.is_empty() { 404 } else { 200 },
        headers: Vec::new(),
    }
}

fn frame_ancestors(base: &str, dev_origin: Option<&str>) -> Vec<String> {
    let authority = base
        .trim_end_matches('/')
        .split('/')
        .take(3)
        .collect::<Vec<_>>()
        .join("/");
    let mut ancestors = vec![APP_ORIGIN.into(), authority];
    ancestors.extend(dev_origin.map(str::to_owned));
    ancestors
}

fn respond(
    content: ContentResponse,
    base: &str,
    dev_origin: Option<&str>,
    head: bool,
    probe: Option<&str>,
) -> Response<Vec<u8>> {
    let policy = content_policy(base, &frame_ancestors(base, dev_origin));
    let (policy, cors) = crate::smoke::policy(policy, probe, base);
    build_response(content, policy, cors, head)
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) mod offline;

pub(crate) const OFFLINE_SCRIPT: &str = include_str!("../../bridge/offline.js");

fn content_policy(base: &str, ancestors: &[String]) -> String {
    let policy = csp(ancestors).replacen("'self'", base, 1);
    let policy = if base.starts_with("http://") {
        // Chromium 不允许通过 frame-ancestors 匹配不透明的书页祖先。
        // 同书嵌入由父页 frame-src 和协议会话约束，所有响应仍使用 sandbox。
        policy
            .split("; ")
            .filter(|directive| !directive.starts_with("frame-ancestors "))
            .collect::<Vec<_>>()
            .join("; ")
            + "; require-trusted-types-for 'script'; trusted-types default"
    } else {
        policy
    };
    policy + "; sandbox allow-scripts"
}

fn build_response(
    content: ContentResponse,
    policy: String,
    cors: bool,
    head: bool,
) -> Response<Vec<u8>> {
    let mut response = Response::builder()
        .status(content.status)
        .header(header::CONTENT_TYPE, content.mime)
        .header(header::CONTENT_SECURITY_POLICY, policy)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header("x-dns-prefetch-control", "off");
    if cors {
        response = response.header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "null");
    }
    for (name, value) in content.headers {
        if !name.eq_ignore_ascii_case("content-security-policy")
            && !name.eq_ignore_ascii_case("link")
            && !name.eq_ignore_ascii_case("x-dns-prefetch-control")
            && !name.eq_ignore_ascii_case("x-content-type-options")
        {
            response = response.header(name, value);
        }
    }
    response
        .body(if head { Vec::new() } else { content.body })
        .unwrap_or_else(|_| empty(StatusCode::INTERNAL_SERVER_ERROR))
}

pub(crate) fn empty(status: StatusCode) -> Response<Vec<u8>> {
    let mut response = Response::new(Vec::new());
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        "no-store".parse().expect("static header"),
    );
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'".parse().expect("static header"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        "no-referrer".parse().expect("static header"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        "nosniff".parse().expect("static header"),
    );
    response
}

fn request_range(request: &Request<Vec<u8>>) -> (Option<ByteRange>, bool) {
    let mut values = request.headers().get_all(header::RANGE).iter();
    let Some(value) = values.next() else {
        return (None, false);
    };
    let range = value.to_str().ok().and_then(parse_range);
    (range, range.is_none() || values.next().is_some())
}

fn parse_range(value: &str) -> Option<ByteRange> {
    fn number(s: &str) -> Option<u64> {
        s.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| s.parse().ok())?
    }

    let (unit, value) = value.split_once('=')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (first, last) = value.trim_ascii().split_once('-')?;
    match (first.is_empty(), last.is_empty()) {
        (true, _) => Some(ByteRange::Suffix(number(last)?)),
        (false, true) => Some(ByteRange::From(number(first)?)),
        (false, false) => Some(ByteRange::Closed(number(first)?, number(last)?)),
    }
}

type Responder = Box<dyn FnOnce(Response<Vec<u8>>) + Send>;

struct Job {
    webview: String,
    request: Request<Vec<u8>>,
    responder: Responder,
}

pub(crate) struct WorkerQueue {
    sender: mpsc::SyncSender<Job>,
    sessions: Arc<Sessions>,
    smoke: Option<Arc<Smoke>>,
}

impl WorkerQueue {
    pub fn start(sessions: Arc<Sessions>, smoke: Option<Arc<Smoke>>) -> std::io::Result<Self> {
        Self::with_capacity(sessions, smoke, WORKERS, QUEUE_CAPACITY)
    }

    fn with_capacity(
        sessions: Arc<Sessions>,
        smoke: Option<Arc<Smoke>>,
        workers: usize,
        capacity: usize,
    ) -> std::io::Result<Self> {
        let (send, receive) = mpsc::sync_channel::<Job>(capacity);
        let receive = Arc::new(Mutex::new(receive));
        for thread in 0..workers {
            let receive = receive.clone();
            let sessions = sessions.clone();
            let smoke = smoke.clone();
            std::thread::Builder::new()
                .name(format!("chimera-content-{thread}"))
                .spawn(move || {
                    loop {
                        let Some(job) = receive.lock().ok().and_then(|queue| queue.recv().ok())
                        else {
                            break;
                        };
                        // 未安装引擎规则时不能给 WebView 交付任何书页。
                        #[cfg(all(any(target_os = "macos", target_os = "linux"), not(test)))]
                        if !offline::ready() {
                            (job.responder)(empty(StatusCode::SERVICE_UNAVAILABLE));
                            continue;
                        }
                        // 先释放队列锁，再读取正文。
                        let prepared =
                            sessions.prepare(&job.webview, &job.request, smoke.is_some());
                        sessions.complete(prepared, |verdict, response| {
                            if let Some(smoke) = &smoke {
                                smoke.protocol(&job.request, verdict, response.status());
                            }
                            (job.responder)(response);
                        });
                    }
                })?;
        }
        Ok(Self {
            sender: send,
            sessions,
            smoke,
        })
    }

    pub fn submit(
        &self,
        webview: &str,
        request: Request<Vec<u8>>,
        responder: impl FnOnce(Response<Vec<u8>>) + Send + 'static,
    ) {
        let job = Job {
            webview: webview.into(),
            request,
            responder: Box::new(responder),
        };
        if let Err(error) = self.sender.try_send(job) {
            let job = match error {
                mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job) => job,
            };
            let status = StatusCode::SERVICE_UNAVAILABLE;
            if let Some(smoke) = &self.smoke {
                let verdict = self
                    .sessions
                    .authorize(&job.webview, job.request.uri())
                    .map_or_else(|verdict| verdict, |_| Verdict::Allowed);
                smoke.protocol(&job.request, verdict, status);
            }
            (job.responder)(empty(status));
        }
    }
}

#[cfg(any(
    test,
    feature = "mobile-reader-test-host",
    feature = "mobile-reader-runtime"
))]
// 尚无产品调用方。独立 feature 只让后续平台适配器能链接内部入口。
#[cfg_attr(all(feature = "mobile-reader-runtime", not(test)), allow(dead_code))]
pub(crate) mod mobile;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::sample;
    use chimera_chm::{ContainerRead, Entry, Section};
    use std::ops::Range;

    fn request(session: &Session, path: &str) -> Request<Vec<u8>> {
        Request::builder()
            .uri(format!("{}{path}", session.base))
            .body(Vec::new())
            .unwrap()
    }

    #[test]
    fn book_responses_ignore_network_hints_and_restrict_chromium_script_sinks() {
        let base = "http://chm.localhost/book/session/";
        let policy = content_policy(base, &[]);
        assert!(policy.contains("worker-src 'none'"));
        assert!(policy.contains("require-trusted-types-for 'script'; trusted-types default"));
        assert!(!content_policy("chm://localhost/book/session/", &[]).contains("trusted-types"));
        let mut content = bridge(false);
        content.headers.extend([
            ("LiNK".into(), "</test>; rel=preconnect".into()),
            ("X-DNS-Prefetch-Control".into(), "on".into()),
        ]);
        let response = build_response(content, policy, false, false);
        assert!(!response.headers().contains_key("link"));
        let dns = response.headers().get_all("x-dns-prefetch-control");
        assert_eq!(dns.iter().count(), 1);
        assert_eq!(dns.iter().next().unwrap(), "off");
    }

    #[test]
    fn mobile_content_open_stays_unavailable_without_registering_a_session() {
        let book = sample("anchors.chm");
        for os in ["ios", "android"] {
            for mapped in [false, true] {
                let sessions = Sessions::for_platform(os, mapped);
                let generation = sessions.generation().unwrap();
                let error = sessions.open(book.clone(), generation, None).err().unwrap();
                assert_eq!(error, ApiError::ContentUnavailable);
                assert_eq!(
                    serde_json::to_value(error).unwrap(),
                    serde_json::json!({"code": "content_unavailable"})
                );
                assert!(sessions.book(&book.id).unwrap().is_none());
                assert_eq!(sessions.generation().unwrap(), generation);
            }
        }
    }

    #[test]
    fn mobile_content_navigation_and_resource_requests_stay_disabled() {
        let book = sample("anchors.chm");
        for (os, mapped) in [("ios", false), ("android", true)] {
            let mut sessions = Sessions::for_platform(os, mapped);
            sessions.dev_origin = Some("http://localhost:5173".into());
            let base = base_url(&book.id, &"a".repeat(43), mapped);
            for (method, path, range) in [
                (Method::GET, "index.htm", None),
                (Method::GET, "_chimera/bridge.js", None),
                (Method::GET, "tall.png", Some("bytes=1-2")),
                (Method::HEAD, "tall.png", Some("bytes=-2")),
            ] {
                let url = format!("{base}{path}");
                assert!(!sessions.allows_navigation(&url));
                let mut request = Request::builder().method(method).uri(url);
                if let Some(range) = range {
                    request = request.header(header::RANGE, range);
                }
                let request = request.body(Vec::new()).unwrap();
                assert!(address(request.uri(), mapped).is_some());
                let prepared = sessions.prepare(MAIN, &request, false);
                assert!(prepared.session.is_none());
                sessions.complete(prepared, |verdict, response| {
                    assert_eq!(verdict, Verdict::Disabled);
                    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
                    assert!(response.body().is_empty());
                    let headers = response.headers();
                    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
                    assert_eq!(
                        headers[header::CONTENT_SECURITY_POLICY],
                        "default-src 'none'"
                    );
                    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
                    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
                    assert!(!headers.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
                });
            }
        }
    }

    #[test]
    fn mobile_content_policy_preserves_desktop_documents_and_byte_ranges() {
        let book = sample("anchors.chm");
        for (os, mapped) in [("macos", false), ("linux", false), ("windows", true)] {
            let sessions = Sessions::for_platform(os, mapped);
            let session = sessions.open(book.clone(), 0, None).unwrap();
            let page = request(&session, "index.htm");
            assert!(sessions.allows_navigation(&page.uri().to_string()));
            let html = sessions.serve(MAIN, &page, false);
            assert_eq!(html.status(), StatusCode::OK);
            assert!(!html.body().is_empty());
            let mut image = request(&session, "tall.png");
            image
                .headers_mut()
                .insert(header::RANGE, "bytes=1-2".parse().unwrap());
            let partial = sessions.serve(MAIN, &image, false);
            assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
            assert_eq!(partial.body(), b"PN");
            sessions.close(&session.token).unwrap();
            let closed = sessions.serve(MAIN, &page, false);
            assert_eq!(closed.status(), StatusCode::FORBIDDEN);
            assert!(closed.body().is_empty());
        }
    }

    #[test]
    fn same_book_shares_paths_but_keeps_session_authorization_separate() {
        let sessions = Sessions::new(false);
        let book = sample("basic-utf8.chm");
        let paths = book.path_index();
        let before = Arc::strong_count(&paths);
        let first = sessions.open(book.clone(), 0, None).unwrap();
        let second = sessions.open(book, 0, Some(&first)).unwrap();
        assert_eq!(Arc::strong_count(&paths), before + 2);
        assert_ne!(first.token, second.token);
        assert_ne!(first.base, second.base);
        let page = request(&first, "index.htm");
        let other = request(&second, "index.htm");
        for (req, own, foreign) in [(&page, &first, &second), (&other, &second, &first)] {
            let response = sessions.serve(MAIN, req, false);
            let html = std::str::from_utf8(response.body()).unwrap();
            assert!(html.contains(&own.base));
            assert!(!html.contains(&foreign.base));
        }
        sessions.close(&first.token).unwrap();
        assert_eq!(
            sessions.serve(MAIN, &page, false).status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(sessions.serve(MAIN, &other, false).status(), StatusCode::OK);
    }

    #[test]
    fn trim_memory_clears_all_sessions_and_preserves_content_service() {
        let sessions = Sessions::new(false);
        let first = sessions.open(sample("anchors.chm"), 0, None).unwrap();
        let second = sessions.open(first.book.clone(), 0, Some(&first)).unwrap();
        let pages = [&first, &second].map(|session| {
            let page = request(session, "index.htm?variant=1");
            let response = sessions.serve(MAIN, &page, false);
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(session.pages.lock().unwrap().len(), 1);
            (session, page, response)
        });
        sessions.trim_memory();
        sessions.trim_memory();
        for (session, page, before) in pages {
            assert!(session.pages.lock().unwrap().is_empty());
            let after = sessions.serve(MAIN, &page, false);
            assert_eq!(after.status(), StatusCode::OK);
            assert_eq!(after.body(), before.body());
            assert_eq!(session.pages.lock().unwrap().len(), 1);
            let mut image = request(session, "tall.png");
            image
                .headers_mut()
                .insert(header::RANGE, "bytes=1-2".parse().unwrap());
            let partial = sessions.serve(MAIN, &image, false);
            assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
            assert_eq!(partial.body(), b"PN");
        }
    }

    #[test]
    fn recent_html_is_bounded_and_private_to_the_session() {
        let sessions = Sessions::new(false);
        let book = sessions.open(sample("basic-utf8.chm"), 0, None).unwrap();
        let other = sessions.open(book.book.clone(), 0, Some(&book)).unwrap();
        let get = |path: &str| sessions.serve(MAIN, &request(&book, path), false);
        let first = get("index.htm");
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(get("index.htm").body(), first.body());
        assert_eq!(book.pages.lock().unwrap().len(), 1);
        assert!(other.pages.lock().unwrap().is_empty());
        get("missing.htm");
        assert_eq!(book.pages.lock().unwrap().len(), 1);
        for i in 0..12 {
            get(&format!("index.htm?variant={i}"));
        }
        let pages = book.pages.lock().unwrap();
        assert_eq!(pages.len(), 4);
        assert_eq!(pages.front().unwrap().1.as_deref(), Some("variant=11"));
        assert!(pages.iter().map(|p| p.2.body.len()).sum::<usize>() <= PAGE_CACHE_BYTES);
    }

    #[test]
    fn revoke_wins_before_delivery_and_cannot_interrupt_the_responder() {
        let sessions = Arc::new(Sessions::new(false));
        let book = sessions.open(sample("basic-utf8.chm"), 0, None).unwrap();
        let prepared = sessions.prepare(MAIN, &request(&book, "index.htm"), false);
        assert_eq!(prepared.response.status(), StatusCode::OK);
        sessions.complete(prepared, |verdict, reply| {
            assert!(sessions.registry.try_write().is_err());
            assert_eq!(verdict, Verdict::Allowed);
            assert_eq!(reply.status(), StatusCode::OK);
        });

        let (ready, wait_ready) = mpsc::channel();
        let (resume, wait_resume) = mpsc::channel();
        let delivery = {
            let sessions = sessions.clone();
            let book = book.clone();
            std::thread::spawn(move || {
                let prepared = sessions.prepare(MAIN, &request(&book, "index.htm"), false);
                ready.send(()).unwrap();
                wait_resume.recv().unwrap();
                sessions.complete(prepared, |verdict, reply| {
                    (verdict, reply.status(), reply.into_body())
                })
            })
        };
        wait_ready.recv().unwrap();
        sessions.close(&book.token).unwrap();
        resume.send(()).unwrap();
        assert_eq!(
            delivery.join().unwrap(),
            (Verdict::Revoked, StatusCode::FORBIDDEN, Vec::new())
        );
    }

    #[test]
    fn closed_cross_book_source_cannot_create_sessions_from_parallel_opens() {
        let sessions = Arc::new(Sessions::new(false));
        let source = sessions.open(sample("cross-book-a.chm"), 0, None).unwrap();
        let target = sample("cross-book-b.chm");
        let ready = Arc::new(std::sync::Barrier::new(5));
        let resume = Arc::new(std::sync::Barrier::new(5));
        let opens: Vec<_> = (0..4)
            .map(|_| {
                let (sessions, source, target, ready, resume) = (
                    sessions.clone(),
                    source.clone(),
                    target.clone(),
                    ready.clone(),
                    resume.clone(),
                );
                std::thread::spawn(move || {
                    assert!(sessions.get(&source.token).is_ok());
                    ready.wait();
                    resume.wait();
                    sessions.open(target, 0, Some(&source))
                })
            })
            .collect();
        ready.wait();
        sessions.close(&source.token).unwrap();
        resume.wait();
        for open in opens {
            assert!(matches!(open.join().unwrap(), Err(ApiError::SessionClosed)));
        }
        assert!(
            sessions
                .registry
                .read()
                .unwrap()
                .sessions
                .records
                .is_empty()
        );
    }

    #[test]
    fn full_queue_backpressures_and_queued_request_observes_close() {
        let sessions = Arc::new(Sessions::new(false));
        let session = sessions.open(sample("basic-utf8.chm"), 0, None).unwrap();
        let queue = WorkerQueue::with_capacity(sessions.clone(), None, 1, 1).unwrap();
        let (entered, wait_entered) = mpsc::channel();
        let (release, wait_release) = mpsc::channel();
        queue.submit("other", request(&session, "index.htm"), move |response| {
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            entered.send(()).unwrap();
            wait_release.recv().unwrap();
        });
        wait_entered.recv().unwrap();

        let (observe, observed) = mpsc::channel();
        queue.submit(MAIN, request(&session, "index.htm"), move |response| {
            observe.send(response.status()).unwrap();
        });
        let (busy, busy_reply) = mpsc::channel();
        queue.submit(MAIN, request(&session, "index.htm"), move |response| {
            busy.send(response.status()).unwrap();
        });
        assert_eq!(busy_reply.recv().unwrap(), StatusCode::SERVICE_UNAVAILABLE);
        sessions.close(&session.token).unwrap();
        release.send(()).unwrap();
        assert_eq!(observed.recv().unwrap(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn oversized_resource_is_rejected_without_allocating_its_full_body() {
        struct LargeEntry([Entry; 1]);

        impl ContainerRead for LargeEntry {
            fn entries(&self) -> &[Entry] {
                &self.0
            }
            fn entry(&self, path: &str) -> Option<&Entry> {
                self.0.iter().find(|entry| entry.path == path)
            }
            fn header_lcid(&self) -> u32 {
                0
            }
            fn read(&self, _: &Entry) -> chimera_chm::Result<Vec<u8>> {
                panic!("large resource must be rejected before reading")
            }
            fn read_range(&self, _: &Entry, range: Range<u64>) -> chimera_chm::Result<Vec<u8>> {
                assert_eq!(range, 0..2);
                Ok(vec![0; 2])
            }
        }

        let sessions = Sessions::new(false);
        let original = sessions.open(sample("basic-utf8.chm"), 0, None).unwrap();
        let service = ContentService::new(
            Arc::new(LargeEntry([Entry {
                path: "/large.png".into(),
                raw_path: b"/large.png".to_vec().into_boxed_slice(),
                section: Section::Uncompressed,
                offset: 0,
                length: 1024 * 1024 * 1024,
            }])),
            ServeOptions {
                book: original.book.id.clone(),
                book_encoding: original.book.document_encoding,
                path_encoding: original.book.path_encoding,
                origin_base: original.base.clone(),
                inject_theme: false,
                frame_ancestors: frame_ancestors(&original.base, None),
            },
        );
        let session = Arc::new(Session {
            token: original.token.clone(),
            base: original.base.clone(),
            book: original.book.clone(),
            service,
            pages: Mutex::default(),
        });
        sessions
            .registry
            .write()
            .unwrap()
            .sessions
            .records
            .insert(session.token.clone(), session.clone());
        let mut request = request(&session, "large.png");
        let response = sessions.serve(MAIN, &request, false);
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(response.body().len() < 100);

        request
            .headers_mut()
            .insert(header::RANGE, "bytes=0-1".parse().unwrap());
        let response = sessions.serve(MAIN, &request, false);
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.body().len(), 2);
    }
}
