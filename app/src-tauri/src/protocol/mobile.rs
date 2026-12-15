//! 移动阅读视图的资源服务原型。只在协议单元测试中编译。
//!
//! 宿主串行分配绑定，原生在每份文档内按递增编号登记请求。工作线程只通知
//! “可以领取”，原生在实际发送前领取头和每段数据，平台回调均在返回后执行。
//!
//! 整份和单段 Range 都按实际响应大小计费。超过 16 MiB 的结果只返回空 503，
//! 大媒体可请求更小的单段。若要透明支持整份大媒体，ContentService 需先给出
//! MIME、长度与已解析的区间，再允许按同一条目分段读取。HTML/CSS 仍须完整改写。

use super::*;

mod tests;

const MAX_REQUESTS: usize = 32;
const MAX_CHUNK: usize = 64 * 1024;
// 仅计算待领和流中的正文。唯一工作线程另有 ContentService 单次至多 64 MiB
// 的临时响应，以及解码和改写所用的工作内存。移动读取不写入会话的页面缓存。
const MAX_RETAINED: usize = 16 * 1024 * 1024;
const MAX_METHOD: usize = 16;
const MAX_RANGE: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Platform {
    Ios,
    Android,
}

impl Platform {
    fn ancestors(self) -> Vec<String> {
        match self {
            Self::Ios => vec![
                "chimera-reader://localhost".into(),
                "chm://localhost".into(),
            ],
            Self::Android => Vec::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Binding {
    generation: u64,
    instance: u64,
    document: u64,
}

#[derive(Clone, Copy)]
struct Ticket {
    binding: Binding,
    number: u64,
}

struct Pending {
    ticket: Ticket,
    // 无正文或头。停止或撤销时断开，原生只可在非 UI 线程限时等待。
    ready: mpsc::Receiver<()>,
}

struct Reader {
    platform: Platform,
    host: Arc<RwLock<Host>>,
    wake: mpsc::SyncSender<()>,
}

// 绑定和逻辑会话共用一把注册表锁。只在持有读锁时再锁当前文档的请求表。
// 原型的会话由合成测试登记，不走主窗口的会话创建或协议授权入口。
#[derive(Default)]
struct Host {
    sessions: Registry,
    last_instance: u64,
    view: Option<View>,
}

struct View {
    binding: Binding,
    session: Arc<Session>,
    requests: Mutex<Requests>,
}

#[derive(Default)]
struct Requests {
    last_number: Option<u64>,
    slots: Vec<Slot>,
}

struct Slot {
    number: u64,
    request: Arc<Request<Vec<u8>>>,
    ready: mpsc::Sender<()>,
    state: State,
}

enum State {
    Queued,
    Reading,
    Ready {
        head: Option<Response<()>>,
        body: Box<[u8]>,
        offset: usize,
    },
}

impl Host {
    fn current(&self, binding: Binding) -> Option<&View> {
        let view = self.view.as_ref().filter(|v| v.binding == binding)?;
        self.sessions
            .check(binding.generation, Some(&view.session))
            .ok()?;
        Some(view)
    }
}

impl Reader {
    fn start(platform: Platform) -> std::io::Result<Self> {
        let host = Arc::new(RwLock::new(Host::default()));
        // 队列中只放一个唤醒信号。请求只存在于当前文档，取消不留下排队副本。
        let (wake, receiver) = mpsc::sync_channel(1);
        let weak = Arc::downgrade(&host);
        std::thread::Builder::new()
            .name("chimera-reader".into())
            .spawn(move || {
                while receiver.recv().is_ok() {
                    while let Some(job) = weak.upgrade().and_then(|host| Job::take(&host)) {
                        let response = job.read(platform);
                        if let Some(host) = weak.upgrade() {
                            job.publish(&host, response);
                        }
                    }
                }
            })?;
        Ok(Self {
            platform,
            host,
            wake,
        })
    }

    fn bind(&self, generation: u64, session: &Arc<Session>) -> ApiResult<Binding> {
        let mut host = self.host.write().map_err(|_| ApiError::Internal)?;
        host.sessions.check(generation, Some(session))?;
        if host.view.is_some() {
            return Err(ApiError::Busy);
        }
        if session.base
            != base_url(
                &session.book.id,
                &session.token,
                self.platform == Platform::Android,
            )
        {
            return Err(ApiError::Forbidden);
        }
        let instance = host
            .last_instance
            .checked_add(1)
            .ok_or(ApiError::Internal)?;
        let binding = Binding {
            generation,
            instance,
            document: 1,
        };
        host.last_instance = instance;
        host.view = Some(View {
            binding,
            session: session.clone(),
            requests: Mutex::default(),
        });
        Ok(binding)
    }

    fn replace_document(&self, previous: Binding) -> ApiResult<Binding> {
        let mut host = self.host.write().map_err(|_| ApiError::Internal)?;
        let view = host.current(previous).ok_or(ApiError::SessionClosed)?;
        let binding = Binding {
            document: previous.document.checked_add(1).ok_or(ApiError::Internal)?,
            ..previous
        };
        host.view = Some(View {
            binding,
            session: view.session.clone(),
            requests: Mutex::default(),
        });
        Ok(binding)
    }

    fn unbind(&self, binding: Binding) {
        if let Ok(mut host) = self.host.write()
            && host.view.as_ref().is_some_and(|v| v.binding == binding)
        {
            host.view = None;
        }
    }

    fn close(&self, session: &Arc<Session>) {
        if let Ok(mut host) = self.host.write()
            && host.sessions.contains(session)
        {
            if host
                .view
                .as_ref()
                .is_some_and(|v| Arc::ptr_eq(&v.session, session))
            {
                host.view = None;
            }
            host.sessions.records.remove(&session.token);
        }
    }

    fn clear(&self) -> ApiResult<u64> {
        let mut host = self.host.write().map_err(|_| ApiError::Internal)?;
        let previous = host.sessions.generation;
        host.sessions.generation = previous.checked_add(1).ok_or(ApiError::Internal)?;
        host.view = None;
        let records = std::mem::take(&mut host.sessions.records);
        drop(host);
        drop(records);
        Ok(previous)
    }

    // Err 由适配器转换成 empty(status)，不产生需释放的句柄。
    fn submit(
        &self,
        binding: Binding,
        number: u64,
        method: &str,
        uri: &str,
        range: Option<&str>,
    ) -> Result<Pending, StatusCode> {
        let host = self.host.read().map_err(|_| StatusCode::FORBIDDEN)?;
        let view = host.current(binding).ok_or(StatusCode::FORBIDDEN)?;
        let request = parse_request(&view.session, method, uri, range)?;
        let mut requests = view
            .requests
            .lock()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if requests.last_number.is_some_and(|last| number <= last) {
            return Err(StatusCode::FORBIDDEN);
        }
        if requests.slots.len() >= MAX_REQUESTS {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        let (send, ready) = mpsc::channel();
        requests.last_number = Some(number);
        requests.slots.push(Slot {
            number,
            request: Arc::new(request),
            ready: send,
            state: State::Queued,
        });
        if let Err(mpsc::TrySendError::Disconnected(_)) = self.wake.try_send(()) {
            requests.slots.pop();
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        Ok(Pending {
            ticket: Ticket { binding, number },
            ready,
        })
    }

    // 原生完成领取后再调用平台 API。None 表示未就绪、已停止或已经领过。
    fn claim_head(&self, ticket: Ticket) -> Option<Response<()>> {
        self.with_ready(ticket, |head, _, _| head.take())
            .unwrap_or_else(|| Some(empty(StatusCode::FORBIDDEN).map(|_| ())))
    }

    // Some(0) 表示 EOF，None 表示不再交付。数据仅复制到调用方的有限缓冲区。
    fn read_chunk(&self, ticket: Ticket, out: &mut [u8]) -> Option<usize> {
        self.with_ready(ticket, |head, body, offset| {
            if head.is_some() || out.is_empty() {
                return None;
            }
            let remaining = body.get(*offset..)?;
            let n = remaining.len().min(MAX_CHUNK).min(out.len());
            out[..n].copy_from_slice(&remaining[..n]);
            *offset += n;
            Some(n)
        })
        .flatten()
    }

    // 外层 None 表示绑定已撤销。读锁覆盖领取动作，与切换文档和关闭会话互斥。
    fn with_ready<T>(
        &self,
        ticket: Ticket,
        take: impl FnOnce(&mut Option<Response<()>>, &[u8], &mut usize) -> Option<T>,
    ) -> Option<Option<T>> {
        let host = self.host.read().ok()?;
        let view = host.current(ticket.binding)?;
        let mut requests = view.requests.lock().ok()?;
        let Some(slot) = requests
            .slots
            .iter_mut()
            .find(|s| s.number == ticket.number)
        else {
            return Some(None);
        };
        request_path(&view.session, slot.request.uri())?;
        match &mut slot.state {
            State::Ready { head, body, offset } => Some(take(head, body, offset)),
            _ => Some(None),
        }
    }

    fn cancel(&self, ticket: Ticket) {
        self.release(ticket);
    }

    fn release(&self, ticket: Ticket) {
        if let Ok(host) = self.host.read()
            && let Some(view) = host.current(ticket.binding)
            && let Ok(mut requests) = view.requests.lock()
        {
            requests.slots.retain(|slot| slot.number != ticket.number);
        }
    }
}

fn parse_request(
    session: &Session,
    method: &str,
    raw: &str,
    range: Option<&str>,
) -> Result<Request<Vec<u8>>, StatusCode> {
    if method.len() > MAX_METHOD
        || range.is_some_and(|r| r.len() > MAX_RANGE)
        || raw.len() > session.base.len() + MAX_LINK
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    if !raw.starts_with(&session.base) {
        return Err(StatusCode::FORBIDDEN);
    }
    let raw = raw.split_once('#').map_or(raw, |(uri, _)| uri);
    let uri: Uri = raw.parse().map_err(|_| StatusCode::FORBIDDEN)?;
    request_path(session, &uri).ok_or(StatusCode::FORBIDDEN)?;
    let mut request = Request::builder().method(method).uri(uri);
    if let Some(value) = range {
        request = request.header(header::RANGE, value);
    }
    request
        .body(Vec::new())
        .map_err(|_| StatusCode::BAD_REQUEST)
}

fn request_path<'a>(session: &Session, uri: &'a Uri) -> Option<&'a str> {
    let mapped = session.base.starts_with("http://");
    let addr = address(uri, mapped)?;
    (addr.book == session.book.id.as_str()
        && addr.token == session.token
        && (!mapped || uri.scheme_str() == Some("http")))
    .then_some(addr.path)
}

struct Job {
    ticket: Ticket,
    session: Arc<Session>,
    request: Arc<Request<Vec<u8>>>,
}

impl Job {
    fn take(host: &RwLock<Host>) -> Option<Self> {
        let host = host.read().ok()?;
        let binding = host.view.as_ref()?.binding;
        let view = host.current(binding)?;
        let mut requests = view.requests.lock().ok()?;
        let slot = requests
            .slots
            .iter_mut()
            .find(|s| matches!(s.state, State::Queued))?;
        request_path(&view.session, slot.request.uri())?;
        slot.state = State::Reading;
        Some(Self {
            ticket: Ticket {
                binding,
                number: slot.number,
            },
            session: view.session.clone(),
            request: slot.request.clone(),
        })
    }

    // 读取 CHM、解码和改写均不持有注册表锁或请求表锁。
    fn read(&self, platform: Platform) -> Response<Vec<u8>> {
        let Some(path) = request_path(&self.session, self.request.uri()) else {
            return empty(StatusCode::FORBIDDEN);
        };
        if path.starts_with("_chimera/") && path != "_chimera/bridge.js" {
            return empty(StatusCode::FORBIDDEN);
        }
        let mut content = match read_resource(&self.request, path, false, |query, range| {
            self.session.service.serve(path, query, range)
        }) {
            Ok(content) => content,
            Err(status) => return empty(status),
        };
        // 在省略 HEAD 正文前执行与 GET 相同的单份上限，发布时再核对总额。
        if content.body.len() > MAX_RETAINED {
            return empty(StatusCode::SERVICE_UNAVAILABLE);
        }
        let base = &self.session.base;
        let policy =
            content_policy(base, &platform.ancestors()) + "; worker-src 'none'; frame-src " + base;
        if path == "_chimera/bridge.js" {
            content
                .headers
                .push(("Content-Length".into(), content.body.len().to_string()));
        }
        build_response(
            content,
            policy,
            false,
            self.request.method() == Method::HEAD,
        )
    }

    fn publish(self, host: &RwLock<Host>, response: Response<Vec<u8>>) {
        let (head, body) = response.into_parts();
        let body = body.into_boxed_slice();
        let Ok(host) = host.read() else { return };
        let Some(view) = host.current(self.ticket.binding) else {
            return;
        };
        let Ok(mut requests) = view.requests.lock() else {
            return;
        };
        let retained: usize = requests
            .slots
            .iter()
            .map(|s| match &s.state {
                State::Ready { body, .. } => body.len(),
                _ => 0,
            })
            .sum();
        let Some(slot) = requests
            .slots
            .iter_mut()
            .find(|s| s.number == self.ticket.number)
        else {
            return;
        };
        let (head, body) = if body.len() > MAX_RETAINED - retained {
            (
                empty(StatusCode::SERVICE_UNAVAILABLE).map(|_| ()),
                Box::default(),
            )
        } else {
            (Response::from_parts(head, ()), body)
        };
        slot.state = State::Ready {
            head: Some(head),
            body,
            offset: 0,
        };
        let _ = slot.ready.send(());
    }
}
