//! 单窗口请求登记表。取消和超时走独立通知，不会被已装满的正文队列阻塞。
use super::*;
use crate::protocol::Session;
use chimera_locator::BookId;
use std::collections::{HashSet, VecDeque};
use std::sync::{OnceLock, Weak};
mod body;
mod decoded;
mod diagnostics;
use base64::{Engine, engine::general_purpose::STANDARD};
use body::CheckedBody;
pub(crate) use diagnostics::ai_diagnostic;
use std::{
    collections::{BTreeMap, HashMap},
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{Instant, sleep_until, timeout},
};

const CONNECT: Duration = Duration::from_secs(15);
const FIRST: Duration = Duration::from_secs(120);
const IDLE: Duration = Duration::from_secs(120);
const TOTAL: Duration = Duration::from_secs(600);
const UNPOLLED: Duration = Duration::from_secs(60);
const REQUEST: usize = 2 * 1024 * 1024;
// 每轮 12 步、每次检索至多 8 页，留出历史与附加上下文的余量。
pub(super) const MAX_BOOKS: usize = 256;
const RESPONSE: usize = 16 * 1024 * 1024;
const CHUNK: usize = 32 * 1024;

// 三个 IPC 入口都在反序列化时限长，不能先分配任意大的 BookId 向量再拒绝。
#[derive(Deserialize)]
#[serde(transparent)]
pub(crate) struct SourceBooks(#[serde(deserialize_with = "read_books")] pub(super) Vec<BookId>);

fn read_books<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<BookId>, D::Error> {
    struct Books;
    impl<'de> serde::de::Visitor<'de> for Books {
        type Value = Vec<BookId>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "至多 {MAX_BOOKS} 个来源书编号")
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> Result<Self::Value, A::Error> {
            let mut ids = Vec::new();
            while let Some(id) = seq.next_element()? {
                if ids.len() == MAX_BOOKS {
                    return Err(serde::de::Error::invalid_length(ids.len() + 1, &self));
                }
                ids.push(id);
            }
            Ok(ids)
        }
    }
    input.deserialize_seq(Books)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Fetch {
    pub(super) request_id: String,
    pub(super) provider_id: String,
    pub(super) revision: String,
    pub(super) endpoint: Endpoint,
    pub(super) body: String,
    pub(super) grant: String,
    #[serde(deserialize_with = "read_books")]
    pub(super) books: Vec<BookId>,
}

#[derive(Serialize)]
pub(crate) struct AgentGrant {
    pub(super) grant: String,
    pub(super) allowed: Vec<BookId>,
}

pub(super) struct Membership {
    revision: chimera_store::LibraryRevision,
    members: HashSet<BookId>,
}

// 仅签发时互斥，网络锁和会话锁均不参与读取快照。弱引用不延长最后一份授权的寿命。
fn membership(state: &AppState) -> ApiResult<Arc<Membership>> {
    let mut cache = state
        .agent
        .membership
        .lock()
        .map_err(|_| ApiError::Internal)?;
    if let Some(snapshot) = cache.upgrade()
        && snapshot.revision == state.store.library_revision()?
    {
        return Ok(snapshot);
    }
    let (revision, members) = state.store.library_membership()?;
    let snapshot = Arc::new(Membership { revision, members });
    *cache = Arc::downgrade(&snapshot);
    Ok(snapshot)
}

struct Grant {
    history: u64,
    generation: u64,
    revision: chimera_store::LibraryRevision,
    scope: Scope,
}
enum Scope {
    Session(Weak<Session>),
    Library(Arc<Membership>),
}

impl Grant {
    fn owner(&self) -> ApiResult<Option<Arc<Session>>> {
        match &self.scope {
            Scope::Session(session) => session.upgrade().map(Some).ok_or(ApiError::SessionClosed),
            Scope::Library(_) => Ok(None),
        }
    }
    fn allowed(&self, state: &AppState, ids: &[BookId]) -> ApiResult<HashSet<BookId>> {
        let scope = match &self.scope {
            Scope::Session(weak) => {
                let owner = weak.upgrade().ok_or(ApiError::SessionClosed)?;
                if !Arc::ptr_eq(&owner, &state.sessions.get(&owner.token)?) {
                    return Err(ApiError::SessionClosed);
                }
                if !state
                    .store
                    .registration_current(self.revision, &owner.book.saved(false)?)?
                {
                    return Err(ApiError::NotFound);
                }
                AgentScope::Session {
                    session: owner.token.clone(),
                }
            }
            Scope::Library(_) => AgentScope::Library,
        };
        let mut allowed = tools::allowed_books(state, &scope, ids, Some(self.revision))?;
        if let Scope::Library(snapshot) = &self.scope {
            allowed.retain(|id| snapshot.members.contains(id));
        }
        Ok(allowed)
    }
}

pub(super) fn open_grant(
    state: &AppState,
    scope: AgentScope,
    mut books: Vec<BookId>,
    expected: &str,
) -> ApiResult<AgentGrant> {
    if books.len() > MAX_BOOKS {
        return Err(ApiError::InvalidInput);
    }
    let network = &state.sessions.network;
    let epoch = {
        let current = state.history.epoch.lock().map_err(|_| ApiError::Storage)?;
        if current.as_deref() != Some(expected) {
            return Err(ApiError::HistoryCleared);
        }
        network.epoch()?
    };
    let generation = state.sessions.generation()?;
    let (revision, scope) = match scope {
        AgentScope::Session { session } => (
            state.store.library_revision()?,
            Scope::Session(Arc::downgrade(&state.sessions.get(&session)?)),
        ),
        AgentScope::Library => {
            let snapshot = membership(state)?;
            (snapshot.revision, Scope::Library(snapshot))
        }
    };
    let grant = Arc::new(Grant {
        history: epoch.history,
        generation,
        revision,
        scope,
    });
    let allowed = grant.allowed(state, &books)?;
    books.retain(|id| allowed.contains(id));
    let owner = grant.owner()?;
    let id = new_id();
    state
        .sessions
        .while_registered(generation, owner.as_deref(), || {
            let mut reg = network.0.lock().map_err(|_| ApiError::Internal)?;
            reg.check_epoch(epoch)?;
            if reg.grants.len() == 8 {
                reg.grants.pop_front();
            }
            reg.grants.push_back((id.clone(), grant));
            Ok(AgentGrant {
                grant: id,
                allowed: books,
            })
        })
}

#[tauri::command]
pub(crate) async fn agent_grant_open(
    state: State<'_, AppState>,
    scope: AgentScope,
    books: SourceBooks,
    epoch: String,
) -> ApiResult<AgentGrant> {
    let state = state.inner().clone();
    blocking(move || open_grant(&state, scope, books.0, &epoch)).await
}

#[derive(Serialize)]
pub(crate) struct Started {
    pub(super) status: u16,
    pub(super) headers: BTreeMap<String, String>,
    pub(super) host: String,
}
#[derive(Serialize)]
pub(crate) struct Chunk {
    pub(super) data: String,
    pub(super) done: bool,
}

#[derive(Default, Clone)]
pub(crate) struct Network(Arc<Mutex<Registry>>);

#[derive(Clone, Copy, Default, PartialEq)]
struct Epoch {
    history: u64,
    window: u64,
    enable: u64,
}

#[derive(Default)]
struct Registry {
    epoch: Epoch,
    // 复核期间配置或登记发生变化，HTTP 正文必须重验，旧见证不再可用。
    policy: Arc<()>,
    cleared_grants: HashSet<String>,
    grants: VecDeque<(String, Arc<Grant>)>,
    active: HashMap<String, Arc<Slot>>,
    // cancel 可能比 start 先被调度。过载时拒绝新请求，不能通过驱逐取消记录恢复发送。
    cancelled: HashMap<String, Instant>,
    saturated: Option<Instant>,
    // 流出错后立即释放连接和队列，但给两次 poll 之间的调用方保留一次终态。
    errors: HashMap<String, (Instant, ApiError)>,
}
struct Slot {
    books: HashSet<BookId>,
    delivery: OnceLock<ApiResult<()>>,
    stop: watch::Sender<Option<ApiError>>,
    deadline: watch::Sender<Option<Instant>>,
    data: tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>,
}

impl Slot {
    async fn stopped(&self) -> ApiError {
        let mut signal = self.stop.subscribe();
        let reason = signal.wait_for(Option::is_some).await;
        reason.ok().and_then(|r| *r).unwrap_or(ApiError::Internal)
    }
    async fn expired(&self) {
        let mut deadline = self.deadline.subscribe();
        loop {
            let when = *deadline.borrow_and_update();
            if let Some(when) = when {
                tokio::select! {
                    biased;
                    _=deadline.changed()=>{},
                    _=sleep_until(when)=>return,
                }
            } else if deadline.changed().await.is_err() {
                return;
            }
        }
    }
}
fn check_id(id: &str) -> ApiResult<()> {
    if uuid::Uuid::parse_str(id).is_ok_and(|v| {
        v.get_version_num() == 4 && v.get_variant() == uuid::Variant::RFC4122 && v.to_string() == id
    }) {
        Ok(())
    } else {
        Err(ApiError::InvalidInput)
    }
}

fn check_sources(state: &AppState, req: &Fetch, grant: &Grant) -> ApiResult<()> {
    let allowed = grant.allowed(state, &req.books)?;
    if !req.books.iter().all(|id| allowed.contains(id)) {
        return Err(ApiError::NotFound);
    }
    Ok(())
}

/// 成功后返回新的历史代次。
pub(super) fn clear_history(state: &AppState) -> ApiResult<String> {
    let mut epoch = state.history.epoch.lock().map_err(|_| ApiError::Storage)?;
    let next = new_id();
    let cleared = next.clone();
    // 代次 → 历史库 → 请求表。只在 COMMIT 前拿请求表锁，绝不反向索取会话锁。
    state.history.open()?.clear_conversations_guarded(|| {
        let mut reg = state
            .sessions
            .network
            .0
            .lock()
            .map_err(|_| chimera_store::StoreError::Database("请求表不可用".into()))?;
        Ok(move || {
            *epoch = Some(next);
            reg.epoch.history = reg.epoch.history.wrapping_add(1);
            // 只保留最近一次清空的授权编号，让已取得授权、尚未登记的调用也得到明确错误。
            reg.cleared_grants = reg.grants.drain(..).map(|(id, _)| id).collect();
            reg.stop_matching(|_| true, ApiError::HistoryCleared);
        })
    })?;
    Ok(cleared)
}

impl Registry {
    fn stop_matching(&mut self, matches: impl Fn(&Slot) -> bool, reason: ApiError) {
        let now = Instant::now();
        self.errors.retain(|_, (until, _)| *until > now);
        self.active.retain(|id, slot| {
            if !matches(slot) {
                return true;
            }
            slot.stop.send_replace(Some(reason));
            if self.errors.len() < 256 {
                self.errors.insert(id.clone(), (now + UNPOLLED, reason));
            }
            false
        });
    }

    fn check_epoch(&self, epoch: Epoch) -> ApiResult<()> {
        if epoch.history != self.epoch.history {
            return Err(ApiError::HistoryCleared);
        }
        if epoch != self.epoch {
            return Err(ApiError::Cancelled);
        }
        Ok(())
    }

    fn grant(&self, id: &str) -> ApiResult<&Arc<Grant>> {
        if self.cleared_grants.contains(id) {
            return Err(ApiError::HistoryCleared);
        }
        self.grants
            .iter()
            .find(|(key, grant)| key == id && grant.history == self.epoch.history)
            .map(|(_, grant)| grant)
            .ok_or(ApiError::NotFound)
    }
}

impl Network {
    fn grant(&self, id: &str) -> ApiResult<Arc<Grant>> {
        self.0
            .lock()
            .map_err(|_| ApiError::Internal)?
            .grant(id)
            .cloned()
    }

    fn epoch(&self) -> ApiResult<Epoch> {
        Ok(self.0.lock().map_err(|_| ApiError::Internal)?.epoch)
    }

    fn verify(&self, epoch: Epoch, id: &str) -> ApiResult<()> {
        let reg = self.0.lock().map_err(|_| ApiError::Internal)?;
        reg.check_epoch(epoch)?;
        if !reg.active.contains_key(id) {
            return Err(ApiError::Cancelled);
        }
        Ok(())
    }

    fn register(
        &self,
        id: &str,
        epoch: Epoch,
        books: &[BookId],
    ) -> ApiResult<(Arc<Slot>, mpsc::Sender<Vec<u8>>)> {
        check_id(id)?;
        if books.len() > MAX_BOOKS {
            return Err(ApiError::InvalidInput);
        }
        let books = books.iter().cloned().collect();
        let mut reg = self.0.lock().map_err(|_| ApiError::Internal)?;
        reg.check_epoch(epoch)?;
        let now = Instant::now();
        reg.cancelled.retain(|_, until| *until > now);
        if reg.cancelled.contains_key(id) {
            return Err(ApiError::Cancelled);
        }
        if reg.saturated.is_some_and(|until| until > now)
            || reg.active.len() >= 2
            || reg.active.contains_key(id)
        {
            return Err(ApiError::Busy);
        }
        reg.errors.remove(id);
        let (tx, rx) = mpsc::channel(8);
        let slot = Arc::new(Slot {
            books,
            delivery: OnceLock::new(),
            stop: watch::channel(None).0,
            deadline: watch::channel(None).0,
            data: tokio::sync::Mutex::new(rx),
        });
        reg.active.insert(id.into(), slot.clone());
        Ok((slot, tx))
    }

    fn finish(&self, id: &str, slot: &Arc<Slot>, reason: ApiError) {
        if let Ok(mut reg) = self.0.lock()
            && reg.active.get(id).is_some_and(|s| Arc::ptr_eq(s, slot))
        {
            reg.active.remove(id);
            if reason != ApiError::RequestExpired {
                let now = Instant::now();
                reg.errors.retain(|_, (until, _)| *until > now);
                if reg.errors.len() < 256 {
                    reg.errors.insert(id.into(), (now + UNPOLLED, reason));
                }
            }
            slot.stop.send_replace(Some(reason));
        }
    }
    pub(super) fn cancel(&self, id: &str) -> ApiResult<()> {
        check_id(id)?;
        let mut reg = self.0.lock().map_err(|_| ApiError::Internal)?;
        if let Some(slot) = reg.active.remove(id) {
            slot.stop.send_replace(Some(ApiError::Cancelled));
        }
        let now = Instant::now();
        reg.cancelled.retain(|_, until| *until > now);
        if reg.cancelled.len() >= 4096 {
            reg.saturated = Some(now + TOTAL)
        } else {
            reg.cancelled.insert(id.into(), now + TOTAL);
        }
        Ok(())
    }
    pub(crate) fn changed(&self) {
        if let Ok(mut reg) = self.0.lock() {
            reg.policy = Arc::new(());
        }
    }

    pub(crate) fn cancel_book(&self, book: &BookId) {
        self.cancel_books([book]);
    }

    pub(crate) fn cancel_books<'a>(&self, books: impl IntoIterator<Item = &'a BookId>) {
        let books: HashSet<_> = books.into_iter().collect();
        if let Ok(mut reg) = self.0.lock() {
            reg.policy = Arc::new(());
            reg.stop_matching(
                |slot| slot.books.iter().any(|id| books.contains(id)),
                ApiError::Cancelled,
            );
        }
    }
    pub(super) fn enable_changed(&self) {
        self.revoke(false)
    }
    pub(crate) fn cancel_all(&self) {
        self.revoke(true)
    }
    fn revoke(&self, window: bool) {
        if let Ok(mut reg) = self.0.lock() {
            if window {
                reg.epoch.window = reg.epoch.window.wrapping_add(1)
            } else {
                reg.epoch.enable = reg.epoch.enable.wrapping_add(1)
            }
            reg.grants.clear();
            for (_, slot) in reg.active.drain() {
                slot.stop.send_replace(Some(ApiError::Cancelled));
            }
        }
    }
    pub(super) async fn poll(&self, id: &str) -> ApiResult<Chunk> {
        check_id(id)?;
        let slot = {
            let mut reg = self.0.lock().map_err(|_| ApiError::Internal)?;
            if let Some((until, error)) = reg.errors.remove(id)
                && until > Instant::now()
            {
                return Err(error);
            }
            if reg
                .cancelled
                .get(id)
                .is_some_and(|until| *until > Instant::now())
            {
                return Err(ApiError::Cancelled);
            }
            reg.active
                .get(id)
                .cloned()
                .ok_or(ApiError::RequestExpired)?
        };
        let mut data = slot.data.try_lock().map_err(|_| ApiError::Busy)?;
        slot.deadline.send_replace(None);
        let result = tokio::select! {
            biased;
            error=slot.stopped()=>Err(error),
            bytes=data.recv()=> match bytes {
                Some(bytes) => Ok(Chunk{data:STANDARD.encode(&bytes),done:bytes.is_empty()}),
                None=>Err(slot.stop.borrow().unwrap_or(ApiError::StreamError)),
            }
        };
        // recv 可与撤销同时就绪。编码完成后再核对一次，丢弃已摘除请求的队列内容。
        if let Some(reason) = *slot.stop.borrow() {
            return Err(reason);
        }
        if result.as_ref().is_ok_and(|chunk| !chunk.done) {
            slot.deadline.send_replace(Some(Instant::now() + UNPOLLED));
        } else {
            self.finish(id, &slot, ApiError::RequestExpired);
        }
        result
    }
}

