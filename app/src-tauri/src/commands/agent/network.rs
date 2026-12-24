//! 单窗口请求登记表。取消和超时走独立通知，不会被已装满的正文队列阻塞。
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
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
const RESPONSE: usize = 16 * 1024 * 1024;
const CHUNK: usize = 32 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Fetch {
    pub(super) request_id: String,
    pub(super) provider_id: String,
    pub(super) revision: String,
    pub(super) endpoint: Endpoint,
    pub(super) body: String,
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
    window: u64,
    enable: u64,
}

#[derive(Default)]
struct Registry {
    epoch: Epoch,
    active: HashMap<String, Arc<Slot>>,
    // cancel 可能比 start 先被调度。过载时拒绝新请求，不能通过驱逐取消记录恢复发送。
    cancelled: HashMap<String, Instant>,
    saturated: Option<Instant>,
    // 流出错后立即释放连接和队列，但给两次 poll 之间的调用方保留一次终态。
    errors: HashMap<String, (Instant, ApiError)>,
}
struct Slot {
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

impl Network {
    fn epoch(&self) -> ApiResult<Epoch> {
        Ok(self.0.lock().map_err(|_| ApiError::Internal)?.epoch)
    }

    fn verify(&self, epoch: Epoch, id: &str) -> ApiResult<()> {
        let reg = self.0.lock().map_err(|_| ApiError::Internal)?;
        if reg.epoch != epoch || !reg.active.contains_key(id) {
            return Err(ApiError::Cancelled);
        }
        Ok(())
    }

