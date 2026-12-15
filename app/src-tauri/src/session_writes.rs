//! 退出时只等已交给宿主的会话写入。macOS 系统退出可以直接进入 Exit，
//! 此时不能再等待 WebView、事件循环或 IPC 回执。
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::{ApiError, ApiResult};
use serde_json::Value;

/// 仅在宿主注入的调用封装和宿主工作线程之间传递，不参与授权或落盘。
pub(crate) const ORDER_HEADER: &str = "x-chimera-tab-order";

#[derive(Default)]
pub(crate) struct SessionWrites {
    count: Mutex<usize>,
    idle: Condvar,
    // 只由存储工作线程持有。退出等待不能依赖这把可能被 SQLite 阻塞的锁。
    committed: Mutex<(u64, u64)>,
}

pub(crate) struct Write(Arc<SessionWrites>);

impl Write {
    /// 同一文档按发送顺序比较，主界面重载后以新一代文档的序号为准。
    /// 在同一锁内检查并完成事务，迟到的旧请求只丢弃会话键。
    pub(crate) fn merge_tabs(
        self,
        order: Option<(u64, u64)>,
        mut patch: Value,
        merge: impl FnOnce(Value) -> ApiResult<()>,
    ) -> ApiResult<()> {
        let mut committed = self.0.committed.lock().map_err(|_| ApiError::Internal)?;
        if order.is_some_and(|id| id <= *committed) {
            let fields = patch.as_object_mut().ok_or(ApiError::InvalidInput)?;
            fields.remove("session.tabs");
            if fields.is_empty() {
                return Ok(());
            }
        }
        merge(patch)?;
        if let Some(id) = order {
            *committed = id.max(*committed);
        }
        Ok(())
    }
}

impl SessionWrites {
    pub(crate) fn begin(self: &Arc<Self>) -> Write {
        *self.count.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        Write(self.clone())
    }

    pub(crate) fn drain(&self, timeout: Duration) -> bool {
        let count = self.count.lock().unwrap_or_else(|e| e.into_inner());
        let (left, _) = self
            .idle
            .wait_timeout_while(count, timeout, |n| *n != 0)
            .unwrap_or_else(|e| e.into_inner());
        *left == 0
    }
}

impl Drop for Write {
    fn drop(&mut self) {
        let mut count = self.0.count.lock().unwrap_or_else(|e| e.into_inner());
        *count -= 1;
        if *count == 0 {
            self.0.idle.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn late_snapshot_cannot_undo_a_switch_or_a_reload() {
        let writes = Arc::new(SessionWrites::default());
        let store = chimera_store::Store::open(std::path::Path::new(":memory:")).unwrap();
        let apply = |id, patch| {
            writes
                .begin()
                .merge_tabs(Some(id), patch, |value| Ok(store.merge_settings(&value)?))
                .unwrap();
        };
        apply((1, 3), json!({"session.tabs":{"active":1}}));
        apply(
            (1, 1),
            json!({"session.tabs":{"active":0},"reading.zoom":120}),
        );
        apply((1, 2), json!({"session.tabs":{"active":0}}));
        assert_eq!(
            store.settings().unwrap(),
            json!({"session.tabs":{"active":1},"reading.zoom":120})
        );
        apply((2, 1), json!({"session.tabs":{"active":0}}));
        apply((1, 4), json!({"session.tabs":{"active":1}}));
        assert_eq!(store.settings().unwrap()["session.tabs"]["active"], 0);
        assert!(writes.drain(Duration::ZERO));
    }

    #[test]
    fn exit_waits_for_all_writes_but_has_a_deadline() {
        let pending = Arc::new(SessionWrites::default());
        assert!(pending.drain(Duration::ZERO));
        let first = pending.begin();
        let second = pending.begin();
        drop(first);
        assert!(!pending.drain(Duration::ZERO));
        let worker = std::thread::spawn(move || drop(second));
        assert!(pending.drain(Duration::from_secs(1)));
        worker.join().unwrap();
    }
}
