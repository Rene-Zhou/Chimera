//! 移动阅读视图的资源服务。仅在协议测试和显式 feature 中编译。
//!
//! 宿主串行分配绑定，原生在每份文档内按递增编号登记请求。工作线程只通知
//! “可以领取”，原生在实际发送前领取头和每段数据，平台回调均在返回后执行。
//!
//! 普通二进制只准备头，每次需求至多排一个块。HEAD 和 416 不保留读取句柄。
//! 宿主切页或重绑时复用线程。销毁服务时先关闭，再在非 UI 线程等待退出，
//! 确认旧线程不再占用容器与读取预算后才创建替代服务。

use super::*;
use chimera_content::serve::BinaryBody;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::Poll;
use std::thread::JoinHandle;

#[cfg(all(target_os = "android", feature = "mobile-reader-test-host"))]
mod android;
#[cfg(any(test, feature = "mobile-reader-runtime"))]
pub(crate) mod contract;
#[cfg(all(test, feature = "mobile-reader-test-host"))]
mod host_tests;
#[cfg(feature = "mobile-reader-runtime")]
pub(crate) mod runtime;
#[cfg(feature = "mobile-reader-runtime")]
pub(super) mod sessions;
#[cfg(feature = "mobile-reader-test-host")]
pub mod test_host;
#[cfg(test)]
mod tests;

const MAX_REQUESTS: usize = 32;
const MAX_CHUNK: usize = 64 * 1024;
// 改写结果逐块计费，二进制只为在途或下一块预留空间。唯一工作线程另有
// HTML/CSS 完整改写的临时内存。移动读取不写入会话的页面缓存。
const MAX_RETAINED: usize = 16 * 1024 * 1024;
const MAX_METHOD: usize = 16;
const MAX_RANGE: usize = 128;

/// 独立阅读视图的虚拟地址和内容策略。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// WKWebView 自定义协议。
    Ios,
    /// Android WebView 进程内 HTTP 映射。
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

/// 原生持有的资源绑定，包含窗口、视图、文档和本次 iframe 加载的身份。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    generation: u64,
    instance: u64,
    document: u64,
    load: u64,
}

/// 一项资源请求的身份。允许取消方独立于等待方持有副本。
#[derive(Clone, Copy)]
pub struct Ticket {
    binding: Binding,
    number: u64,
}

/// 仅接收就绪信号的等待端，丢弃它不会自动取消请求。
pub struct Pending {
    /// 用于领取和释放本请求。
    pub ticket: Ticket,
    // 无正文或头。停止或撤销时断开，原生只可在非 UI 线程限时等待。
    ready: mpsc::Receiver<()>,
}

struct Reader {
    #[cfg(feature = "mobile-reader-runtime")]
    connection: sessions::Connection,
    platform: Platform,
    resources: Arc<Resources>,
    worker: JoinHandle<()>,
}

/// 原生资源线程的非阻塞入口。视图仅保存弱引用，等待通知时不得持有强引用。
pub(crate) struct Resources {
    host: Arc<RwLock<Host>>,
    wake: mpsc::SyncSender<()>,
}

impl std::ops::Deref for Reader {
    type Target = Resources;
    fn deref(&self) -> &Resources {
        &self.resources
    }
}

pub(super) struct View {
    binding: Binding,
    session: Arc<Session>,
    requests: Mutex<Requests>,
    accepting: bool,
}

#[derive(Default)]
struct Requests {
    last_number: Option<u64>,
    slots: Vec<Slot>,
}

struct Slot {
    number: u64,
    request: Arc<Request<Vec<u8>>>,
    ready: mpsc::SyncSender<()>,
    reserved: usize,
    state: State,
}

impl Requests {
    fn retained(&self) -> usize {
        self.slots.iter().map(|slot| slot.reserved).sum()
    }
}

enum State {
    Queued(Task),
    Reading,
    Ready(Delivery),
}

enum Task {
    Prepare,
    Chunk(BinaryBody, usize),
}

struct Delivery {
    head: Option<Response<()>>,
    stream: Option<BinaryBody>,
    blocks: VecDeque<Box<[u8]>>,
    offset: usize,
}

impl Delivery {
    fn response(response: Response<Vec<u8>>, stream: Option<BinaryBody>) -> Self {
        let (head, bytes) = response.into_parts();
        let blocks = if bytes.is_empty() {
            VecDeque::new()
        } else if bytes.len() <= MAX_CHUNK {
            VecDeque::from([bytes.into_boxed_slice()])
        } else {
            // 完整改写的文档在工作线程上拆成独立分配的块，领取后即可逐块回收。
            bytes.chunks(MAX_CHUNK).map(Box::from).collect()
        };
        Self {
            head: Some(Response::from_parts(head, ())),
            stream,
            blocks,
            offset: 0,
        }
    }

