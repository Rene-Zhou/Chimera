//! Android 阅读器沿用 Wry 主视图及其线程，不创建第二个 Tauri 窗口。
use super::*;
use crate::reader_commands::Dispatch;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use tauri::wry::prelude::find_class;

static NEXT: AtomicI64 = AtomicI64::new(1);
static JOINING: AtomicBool = AtomicBool::new(false);

pub(crate) fn connect(
    webview: tauri::WebviewWindow,
    sessions: Arc<Sessions>,
    dispatch: Dispatch,
    generation: u64,
) {
    let _ = webview.with_webview(move |w| {
        let handle = w.jni_handle();
        let owner = NEXT.fetch_add(1, Ordering::Relaxed);
        // 换代由旧窗口的时钟驱动，Activity 销毁则主动交还宿主。等待与 join 均不在 WebView 线程。
        tauri::async_runtime::spawn_blocking(move || {
            for _ in 0..100 {
                if sessions.generation() != Ok(generation) {
                    return;
                }
                let (reply, result) = mpsc::sync_channel(1);
                let sessions = sessions.clone();
                let dispatch = dispatch.clone();
                handle.exec(move |env, activity, main| {
                    if JOINING.load(Ordering::Acquire) || WINDOW.with(|s| s.borrow().is_some()) {
                        let _ = reply.try_send(false);
                        return;
                    }
                    let _ = reply.try_send(true);
                    if sessions.generation() != Ok(generation) {
                        return;
                    }
                    let install = || -> Option<()> {
                        let class = find_class(
                            env, activity, "io/github/rene/chimera/debug/mobileport/ReadingFlow".into(),
                        ).ok()?;
                        let flow = env.new_object(
                            class,
                            "(Lio/github/rene/chimera/debug/MainActivity;Landroid/webkit/WebView;J)V",
                            &[activity.into(), main.into(), JValue::Long(owner)],
                        ).ok()?;
                        let port = env.call_method(
                            &flow, "getPort", "()Lio/github/rene/chimera/debug/mobileport/AndroidPort;", &[],
                        ).ok()?.l().ok()?;
                        AndroidPort::install(env, &port, owner, sessions)?;
                        env.call_method(&flow, "start", "()V", &[]).ok()?;
                        on_ui(owner, |host, _| {
                            host.preflight(generation, dispatch, move |task| {
                                handle.exec(move |_, _, _| {
                                    on_ui(owner, |host, _| {
                                        let was = host.window.listening();
                                        task.run(host);
                                        if !was && host.window.listening() {
                                            host.native_port().call("system", None, "listening");
                                        }
                                        Some(())
                                    });
                                });
                                Ok(())
                            }).ok()
                        })
                    };
                    if install().is_none() {
                        let _ = env.exception_clear();
                        eprintln!("Chimera reading flow: Android preflight unavailable");
                    }
                });
                if result.recv_timeout(SECOND) != Ok(false) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        });
    });
}

pub(super) fn retire(owner: jlong) {
    WINDOW.with(|slot| {
        let Ok(mut slot) = slot.try_borrow_mut() else {
            return;
        };
        let Some(host) = slot.as_mut().filter(|h| h.adapter.port.owner == owner) else {
            return;
        };
        if host.sessions.generation() == Ok(host.adapter.port.generation) || host.active.is_some() {
            return;
        }
        if let Some(check) = host.adapter.preflight.take() {
            let b = Binding {
                generation: check.generation,
                instance: 0,
                document: 1,
                load: 1,
            };
            let _ = host.native_port().deliver(b, Control::Destroy);
        }
        host.native_port().call("system", None, "retire");
        if let Some(old) = slot.take() {
            shutdown(old);
        }
    });
}

// Kotlin 已停止端口并移除原生视图。此时不再等主窗口换代或 destroyed 回调，
// 即使预检或正文仍在途也直接撤销。旧 Activity 的迟到通知不能摘下新窗口。
pub(super) fn activity_destroyed(owner: jlong) {
    WINDOW.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut()
            && let Some(old) = slot.take_if(|h| h.adapter.port.owner == owner)
        {
            shutdown(old);
        }
    });
}

fn shutdown(old: Host) {
    JOINING.store(true, Ordering::Release);
    transfer::replace(None);
    let worker = old.shutdown();
    tauri::async_runtime::spawn_blocking(move || {
        let _ = worker.join();
        JOINING.store(false, Ordering::Release);
    });
}