    fn register(&self, id: &str, epoch: Epoch) -> ApiResult<(Arc<Slot>, mpsc::Sender<Vec<u8>>)> {
        check_id(id)?;
        let mut reg = self.0.lock().map_err(|_| ApiError::Internal)?;
        if reg.epoch != epoch {
            return Err(ApiError::Cancelled);
        }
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
    pub(super) fn enable_changed(&self) {
        self.revoke(false)
    }
    pub(super) fn cancel_all(&self) {
        self.revoke(true)
    }
    fn revoke(&self, window: bool) {
        if let Ok(mut reg) = self.0.lock() {
            if window {
                reg.epoch.window = reg.epoch.window.wrapping_add(1)
            } else {
                reg.epoch.enable = reg.epoch.enable.wrapping_add(1)
            }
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
    let epoch = state.agent.network.epoch();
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
    begin(state, request, state.agent.network.epoch())
}

async fn begin(state: &AppState, request: Fetch, epoch: ApiResult<Epoch>) -> ApiResult<Started> {
    let epoch = epoch?;
    let net = state.agent.network.clone();
    let id = request.request_id.clone();
    let (slot, tx) = net.register(&id, epoch)?;
    let (head, rx) = oneshot::channel();
    let state = state.clone();
    let worker = slot.clone();
    let end = Instant::now() + TOTAL;
    tokio::spawn(async move {
        let run = async {
            let (mut response, started, key) = connect(state, request, epoch).await?;
            worker
                .deadline
                .send_replace(Some(Instant::now() + UNPOLLED));
            head.send(started).map_err(|_| ApiError::Cancelled)?;
            stream(&mut response, key, tx).await?;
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
    state.agent.network.poll(&request_id).await
}
#[tauri::command]
pub(crate) fn ai_fetch_cancel(state: State<'_, AppState>, request_id: String) -> ApiResult<()> {
    state.agent.network.cancel(&request_id)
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
    if host == "localhost" || host.ends_with(".localhost") {
        return false;
    }
    !host.contains('.')
        || [".local", ".lan", ".home.arpa", ".internal"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
}

async fn destination(url: &Url) -> ApiResult<Pinned> {
    let port = url.port_or_known_default().ok_or(ApiError::InvalidInput)?;
    let addrs = if let Some(ip) = literal(url) {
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

fn prepare(state: &AppState, req: &Fetch, epoch: Epoch) -> ApiResult<(Provider, Option<Secret>)> {
    #[derive(Deserialize)]
    struct Model {
        model: String,
    }
    state.agent.network.verify(epoch, &req.request_id)?;
    if !state.store.ai_settings()?.enabled {
        return Err(ApiError::AiDisabled);
    }
    if req.body.len() > REQUEST {
        return Err(ApiError::RequestTooLarge);
    }
    let p = confirmed(state, &req.provider_id, &req.revision)?;
    // 结构体反序列化拒绝重名 model，额外要求外层对象，不能用位置数组。
    if req.endpoint != p.input.endpoint
        || !req.body.trim_start().starts_with('{')
        || !serde_json::from_str::<Model>(&req.body).is_ok_and(|m| m.model == p.input.model)
    {
        return Err(ApiError::EndpointDenied);
    }
    let lease = state
        .agent
        .work
        .reserve(format!("read:{}", req.request_id))?;
    let s = state.clone();
    let id = req.request_id.clone();
    let (p, secret) = vault_work::run(lease, move || {
        s.agent.network.verify(epoch, &id)?;
        confirmed(&s, &p.id, &p.revision)?;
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
) -> ApiResult<(reqwest::Response, Started, Option<Secret>)> {
    let s = state.clone();
    let (req, p, key) = blocking(move || {
        let (p, key) = prepare(&s, &req, epoch)?;
        Ok((req, p, key))
    })
    .await?;
    let url = Url::parse(&format!("{}/{}", p.input.base_url, p.input.endpoint.path()))
        .map_err(|_| ApiError::EndpointDenied)?;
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
    let verify = || {
        let s = state.clone();
        let request_id = req.request_id.clone();
        let id = p.id.clone();
        let revision = p.revision.clone();
        blocking(move || {
            let _lock = s.agent.lock()?;
            s.agent.network.verify(epoch, &request_id)?;
            confirmed(&s, &id, &revision)?;
            if !s.store.ai_settings()?.enabled {
                return Err(ApiError::AiDisabled);
            }
            Ok(())
        })
    };
    verify().await?;
    let lan = needs_lan(&url);
    #[cfg(target_os = "android")]
    if lan {
        blocking(credentials::android::request_lan).await?;
        verify().await?;
    }
    let budget = if lan || p.insecure || key.is_none() || literal(&url).is_some_and(local) {
        // 校验全部候选地址，再把不可变副本交给本次连接器，绝不回退 DNS 或系统代理。
        let until = Instant::now() + CONNECT;
        let pinned = resolve_before(until, destination(&url)).await?;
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
    let mut send = client
        .post(url)
        .header("content-type", "application/json")
        .body(req.body);
    if p.input.endpoint == Endpoint::Messages {
        send = send.header("anthropic-version", "2023-06-01");
    }
    if let Some(value) = &key {
        let (name, header) = authentication(p.input.endpoint, value)?;
        send = send.header(name, header);
    }
    verify().await?;
    state.agent.network.verify(epoch, &req.request_id)?;
    let response = timeout(FIRST, send.send())
        .await
        .map_err(|_| ApiError::Timeout)?
        .map_err(transport_error)?;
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
            if key.as_ref().is_some_and(|k| value.contains(k.as_str())) {
                return Err(ApiError::StreamError);
            }
            headers.insert(name.into(), value.into());
        }
    }
    let started = Started {
        status: response.status().as_u16(),
        headers,
        host: p.host,
    };
    Ok((response, started, key))
}

async fn stream(
    response: &mut reqwest::Response,
    key: Option<Secret>,
    tx: mpsc::Sender<Vec<u8>>,
) -> ApiResult<()> {
    let mut total = 0;
    let mut filter = EchoFilter::new(key.as_ref());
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
            let safe = filter.filter(chunk)?;
            for part in safe.chunks(CHUNK) {
                tx.send(part.to_vec())
                    .await
                    .map_err(|_| ApiError::Cancelled)?;
            }
        }
    }
    if filter.matched != 0 {
        tx.send(filter.key[..filter.matched].to_vec())
            .await
            .map_err(|_| ApiError::Cancelled)?;
    }
    tx.send(Vec::new()).await.map_err(|_| ApiError::Cancelled)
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
        for &b in bytes {
            while self.matched > 0 && self.key[self.matched] != b {
                self.matched = self.fallback[self.matched - 1];
            }
            self.matched += usize::from(self.key[self.matched] == b);
            if self.matched == self.key.len() {
                return Err(ApiError::StreamError);
            }
        }
        safe.truncate(safe.len() - self.matched);
        Ok(safe)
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
        let (slot, tx) = net.register(&id, net.epoch().unwrap()).unwrap();
        assert_eq!(tx.capacity(), 8);
        let _other = net.register(&new_id(), net.epoch().unwrap()).unwrap();
        assert!(matches!(
            net.register(&new_id(), net.epoch().unwrap()),
            Err(ApiError::Busy)
        ));
        assert!(matches!(
            net.register(&id, net.epoch().unwrap()),
            Err(ApiError::Busy)
        ));
        let start = Instant::now();
        let result = resolve_before(start + CONNECT, std::future::pending()).await;
        assert!(matches!(result, Err(ApiError::Timeout)));
        assert_eq!(start.elapsed(), Duration::from_secs(15));
        net.cancel_all();
        assert_eq!(slot.stopped().await, ApiError::Cancelled);
        assert!(net.register(&new_id(), net.epoch().unwrap()).is_ok());
    }
}