    // 仅在响应刚准备好、或流的前一块已完全释放时计算，读取中继续占用原额度。
    fn reservation(&self) -> usize {
        match &self.stream {
            Some(stream) => stream.remaining().min(MAX_CHUNK as u64) as usize,
            None => self.blocks.iter().map(|b| b.len()).sum(),
        }
    }
}

impl Host {
    pub(super) fn revoke(&mut self, token: &str) {
        if self.view.as_ref().is_some_and(|v| v.session.token == token) {
            self.view = None;
        }
    }

    fn current(&self, binding: Binding) -> Option<&View> {
        let view = self.view.as_ref().filter(|v| v.binding == binding)?;
        self.sessions
            .check(binding.generation, Some(&view.session))
            .ok()?;
        Some(view)
    }
}

impl Reader {
    #[cfg(any(test, feature = "mobile-reader-test-host"))]
    fn start(platform: Platform) -> std::io::Result<Self> {
        Self::with_host(platform, Arc::default())
    }

    fn with_host(platform: Platform, host: Arc<RwLock<Host>>) -> std::io::Result<Self> {
        // 队列中只放一个唤醒信号。请求只存在于当前文档，取消不留下排队副本。
        let (wake, receiver) = mpsc::sync_channel(1);
        let resources = Arc::new(Resources { host, wake });
        let weak = Arc::downgrade(&resources);
        // 同一主窗口的第二个运行时不能越过原生销毁确认，或用另一平台策略取走任务。
        #[cfg(feature = "mobile-reader-runtime")]
        {
            let mut owner = resources
                .host
                .write()
                .map_err(|_| std::io::ErrorKind::Other)?;
            if owner.reader.strong_count() != 0 || owner.view.is_some() {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            owner.reader = weak.clone();
        }
        #[cfg(feature = "mobile-reader-runtime")]
        let connection = sessions::Connection::new(&resources);
        #[cfg(feature = "mobile-reader-runtime")]
        let worker_connection = connection.clone();
        let worker = std::thread::Builder::new()
            .name("chimera-reader".into())
            .spawn(move || {
                #[cfg(feature = "mobile-reader-runtime")]
                let _connection = worker_connection;
                while receiver.recv().is_ok() {
                    while let Some(job) = weak.upgrade().and_then(|port| Job::take(&port.host)) {
                        let ticket = job.ticket;
                        let response = job.read(platform);
                        if let Some(port) = weak.upgrade() {
                            Job::publish(ticket, &port.host, response);
                        }
                    }
                }
            })?;
        Ok(Self {
            #[cfg(feature = "mobile-reader-runtime")]
            connection,
            platform,
            resources,
            worker,
        })
    }

    // 断开唤醒通道并释放注册表。已开始的 I/O 可自行结束，线程只持弱引用，
    // 返回的句柄交给后台宿主 join，不能在 UI 线程等待或提前重建。
    fn shutdown(self) -> JoinHandle<()> {
        // 即使平台回调暂持 Resources，也要先停止签发并拒绝旧票据。
        #[cfg(feature = "mobile-reader-runtime")]
        drop(self.connection);
        drop(self.resources);
        self.worker
    }

    #[cfg(any(test, feature = "mobile-reader-test-host"))]
    fn bind(&self, generation: u64, session: &Arc<Session>) -> ApiResult<Binding> {
        self.reserve(generation, session, true)
    }

    fn reserve(
        &self,
        generation: u64,
        session: &Arc<Session>,
        accepting: bool,
    ) -> ApiResult<Binding> {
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
        // 服务重建后也不能把上一实例的领取或取消操作用于新请求。
        static LAST_INSTANCE: AtomicU64 = AtomicU64::new(0);
        let instance = LAST_INSTANCE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| ApiError::Internal)?
            + 1;
        let binding = Binding {
            generation,
            instance,
            document: 1,
            load: 1,
        };
        host.view = Some(View {
            binding,
            session: session.clone(),
            accepting,
            requests: Mutex::default(),
        });
        Ok(binding)
    }

    fn replace_document(&self, previous: Binding) -> ApiResult<Binding> {
        self.replace(
            previous,
            Binding {
                document: previous.document.checked_add(1).ok_or(ApiError::Internal)?,
                load: 1,
                ..previous
            },
        )
    }

