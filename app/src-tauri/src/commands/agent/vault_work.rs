//! 系统接口可能等待解锁甚至不返回。给每次调用独立的截止时间和有界线程数。
//! 超时只停止等待，实际退出前仍持有该项的占用，避免迟到写入覆盖新值。
use super::*;
use std::{
    collections::HashMap,
    sync::mpsc,
    time::{Duration, Instant},
};

#[cfg(not(test))]
const LIMIT: Duration = Duration::from_secs(5);
#[cfg(test)]
const LIMIT: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Work {
    active: Mutex<HashMap<String, Option<Completion>>>,
    cache: Mutex<HashMap<String, Arc<KeyStatus>>>,
}

type Completion = Box<dyn FnOnce() + Send>;
pub(super) type Lease = Arc<Reservation>;
pub(super) struct Reservation(Arc<Work>, String);
impl Drop for Reservation {
    fn drop(&mut self) {
        let notify = self
            .0
            .active
            .lock()
            .ok()
            .and_then(|mut active| active.remove(&self.1).flatten());
        if let Some(notify) = notify {
            notify();
        }
    }
}

impl Work {
    pub(super) fn reserve(self: &Arc<Self>, name: String) -> ApiResult<Lease> {
        let mut active = self.active.lock().map_err(|_| ApiError::Internal)?;
        if active.len() >= 64 || active.contains_key(&name) {
            return Err(ApiError::Busy);
        }
        active.insert(name.clone(), None);
        Ok(Arc::new(Reservation(self.clone(), name)))
    }
    #[cfg(any(test, target_os = "macos"))]
    pub(super) fn on_completion(&self, id: &str, notify: Completion) {
        if let Ok(mut active) = self.active.lock()
            && let Some(slot) = active.get_mut(id)
        {
            *slot = Some(notify);
            return;
        }
        // 系统恰好在返回超时与登记回调之间完成。
        notify();
    }
    fn observed(&self, account: &str) -> Option<Arc<KeyStatus>> {
        self.cache.lock().ok().and_then(|m| m.get(account).cloned())
    }
    pub(super) fn cached(&self, account: &str) -> KeyStatus {
        self.observed(account)
            .map_or(KeyStatus::Unavailable, |v| *v)
    }
    fn publish(&self, account: String, observed: Option<Arc<KeyStatus>>, status: KeyStatus) {
        if let Ok(mut cache) = self.cache.lock() {
            // 查询开始后发生过写入或清除时，旧结果不能替换更新的状态。
            let current = match (observed.as_ref(), cache.get(&account)) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            };
            if current {
                cache.insert(account, Arc::new(status));
            }
        }
    }
    pub(super) fn remember(&self, account: String, status: KeyStatus) {
        if let Ok(mut cache) = self.cache.lock() {
            if cache.len() >= 100 && !cache.contains_key(&account) {
                cache.retain(|_, status| **status == KeyStatus::Pending)
            }
            cache.insert(account, Arc::new(status));
        }
    }
}

fn spawn<T: Send + 'static>(
    lease: Lease,
    work: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<mpsc::Receiver<ApiResult<T>>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("chimera-credential".into())
        .spawn(move || {
            let result = work();
            drop(lease);
            let _ = tx.send(result);
        })
        .map_err(|_| ApiError::CredentialUnavailable)?;
    Ok(rx)
}

pub(super) fn run<T: Send + 'static>(
    lease: Lease,
    work: impl FnOnce() -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    spawn(lease, work)?
        .recv_timeout(LIMIT)
        .map_err(|_| ApiError::CredentialUnavailable)?
}

// 先占用账号并发布 pending，旧查询不能覆盖它。只有实际执行的线程可以结束
// pending，调用方超时后不会再写缓存，也不会提交依赖此次操作的配置。
pub(super) fn mutate(
    lease: Lease,
    account: String,
    success: KeyStatus,
    mutation: impl FnOnce(&str) -> ApiResult<()> + Send + 'static,
) -> ApiResult<()> {
    let work = lease.0.clone();
    work.remember(account.clone(), KeyStatus::Pending);
    let name = account.clone();
    let owner = work.clone();
    let rx = spawn(lease, move || {
        let result = mutation(&name);
        owner.remember(
            name,
            if result.is_ok() {
                success
            } else {
                KeyStatus::Unavailable
            },
        );
        result
    })
    .inspect_err(|_| work.remember(account, KeyStatus::Unavailable))?;
    match rx.recv_timeout(LIMIT) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(ApiError::CredentialPending),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(ApiError::CredentialUnavailable),
    }
}

// 每次刷新共用同一等待预算。写配置和停用时直接用上次的状态，绝不触发系统查询。
pub(super) fn refresh(agent: &Agent, providers: &[Provider]) {
    let deadline = Instant::now() + LIMIT;
    let mut waiting = Vec::new();
    for p in providers {
        let Ok(account) = p.account() else { continue };
        let Ok(lease) = agent.work.reserve(format!("status:{}", p.id)) else {
            continue;
        };
        let vault = agent.vault.clone();
        let name = account.clone();
        let observed = agent.work.observed(&account);
        if observed.as_deref() == Some(&KeyStatus::Pending) {
            continue;
        }
        if let Ok(rx) = spawn(lease, move || vault.present(&name)) {
            waiting.push((observed, account, rx));
        }
    }
    for (observed, account, rx) in waiting {
        let status = match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(Ok(true)) => KeyStatus::Present,
            Ok(Ok(false)) => KeyStatus::Missing,
            _ => KeyStatus::Unavailable,
        };
        agent.work.publish(account, observed, status);
    }
}

pub(super) fn cleanup(state: &AppState) {
    let Ok(accounts) = state.store.pending_credentials() else {
        return;
    };
    for account in accounts {
        let Some(id) = account.get(..36) else {
            continue;
        };
        if uuid::Uuid::parse_str(id).is_err()
            || account.len() != 80
            || !account
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            continue;
        }
        let Ok(lease) = state.agent.work.reserve(id.into()) else {
            continue;
        };
        let vault = state.agent.vault.clone();
        let store = state.store.clone();
        // 不在启动、读取或删除的返回路径上等待系统服务。失败保留记录。
        let _ = spawn(lease, move || {
            vault.clear(&account)?;
            store.finish_credential_cleanup(&account)?;
            Ok(())
        });
    }
}
