//! 只传可移动的命令和一次性回执。平台持有的 Runtime 和 Port 始终留在原视图线程。
//! 原生定时器继续独立驱动 tick，不能依赖主窗口轮询或这里的撤销通知。
use super::super::sessions::Lease;
use super::native::{Native, Port};
use super::*;
use crate::protocol::OpenPermit;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// 每个就绪窗口最多保留的命令数，含排队、待回执和未完成的取消。
pub(crate) const CAPACITY: usize = 8;
const HANDOFF: Duration = Duration::from_secs(2);
type PostTask = dyn Fn(Task) -> ApiResult<()> + Send + Sync;

/// 可选的 Tauri managed state。只随已预检的原生主窗口安装，不持有原生对象。
#[derive(Clone)]
pub(crate) struct Dispatch(Arc<WindowDispatch>);

struct WindowDispatch {
    sessions: Arc<Sessions>,
    installed: Mutex<Installed>,
}

#[derive(Default)]
struct Installed {
    active: Option<(Lease, Arc<Route>)>,
    clearing: bool,
}

// 每次预检独立计数。旧回执、超时和取消不会释放另一代的轮询名额。
struct Route {
    owner: Weak<WindowDispatch>,
    sessions: Arc<Sessions>,
    permit: OpenPermit,
    post: Box<PostTask>,
    pending: AtomicUsize,
    polling: AtomicBool,
    ticking: AtomicBool,
}

impl Route {
    fn check(&self, session: Option<&Session>) -> ApiResult<()> {
        if self.sessions.generation()? != self.permit.generation {
            return Err(ApiError::SessionClosed);
        }
        self.sessions.check_permit(&self.permit, session)
    }

    fn send(self: &Arc<Self>, work: Work) -> ApiResult<()> {
        (self.post)(Task {
            route: self.clone(),
            work,
        })
    }

    fn tick(self: &Arc<Self>) {
        // 后台已撤销。即使投递失败，原生时钟也会继续驱动销毁。
        if !self.ticking.swap(true, Ordering::AcqRel) {
            let _ = self.send(Work::Tick(Tick(self.clone())));
        }
    }
}

impl Dispatch {
    /// 使用 AppState 的原始会话注册表。只有明确的移动窗口可装配。
    pub(crate) fn new(sessions: Arc<Sessions>) -> ApiResult<Self> {
        if sessions.platform.is_none() || !matches!(sessions.content, TauriContent::Disabled) {
            return Err(UNAVAILABLE);
        }
        Ok(Self(Arc::new(WindowDispatch {
            sessions,
            installed: Mutex::default(),
        })))
    }

    /// 在平台预检成功后于视图线程调用。generation 必须在开始预检时捕获。
    /// post 只入队，不能同步借用 host。平台用原 owner 的 with_host / on_ui 执行 Task。
    pub(crate) fn ready<P: Port>(
        &self,
        host: &mut Runtime<Native<P>>,
        generation: u64,
        post: impl Fn(Task) -> ApiResult<()> + Send + Sync + 'static,
    ) -> ApiResult<()> {
        let sessions = &self.0.sessions;
        if !Arc::ptr_eq(sessions, &host.sessions) {
            return Err(UNAVAILABLE);
        }
        let mut slot = self.0.installed.try_lock().map_err(|_| ApiError::Busy)?;
        if slot.clearing || slot.active.is_some() || host.active.is_some() {
            return Err(ApiError::Busy);
        }
        let lease = host.reader.adapter_ready(sessions, generation)?;
        let route = Arc::new(Route {
            owner: Arc::downgrade(&self.0),
            sessions: sessions.clone(),
            permit: sessions.open_permit()?,
            post: Box::new(post),
            pending: AtomicUsize::new(0),
            polling: AtomicBool::new(false),
            ticking: AtomicBool::new(false),
        });
        slot.active = Some((lease, route));
        Ok(())
    }