    fn replace(&self, previous: Binding, binding: Binding) -> ApiResult<Binding> {
        const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
        if binding.document > MAX_SAFE_INTEGER || binding.load > MAX_SAFE_INTEGER {
            return Err(ApiError::InvalidInput);
        }
        let mut host = self.host.write().map_err(|_| ApiError::Internal)?;
        let view = host.current(previous).ok_or(ApiError::SessionClosed)?;
        host.view = Some(View {
            binding,
            session: view.session.clone(),
            accepting: view.accepting,
            requests: Mutex::default(),
        });
        Ok(binding)
    }

    // 预留即暂停接收并同步取消所有旧任务。卸载直接 unbind。
    #[cfg(feature = "mobile-reader-runtime")]
    fn accepting(&self, binding: Binding, enabled: bool) -> ApiResult<()> {
        let mut host = self.host.write().map_err(|_| ApiError::Internal)?;
        let view = host
            .view
            .as_mut()
            .filter(|v| v.binding == binding)
            .ok_or(ApiError::SessionClosed)?;
        if !enabled {
            view.requests = Mutex::default();
        }
        view.accepting = enabled;
        Ok(())
    }

    fn unbind(&self, binding: Binding) {
        if let Ok(mut host) = self.host.write()
            && host.view.as_ref().is_some_and(|v| v.binding == binding)
        {
            host.view = None;
        }
    }

    #[cfg(any(test, feature = "mobile-reader-test-host"))]
    fn close(&self, session: &Arc<Session>) {
        if let Ok(mut host) = self.host.write()
            && host.sessions.contains(session)
        {
            host.revoke(&session.token);
            host.sessions.records.remove(&session.token);
        }
    }

    #[cfg(any(test, feature = "mobile-reader-test-host"))]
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
}

#[cfg(feature = "mobile-reader-runtime")]
#[cfg(not(feature = "mobile-reader-test-host"))]
impl Pending {
    /// 仅限后台等待。断开或超时后先移除原生任务再取消票据。
    pub(crate) fn wait_ready(
        &self,
        limit: std::time::Duration,
    ) -> Result<(), mpsc::RecvTimeoutError> {
        self.ready.recv_timeout(limit)
    }
}

