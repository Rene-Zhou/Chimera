//! Swift 只借用本地 main 的 WKWebView，预检回调不接受 WebView 指针。
use super::*;
#[cfg(target_os = "ios")]
use crate::reader_commands::Dispatch;
use std::cell::RefCell;
#[cfg(target_os = "ios")]
use std::ffi::c_void;
#[cfg(target_os = "ios")]
use tauri::Manager;

#[cfg(target_os = "ios")]
struct Startup {
    sessions: Arc<Sessions>,
    dispatch: Dispatch,
    generation: u64,
    app: tauri::AppHandle,
}

thread_local! {
    #[cfg(target_os = "ios")]
    static NEXT: RefCell<Option<Startup>> = const { RefCell::new(None) };
    static OWNER: RefCell<Option<u64>> = const { RefCell::new(None) };
}

#[cfg(target_os = "ios")]
#[allow(unsafe_code)]
unsafe extern "C" {
    fn chimera_flow_attach(view: *mut c_void, generation: u64);
}

#[cfg(target_os = "ios")]
#[allow(unsafe_code)]
pub(crate) fn connect(
    webview: tauri::WebviewWindow,
    sessions: Arc<Sessions>,
    dispatch: Dispatch,
    generation: u64,
) {
    let app = webview.app_handle().clone();
    let _ = webview.with_webview(move |view| {
        if !abi::is_main() || sessions.generation() != Ok(generation) || view.inner().is_null() {
            return;
        }
        NEXT.with(|next| {
            next.replace(Some(Startup {
                sessions,
                dispatch,
                generation,
                app,
            }))
        });
        // SAFETY: with_webview 保证当前 UIKit 线程上的 WKWebView 在回调内有效。
        // Swift 立即转成弱引用，不移交所有权，不把指针传给异步工作。
        unsafe { chimera_flow_attach(view.inner(), generation) };
    });
}

#[cfg(target_os = "ios")]
pub(super) fn install(generation: u64) -> ApiResult<()> {
    if !abi::is_main() {
        return Err(UNAVAILABLE);
    }
    let startup = NEXT
        .with(|slot| slot.borrow_mut().take_if(|s| s.generation == generation))
        .ok_or(UNAVAILABLE)?;
    if startup.dispatch.preflight_generation()? != generation {
        return Err(UNAVAILABLE);
    }
    start(startup.sessions)?;
    let result = with_host(|host| {
        host.preflight(generation, startup.dispatch, move |task| {
            let app = startup.app.clone();
            // Tauri 在主线程可能同步执行，因此先异步交接，避免在 deliver 内重入。
            tauri::async_runtime::spawn(async move {
                let _ = app.run_on_main_thread(move || {
                    if OWNER.with(|slot| *slot.borrow() == Some(generation)) {
                        let _ = with_host(|host| {
                            task.run(host);
                            Ok(())
                        });
                    }
                });
            });
            Ok(())
        })
    });
    finish_install(generation, result, shutdown)
}

fn finish_install(
    generation: u64,
    result: ApiResult<()>,
    rollback: impl FnOnce() -> ApiResult<()>,
) -> ApiResult<()> {
    if let Err(error) = result {
        // 实例 0 不持有资源或阅读租约。Swift 同步拆除部分视图，并在后台
        // 调用 join；此处立即摘下 MAIN，不能留下需要 op 15 才能回收的宿主。
        rollback()?;
        return Err(error);
    }
    OWNER.with(|slot| slot.replace(Some(generation)));
    Ok(())
}

#[cfg(target_os = "ios")]
pub(super) fn retire(generation: u64) -> ApiResult<()> {
    if !abi::is_main() || !OWNER.with(|slot| *slot.borrow() == Some(generation)) {
        return Err(UNAVAILABLE);
    }
    with_host(|host| {
        if host.sessions.generation()? == generation {
            return Err(UNAVAILABLE);
        }
        host.tick();
        if let Some(check) = host.adapter.preflight.take() {
            let b = Binding {
                generation: check.generation,
                instance: 0,
                document: 1,
                load: 1,
            };
            host.native_port().deliver(b, Control::Destroy)?;
            return Err(ApiError::Busy);
        }
        Ok(())
    })?;
    shutdown()?;
    OWNER.with(|slot| slot.replace(None));
    Ok(())
}

#[cfg(not(target_os = "ios"))]
#[test]
fn failed_install_releases_reader_before_next_generation() {
    let (host, _) = fixture(Platform::Ios);
    let sessions = host.sessions.clone();
    let mut retiring = None;
    assert_eq!(
        finish_install(0, Err(UNAVAILABLE), || {
            retiring = Some(host.shutdown());
            Ok(())
        }),
        Err(UNAVAILABLE)
    );
    OWNER.with(|owner| assert_eq!(*owner.borrow(), None));
    retiring.unwrap().join().unwrap();
    sessions.clear();
    let generation = sessions.generation().unwrap();
    let next = Runtime::start(sessions, Platform::Ios, test_adapter()).unwrap();
    finish_install(generation, Ok(()), || panic!("成功时不应回滚")).unwrap();
    OWNER.with(|owner| assert_eq!(owner.take(), Some(generation)));
    next.shutdown().join().unwrap();
}
