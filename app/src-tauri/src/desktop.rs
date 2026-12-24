//! macOS 原生标题栏与独立设置窗口。设置窗口不加载书页，使用独立 IPC 密钥。
use crate::{
    ApiError, ApiResult, MAIN, initialization_script, is_shell_url, random_token, valid_key,
};
use tauri::http::HeaderMap;
use tauri::webview::NewWindowResponse;
use tauri::{
    LogicalPosition, Manager, TitleBarStyle, WebviewUrl, WebviewWindow, WebviewWindowBuilder, Wry,
};

const PREFS: &str = "preferences";

#[derive(Clone)]
pub(crate) struct Preferences {
    secret: String,
    dev_origin: Option<String>,
}

impl Preferences {
    pub fn new(dev_origin: Option<String>) -> ApiResult<Self> {
        Ok(Self {
            secret: random_token()?,
            dev_origin,
        })
    }

    pub fn authorized(&self, label: &str, command: &str, headers: &HeaderMap) -> bool {
        label == PREFS
            && matches!(
                command,
                "settings_get"
                    | "settings_merge"
                    | "desktop_window"
                    | "ai_config_get"
                    | "ai_config_set"
                    | "ai_provider_save"
                    | "ai_provider_remove"
                    | "ai_key_set"
                    | "ai_key_clear"
                    | "conversations_clear"
            )
            && valid_key(headers, &self.secret)
    }
}

pub(crate) fn identify(script: String, label: &str) -> String {
    format!(
        "{script}\nif(window===window.top && window.chimeraInvoke) Object.defineProperty(window,'chimeraMacWindow',{{value:'{label}'}});"
    )
}

pub(crate) fn overlay<M: Manager<Wry>>(
    builder: WebviewWindowBuilder<'_, Wry, M>,
) -> WebviewWindowBuilder<'_, Wry, M> {
    builder
        .title_bar_style(TitleBarStyle::Overlay)
        .hidden_title(true)
        // Tao 的纵向偏移影响标题容器高度。AppKit 实测 23 对应 42pt 工具栏的中线。
        .traffic_light_position(LogicalPosition::new(14., 23.))
}

pub(crate) fn preference_key(key: &str) -> bool {
    matches!(
        key,
        "appearance.mode"
            | "appearance.scheme"
            | "appearance.customSchemes"
            | "reading.pageScheme"
            | "reading.defaults"
            | "ui.language"
            | "toc.autoReveal"
    )
}