impl Resources {
    // Err 由适配器转换成 empty(status)，不产生需释放的句柄。
    pub(crate) fn submit(
        &self,
        binding: Binding,
        number: u64,
        method: &str,
        uri: &str,
        range: Option<&str>,
    ) -> Result<Pending, StatusCode> {
        let host = self.host.read().map_err(|_| StatusCode::FORBIDDEN)?;
        let view = host.current(binding).ok_or(StatusCode::FORBIDDEN)?;
        if !view.accepting {
            return Err(StatusCode::FORBIDDEN);
        }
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
        let (send, ready) = mpsc::sync_channel(1);
        requests.last_number = Some(number);
        requests.slots.push(Slot {
            number,
            request: Arc::new(request),
            ready: send,
            reserved: 0,
            state: State::Queued(Task::Prepare),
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
    pub(crate) fn claim_head(&self, ticket: Ticket) -> Option<Response<()>> {
        self.with_slot(ticket, |slot| match &mut slot.state {
            State::Ready(delivery) => delivery.head.take(),
            _ => None,
        })
        .unwrap_or_else(|| Some(empty(StatusCode::FORBIDDEN).map(|_| ())))
    }

    // 仅复制已就绪的字节。Pending 时等下次 ready 通知再领取，不在这里等 I/O。
    // Ready(0) 是 EOF。None 或通知通道断开表示停止，不能把读错当成正常结束。
    pub(crate) fn read_chunk(&self, ticket: Ticket, out: &mut [u8]) -> Option<Poll<usize>> {
        if out.is_empty() {
            return None;
        }
        self.with_slot(ticket, |slot| {
            let State::Ready(delivery) = &mut slot.state else {
                return Some(Poll::Pending);
            };
            if delivery.head.is_some() {
                return None;
            }
            if let Some(block) = delivery.blocks.front() {
                let rest = block.get(delivery.offset..)?;
                let n = rest.len().min(out.len());
                out[..n].copy_from_slice(&rest[..n]);
                delivery.offset += n;
                if delivery.offset == block.len() {
                    // 整块释放后才退还额度。部分领取仍按实际占用计费。
                    let released = block.len();
                    delivery.blocks.pop_front();
                    delivery.offset = 0;
                    slot.reserved = if delivery.stream.is_some() {
                        delivery.reservation()
                    } else {
                        slot.reserved - released
                    };
                }
                return Some(Poll::Ready(n));
            }
            let Some(stream) = delivery.stream.take() else {
                return Some(Poll::Ready(0));
            };
            if stream.remaining() == 0 {
                return Some(Poll::Ready(0));
            }
            slot.state = State::Queued(Task::Chunk(stream, out.len().min(MAX_CHUNK)));
            if let Err(mpsc::TrySendError::Disconnected(_)) = self.wake.try_send(()) {
                return None;
            }
            Some(Poll::Pending)
        })
        .flatten()
    }

    // 外层 None 表示绑定已撤销。读锁覆盖领取动作，与切换文档和关闭会话互斥。
    fn with_slot<T>(
        &self,
        ticket: Ticket,
        take: impl FnOnce(&mut Slot) -> Option<T>,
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
        Some(take(slot))
    }

    pub(crate) fn cancel(&self, ticket: Ticket) {
        self.release(ticket);
    }

    pub(crate) fn release(&self, ticket: Ticket) {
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
    task: Task,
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
            .find(|s| matches!(s.state, State::Queued(_)))?;
        request_path(&view.session, slot.request.uri())?;
        let State::Queued(task) = std::mem::replace(&mut slot.state, State::Reading) else {
            return None;
        };
        Some(Self {
            task,
            ticket: Ticket {
                binding,
                number: slot.number,
            },
            session: view.session.clone(),
            request: slot.request.clone(),
        })
    }

    // 读取 CHM、解码和改写均不持有注册表锁或请求表锁。
    fn read(self, platform: Platform) -> Option<Delivery> {
        match self.task {
            Task::Prepare => Some(self.prepare(platform)),
            Task::Chunk(mut stream, max) => {
                let block = stream.read_chunk(max).ok()?.into_boxed_slice();
                Some(Delivery {
                    head: None,
                    stream: Some(stream),
                    blocks: VecDeque::from([block]),
                    offset: 0,
                })
            }
        }
    }

    fn prepare(&self, platform: Platform) -> Delivery {
        let error = |status| Delivery::response(empty(status), None);
        let Some(path) = request_path(&self.session, self.request.uri()) else {
            return error(StatusCode::FORBIDDEN);
        };
        if path.starts_with("_chimera/") && path != "_chimera/bridge.js" {
            return error(StatusCode::FORBIDDEN);
        }
        let mut stream = None;
        let mut content = match read_resource(&self.request, path, false, |query, range| {
            let (content, binary) = self.session.service.prepare(path, query, range);
            stream = binary;
            content
        }) {
            Ok(content) => content,
            Err(status) => return error(status),
        };
        // 这里只剩完整改写的文档、保留资源与错误页，沿用单份上限。
        if content.body.len() > MAX_RETAINED {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        }
        let base = &self.session.base;
        let policy =
            content_policy(base, &platform.ancestors()) + "; worker-src 'none'; frame-src " + base;
        if path == "_chimera/bridge.js" {
            content
                .headers
                .push(("Content-Length".into(), content.body.len().to_string()));
        }
        let head = self.request.method() == Method::HEAD;
        let response = build_response(content, policy, false, head);
        if head || !response.status().is_success() {
            stream = None;
        }
        Delivery::response(response, stream)
    }

    fn publish(ticket: Ticket, host: &RwLock<Host>, response: Option<Delivery>) {
        let Ok(host) = host.read() else { return };
        let Some(view) = host.current(ticket.binding) else {
            return;
        };
        let Ok(mut requests) = view.requests.lock() else {
            return;
        };
        let Some(index) = requests
            .slots
            .iter()
            .position(|s| s.number == ticket.number && matches!(s.state, State::Reading))
        else {
            return;
        };
        let Some(mut delivery) = response else {
            // 响应头已被领取，后续读取失败只能断开流，不能替换状态码或发送 EOF。
            requests.slots.remove(index);
            return;
        };
        if delivery.head.is_some() {
            let size = delivery.reservation();
            if size > MAX_RETAINED - requests.retained() {
                delivery = Delivery::response(empty(StatusCode::SERVICE_UNAVAILABLE), None);
            } else {
                requests.slots[index].reserved = size;
            }
        }
        let slot = &mut requests.slots[index];
        slot.state = State::Ready(delivery);
        let _ = slot.ready.try_send(());
    }
}
