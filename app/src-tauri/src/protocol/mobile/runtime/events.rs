//! 窗口请求不隶属于视图。只要该窗口仍存活，读书、销毁或没有视图都可收发。
use super::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};

const MAX_BATCH: usize = 32;
const BATCH_BYTES: usize = 256 * 1024;
const QUEUE_BYTES: usize = 1024 * 1024;
const MAX_QUEUE: usize = 128;

#[derive(Default)]
pub(super) struct Queue {
    events: VecDeque<(ReaderEvent, usize)>,
    bytes: usize,
}

fn merge(a: &ReaderEvent, b: &ReaderEvent) -> bool {
    use FromContent::{Position, Scroll, Selection};
    if let (
        ReaderEvent::Content {
            current,
            message: a,
            ..
        },
        ReaderEvent::Content {
            current: other,
            message: b,
            ..
        },
    ) = (a, b)
    {
        current == other
            && matches!(
                (a, b),
                (Position { .. }, Position { .. })
                    | (Scroll { .. }, Scroll { .. })
                    | (Selection { .. }, Selection { .. })
            )
    } else {
        false
    }
}

fn size(event: &ReaderEvent) -> ApiResult<usize> {
    serde_json::to_vec(event)
        .map(|bytes| bytes.len())
        .map_err(|_| UNAVAILABLE)
}

impl Queue {
    pub(super) fn push(&mut self, event: ReaderEvent) -> ApiResult<()> {
        let len = size(&event)?;
        if len + 2 > BATCH_BYTES {
            return Err(UNAVAILABLE);
        }
        if self
            .events
            .back()
            .is_some_and(|(last, _)| merge(last, &event))
            && let Some((_, previous)) = self.events.pop_back()
        {
            self.bytes -= previous;
        }
        if self.events.len() >= MAX_QUEUE || self.bytes + len > QUEUE_BYTES {
            return Err(UNAVAILABLE);
        }
        self.bytes += len;
        self.events.push_back((event, len));
        Ok(())
    }

    // 失焦等被动隐藏只使可见确认过期。新布局请求才取代上一份隐藏确认。
    pub(super) fn invalidate_layout(&mut self, superseded: bool) {
        self.events.retain(|(event, len)| {
            if matches!(event, ReaderEvent::Layout { visible, .. } if superseded || *visible) {
                self.bytes -= len;
                return false;
            }
            true
        });
    }

    fn take(
        &mut self,
        id: &ReaderId,
        can_show: bool,
        batch: &mut Vec<ReaderEvent>,
    ) -> ApiResult<()> {
        // 方括号计两字节，每两个相邻事件间计一个逗号。
        let mut used = 2 + batch.len().saturating_sub(1);
        for event in batch.iter() {
            used += size(event)?;
        }
        while let Some((head, _)) = self.events.front() {
            // 揭页和随后的父页事件按原序等最新主题。原生隐藏确认有独立的一秒期限，
            // 不参与父页序号，必须允许它先交付。主题在入队时确认，无需 UI 先消费。
            let index = if !can_show
                && matches!(
                    head,
                    ReaderEvent::State {
                        state: ReaderState::Shown { .. } | ReaderState::Degraded { .. },
                        ..
                    }
                ) {
                let Some(i) = self
                    .events
                    .iter()
                    .position(|(e, _)| matches!(e, ReaderEvent::Layout { visible: false, .. }))
                else {
                    break;
                };
                i
            } else {
                0
            };
            let (event, len) = &self.events[index];
            let current = match event {
                ReaderEvent::Layout { current, .. }
                | ReaderEvent::Content { current, .. }
                | ReaderEvent::State { current, .. } => current,
                _ => return Err(UNAVAILABLE),
            };
            if current != id {
                return Err(UNAVAILABLE);
            }
            used += len + usize::from(!batch.is_empty());
            if used > BATCH_BYTES || batch.len() == MAX_BATCH {
                break;
            }
            let (event, len) = self.events.remove(index).ok_or(UNAVAILABLE)?;
            self.bytes -= len;
            batch.push(event);
        }
        Ok(())
    }
}

