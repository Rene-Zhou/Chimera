//! WebKit 两端的公开内容规则。只有一个桌面主窗口，编译在 UI 线程异步发起，
//! 协议工作线程在交付第一份内容前等待安装完成，失败或超时不交付正文。
#![allow(unsafe_code)]

use std::sync::{Condvar, Mutex};
use tauri::webview::PlatformWebview;

static INSTALLED: Mutex<Option<bool>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();
const RULES: &str = r#"[
  {"trigger":{"url-filter":"^https?://","load-context":["child-frame"]},"action":{"type":"block"}},
  {"trigger":{"url-filter":"^wss?://","load-context":["child-frame"]},"action":{"type":"block"}},
  {"trigger":{"url-filter":"^ftp://","load-context":["child-frame"]},"action":{"type":"block"}}
]"#;

extern "C" fn complete(ok: bool) {
    if let Ok(mut state) = INSTALLED.lock() {
        *state = Some(ok);
        CHANGED.notify_all();
    }
}

#[cfg(not(test))]
pub(super) fn ready() -> bool {
    let Ok(state) = INSTALLED.lock() else {
        return false;
    };
    CHANGED
        .wait_timeout_while(state, std::time::Duration::from_secs(5), |s| s.is_none())
        .is_ok_and(|(state, _)| *state == Some(true))
}

#[cfg(target_os = "macos")]
pub(crate) fn install(view: PlatformWebview) {
    unsafe extern "C" {
        fn chimera_install_reader_rules(
            controller: *mut std::ffi::c_void,
            rules: *const u8,
            length: usize,
            done: extern "C" fn(bool),
        );
    }
    // SAFETY: Tauri 在主线程回调期间借出控制器。规则在返回前复制，ARC 保持控制器强引用。
    unsafe {
        chimera_install_reader_rules(view.controller(), RULES.as_ptr(), RULES.len(), complete)
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn install(view: PlatformWebview) {
    use glib::translate::ToGlibPtr;
    use std::ptr::null_mut;
    use webkit2gtk::{SettingsExt, UserContentManager, WebViewExt, ffi, gio, glib};

    // 高层绑定尚未封装 WebKitUserContentFilter。回调在创建 GTask 的主上下文执行。
    unsafe extern "C" fn saved(
        store: *mut glib::gobject_ffi::GObject,
        result: *mut gio::ffi::GAsyncResult,
        data: *mut std::ffi::c_void,
    ) {
        // SAFETY: save 的一次性完成回调收回 Box。store 与 result 在回调内有效。
        unsafe {
            let manager = Box::from_raw(data.cast::<UserContentManager>());
            let filter =
                ffi::webkit_user_content_filter_store_save_finish(store.cast(), result, null_mut());
            if filter.is_null() {
                complete(false);
                return;
            }
            ffi::webkit_user_content_manager_add_filter(manager.to_glib_none().0, filter);
            ffi::webkit_user_content_filter_unref(filter);
            complete(true);
        }
    }

    let web = view.inner();
    let (Some(settings), Some(manager)) = (web.settings(), web.user_content_manager()) else {
        return complete(false);
    };
    settings.set_enable_webrtc(false);
    settings.set_enable_dns_prefetching(false);
    let dir = glib::user_cache_dir().join("chimera/reader-rules");
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes()) else {
        return complete(false);
    };
    let source = glib::Bytes::from_static(RULES.as_bytes());
    // SAFETY: store 复制目录，异步 save 持有 store 和源字节，manager 的强引用交给 saved。
    unsafe {
        let store = ffi::webkit_user_content_filter_store_new(path.as_ptr());
        if store.is_null() {
            return complete(false);
        }
        ffi::webkit_user_content_filter_store_save(
            store,
            c"chimera-offline".as_ptr(),
            source.to_glib_none().0,
            null_mut(),
            Some(saved),
            Box::into_raw(Box::new(manager)).cast(),
        );
        glib::gobject_ffi::g_object_unref(store.cast());
    }
}
