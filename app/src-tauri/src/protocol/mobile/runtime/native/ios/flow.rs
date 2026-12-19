//! Swift 只借用本地 main 的 WKWebView，预检回调不接受 WebView 指针。
use super::*;
use crate::reader_commands::Dispatch;
use std::ffi::c_void;
use tauri::Manager;

struct Startup {
    sessions: Arc<Sessions>,
    dispatch: Dispatch,
    generation: u64,
    app: tauri::AppHandle,
}

thread_local! {
    static NEXT: RefCell<Option<Startup>> = const { RefCell::new(None) };
    static OWNER: RefCell<Option<u64>> = const { RefCell::new(None) };
}

#[allow(unsafe_code)]
unsafe extern "C" {
    fn chimera_flow_attach(view: *mut c_void, generation: u64);
}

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
    OWNER.with(|slot| slot.replace(Some(generation)));
    with_host(|host| {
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
    })
}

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
