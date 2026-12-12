//! 在调用内容管线之前校验地址，并限制并行读取和改写数。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock, mpsc};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chimera_content::serve::{ByteRange, ContentResponse, ContentService, ServeOptions, csp};
use chimera_locator::BookId;
use tauri::UriSchemeResponder;
use tauri::http::{Method, Request, Response, StatusCode, Uri, header};

use crate::{APP_ORIGIN, ApiError, ApiResult, MAIN, book::Book};

const MAX_SESSIONS: usize = 64;
const MAX_URI_PATH: usize = 20 * 1024;
const WORKERS: usize = 2;
const QUEUE_CAPACITY: usize = 64;
const HTTP_MAPPING: bool = cfg!(any(windows, target_os = "android"));

pub(crate) fn random_token() -> ApiResult<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| ApiError::Internal)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn valid_token(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn base_url(book: &BookId, token: &str, mapped: bool) -> String {
    if mapped {
        format!("http://chm.localhost/{book}/{token}/")
    } else {
        format!("chm://{book}/{token}/")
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
    let (book, path) = match (mapped, uri.scheme_str()?, authority) {
        (true, "http", "chm.localhost") | (true, "chm", "localhost") => {
            uri.path().strip_prefix('/')?.split_once('/')?
        }
        (false, "chm", book) => (book, uri.path().strip_prefix('/')?),
        _ => return None,
    };
    let (token, path) = path.split_once('/')?;
    if book.len() != 64 || !valid_token(token) || path.len() > MAX_URI_PATH {
        return None;
    }
    Some(Address { book, token, path })
}

pub(crate) struct Session {
    pub token: String,
    pub base: String,
    pub book: Arc<Book>,
    service: ContentService,
}

#[derive(Default)]
struct Registry {
    generation: u64,
    records: HashMap<String, Arc<Session>>,
}

pub(crate) struct Sessions {
    registry: RwLock<Registry>,
    mapped: bool,
}

impl Default for Sessions {
    fn default() -> Self {
        Self::new(HTTP_MAPPING)
    }
}

impl Sessions {
    pub fn new(mapped: bool) -> Self {
        Self {
            registry: RwLock::default(),
            mapped,
        }
    }

    pub fn generation(&self) -> ApiResult<u64> {
        Ok(self
            .registry
            .read()
            .map_err(|_| ApiError::Internal)?
            .generation)
    }

    pub fn open(&self, book: Arc<Book>, generation: u64) -> ApiResult<Arc<Session>> {
        let token = random_token()?;
        let base = base_url(&book.id, &token, self.mapped);
        let service = ContentService::new(
            book.chm.container().clone(),
            ServeOptions {
                book: book.id.clone(),
                book_encoding: book.document_encoding,
                path_encoding: book.path_encoding,
                origin_base: base.clone(),
                inject_theme: false,
                frame_ancestors: frame_ancestors(&base),
            },
        );
        let session = Arc::new(Session {
            token: token.clone(),
            base,
            book,
            service,
        });
        let mut registry = self.registry.write().map_err(|_| ApiError::Internal)?;
        if registry.generation != generation {
            return Err(ApiError::SessionClosed);
        }
        let records = &mut registry.records;
        if records.len() >= MAX_SESSIONS {
            return Err(ApiError::Busy);
        }
        if records.contains_key(&token) {
            return Err(ApiError::Internal);
        }
        records.insert(token, session.clone());
        Ok(session)
    }

    pub fn get(&self, token: &str) -> ApiResult<Arc<Session>> {
        self.registry
            .read()
            .map_err(|_| ApiError::Internal)?
            .records
            .get(token)
            .cloned()
            .ok_or(ApiError::SessionClosed)
    }

    pub fn close(&self, token: &str) -> ApiResult<()> {
        self.registry
            .write()
            .map_err(|_| ApiError::Internal)?
            .records
            .remove(token);
        Ok(())
    }

    pub fn clear(&self) {
        if let Ok(mut registry) = self.registry.write() {
            registry.generation = registry.generation.wrapping_add(1);
            registry.records.clear();
        }
    }

    fn authorize<'a>(&self, webview: &str, uri: &'a Uri) -> Option<(Arc<Session>, &'a str)> {
        if webview != MAIN {
            return None;
        }
        let address = address(uri, self.mapped)?;
        let session = self.get(address.token).ok()?;
        (session.book.id.as_str() == address.book).then_some((session, address.path))
    }

    pub fn allows_navigation(url: &str) -> bool {
        url.split('#')
            .next()
            .and_then(|url| url.parse().ok())
            .is_some_and(|uri| address(&uri, HTTP_MAPPING).is_some())
    }

    pub(crate) fn serve(
        &self,
        webview: &str,
        request: &Request<Vec<u8>>,
        smoke: bool,
    ) -> Response<Vec<u8>> {
        let Some((session, path)) = self.authorize(webview, request.uri()) else {
            return empty(StatusCode::FORBIDDEN);
        };
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            return empty(StatusCode::METHOD_NOT_ALLOWED);
        }

        let (range, invalid_range) = request_range(request);
        let range = if invalid_range {
            Some(ByteRange::Suffix(0))
        } else {
            range
        };
        let content = match path {
            "_chimera/bridge.js" => reserved(
                "text/javascript; charset=utf-8",
                if smoke {
                    include_str!("../placeholder-ui/smoke-bridge.js")
                } else {
                    ""
                },
            ),
            "_chimera/smoke-script.js" if smoke => reserved(
                "text/javascript; charset=utf-8",
                "window.chimeraSmokeCrossScript = true;",
            ),
            "_chimera/smoke" if smoke => reserved(
                "text/html; charset=utf-8",
                include_str!("../placeholder-ui/smoke-content.html"),
            ),
            _ => session.service.serve(path, request.uri().query(), range),
        };

        if self.get(&session.token).is_err() {
            return empty(StatusCode::FORBIDDEN);
        }
        respond(
            content,
            &session.base,
            request.method() == Method::HEAD,
            smoke && path == "_chimera/smoke",
        )
    }
}