// 必须在 invoke_handler 同步执行，不能将代次读取放入 async fn 的首次 poll。
pub(crate) fn ai_fetch_start(invoke: tauri::ipc::Invoke) {
    use tauri::{Manager, ipc::InvokeBody};
    let window = invoke.message.webview_ref();
    let state = window.state::<AppState>();
    let epoch = state.sessions.network.epoch();
    let InvokeBody::Json(body) = invoke.message.payload() else {
        invoke.resolver.reject(ApiError::InvalidInput);
        return;
    };
    let Ok(request) = Fetch::deserialize(&body["request"]) else {
        invoke.resolver.reject(ApiError::InvalidInput);
        return;
    };
    let state = state.inner().clone();
    let resolver = invoke.resolver;
    tauri::async_runtime::spawn(async move {
        match begin(&state, request, epoch).await {
            Ok(started) => resolver.resolve(started),
            Err(error) => resolver.reject(error),
        }
    });
}

#[cfg(test)]
pub(super) fn start(state: &AppState, request: Fetch) -> impl Future<Output = ApiResult<Started>> {
    begin(state, request, state.sessions.network.epoch())
}

async fn begin(state: &AppState, request: Fetch, epoch: ApiResult<Epoch>) -> ApiResult<Started> {
    let epoch = epoch?;
    let net = state.sessions.network.clone();
    let id = request.request_id.clone();
    let (slot, tx) = net.register(&id, epoch, &request.books)?;
    let (head, rx) = oneshot::channel();
    let state = state.clone();
    let worker = slot.clone();
    let end = Instant::now() + TOTAL;
    tokio::spawn(async move {
        let run = async {
            let endpoint = request.endpoint;
            let (mut response, started, key) =
                connect(state, request, epoch, worker.clone()).await?;
            worker
                .deadline
                .send_replace(Some(Instant::now() + UNPOLLED));
            head.send(started).map_err(|_| ApiError::Cancelled)?;
            stream(&mut response, endpoint, key, tx).await?;
            // EOF 也要等最后一次领取，始终保留弃读和总时限。
            std::future::pending::<ApiResult<()>>().await
        };
        let reason = tokio::select! {
            biased;
            _=worker.stopped()=>return,
            _=sleep_until(end)=>ApiError::Timeout,
            _=worker.expired()=>ApiError::RequestExpired,
            result=run=>result.err().unwrap_or(ApiError::Internal)
        };
        net.finish(&id, &worker, reason);
    });
    tokio::select! {
        biased;
        error=slot.stopped()=>Err(error),
        head=rx=>match head {Ok(value)=>Ok(value),Err(_)=>Err(slot.stopped().await)}
    }
}