    /// 平台失联或停服时先撤销原租约。只有原 Runtime 能撤销其预检结果。
    pub(crate) fn disconnect<P: Port>(
        &self,
        host: &mut Runtime<Native<P>>,
        generation: u64,
    ) -> ApiResult<()> {
        if !Arc::ptr_eq(&self.0.sessions, &host.sessions) {
            return Err(UNAVAILABLE);
        }
        let mut slot = self.0.installed.try_lock().map_err(|_| ApiError::Busy)?;
        if slot
            .active
            .as_ref()
            .is_some_and(|(_, route)| route.permit.generation != generation)
        {
            return Err(ApiError::SessionClosed);
        }
        slot.active.take();
        drop(slot);
        host.tick();
        // 即使 host.view 已摘下，仍须等原生 destroyed 才可 shutdown。
        if host.active.is_some() {
            return Err(ApiError::Busy);
        }
        Ok(())
    }

    /// 平台持有 Option 时可直接交接退出。Busy 时必须保留原实例接收 destroyed。
    /// 成功后只在后台等待回执，确认资源线程已退出后平台才能重建。
    pub(crate) fn shutdown<P: Port>(
        &self,
        slot: &mut Option<Runtime<Native<P>>>,
        generation: u64,
    ) -> ApiResult<mpsc::Receiver<ApiResult<()>>> {
        self.disconnect(slot.as_mut().ok_or(UNAVAILABLE)?, generation)?;
        let worker = slot.take().ok_or(UNAVAILABLE)?.shutdown();
        let (done, result) = mpsc::sync_channel(1);
        tauri::async_runtime::spawn_blocking(move || {
            let _ = done.try_send(worker.join().map_err(|_| UNAVAILABLE));
        });
        Ok(result)
    }

    /// close 必须在后台完成实际撤销才可回复。唤醒的是提交时的平台，不重新寻址。
    pub(crate) async fn close(
        &self,
        work: impl FnOnce() -> ApiResult<()> + Send + 'static,
    ) -> ApiResult<()> {
        let route = self.route().ok();
        tauri::async_runtime::spawn_blocking(move || {
            let result = work();
            if let Some(route) = route {
                route.tick();
            }
            result
        })
        .await
        .map_err(|_| ApiError::Internal)?
    }

    /// 同步摘租约，慢事务和清空在后台结束。清空期间没有新许可，连续重载合并。
    pub(crate) fn clear(&self, work: impl FnOnce() + Send + 'static) {
        let mut slot = self.0.installed.lock().unwrap_or_else(|p| p.into_inner());
        if slot.clearing {
            return;
        }
        slot.clearing = true;
        let active = slot.active.take();
        drop(slot);
        let route = active.map(|(lease, route)| {
            lease.invalidate();
            route.tick();
            route
        });
        let owner = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            work();
            if let Ok(mut slot) = owner.0.installed.lock() {
                slot.clearing = false;
            }
            if let Some(route) = route {
                route.tick();
            }
        });
    }

    /// 在上次主窗口的后台清空结束后才能固定下一次预检的代次。
    #[cfg(any(chimera_mobile_reader, test))]
    pub(crate) fn preflight_generation(&self) -> ApiResult<u64> {
        let slot = self.0.installed.try_lock().map_err(|_| ApiError::Busy)?;
        if slot.clearing || slot.active.is_some() {
            return Err(ApiError::Busy);
        }
        self.0.sessions.generation()
    }

    pub(crate) fn owns(&self, sessions: &Arc<Sessions>) -> bool {
        Arc::ptr_eq(&self.0.sessions, sessions)
    }

    fn route(&self) -> ApiResult<Arc<Route>> {
        self.0
            .installed
            .try_lock()
            .map_err(|_| ApiError::Busy)?
            .active
            .as_ref()
            .map(|(_, route)| route.clone())
            .ok_or(UNAVAILABLE)
    }

    /// 在已授权的同步入口占位，先固定许可再解析参数，不能在工作线程补取新代次。
    pub(crate) fn submit(&self, parse: impl FnOnce() -> ApiResult<Request>) -> ApiResult<Pending> {
        let route = self.route()?;
        route.check(None)?;
        let request = parse()?;
        let poll = matches!(request, Request::Poll(_));
        if route
            .pending
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < CAPACITY).then_some(n + 1)
            })
            .is_err()
        {
            return Err(ApiError::Busy);
        }
        if poll && route.polling.swap(true, Ordering::AcqRel) {
            route.pending.fetch_sub(1, Ordering::AcqRel);
            return Err(ApiError::Busy);
        }
        let flight = Arc::new(Flight {
            route: route.clone(),
            poll,
            cancelled: AtomicBool::new(false),
            affected: OnceLock::new(),
            deadline: Instant::now() + HANDOFF,
        });
        let (tx, rx) = mpsc::sync_channel(1);
        route.send(Work::Call(flight.clone(), request, tx))?;
        Ok(Pending {
            flight,
            rx,
            delivered: false,
        })
    }
}