fn frame_ancestors(base: &str) -> Vec<String> {
    let authority = base
        .trim_end_matches('/')
        .split('/')
        .take(3)
        .collect::<Vec<_>>()
        .join("/");
    vec![APP_ORIGIN.into(), authority]
}

fn reserved(mime: &str, body: &str) -> ContentResponse {
    ContentResponse {
        mime: mime.into(),
        body: body.as_bytes().to_vec(),
        status: 200,
        headers: Vec::new(),
    }
}

fn respond(content: ContentResponse, base: &str, head: bool, probe: bool) -> Response<Vec<u8>> {
    let mut policy = csp(&frame_ancestors(base)).replacen("'self'", base, 1);
    policy.push_str("; sandbox allow-scripts");
    if probe {
        // 仅合成冒烟页放行探针，令请求能够触及协议层。
        let scheme_source = if HTTP_MAPPING {
            "http://chm.localhost"
        } else {
            "chm:"
        };
        policy = policy.replace(
            "connect-src 'none'",
            &format!("connect-src {scheme_source}"),
        );
        policy.push_str(&format!(
            "; script-src 'unsafe-inline' {scheme_source}; frame-src {scheme_source}"
        ));
    }
    let mut response = Response::builder()
        .status(content.status)
        .header(header::CONTENT_TYPE, content.mime)
        .header(header::CONTENT_SECURITY_POLICY, policy)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::REFERRER_POLICY, "no-referrer")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header("x-dns-prefetch-control", "off");
    for (name, value) in content.headers {
        if !name.eq_ignore_ascii_case("content-security-policy")
            && !name.eq_ignore_ascii_case("x-content-type-options")
        {
            response = response.header(name, value);
        }
    }
    response
        .body(if head { Vec::new() } else { content.body })
        .unwrap_or_else(|_| empty(StatusCode::INTERNAL_SERVER_ERROR))
}

fn empty(status: StatusCode) -> Response<Vec<u8>> {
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

struct Job {
    webview: String,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
}

pub(crate) struct WorkerQueue(mpsc::SyncSender<Job>);

impl WorkerQueue {
    pub fn start(sessions: Arc<Sessions>, smoke: bool) -> std::io::Result<Self> {
        let (send, receive) = mpsc::sync_channel::<Job>(QUEUE_CAPACITY);
        let receive = Arc::new(Mutex::new(receive));
        for thread in 0..WORKERS {
            let receive = receive.clone();
            let sessions = sessions.clone();
            std::thread::Builder::new()
                .name(format!("chimera-content-{thread}"))
                .spawn(move || {
                    loop {
                        let Some(job) = receive.lock().ok().and_then(|queue| queue.recv().ok())
                        else {
                            break;
                        };
                        // 先释放队列锁，再读取正文。
                        let response = sessions.serve(&job.webview, &job.request, smoke);
                        job.responder.respond(response);
                    }
                })?;
        }
        Ok(Self(send))
    }

    pub fn submit(&self, webview: &str, request: Request<Vec<u8>>, responder: UriSchemeResponder) {
        if !matches!(*request.method(), Method::GET | Method::HEAD) {
            responder.respond(empty(StatusCode::METHOD_NOT_ALLOWED));
            return;
        }
        let job = Job {
            webview: webview.into(),
            request,
            responder,
        };
        if let Err(error) = self.0.try_send(job) {
            let job = match error {
                mpsc::TrySendError::Full(job) | mpsc::TrySendError::Disconnected(job) => job,
            };
            job.responder
                .respond(empty(StatusCode::SERVICE_UNAVAILABLE));
        }
    }
}