#[tauri::command]
pub(crate) async fn ai_fetch_poll(
    state: State<'_, AppState>,
    request_id: String,
) -> ApiResult<Chunk> {
    state.sessions.network.poll(&request_id).await
}
#[tauri::command]
pub(crate) fn ai_fetch_cancel(state: State<'_, AppState>, request_id: String) -> ApiResult<()> {
    state.sessions.network.cancel(&request_id)
}

pub(super) fn local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local(),
    }
}
pub(super) fn literal(url: &Url) -> Option<IpAddr> {
    match url.host()? {
        url::Host::Ipv4(v) => Some(v.into()),
        url::Host::Ipv6(v) => Some(v.into()),
        _ => None,
    }
}

struct Pinned(Vec<SocketAddr>);
impl reqwest::dns::Resolve for Pinned {
    fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let addrs: reqwest::dns::Addrs = Box::new(self.0.clone().into_iter());
        Box::pin(async move { Ok(addrs) })
    }
}

fn pin(addrs: Vec<SocketAddr>, plain: bool) -> ApiResult<Pinned> {
    if addrs.is_empty() {
        return Err(ApiError::NetworkError);
    }
    if !addrs.iter().all(|addr| local(addr.ip())) {
        return Err(if plain {
            ApiError::EndpointDenied
        } else {
            ApiError::CredentialMissing
        });
    }
    Ok(Pinned(addrs))
}

