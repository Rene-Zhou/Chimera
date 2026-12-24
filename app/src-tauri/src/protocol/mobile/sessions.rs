//! 原生阅读会话只由通过平台预检的适配器签发。运行时、资源线程或 feature
//! 单独存在都不能表示就绪。这里没有产品启动入口。

use super::*;
use std::sync::Weak;
use std::sync::atomic::AtomicBool;

#[cfg(test)]
mod tests;

/// 每次就绪分配新身份。开书请求仅记住这次身份，不延长适配器或工作线程寿命。
pub(in crate::protocol) struct Grant {
    platform: Platform,
    reader: Weak<Resources>,
    window: Weak<Sessions>,
}

pub(in crate::protocol) struct Backend {
    grant: Arc<Grant>,
    retiring: bool,
    retired: mpsc::SyncSender<()>,
}

impl Backend {
    pub(in crate::protocol) fn active(&self) -> bool {
        !self.retiring && self.grant.reader.strong_count() != 0
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        let _ = self.retired.try_send(());
    }
}

/// 由原生适配器唯一持有。失去预检条件时立即失效；只允许后台等待清理。
#[must_use]
pub(super) struct Lease {
    window: Arc<Sessions>,
    grant: Arc<Grant>,
    /// 后台可等待旧会话撤销完成，视图线程只可 try_recv。
    pub(super) retired: mpsc::Receiver<()>,
}

impl Lease {
    pub(super) fn invalidate(&self) {
        retire(&self.window.registry, |current| {
            Arc::ptr_eq(current, &self.grant)
        });
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.invalidate();
    }
}

// Reader 被丢弃、显式停服或工作线程意外退出时，不能靠平台暂持的 Resources
// 继续签发。只撤销本实例，旧线程退出不得影响重建的 Reader。
#[derive(Clone)]
pub(super) struct Connection {
    reader: Weak<Resources>,
    stopped: Arc<AtomicBool>,
}

impl Connection {
    pub(super) fn new(reader: &Arc<Resources>) -> Self {
        Self {
            reader: Arc::downgrade(reader),
            stopped: Arc::default(),
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // 工作线程退出钩子执行时 JoinHandle 可能尚未显示完成。
        self.stopped.store(true, Ordering::Release);
        if let Some(reader) = self.reader.upgrade() {
            retire(&reader.host, |grant| self.reader.ptr_eq(&grant.reader));
        }
    }
}

impl Reader {
    /// 只在本平台的隔离、离线规则和固定父页信道均经原生预检后调用。
    /// generation 必须来自预检开始时的窗口，不能在完成回调里重新读取。
    pub(super) fn adapter_ready(
        &self,
        window: &Arc<Sessions>,
        generation: u64,
    ) -> ApiResult<Lease> {
        if !matches!(window.content, TauriContent::Disabled)
            || window.platform != Some(self.platform)
            || !Arc::ptr_eq(&window.registry, &self.host)
            || bridge(false).body.is_empty()
        {
            return Err(ApiError::ContentUnavailable);
        }
        let mut host = self.host.write().map_err(|_| ApiError::Internal)?;
        host.sessions.check(generation, None)?;
        if !host.reader.ptr_eq(&self.connection.reader)
            || self.connection.stopped.load(Ordering::Acquire)
        {
            return Err(ApiError::ContentUnavailable);
        }
        if host.sessions.backend.is_some()
            || host.view.is_some()
            || !host.sessions.records.is_empty()
        {
            return Err(ApiError::Busy);
        }
        let grant = Arc::new(Grant {
            platform: self.platform,
            reader: self.connection.reader.clone(),
            window: Arc::downgrade(window),
        });
        let (done, retired) = mpsc::sync_channel(1);
        host.sessions.backend = Some(Backend {
            grant: grant.clone(),
            retiring: false,
            retired: done,
        });
        Ok(Lease {
            window: window.clone(),
            grant,
            retired,
        })
    }
}

// 视图线程只在与领取互斥的短写锁中阻止新操作、摘下绑定。回收资源、等待
// 已开始的登记与首次写入、删除会话均在后台；窗口 clear 可能已经完成了撤销。
fn retire(registry: &RwLock<Host>, matches: impl FnOnce(&Arc<Grant>) -> bool) {
    let (window, grant, view) = {
        let Ok(mut host) = registry.write() else {
            return;
        };
        let Some(backend) = &mut host.sessions.backend else {
            return;
        };
        if backend.retiring || !matches(&backend.grant) {
            return;
        }
        backend.retiring = true;
        let Some(window) = backend.grant.window.upgrade() else {
            return;
        };
        let grant = backend.grant.clone();
        // 撤销与正文交付使用相同的锁序。不能等后台收尾才停止已在读取的响应。
        window
            .network
            .cancel_books(host.sessions.records.values().map(|s| &s.book.id));
        (window, grant, host.view.take())
    };
    tauri::async_runtime::spawn_blocking(move || {
        drop(view);
        let Ok(_revoke) = window.revocation() else {
            return;
        };
        let Ok(mut host) = window.registry.write() else {
            return;
        };
        if let Some(backend) = host
            .sessions
            .backend
            .take_if(|b| Arc::ptr_eq(&b.grant, &grant))
        {
            let records = std::mem::take(&mut host.sessions.records);
            drop(host);
            drop(records);
            drop(backend);
        }
    });
}

impl Registry {
    pub(in crate::protocol) fn native_grant(&self) -> ApiResult<&Arc<Grant>> {
        self.backend
            .as_ref()
            .filter(|b| b.active())
            .map(|b| &b.grant)
            .ok_or(ApiError::ContentUnavailable)
    }
}

impl Sessions {
    pub(in crate::protocol) fn open_native(
        &self,
        book: Arc<Book>,
        generation: u64,
        source: Option<&Session>,
        grant: &Arc<Grant>,
    ) -> ApiResult<Arc<Session>> {
        let platform = grant.platform;
        let session = Session::new(book, platform == Platform::Android, |_| {
            platform.ancestors()
        })?;
        let mut host = self.registry.write().map_err(|_| ApiError::Internal)?;
        host.sessions.check(generation, None)?;
        if !Arc::ptr_eq(host.sessions.native_grant()?, grant) {
            return Err(ApiError::ContentUnavailable);
        }
        host.sessions.register(generation, source, &session)?;
        Ok(session)
    }
}