struct Pending {
    id: Token,
    deadline: Instant,
}

impl Pending {
    fn new(now: Instant, limit: Duration) -> ApiResult<Self> {
        Ok(Self {
            id: Token(random_token()?),
            deadline: now + limit.min(SECOND),
        })
    }
}

pub(super) struct Window {
    pub(super) generation: u64,
    pub(super) focused: bool,
    closed: VecDeque<(ReaderId, usize)>,
    listening: bool,
    back: Option<Pending>,
    save: Option<Pending>,
    trim: Arc<AtomicU8>,
}

const IDLE: u8 = 0;
const TRIMMING: u8 = 1;
const REQUESTED: u8 = 2;

impl Window {
    pub(super) fn new(generation: u64) -> Self {
        Self {
            generation,
            focused: true,
            listening: false,
            back: None,
            save: None,
            closed: VecDeque::new(),
            trim: Arc::new(AtomicU8::new(IDLE)),
        }
    }

    #[cfg(test)]
    pub(super) fn trimming(&self) -> bool {
        self.trim.load(Ordering::Acquire) != IDLE
    }

    fn request_trim(&self, sessions: &Arc<Sessions>) {
        // 每代最多一个工作任务。清理期间的新通知只要求再取一次会话快照。
        if self.trim.swap(REQUESTED, Ordering::AcqRel) != IDLE {
            return;
        }
        let state = self.trim.clone();
        let sessions = sessions.clone();
        tauri::async_runtime::spawn_blocking(move || {
            loop {
                state.store(TRIMMING, Ordering::Release);
                sessions.trim_memory();
                // 新通知与退出竞争时，要么本任务继续，要么通知方从 IDLE 启动下一轮。
                if state
                    .compare_exchange(TRIMMING, IDLE, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    break;
                }
            }
        });
    }

    #[cfg(all(chimera_mobile_reader, target_os = "android"))]
    pub(super) fn listening(&self) -> bool {
        self.listening
    }

    pub(super) fn full(&self) -> bool {
        self.closed.len() >= MAX_QUEUE
    }

    // 旧视图在确认移除时只留下 closed。新视图与这些待投递通知共用阅读队列预算。
    pub(super) fn removed(&mut self, id: ReaderId) {
        let len = size(&ReaderEvent::Closed {
            current: id.clone(),
        })
        .unwrap_or(BATCH_BYTES);
        self.closed.push_back((id, len));
    }

    pub(super) fn fits(&self, queue: &Queue) -> bool {
        self.closed.len() + queue.events.len() <= MAX_QUEUE
            && queue.bytes + self.closed.iter().map(|(_, bytes)| bytes).sum::<usize>()
                <= QUEUE_BYTES
    }

    pub(super) fn expire(&mut self, adapter: &mut impl Adapter, now: Instant) {
        if self.back.as_ref().is_some_and(|p| now >= p.deadline) {
            self.back = None;
            self.listening = false;
            adapter.system(self.generation, System::Disconnected);
        }
        if self.save.as_ref().is_some_and(|p| now >= p.deadline) {
            self.save = None;
            adapter.system(self.generation, System::Saved(false));
        }
    }