async fn resolve_before(
    until: Instant,
    resolve: impl Future<Output = ApiResult<Pinned>>,
) -> ApiResult<Pinned> {
    tokio::time::timeout_at(until, resolve)
        .await
        .map_err(|_| ApiError::Timeout)?
}

// 只按显式的本地目标判断，不为普通公网 HTTPS 预先解析或弹出授权。
pub(super) fn needs_lan(url: &Url) -> bool {
    if let Some(ip) = literal(url) {
        return local(ip) && !ip.to_canonical().is_loopback();
    }
    let Some(host) = url.domain() else {
        return false;
    };
    let host = host.trim_end_matches('.');
    if localhost(url) {
        return false;
    }
    !host.contains('.')
        || [".local", ".lan", ".home.arpa", ".internal"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
}

fn localhost(url: &Url) -> bool {
    url.domain().is_some_and(|host| {
        let host = host.trim_end_matches('.');
        host == "localhost" || host.ends_with(".localhost")
    })
}

pub(super) fn must_pin(url: &Url, has_key: bool) -> bool {
    !has_key
        || url.scheme() == "http"
        || localhost(url)
        || needs_lan(url)
        || literal(url).is_some_and(local)
}

async fn destination(url: &Url, _state: &AppState) -> ApiResult<Pinned> {
    #[cfg(test)]
    {
        let wait = _state.agent.resolving.lock().unwrap().take();
        if let Some(wait) = wait {
            tokio::task::spawn_blocking(wait)
                .await
                .map_err(|_| ApiError::Internal)?;
        }
    }
    let port = url.port_or_known_default().ok_or(ApiError::InvalidInput)?;
    let addrs = if localhost(url) {
        // 不把带密钥的 localhost 服务交给系统代理、域名搜索后缀或外部解析器。
        vec![
            SocketAddr::new(std::net::Ipv6Addr::LOCALHOST.into(), port),
            SocketAddr::new(std::net::Ipv4Addr::LOCALHOST.into(), port),
        ]
    } else if let Some(ip) = literal(url) {
        vec![SocketAddr::new(ip, port)]
    } else {
        tokio::net::lookup_host((url.host_str().ok_or(ApiError::InvalidInput)?, port))
            .await
            .map_err(|_| ApiError::NetworkError)?
            .collect()
    };
    pin(addrs, url.scheme() == "http")
}

fn transport_error(err: reqwest::Error) -> ApiError {
    use std::error::Error;
    if err.is_timeout() {
        return ApiError::Timeout;
    }
    let mut cause = err.source();
    while let Some(inner) = cause {
        if inner.is::<rustls::Error>() {
            return ApiError::TlsError;
        }
        // hyper-rustls 可能多层包装 io::Error。其 source() 会跳过内层错误本身。
        cause = if let Some(io) = inner.downcast_ref::<std::io::Error>() {
            io.get_ref().map(|source| source as &(dyn Error + 'static))
        } else {
            inner.source()
        };
    }
    ApiError::NetworkError
}

fn policy(state: &AppState, req: &Fetch, epoch: Epoch) -> ApiResult<Provider> {
    target(
        state,
        &req.request_id,
        epoch,
        &req.provider_id,
        &req.revision,
        true,
    )
}

fn target(
    state: &AppState,
    request_id: &str,
    epoch: Epoch,
    id: &str,
    revision: &str,
    require_active: bool,
) -> ApiResult<Provider> {
    let _gate = state.agent.lock()?;
    state.sessions.network.verify(epoch, request_id)?;
    let settings = state.store.ai_settings()?;
    if !settings.enabled {
        return Err(ApiError::AiDisabled);
    }
    let p = provider_at_revision(state, id, revision)?;
    if require_active && settings.active_provider.as_deref() != Some(id) {
        return Err(ApiError::ProviderChanged);
    }
    Ok(p)
}

fn prepare(state: &AppState, req: &Fetch, epoch: Epoch) -> ApiResult<(Provider, Option<Secret>)> {
    #[derive(Deserialize)]
    struct Model {
        model: String,
    }
    if req.body.len() > REQUEST {
        return Err(ApiError::RequestTooLarge);
    }
    let p = policy(state, req, epoch)?;
    reject_token(state, &req.body)?;
    let grant = state.sessions.network.grant(&req.grant)?;
    check_sources(state, req, &grant)?;
    // 结构体反序列化拒绝重名 model，额外要求外层对象，不能用位置数组。
    if p.input.model.trim().is_empty()
        || req.endpoint != p.input.endpoint
        || !req.body.trim_start().starts_with('{')
        || !serde_json::from_str::<Model>(&req.body).is_ok_and(|m| m.model == p.input.model)
    {
        return Err(ApiError::EndpointDenied);
    }
    read_credential(state, &req.request_id, epoch, p)
}

fn read_credential(
    state: &AppState,
    request_id: &str,
    epoch: Epoch,
    p: Provider,
) -> ApiResult<(Provider, Option<Secret>)> {
    let lease = state.agent.work.reserve(format!("read:{request_id}"))?;
    let s = state.clone();
    let id = request_id.to_owned();
    let (p, secret) = vault_work::run(lease, move || {
        s.sessions.network.verify(epoch, &id)?;
        provider_at_revision(&s, &p.id, &p.revision)?;
        let secret = s.agent.vault.get(&p.account()?)?;
        Ok((p, secret))
    })?;
    if let Some(secret) = &secret {
        secret.validate()?;
    }
    Ok((p, secret))
}

fn authentication(
    endpoint: Endpoint,
    key: &Secret,
) -> ApiResult<(&'static str, reqwest::header::HeaderValue)> {
    use reqwest::header::HeaderValue;
    let (name, value) = if endpoint == Endpoint::Messages {
        ("x-api-key", HeaderValue::from_str(key.as_str()))
    } else {
        let bearer = zeroize::Zeroizing::new(format!("Bearer {}", key.as_str()));
        ("authorization", HeaderValue::from_str(&bearer))
    };
    let mut value = value.map_err(|_| ApiError::CredentialUnavailable)?;
    value.set_sensitive(true);
    Ok((name, value))
}

async fn connect(
    state: AppState,
    req: Fetch,
    epoch: Epoch,
    slot: Arc<Slot>,
) -> ApiResult<(reqwest::Response, Started, Option<Secret>)> {
    let s = state.clone();
    let (req, p, key) = blocking(move || {
        let (p, key) = prepare(&s, &req, epoch)?;
        Ok((Arc::new(req), p, key))
    })
    .await?;
    let url = endpoint_url(&p, p.input.endpoint.path())?;
    let verify = || {
        let state = state.clone();
        let req = req.clone();
        blocking(move || {
            policy(&state, &req, epoch)?;
            state.sessions.network.grant(&req.grant)?;
            Ok(())
        })
    };
    let body = reqwest::Body::wrap(CheckedBody::new(
        state.clone(),
        req.clone(),
        epoch,
        slot.clone(),
    ));
    let send = request_builder(
        state.clone(),
        url,
        p.input.endpoint,
        key.as_ref(),
        Some(body),
        verify,
    )
    .await?;
    let response = send_request(send).await;
    // 与 poll_frame 的 set(Ok) 争用同一个一次性结果。提前响应先封死交付，
    // 即使丢弃 Response 后 hyper 仍在拉取，也不可能再取到一帧。
    (*slot.delivery.get_or_init(|| {
        Err(response
            .as_ref()
            .err()
            .copied()
            .unwrap_or(ApiError::NotDelivered))
    }))?;
    let response = response?;
    let headers = checked_headers(&response, key.as_ref())?;
    let started = Started {
        status: response.status().as_u16(),
        headers,
        host: p.host,
    };
    Ok((response, started, key))
}

fn endpoint_url(p: &Provider, path: &str) -> ApiResult<Url> {
    let url = Url::parse(&format!("{}/{path}", p.input.base_url))
        .map_err(|_| ApiError::EndpointDenied)?;
    if url.origin().ascii_serialization() != p.origin {
        return Err(ApiError::EndpointDenied);
    }
    Ok(url)
}

async fn request_builder<F: Future<Output = ApiResult<()>>>(
    state: AppState,
    url: Url,
    endpoint: Endpoint,
    key: Option<&Secret>,
    body: Option<reqwest::Body>,
    verify: impl Fn() -> F,
) -> ApiResult<reqwest::RequestBuilder> {
    // 五端只启用 ring，显式绑定，避免依赖进程级 provider。
    #[expect(
        deprecated,
        reason = "ring 不提供后量子算法，当前使用五个平台均支持的 TLS 1.2/1.3 套件"
    )]
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| ApiError::TlsError)?
    .with_root_certificates(rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    ))
    .with_no_client_auth();
    let mut builder = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .http1_only();
    verify().await?;
    #[cfg(target_os = "android")]
    if needs_lan(&url) {
        blocking(credentials::android::request_lan).await?;
        verify().await?;
    }
    let budget = if must_pin(&url, key.is_some()) {
        // 校验全部候选地址，再把不可变副本交给本次连接器，绝不回退 DNS 或系统代理。
        let until = Instant::now() + CONNECT;
        let pinned = resolve_before(until, destination(&url, &state)).await?;
        let left = until
            .checked_duration_since(Instant::now())
            .ok_or(ApiError::Timeout)?;
        builder = builder.no_proxy().dns_resolver(Arc::new(pinned));
        left
    } else {
        CONNECT
    };
    let client = builder
        .connect_timeout(budget)
        .build()
        .map_err(transport_error)?;
    let mut send = match body {
        Some(body) => client
            .post(url)
            .header("content-type", "application/json")
            .body(body),
        None => client.get(url),
    };
    if endpoint == Endpoint::Messages {
        send = send.header("anthropic-version", "2023-06-01");
    }
    if let Some(value) = key {
        let (name, header) = authentication(endpoint, value)?;
        send = send.header(name, header);
    }
    verify().await?;
    Ok(send)
}

