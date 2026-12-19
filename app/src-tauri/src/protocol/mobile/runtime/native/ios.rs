//! 主窗口的 iOS 端口。Runtime 只在主线程借用，Swift 保留值类型身份。
//! 除验收构建的 probe 外，只有已有的 Rust 宿主能用自己的 Sessions 启动。
use super::*;
use std::cell::RefCell;
use std::sync::Mutex;
use std::thread::JoinHandle;

mod abi;
#[cfg(chimera_mobile_reader)]
mod flow;
#[cfg(chimera_mobile_reader)]
pub(crate) use flow::connect;
#[cfg(all(
    target_abi = "sim",
    chimera_ios_port_probe,
    debug_assertions,
    feature = "mobile-reader-test-host",
    feature = "mobile-reader-runtime"
))]
mod probe;
mod resources;

use abi::Key;

pub(crate) type Host = Runtime<Native<IosPort>>;

thread_local! {
    // 一个 main 一份。try_borrow_mut 令同步交接期间的意外重入直接失败。
    static MAIN: RefCell<Option<Host>> = const { RefCell::new(None) };
}

static RETIRING: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// 在 UIKit 主线程将已授权的窗口接到独立阅读视图。没有打开书籍的能力。
pub(crate) fn start(sessions: Arc<Sessions>) -> ApiResult<()> {
    if !abi::is_main() || RETIRING.try_lock().map_err(|_| ApiError::Busy)?.is_some() {
        return Err(ApiError::Busy);
    }
    MAIN.with(|slot| {
        let mut slot = slot.try_borrow_mut().map_err(|_| ApiError::Busy)?;
        if slot.is_some() {
            return Err(ApiError::Busy);
        }
        let port = IosPort {
            source: None,
            actual: None,
            send: abi::deliver,
        };
        *slot = Some(Runtime::start(sessions, Platform::Ios, Native::new(port))?);
        Ok(())
    })
}

/// 主窗口的命令和原生回调共用此入口，闭包内不得等待或重入。
pub(crate) fn with_host<T>(f: impl FnOnce(&mut Host) -> ApiResult<T>) -> ApiResult<T> {
    if !abi::is_main() {
        return Err(UNAVAILABLE);
    }
    MAIN.with(|slot| {
        let mut slot = slot.try_borrow_mut().map_err(|_| ApiError::Busy)?;
        f(slot.as_mut().ok_or(UNAVAILABLE)?)
    })
}

/// 移除确认前保留原 Runtime，之后先断开资源服务，再由后台调用 join。
pub(crate) fn shutdown() -> ApiResult<()> {
    if !abi::is_main() {
        return Err(UNAVAILABLE);
    }
    MAIN.with(|slot| {
        let mut slot = slot.try_borrow_mut().map_err(|_| ApiError::Busy)?;
        if slot.as_ref().is_some_and(|h| h.active.is_some()) {
            return Err(ApiError::Busy);
        }
        let mut worker = RETIRING.try_lock().map_err(|_| ApiError::Busy)?;
        *worker = Some(slot.take().ok_or(UNAVAILABLE)?.shutdown());
        Ok(())
    })
}

fn join() -> ApiResult<()> {
    if abi::is_main() {
        return Err(UNAVAILABLE);
    }
    // 在后台持有退出锁至 join 结束。主线程只会 try_lock。
    let mut worker = RETIRING.lock().map_err(|_| UNAVAILABLE)?;
    worker
        .take()
        .ok_or(UNAVAILABLE)?
        .join()
        .map_err(|_| UNAVAILABLE)
}

/// 仅保存已接受的资源来源和加载器实测的文档。销毁确认仍由 Runtime 管理。
pub(crate) struct IosPort {
    source: Option<Source>,
    actual: Option<String>,
    // 只由 start 绑定固定的 Swift 符号。未接入的 Rust 宿主无需链接 Swift。
    send: fn(Key, &[u8]) -> bool,
}

impl IosPort {
    fn source(&self, b: Binding) -> Option<&Source> {
        self.source.as_ref().filter(|s| s.binding == b)
    }

    fn observed(&mut self, b: Binding, url: &str) -> ApiResult<()> {
        if self.source(b).is_none()
            || self.actual.is_some()
            || url.is_empty()
            || url.len() > crate::MAX_LINK + 512
        {
            return Err(UNAVAILABLE);
        }
        self.actual = Some(url.to_owned());
        Ok(())
    }

    fn retire(&mut self, b: Binding) {
        if self.source(b).is_some() {
            resources::discard(b);
            self.actual = None;
            self.source = None;
        }
    }
}

impl Port for IosPort {
    fn deliver(&mut self, b: Binding, control: Control<'_>) -> ApiResult<()> {
        let data = serde_json::to_vec(&control).map_err(|_| UNAVAILABLE)?;
        let key = Key::from(b);
        match control {
            Control::Init { source, .. } => {
                // 即使 Swift 只完成了部分初始化，也要能按原身份 Hide / Destroy。
                self.source = Some(source);
                self.actual = None;
            }
            Control::Rebind { source } => {
                let old = self.source.as_ref().ok_or(UNAVAILABLE)?.binding;
                if old.instance != b.instance
                    || old.generation != b.generation
                    || !(self.send)(key, &data)
                {
                    return Err(UNAVAILABLE);
                }
                self.retire(old);
                self.source = Some(source);
                return Ok(());
            }
            Control::Destroy => resources::discard(b),
            Control::Hide => {}
            _ if self.source(b).is_none() => return Err(UNAVAILABLE),
            _ => {}
        }
        (self.send)(key, &data).then_some(()).ok_or(UNAVAILABLE)
    }

    fn document_url(&self, b: Binding) -> Option<&str> {
        self.source(b)?;
        self.actual.as_deref()
    }

    fn system(&mut self, generation: u64, result: System) {
        let name = match result {
            System::DefaultBack => "defaultBack",
            System::Handled => "handled",
            System::Disconnected => "disconnected",
            System::Saved(true) => "saved",
            System::Saved(false) => "unsaved",
        };
        let msg = serde_json::json!({"kind":"system", "result":name}).to_string();
        (self.send)(
            Key {
                generation,
                ..Key::default()
            },
            msg.as_bytes(),
        );
    }
}