/// 两个窗口只提交各自修改的阅读字段。锁覆盖读取和写入，存储层的通用浅合并语义不变。
pub(crate) fn merge_preferences(
    store: &chimera_store::Store,
    mut patch: serde_json::Value,
) -> ApiResult<()> {
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITER.lock().map_err(|_| ApiError::Internal)?;
    if let Some(changes) = patch
        .get_mut("reading.defaults")
        .and_then(serde_json::Value::as_object_mut)
        && let Some(previous) = store
            .settings()?
            .get("reading.defaults")
            .and_then(serde_json::Value::as_object)
    {
        for (key, value) in previous {
            changes.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    Ok(store.merge_settings(&patch)?)
}

/// 附带新代次，另一窗口已经读到它时不再重复清空。
pub(crate) fn notify_history_cleared(window: &WebviewWindow, epoch: &str) {
    let other = if window.label() == MAIN { PREFS } else { MAIN };
    if let Some(peer) = window.get_webview_window(other) {
        let detail = serde_json::Value::from(epoch);
        let _ = peer.eval(format!(
            "window.dispatchEvent(new CustomEvent('chimera-history-cleared',{{detail:{detail}}}))"
        ));
    }
}

pub(crate) fn notify_credentials(app: &tauri::AppHandle) {
    for label in [MAIN, PREFS] {
        if let Some(window) = app.get_webview_window(label) {
            let _ = window.eval("window.dispatchEvent(new Event('chimera-preferences'))");
        }
    }
}

pub(crate) fn notify_change(window: &WebviewWindow) {
    let other = if window.label() == MAIN { PREFS } else { MAIN };
    if let Some(peer) = window.get_webview_window(other) {
        let _ = peer.eval("window.dispatchEvent(new Event('chimera-preferences'))");
    }
}

pub(crate) fn action(window: &WebviewWindow, action: &str) -> ApiResult<()> {
    let fail = |_: tauri::Error| ApiError::Internal;
    match action {
        "drag" => window.start_dragging().map_err(fail),
        "zoom" => {
            if window.is_maximized().map_err(fail)? {
                window.unmaximize().map_err(fail)
            } else {
                window.maximize().map_err(fail)
            }
        }
        "close" if window.label() == PREFS => window.destroy().map_err(fail),
        "import" if window.label() == PREFS => {
            let main = window.get_webview_window(MAIN).ok_or(ApiError::Forbidden)?;
            main.eval("window.dispatchEvent(new Event('chimera-import'))")
                .map_err(fail)?;
            main.set_focus().map_err(fail)?;
            window.destroy().map_err(fail)
        }
        "general" | "appearance" | "agent" | "keys" if window.label() == MAIN => {
            if let Some(existing) = window.get_webview_window(PREFS) {
                existing.unminimize().map_err(fail)?;
                existing.show().map_err(fail)?;
                existing.set_focus().map_err(fail)?;
                return existing.eval(format!("window.dispatchEvent(new CustomEvent('chimera-section',{{detail:'{action}'}}))")).map_err(fail);
            }
            let prefs = window.state::<Preferences>();
            let dev = prefs.dev_origin.clone();
            let script = identify(
                initialization_script(&prefs.secret, false, dev.as_deref()),
                PREFS,
            );
            let builder = WebviewWindowBuilder::new(
                window.app_handle(),
                PREFS,
                WebviewUrl::App("index.html".into()),
            );
            overlay(builder)
                .title("Chimera")
                .inner_size(740., 540.)
                .min_inner_size(640., 440.)
                .center()
                .initialization_script(format!("{script}\nwindow.chimeraSection='{action}';"))
                .on_navigation(move |url| is_shell_url(url, dev.as_deref()))
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .build()
                .map_err(fail)?;
            Ok(())
        }
        _ => Err(ApiError::Forbidden),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_windows_can_change_separate_reading_options() {
        use serde_json::json;
        let store = chimera_store::Store::open(std::path::Path::new(":memory:")).unwrap();
        merge_preferences(&store, json!({"reading.defaults":{"fontSize":22}})).unwrap();
        merge_preferences(&store, json!({"reading.defaults":{"lineHeight":1.75}})).unwrap();
        assert_eq!(
            store.settings().unwrap()["reading.defaults"],
            json!({"fontSize":22,"lineHeight":1.75})
        );
    }

    #[test]
    fn preferences_are_local_separate_and_limited() {
        let prefs = Preferences::new(None).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(crate::IPC_HEADER, prefs.secret.parse().unwrap());
        assert!(prefs.authorized(PREFS, "settings_get", &headers));
        assert!(!prefs.authorized(MAIN, "settings_get", &headers));
        assert!(!prefs.authorized(PREFS, "agent_grant_open", &headers));
        assert!(!prefs.authorized(PREFS, "open_book", &headers));
        assert!(!prefs.authorized(PREFS, "import_v1", &headers));
        let acl: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let allowed = acl["app"]["security"]["capabilities"][1]["permissions"]
            .as_array()
            .unwrap();
        let main: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/main.json")).unwrap();
        for permission in main["permissions"].as_array().unwrap() {
            let command = permission
                .as_str()
                .unwrap()
                .trim_start_matches("allow-")
                .replace('-', "_");
            assert_eq!(
                prefs.authorized(PREFS, &command, &headers),
                allowed.contains(permission),
                "{command}"
            );
        }
        assert!(!crate::ipc_authorized(MAIN, &headers, "main-key"));
        headers.insert(crate::IPC_HEADER, "main-key".parse().unwrap());
        assert!(!prefs.authorized(PREFS, "settings_merge", &headers));
        assert!(!preference_key("session.tabs"));
        assert!(preference_key("reading.defaults"));
    }
}