async fn send_request(send: reqwest::RequestBuilder) -> ApiResult<reqwest::Response> {
    timeout(FIRST, send.send())
        .await
        .map_err(|_| ApiError::Timeout)
        .and_then(|result| result.map_err(transport_error))
}

fn checked_headers(
    response: &reqwest::Response,
    key: Option<&Secret>,
) -> ApiResult<BTreeMap<String, String>> {
    if response.status().is_redirection() {
        return Err(ApiError::EndpointDenied);
    }
    if response
        .content_length()
        .is_some_and(|n| n > RESPONSE as u64)
    {
        return Err(ApiError::ResponseTooLarge);
    }
    let mut headers = BTreeMap::new();
    for name in [
        "content-type",
        "retry-after",
        "request-id",
        "x-request-id",
        "anthropic-request-id",
        "openai-request-id",
    ] {
        if let Some(value) = response.headers().get(name).and_then(|v| v.to_str().ok()) {
            if key.is_some_and(|k| value.contains(k.as_str())) {
                return Err(ApiError::StreamError);
            }
            headers.insert(name.into(), value.into());
        }
    }
    Ok(headers)
}

async fn stream(
    response: &mut reqwest::Response,
    endpoint: Endpoint,
    key: Option<Secret>,
    tx: mpsc::Sender<Vec<u8>>,
) -> ApiResult<()> {
    let mut total = 0;
    let mut filter = EchoFilter::new(key.as_ref());
    let mut decoded = decoded::Decoded::default();
    while let Some(bytes) = timeout(IDLE, response.chunk())
        .await
        .map_err(|_| ApiError::Timeout)?
        .map_err(|_| ApiError::StreamError)?
    {
        if bytes.len() > RESPONSE - total {
            return Err(ApiError::ResponseTooLarge);
        }
        total += bytes.len();
        for chunk in bytes.chunks(CHUNK) {
            if key.is_some() {
                let raw = filter.filter(chunk)?;
                let safe = decoded.push(&filter, endpoint, &raw, false)?;
                publish(&tx, &safe).await?;
            } else {
                publish(&tx, chunk).await?;
            }
        }
    }
    if key.is_some() {
        let tail = decoded.push(&filter, endpoint, &filter.key[..filter.matched], true)?;
        publish(&tx, &tail).await?;
    }
    tx.send(Vec::new()).await.map_err(|_| ApiError::Cancelled)
}