/// 主窗口只提交既有类型。这里没有调用者可指定的窗口、平台或代次。
pub(crate) enum Request {
    Mount(Box<Mount>),
    Update(Box<Update>),
    Poll(Poll),
    Unmount(Unmount),
}

enum Response {
    Mount(mpsc::Receiver<ApiResult<ReaderId>>),
    Update(ReaderId),
    Poll(Vec<ReaderEvent>),
    Unmount(mpsc::Receiver<ApiResult<ReaderUnload>>, Arc<Session>),
}

struct Flight {
    route: Arc<Route>,
    poll: bool,
    cancelled: AtomicBool,
    affected: OnceLock<(Binding, Arc<Session>)>,
    deadline: Instant,
}

impl Drop for Flight {
    fn drop(&mut self) {
        if self.poll {
            self.route.polling.store(false, Ordering::Release);
        }
        self.route.pending.fetch_sub(1, Ordering::AcqRel);
    }
}

// 大量 close 和连续重载只保留一次待处理的 tick，平台拒收时也要释放名额。
struct Tick(Arc<Route>);

impl Drop for Tick {
    fn drop(&mut self) {
        self.0.ticking.store(false, Ordering::Release);
    }
}

// 丢失阅读回执时先按原绑定交给 Runtime::lost。若连这次通知也被平台丢弃，
// 只有仍占用该绑定的原租约才失效。正常取消不影响窗口控制和其他会话。
struct Lost {
    flight: Arc<Flight>,
    binding: Option<Binding>,
}

impl Drop for Lost {
    fn drop(&mut self) {
        let Some(binding) = self.binding else { return };
        let route = &self.flight.route;
        let Some(owner) = route.owner.upgrade() else {
            return;
        };
        let mut slot = owner.installed.lock().unwrap_or_else(|p| p.into_inner());
        if slot
            .active
            .as_ref()
            .is_some_and(|(_, r)| Arc::ptr_eq(r, route))
            && owner
                .sessions
                .registry
                .read()
                .is_ok_and(|h| h.current(binding).is_some())
        {
            slot.active.take();
        }
    }
}

enum Work {
    Call(Arc<Flight>, Request, mpsc::SyncSender<ApiResult<Response>>),
    Lost(Lost),
    Tick(Tick),
}

/// 平台只在原视图线程、原实例的借用闭包里消费一次。拒收或丢弃即断开回执。
pub(crate) struct Task {
    route: Arc<Route>,
    work: Work,
}

