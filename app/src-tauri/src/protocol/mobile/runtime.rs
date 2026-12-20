//! WP4.1r。视图线程串行驱动，平台方法只接受动作，绝不等待下一次回调。
//! 控制面只持有已授权的 Sessions。资源线程只有 Resources 的弱引用和绑定。
//! 不创建书、注册命令或改变主窗口内容策略。

use super::contract::*;
use super::{Binding, Platform, Reader, Resources};
use crate::protocol::{PageTarget, Session, Sessions, TauriContent, bridge, random_token};
use crate::{ApiError, ApiResult};
use serde::Serialize;
use std::sync::{Arc, Weak, mpsc};
use std::time::{Duration, Instant};

pub(crate) mod dispatch;
mod document;
mod events;
pub(crate) mod native;
#[cfg(test)]
mod tests;

use document::Document;
use events::{Queue, Window};

const SECOND: Duration = Duration::from_secs(1);
const UNAVAILABLE: ApiError = ApiError::ContentUnavailable;

/// 由平台在视图线程实施。发送成功指通道已接受，异步发送失败须回报 lost。
/// Prepare 仅测量，收到 Apply 才同步提交裁剪、触摸和读屏树。Hide 同步停用三者。
/// Rebind 返回成功才切换绑定。拒收时保留旧绑定，以便按原身份隐藏和移除。
/// Hide、Rebind 和 Destroy 均须废弃旧布局任务。Destroy 按实例幂等，必须检查原绑定，
/// 仅在确认移除后回报 destroyed。平台恢复后可通过 removal_ready 唤醒未完成的销毁。
pub(crate) trait Adapter {
    fn dispatch(&mut self, binding: Binding, id: &ReaderId, action: Action<'_>) -> ApiResult<()>;
    /// 来自原生加载器的当前主文档地址，不能取自正文上报。
    fn document_url(&self, binding: Binding) -> Option<&str>;
    /// 由窗口处理，即使当前没有视图也会调用。
    fn system(&mut self, generation: u64, result: System);
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// 仅供原生适配层使用。只有 Post 的载荷与 Init 的 prefix 可交给固定父页。
pub(crate) enum Action<'a> {
    Init {
        prefix: &'a str,
        resources: Weak<Resources>,
    },
    Hide,
    Rebind,
    Prepare {
        seq: u32,
        layout: Option<&'a Layout>,
    },
    Apply {
        seq: u32,
        layout: Option<&'a Layout>,
    },
    Post(Post<'a>),
    Destroy,
}

/// 信封的 r、bind、seq、doc 和适用的 load 由原生按固定父页协议添加。
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Post<'a> {
    Load {
        url: &'a str,
        theme: &'a Theme,
        background: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        reveal: Option<&'a Reveal>,
    },
    Theme {
        theme: &'a Theme,
        background: &'a str,
    },
    Content {
        message: &'a ToContent,
    },
    Confirm {},
    Unload {
        capture: bool,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reveal {
    request_id: Serial,
    locator: PageLocator,
    highlight: bool,
}

/// 原生已核对实例、来源、信封和长度。解析失败或失去原生确认时调用 lost。
pub(crate) enum Parent {
    State(ReaderState),
    Content(FromContent),
    Failed,
    Unloaded(End),
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum End {
    Captured,
    Timeout,
    None,
    Aborted,
}

/// DefaultBack 是唯一允许执行平台默认返回的动作。
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum System {
    DefaultBack,
    Handled,
    Disconnected,
    Saved(bool),
}

type Reply<T> = mpsc::SyncSender<ApiResult<T>>;

struct Placement {
    seq: Serial,
    layout: Option<Layout>,
    deadline: Instant,
}

struct Capture {
    reply: Reply<ReaderUnload>,
    load: Serial,
    until: Option<Instant>,
    deadline: Instant,
    position: Option<PageLocator>,
}

enum Phase {
    Attaching(Reply<ReaderId>, Instant),
    Active,
    Unloading(Capture),
    Destroying(Removal),
}

enum AfterDestroy {
    Rejected,
    Closed,
    Unmount(Reply<ReaderUnload>, ReaderUnload),
}

// 交付调用结果与释放原生实例是两个不同的完成点。超时可以拒绝前者，
// 只有从原生收到本实例的移除确认，才允许复用窗口的视图位置。
struct Removal {
    after: AfterDestroy,
    deadline: Instant,
    retry_at: Instant,
    armed: bool,
}

impl Removal {
    fn expire(&mut self, now: Instant) {
        if now >= self.deadline
            && let AfterDestroy::Unmount(reply, _) = &self.after
        {
            let _ = reply.try_send(Err(UNAVAILABLE));
            self.after = AfterDestroy::Closed;
        }
    }

    fn drive(&mut self, adapter: &mut impl Adapter, binding: Binding, id: &ReaderId) {
        let now = adapter.now();
        self.expire(now);
        if !self.armed || now < self.retry_at {
            return;
        }
        // 不补跑漏掉的定时器。拒收时最多每 100 ms 一次，已接收时留一秒等确认。
        // 到期后至多再尝试一次，之后等待适配器主动报告恢复或实际移除。
        let accepted = adapter.dispatch(binding, id, Action::Destroy).is_ok();
        self.armed = now < self.deadline;
        self.retry_at = now
            + if accepted || !self.armed {
                SECOND
            } else {
                Duration::from_millis(100)
            };
    }
}

struct Active {
    binding: Binding,
    id: ReaderId,
    session: Arc<Session>,
    phase: Phase,
    document: Document,
    placement: Option<Placement>,
    update_seq: u32,
    parent_seq: u32,
    queue: Queue,
}

impl Active {
    // 同一父页的旧回调只能消费紧邻的序号，不能越过缺口或推进新实例。
    fn consume_stale_seq(&mut self, seq: u32) {
        if seq == self.parent_seq + 1 && seq < i32::MAX as u32 {
            self.parent_seq = seq;
        }
    }

    fn send(&self, adapter: &mut impl Adapter, action: Action<'_>) -> ApiResult<()> {
        adapter
            .dispatch(self.binding, &self.id, action)
            .map_err(|_| UNAVAILABLE)
    }

    fn hide(&mut self, adapter: &mut impl Adapter) -> ApiResult<()> {
        self.placement = None;
        self.queue.invalidate_layout(false);
        self.send(adapter, Action::Hide)
    }
}

/// 一个主窗口一份，由视图线程独占。调度方须独立驱动 tick，不能依赖主窗口轮询。
pub(crate) struct Runtime<A> {
    sessions: Arc<Sessions>,
    reader: Reader,
    adapter: A,
    window: Window,
    active: Option<Active>,
}

impl<A: Adapter> Runtime<A> {
    /// 只能接入内容协议已关闭的主窗口。这里没有登记新会话的入口。
    pub(crate) fn start(
        sessions: Arc<Sessions>,
        platform: Platform,
        adapter: A,
    ) -> ApiResult<Self> {
        if !matches!(sessions.content, TauriContent::Disabled) || bridge(false).body.is_empty() {
            return Err(UNAVAILABLE);
        }
        let reader =
            Reader::with_host(platform, sessions.registry.clone()).map_err(|_| UNAVAILABLE)?;
        let window = Window::new(sessions.generation()?);
        Ok(Self {
            sessions,
            reader,
            adapter,
            window,
            active: None,
        })
    }

    /// 每次操作的 generation 来自可信主窗口入口，永远不从 request 取。
    fn check(&mut self, generation: u64) -> ApiResult<()> {
        self.tick();
        self.sessions.while_registered(generation, None, || Ok(()))
    }

    /// 成功仅代表开始握手。调用方异步等 attached 的单次结果。
    pub(crate) fn mount(
        &mut self,
        generation: u64,
        request: Mount,
    ) -> ApiResult<mpsc::Receiver<ApiResult<ReaderId>>> {
        self.check(generation)?;
        if self.active.is_some() || self.window.full() {
            return Err(ApiError::Busy);
        }
        let session = self.sessions.get(&request.session.0)?;
        let document = Document::reserve(request.page, &session, &self.sessions)?;
        let id = ReaderId {
            bind: Token(random_token()?),
            doc: Serial(1),
            load: Serial(1),
        };
        let binding = self.reader.reserve(generation, &session, false)?;
        let (reply, response) = mpsc::sync_channel(1);
        let active = Active {
            binding,
            session,
            id,
            document,
            placement: None,
            update_seq: 0,
            parent_seq: 0,
            phase: Phase::Attaching(reply, self.adapter.now() + Duration::from_secs(10)),
            queue: Queue::default(),
        };
        let result = active.send(
            &mut self.adapter,
            Action::Init {
                prefix: &active.session.base,
                resources: Arc::downgrade(&self.reader.resources),
            },
        );
        self.active = Some(active);
        if result.is_err() {
            self.destroy(None);
        }
        Ok(response)
    }

    /// 原生核对固定父页握手后调用。过期实例的回调没有副作用。
    pub(crate) fn attached(&mut self, binding: Binding, seq: u32, bridge: u32) {
        self.tick();
        let Some(v) = self.active.as_mut().filter(|v| v.binding == binding) else {
            return;
        };
        let Phase::Attaching(reply, _) = &v.phase else {
            return;
        };
        if seq != 1
            || bridge != 1
            || self
                .sessions
                .while_registered(binding.generation, Some(&v.session), || {
                    reply.try_send(Ok(v.id.clone())).map_err(|_| UNAVAILABLE)
                })
                .is_err()
        {
            self.destroy(None);
            return;
        }
        v.parent_seq = seq;
        v.phase = Phase::Active;
    }

    fn current(&mut self, generation: u64, current: &ReaderId) -> ApiResult<()> {
        self.check(generation)?;
        let v = self
            .active
            .as_ref()
            .filter(|v| v.id == *current && matches!(v.phase, Phase::Active))
            .ok_or(ApiError::SessionClosed)?;
        self.sessions
            .while_registered(generation, Some(&v.session), || Ok(()))
    }

    /// 接受的序号跨文档递增。返回预留身份，布局与文档确认另经 poll。
    pub(crate) fn update(&mut self, generation: u64, request: Update) -> ApiResult<ReaderId> {
        self.current(generation, &request.current)?;
        let v = self.active.as_mut().ok_or(ApiError::SessionClosed)?;
        if request.seq.0 <= v.update_seq {
            return Err(ApiError::InvalidInput);
        }
        let result = v.change(
            &mut self.adapter,
            &self.reader,
            &self.sessions,
            self.window.focused,
            request.seq,
            request.change,
        );
        if let Err(error) = result {
            if matches!(
                error,
                ApiError::ContentUnavailable | ApiError::SessionClosed | ApiError::Internal
            ) {
                self.destroy(None);
            }
            return Err(error);
        }
        v.update_seq = request.seq.0;
        let result = self
            .sessions
            .while_registered(generation, Some(&v.session), || Ok(v.id.clone()));
        if result.is_err() {
            self.destroy(None);
        }
        result
    }

    /// Prepare 的异步回调必须携带原绑定和布局序号。只在此处允许提交实际布局。
    pub(crate) fn layout_ready(&mut self, binding: Binding, seq: u32) {
        self.tick();
        let Some(v) = self
            .active
            .as_mut()
            .filter(|v| v.binding == binding && matches!(v.phase, Phase::Active))
        else {
            return;
        };
        if !v.placement.as_ref().is_some_and(|p| p.seq.0 == seq) {
            return;
        }
        if v.apply(&mut self.adapter, &self.reader).is_err() || !self.window.fits(&v.queue) {
            self.destroy(None);
        }
    }

    /// 原生观察到当前 iframe 自行导航起始时立即调用。只允许同目标重载。
    pub(crate) fn navigating(&mut self, binding: Binding, url: &str) {
        self.tick();
        let Some(v) = self
            .active
            .as_mut()
            .filter(|v| v.binding == binding && matches!(v.phase, Phase::Active))
        else {
            return;
        };
        if url != v.document.target.url
            || !v.document.loading
            || v.document.navigating
            || v.begin_reload(&mut self.adapter, &self.reader).is_err()
        {
            self.destroy(None);
        }
    }

    /// binding 必须来自接收端口，load 是父页原始可选字段，禁止补成当前值。
    pub(crate) fn parent(
        &mut self,
        binding: Binding,
        seq: u32,
        doc: u32,
        load: Option<u32>,
        event: Parent,
    ) {
        self.tick();
        let Some(v) = self.active.as_mut() else {
            return;
        };
        if binding.instance != v.binding.instance
            || seq <= v.parent_seq
            || matches!(v.phase, Phase::Destroying(_))
        {
            return;
        }
        if binding != v.binding {
            v.consume_stale_seq(seq);
            return;
        }
        if seq != v.parent_seq + 1 || seq >= i32::MAX as u32 {
            self.destroy(None);
            return;
        }
        v.parent_seq = seq;
        if doc != v.id.doc.0 {
            return;
        }
        match v.receive(&mut self.adapter, &self.reader, load, event) {
            Ok(None) if self.window.fits(&v.queue) => {}
            Ok(Some(done)) => self.destroy(Some(done)),
            _ => self.destroy(None),
        }
    }

    /// 先停止交付。仅在实际移除确认后交付成功结果，外层一秒内未确认则返回失败。
    pub(crate) fn unmount(
        &mut self,
        generation: u64,
        request: Unmount,
    ) -> ApiResult<mpsc::Receiver<ApiResult<ReaderUnload>>> {
        self.current(generation, &request.current)?;
        let v = self.active.as_mut().ok_or(ApiError::SessionClosed)?;
        let action = v.document.delivery.begin_unmount(&request)?;
        self.reader.unbind(v.binding);
        v.queue = Queue::default();
        let (reply, response) = mpsc::sync_channel(1);
        let now = self.adapter.now();
        v.phase = Phase::Unloading(Capture {
            reply,
            load: v.id.load,
            position: None,
            deadline: now + SECOND,
            until: (request.capture && v.document.ready && !v.document.navigating)
                .then_some(now + Duration::from_millis(200)),
        });
        if v.hide(&mut self.adapter).is_err() {
            self.destroy(None);
        } else {
            match action {
                UnmountAction::Destroy(result) => self.destroy(Some(result)),
                UnmountAction::SendUnload { capture } => {
                    if v.send(&mut self.adapter, Action::Post(Post::Unload { capture }))
                        .is_err()
                    {
                        self.destroy(None);
                    }
                }
            }
        }
        Ok(response)
    }

    /// 进程退出、解析失败或异步发送失败。旧实例、旧加载不能撤销新绑定。
    pub(crate) fn lost(&mut self, binding: Binding) {
        self.tick();
        if self.active.as_ref().is_some_and(|v| v.binding == binding) {
            self.destroy(None);
        }
    }

    // 进入销毁屏障前先在注册表中撤销，销毁未确认时保留唯一实例的位置。
    fn destroy(&mut self, result: Option<ReaderUnload>) {
        let Some(v) = &mut self.active else { return };
        if matches!(v.phase, Phase::Destroying(_)) {
            return;
        }
        self.reader.unbind(v.binding);
        v.queue = Queue::default();
        let _ = v.hide(&mut self.adapter);
        let now = self.adapter.now();
        let deadline = match &v.phase {
            Phase::Unloading(c) => c.deadline,
            _ => now + SECOND,
        };
        let removal = Removal {
            after: AfterDestroy::Rejected,
            deadline,
            retry_at: now,
            armed: true,
        };
        let previous = std::mem::replace(&mut v.phase, Phase::Destroying(removal));
        let Phase::Destroying(removal) = &mut v.phase else {
            return;
        };
        removal.after = match previous {
            Phase::Attaching(reply, _) => {
                let _ = reply.try_send(Err(UNAVAILABLE));
                AfterDestroy::Rejected
            }
            Phase::Active => AfterDestroy::Closed,
            Phase::Unloading(capture) => {
                AfterDestroy::Unmount(capture.reply, result.unwrap_or(ReaderUnload::Aborted {}))
            }
            Phase::Destroying(_) => return,
        };
        removal.drive(&mut self.adapter, v.binding, &v.id);
    }

    /// 平台恢复可接收销毁请求时调用。即使反复通知，也不能越过重试间隔或影响新实例。
    pub(crate) fn removal_ready(&mut self, binding: Binding) {
        if let Some(v) = &mut self.active
            && v.binding == binding
            && let Phase::Destroying(removal) = &mut v.phase
        {
            removal.armed = true;
            removal.drive(&mut self.adapter, binding, &v.id);
        }
    }

    /// 仅当监听、端口、视图已实际移除时调用。迟到的确认不能释放下一实例。
    pub(crate) fn destroyed(&mut self, binding: Binding) {
        if !self
            .active
            .as_ref()
            .is_some_and(|v| v.binding == binding && matches!(v.phase, Phase::Destroying(_)))
        {
            return;
        }
        let Some(v) = self.active.take() else {
            return;
        };
        // 先摘下原实例，避免在处理真实确认的同一轮 tick 重投 Destroy。
        self.tick();
        let Phase::Destroying(mut removal) = v.phase else {
            return;
        };
        removal.expire(self.adapter.now());
        match removal.after {
            AfterDestroy::Closed if self.window.generation == binding.generation => {
                self.window.removed(v.id);
            }
            AfterDestroy::Unmount(reply, result) => {
                let sent =
                    self.sessions
                        .while_registered(binding.generation, Some(&v.session), || {
                            let _ = reply.try_send(Ok(result));
                            Ok(())
                        });
                if sent.is_err() {
                    let _ = reply.try_send(Ok(ReaderUnload::Aborted {}));
                }
            }
            _ => {}
        }
    }

    /// 由原生定时器、会话关闭和窗口 clear 后的通知驱动。无视图时仍须驱动。
    pub(crate) fn tick(&mut self) {
        let now = self.adapter.now();
        // 逻辑会话或窗口先撤销也不能中断移除、超时通知和后续重试。
        if let Some(v) = &mut self.active
            && let Phase::Destroying(removal) = &mut v.phase
        {
            removal.drive(&mut self.adapter, v.binding, &v.id);
        }
        let Ok(generation) = self.sessions.generation() else {
            self.destroy(None);
            return;
        };
        if self.window.generation != generation {
            self.window = Window::new(generation);
        }
        self.window.expire(&mut self.adapter, now);
        let Some(v) = &self.active else { return };
        if matches!(v.phase, Phase::Destroying(_)) {
            return;
        }
        if self
            .sessions
            .while_registered(v.binding.generation, Some(&v.session), || Ok(()))
            .is_err()
        {
            self.destroy(None);
            return;
        }
        match &v.phase {
            Phase::Attaching(_, deadline) if now >= *deadline => self.destroy(None),
            Phase::Unloading(c) if now >= c.deadline => {
                self.destroy(Some(ReaderUnload::Timeout {}))
            }
            Phase::Active
                if v.placement.as_ref().is_some_and(|p| now >= p.deadline)
                    || v.document.expired(now) =>
            {
                self.destroy(None)
            }
            _ => {}
        }
    }

    /// 所有原生销毁确认完成后停止服务。交给后台线程 join，禁止在 UI 线程等待。
    pub(crate) fn shutdown(self) -> std::thread::JoinHandle<()> {
        if let Some(v) = self.active {
            self.reader.unbind(v.binding);
        }
        self.reader.shutdown()
    }
}