async fn publish(tx: &mpsc::Sender<Vec<u8>>, bytes: &[u8]) -> ApiResult<()> {
    for part in bytes.chunks(CHUNK) {
        tx.send(part.to_vec())
            .await
            .map_err(|_| ApiError::Cancelled)?;
    }
    Ok(())
}

// 上游异常回显凭据时整流失败。只扣留跨块的潜在前缀，不延迟其余 SSE 字节。
struct EchoFilter<'a> {
    key: &'a [u8],
    fallback: Vec<usize>,
    matched: usize,
}
impl<'a> EchoFilter<'a> {
    fn new(secret: Option<&'a Secret>) -> Self {
        let key = secret.map_or(&[][..], |s| s.as_str().as_bytes());
        let mut fallback = vec![0; key.len()];
        for i in 1..key.len() {
            let mut j = fallback[i - 1];
            while j > 0 && key[i] != key[j] {
                j = fallback[j - 1];
            }
            fallback[i] = j + usize::from(key[i] == key[j]);
        }
        Self {
            key,
            fallback,
            matched: 0,
        }
    }
    fn filter(&mut self, bytes: &[u8]) -> ApiResult<Vec<u8>> {
        if self.key.is_empty() {
            return Ok(bytes.to_vec());
        }
        let mut safe = self.key[..self.matched].to_vec();
        safe.extend_from_slice(bytes);
        self.matched = self.scan(self.matched, bytes)?;
        safe.truncate(safe.len() - self.matched);
        Ok(safe)
    }