impl Task {
    pub(crate) fn run<P: Port>(self, host: &mut Runtime<Native<P>>) {
        if !Arc::ptr_eq(&self.route.sessions, &host.sessions) {
            return;
        }
        let (flight, request, tx) = match self.work {
            Work::Tick(tick) => {
                drop(tick);
                return host.tick();
            }
            Work::Lost(mut lost) => {
                if let Some(binding) = lost.binding.take() {
                    host.lost(binding);
                }
                return;
            }
            Work::Call(flight, request, tx) => (flight, request, tx),
        };
        let generation = self.route.permit.generation;
        let result = (|| {
            if flight.cancelled.load(Ordering::Acquire) || Instant::now() >= flight.deadline {
                return Err(UNAVAILABLE);
            }
            self.route.check(None)?;
            let response = match request {
                Request::Mount(request) => Response::Mount(host.mount(generation, *request)?),
                Request::Update(request) => Response::Update(host.update(generation, *request)?),
                Request::Unmount(request) => {
                    let rx = host.unmount(generation, request)?;
                    Response::Unmount(rx, host.active.as_ref().ok_or(UNAVAILABLE)?.session.clone())
                }
                Request::Poll(request) => {
                    // 在 Runtime 的注册表读锁内只做一次 try_send。失去接收端时由
                    // Runtime 关闭被取走阅读消息的视图，返回/保存仍由窗口保留。
                    let source = host.active.as_ref().map(|v| (v.binding, v.session.clone()));
                    host.poll(generation, request, |batch| {
                        if batch.iter().any(|event| {
                            matches!(
                                event,
                                ReaderEvent::Content { .. }
                                    | ReaderEvent::Layout { .. }
                                    | ReaderEvent::State { .. }
                            )
                        }) && let Some(source) = source
                        {
                            let _ = flight.affected.set(source);
                        }
                        if flight.cancelled.load(Ordering::Acquire) {
                            return Err(UNAVAILABLE);
                        }
                        tx.try_send(Ok(Response::Poll(batch)))
                            .map_err(|_| UNAVAILABLE)
                    })?;
                    return Ok(None);
                }
            };
            if !matches!(response, Response::Unmount(..))
                && let Some(v) = &host.active
            {
                let _ = flight.affected.set((v.binding, v.session.clone()));
            }
            Ok(Some(response))
        })();
        if let Some(answer) = result.transpose()
            && (flight.cancelled.load(Ordering::Acquire) || tx.try_send(answer).is_err())
            && let Some((binding, _)) = flight.affected.get()
        {
            host.lost(*binding);
        }
    }
}

/// IPC 后台等待端。排队任务和等待者共占一个名额；任一方仍持有时都不能突破上限。
pub(crate) struct Pending {
    flight: Arc<Flight>,
    rx: mpsc::Receiver<ApiResult<Response>>,
    delivered: bool,
}

impl Pending {
    fn receive<T>(&self, rx: &mpsc::Receiver<ApiResult<T>>, deadline: Instant) -> ApiResult<T> {
        loop {
            self.flight.route.check(None)?;
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(UNAVAILABLE);
            }
            match rx.recv_timeout(left.min(Duration::from_millis(50))) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(UNAVAILABLE),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    /// 仅可在后台调用。先序列化，再复核原主窗口许可及实际涉及的会话，最后交给 resolver。
    pub(crate) fn finish(mut self, deliver: impl FnOnce(ApiResult<String>)) {
        let result = (|| {
            let encoded = match self.receive(&self.rx, self.flight.deadline)? {
                Response::Mount(rx) => {
                    serde_json::to_string(&self.receive(&rx, Instant::now() + 12 * SECOND)?)
                }
                Response::Unmount(rx, source) => {
                    let mut result = self.receive(&rx, Instant::now() + 2 * SECOND)?;
                    if self.flight.route.check(Some(&source)).is_err() {
                        result = ReaderUnload::Aborted {};
                    }
                    serde_json::to_string(&result)
                }
                Response::Update(id) => serde_json::to_string(&id),
                Response::Poll(batch) => serde_json::to_string(&batch),
            }
            .map_err(|_| ApiError::Internal)?;
            let source = self
                .flight
                .affected
                .get()
                .map(|(_, source)| source.as_ref());
            self.flight.route.check(source)?;
            Ok(encoded)
        })();
        let success = result.is_ok();
        deliver(result);
        self.delivered = success;
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if self.delivered {
            return;
        }
        self.flight.cancelled.store(true, Ordering::Release);
        if let Some((binding, _)) = self.flight.affected.get()
            && self.flight.route.check(None).is_ok()
        {
            let _ = self.flight.route.send(Work::Lost(Lost {
                flight: self.flight.clone(),
                binding: Some(*binding),
            }));
        }
    }
}

#[cfg(test)]
pub(crate) fn test_window(platform: Platform) -> Arc<Sessions> {
    Arc::new(match platform {
        Platform::Ios => Sessions::for_platform("ios", false),
        Platform::Android => Sessions::for_platform("android", true),
    })
}