    fn poll(&mut self, reply: Option<WindowReply>, adapter: &mut impl Adapter) -> Vec<ReaderEvent> {
        match reply {
            Some(WindowReply::Back { id, handled })
                if self.back.as_ref().is_some_and(|p| p.id == id) =>
            {
                self.back = None;
                adapter.system(
                    self.generation,
                    if handled {
                        System::Handled
                    } else {
                        System::DefaultBack
                    },
                );
            }
            Some(WindowReply::Save { id, saved })
                if self.save.as_ref().is_some_and(|p| p.id == id) =>
            {
                self.save = None;
                adapter.system(self.generation, System::Saved(saved));
            }
            _ => {}
        }
        let mut batch = Vec::new();
        if let Some(p) = &self.back {
            batch.push(ReaderEvent::Back { id: p.id.clone() });
        }
        if let Some(p) = &self.save {
            batch.push(ReaderEvent::Save { id: p.id.clone() });
        }
        for (current, _) in self.closed.iter().take(MAX_BATCH - batch.len()) {
            batch.push(ReaderEvent::Closed {
                current: current.clone(),
            });
        }
        batch
    }
}

impl<A: Adapter> Runtime<A> {
    /// 视图线程只收缩空闲缓冲，后台清理会话缓存。保留在途事件、资源票据和系统回执。
    pub(crate) fn trim_memory(&mut self, generation: u64) -> ApiResult<()> {
        if generation != self.window.generation || generation != self.sessions.generation()? {
            return Err(ApiError::SessionClosed);
        }
        self.window.closed.shrink_to_fit();
        if let Some(view) = &mut self.active {
            view.queue.events.shrink_to_fit();
            view.document.trim_memory(&view.phase);
        }
        self.window.request_trim(&self.sessions);
        Ok(())
    }

    /// 只接收已提交的手势。未建立监听或失联时由系统接管。
    pub(crate) fn back(&mut self, generation: u64, limit: Duration) -> ApiResult<()> {
        self.check(generation)?;
        if !self.window.listening {
            self.adapter.system(generation, System::DefaultBack);
        } else if self.window.back.is_none() {
            self.window.back = Some(Pending::new(self.adapter.now(), limit)?);
        }
        Ok(())
    }

    /// 同类请求只保留最新快照。旧回执不能结算新一轮保存。
    pub(crate) fn save(&mut self, generation: u64, limit: Duration) -> ApiResult<()> {
        self.check(generation)?;
        self.window.save = Some(Pending::new(self.adapter.now(), limit)?);
        Ok(())
    }

    /// 失焦立即停用，恢复后等待新布局。保存和失焦也可独立发生。
    pub(crate) fn focus(&mut self, generation: u64, focused: bool) -> ApiResult<()> {
        self.check(generation)?;
        self.window.focused = focused;
        if !focused
            && let Some(v) = &mut self.active
            && matches!(v.phase, Phase::Active)
            && v.hide(&mut self.adapter).is_err()
        {
            self.destroy(None);
            return Err(UNAVAILABLE);
        }
        Ok(())
    }

    /// 先结算回执再取批。deliver 只向当前窗口非阻塞交接一次，失败则放弃该视图，
    /// 未结系统请求仍由下一批重发。不能在此闭包内调用平台 API 或重入宿主。
    pub(crate) fn poll(
        &mut self,
        generation: u64,
        request: Poll,
        deliver: impl FnOnce(Vec<ReaderEvent>) -> ApiResult<()>,
    ) -> ApiResult<()> {
        self.check(generation)?;
        let mut batch = self.window.poll(request.reply, &mut self.adapter);
        let removed = batch
            .iter()
            .filter(|e| matches!(e, ReaderEvent::Closed { .. }))
            .count();
        let mut source = None;
        if let Some(v) = &mut self.active
            && matches!(v.phase, Phase::Active)
            && v.binding.generation == generation
        {
            let n = batch.len();
            if v.queue
                .take(&v.id, v.document.can_show(), &mut batch)
                .is_err()
            {
                self.destroy(None);
                return Err(UNAVAILABLE);
            }
            if batch.len() > n {
                source = Some(v.session.clone());
            }
        }
        let result = self
            .sessions
            .while_registered(generation, source.as_deref(), || deliver(batch));
        if result.is_ok() {
            self.window.listening = true;
            self.window.closed.drain(..removed);
        } else if source.is_some() {
            self.destroy(None);
        }
        result
    }
}