    // 所有增量共享同一张前缀表，分别保存已匹配长度。
    fn scan(&self, mut matched: usize, bytes: &[u8]) -> ApiResult<usize> {
        for &b in bytes {
            while matched > 0 && self.key[matched] != b {
                matched = self.fallback[matched - 1];
            }
            matched += usize::from(self.key[matched] == b);
            if matched == self.key.len() {
                return Err(ApiError::StreamError);
            }
        }
        Ok(matched)
    }
}

#[cfg(test)]
mod limits {
    use super::*;
    use reqwest::dns::Resolve;

    #[tokio::test]
    async fn all_dns_results_are_checked_and_never_resolved_again() {
        let inside = "127.0.0.1:9010".parse().unwrap();
        let outside = "203.0.113.1:9010".parse().unwrap();
        let fixed = pin(vec![inside], true).unwrap();
        for _ in 0..2 {
            let addresses = fixed.resolve("rebind.test".parse().unwrap()).await.unwrap();
            assert_eq!(addresses.collect::<Vec<_>>(), [inside]);
        }
        assert!(matches!(
            pin(vec![inside, outside], true),
            Err(ApiError::EndpointDenied)
        ));
        assert!(matches!(
            pin(vec![outside], false),
            Err(ApiError::CredentialMissing)
        ));
        for ip in [
            "10.0.0.1",
            "192.168.0.1",
            "172.31.255.255",
            "::1",
            "fc00::2",
            "::ffff:127.0.0.1",
        ] {
            assert!(local(ip.parse().unwrap()))
        }
        for ip in [
            "0.0.0.0",
            "172.32.0.1",
            "169.254.1.1",
            "::",
            "fe80::1",
            "::ffff:203.0.113.1",
        ] {
            assert!(!local(ip.parse().unwrap()))
        }
    }

