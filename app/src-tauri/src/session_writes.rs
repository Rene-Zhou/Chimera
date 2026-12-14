//! 退出时只等已交给宿主的会话写入。macOS 系统退出可以直接进入 Exit，
//! 此时不能再等待 WebView、事件循环或 IPC 回执。
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct SessionWrites {
    count: Mutex<usize>,
    idle: Condvar,
}

pub(crate) struct Write(Arc<SessionWrites>);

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