    #[test]
    fn library_grants_share_only_an_identical_revision() {
        let state = super::super::super::tests::library_state();
        let epoch = list(&state.history).unwrap().epoch;
        let get = || {
            let id = open_grant(&state, AgentScope::Library, vec![], &epoch)
                .unwrap()
                .grant;
            let grant = state.sessions.network.grant(&id).unwrap();
            let Scope::Library(snapshot) = &grant.scope else {
                panic!()
            };
            snapshot.clone()
        };
        let first = get();
        for _ in 1..8 {
            assert!(Arc::ptr_eq(&first, &get()));
        }
        let book = crate::tests::sample("anchors.chm");
        state.library.register(book.saved(false).unwrap()).unwrap();
        let next = get();
        assert!(!Arc::ptr_eq(&first, &next));
        assert!(!first.members.contains(&book.id));
        assert!(next.members.contains(&book.id));
    }

    #[test]
    fn auth_header_debug_never_prints_the_key() {
        let key = Secret::new("synthetic-sensitive".into());
        for ep in [Endpoint::Messages, Endpoint::Chat, Endpoint::Responses] {
            let (name, header) = authentication(ep, &key).unwrap();
            assert!(header.is_sensitive());
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(name, header);
            assert!(!format!("{headers:?}").contains(key.as_str()));
        }
    }

    #[test]
    fn echoed_secret_is_blocked_at_every_split() {
        let secret = Secret::new("abaabc".into());
        for n in 0..6 {
            let mut filter = EchoFilter::new(Some(&secret));
            assert_eq!(filter.filter(b"ok:aba").unwrap(), b"ok:");
            let bytes = secret.as_str().as_bytes();
            let _ = filter.filter(&bytes[..n]).unwrap();
            assert_eq!(filter.filter(&bytes[n..]), Err(ApiError::StreamError));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn connect_budget_and_two_slot_queue_are_bounded() {
        let net = Network::default();
        let id = new_id();
        let (slot, tx) = net.register(&id, net.epoch().unwrap(), &[]).unwrap();
        assert_eq!(tx.capacity(), 8);
        let _other = net.register(&new_id(), net.epoch().unwrap(), &[]).unwrap();
        assert!(matches!(
            net.register(&new_id(), net.epoch().unwrap(), &[]),
            Err(ApiError::Busy)
        ));
        assert!(matches!(
            net.register(&id, net.epoch().unwrap(), &[]),
            Err(ApiError::Busy)
        ));
        let start = Instant::now();
        let result = resolve_before(start + CONNECT, std::future::pending()).await;
        assert!(matches!(result, Err(ApiError::Timeout)));
        assert_eq!(start.elapsed(), Duration::from_secs(15));
        net.cancel_all();
        assert_eq!(slot.stopped().await, ApiError::Cancelled);
        assert!(net.register(&new_id(), net.epoch().unwrap(), &[]).is_ok());
    }
}
