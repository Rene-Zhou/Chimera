//! Chimera 的 Tauri 宿主。

#[cfg(all(not(debug_assertions), feature = "smoke"))]
compile_error!("smoke is debug only");
#[cfg(all(not(debug_assertions), feature = "mobile-reader-test-host"))]
compile_error!("mobile-reader-test-host is debug only");

#[cfg(all(
    chimera_mobile_reader,
    not(all(
        any(target_os = "android", target_os = "ios"),
        feature = "mobile-reader-runtime",
        feature = "custom-protocol",
        not(any(feature = "smoke", feature = "mobile-reader-test-host"))
    ))
))]
compile_error!("the native reader requires a packaged mobile build without test hosts");

#[cfg(any(target_os = "android", all(test, unix)))]
mod android_files;
mod book;
mod commands;
#[cfg(target_os = "macos")]
mod desktop;
#[cfg(any(target_os = "ios", all(test, unix)))]
mod ios;
mod library;
mod open_requests;
mod protocol;
#[cfg(all(feature = "mobile-reader-runtime", any(mobile, test)))]
#[cfg_attr(not(any(chimera_mobile_reader, test)), allow(dead_code))]
mod reader_commands;
mod search;
mod session_writes;
mod smoke;
include!("command_names.rs");

#[cfg(feature = "mobile-reader-test-host")]
pub use protocol::mobile::test_host as mobile_reader_test_host;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use chimera_store::Store;
use serde::Serialize;
use tauri::http::HeaderMap;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{App, AppHandle, Manager, RunEvent, WebviewWindowBuilder};
use url::Url;

use crate::open_requests::OpenRequests;
use crate::protocol::{Sessions, WorkerQueue, random_token};
use crate::smoke::Smoke;

const SCHEMA_VERSION: u32 = 1;
const MAIN: &str = "main";
const IPC_HEADER: &str = "x-chimera-main";
const APP_ORIGIN: &str = if cfg!(any(windows, target_os = "android")) {
    "http://tauri.localhost"
} else {
    "tauri://localhost"
};
const MAX_LINK: usize = 16 * 1024;
const CONTENT_ENABLED: bool = !cfg!(any(target_os = "android", target_os = "ios"));

type ApiResult<T> = Result<T, ApiError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, thiserror::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
enum ApiError {
    #[error("参数无效")]
    InvalidInput,
    #[error("找不到书或页面")]
    NotFound,
    #[error("找到多本同名书")]
    Ambiguous,
    #[error("内容会话已关闭")]
    SessionClosed,
    #[error("当前平台尚未启用书页内容协议")]
    ContentUnavailable,
    #[error("检索已取消")]
    Cancelled,
    #[error("当前请求未授权")]
    Forbidden,
    #[error("无法解析 CHM 文件")]
    Book,
    #[error("存储操作失败")]
    Storage,
    #[error("检索失败")]
    Search,
    #[error("应用正忙")]
    Busy,
    #[error("文件或系统操作失败")]
    Io,
    #[error("应用内部错误")]
    Internal,
    #[error("问答未启用")]
    AiDisabled,
    #[error("提供方未配置")]
    ProviderNotConfigured,
    #[error("提供方已变更")]
    ProviderChanged,
    #[error("目标未获授权")]
    EndpointDenied,
    #[error("缺少凭据")]
    CredentialMissing,
    #[error("凭据不可用")]
    CredentialUnavailable,
    #[error("凭据操作仍在等待系统答复")]
    CredentialPending,
    #[error("需要确认后再发送")]
    ConfirmationRequired,
    #[error("会话历史已清空")]
    HistoryCleared,
    #[error("上游提前响应，正文没有交付")]
    NotDelivered,
    #[error("网络错误")]
    NetworkError,
    #[error("TLS错误")]
    TlsError,
    #[error("请求超时")]
    Timeout,
    #[error("响应流错误")]
    StreamError,
    #[error("请求过大")]
    RequestTooLarge,
    #[error("响应过大")]
    ResponseTooLarge,
    #[error("请求已过期")]
    RequestExpired,
}

impl From<std::io::Error> for ApiError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::InvalidInput => Self::InvalidInput,
            std::io::ErrorKind::NotFound => Self::NotFound,
            _ => Self::Io,
        }
    }
}

impl From<chimera_chm::ChmError> for ApiError {
    fn from(_: chimera_chm::ChmError) -> Self {
        Self::Book
    }
}

impl From<chimera_store::StoreError> for ApiError {
    fn from(_: chimera_store::StoreError) -> Self {
        Self::Storage
    }
}

// Android 取得 noBackupFilesDir 要经过视图线程，首次使用时才在阻塞线程打开。
#[derive(Default)]
struct LocalHistory {
    epoch: std::sync::Mutex<Option<String>>,
    root: Option<PathBuf>,
    store: std::sync::Mutex<Option<Arc<Store>>>,
}

impl LocalHistory {
    fn open(&self) -> ApiResult<Arc<Store>> {
        let mut slot = self.store.lock().map_err(|_| ApiError::Storage)?;
        if let Some(store) = slot.as_ref() {
            return Ok(store.clone());
        }
        let path = match &self.root {
            None => PathBuf::from(":memory:"),
            Some(root) => {
                let dir = commands::history_directory(root)?;
                dir.join("history.sqlite")
            }
        };
        let store = Arc::new(Store::open_history(&path)?);
        *slot = Some(store.clone());
        Ok(store)
    }
}

#[derive(Clone)]
struct AppState {
    store: Arc<Store>,
    agent: Arc<commands::Agent>,
    history: Arc<LocalHistory>,
    session_writes: Arc<session_writes::SessionWrites>,
    library: library::Library,
    warmup: Option<search::Warmup>,
    v1_dir: Option<PathBuf>,
    sessions: Arc<Sessions>,
    jobs: Arc<search::Jobs>,
    pending: Arc<OpenRequests>,
    external: Arc<commands::ExternalLinks>,
    #[cfg(feature = "smoke")]
    smoke: Option<Arc<Smoke>>,
}

impl AppState {
    fn setup(
        app: &App,
        sessions: Arc<Sessions>,
        pending: Arc<OpenRequests>,
        smoke: Option<Arc<Smoke>>,
    ) -> anyhow::Result<Self> {
        let path = app.path();
        let db_path = if smoke.is_some() || cfg!(feature = "reader-network-smoke") {
            None
        } else {
            let state_dir = match env_path("CHIMERA_STATE_DIR") {
                Some(dir) => dir,
                None => path.app_data_dir()?,
            };
            std::fs::create_dir_all(&state_dir)?;
            Some(state_dir.join("store.sqlite"))
        };
        let store = Store::open(db_path.as_deref().unwrap_or(Path::new(":memory:")))?;
        let index_root = match env_path("CHIMERA_CACHE_DIR") {
            Some(dir) => dir,
            None if cfg!(windows) => path.app_local_data_dir()?,
            None => path.app_cache_dir()?,
        };
        let v1_dir = if cfg!(target_os = "macos") {
            path.home_dir()
                .ok()
                .map(|home| home.join("Library/Application Support/Chimera"))
        } else {
            None
        };
        let store = Arc::new(store);
        let library = if smoke.is_some() {
            library::Library::new(store.clone(), sessions.clone(), index_root)
        } else {
            library::Library::start(store.clone(), sessions.clone(), index_root)?
        };
        #[cfg(target_os = "android")]
        let library =
            library.with_android_files(android_files::bind(store.clone(), pending.clone())?);
        Ok(Self {
            store,
            session_writes: Default::default(),
            agent: Default::default(),
            history: Arc::new(LocalHistory {
                root: if smoke.is_some() {
                    None
                } else {
                    Some(match env_path("CHIMERA_STATE_DIR") {
                        Some(dir) => dir,
                        None => path.app_local_data_dir()?,
                    })
                },
                ..Default::default()
            }),
            warmup: smoke
                .is_none()
                .then(|| search::Warmup::new(library.clone()).ok())
                .flatten(),
            library,
            v1_dir,
            sessions,
            jobs: Arc::new(search::Jobs::default()),
            pending,
            external: Arc::new(commands::ExternalLinks::default()),
            #[cfg(feature = "smoke")]
            smoke,
        })
    }

    fn reset_window(&self) {
        if let Some(generation) = self.sessions.clear() {
            self.jobs.cancel_window(generation);
            self.library.retry();
            self.external.clear(generation);
        }
    }

    fn reset_main(manager: &impl Manager<tauri::Wry>) {
        let state = manager.state::<Self>();
        #[cfg(chimera_mobile_reader)]
        state.sessions.network.cancel_all();
        #[cfg(chimera_mobile_reader)]
        if let Some(reader) = manager.try_state::<reader_commands::Dispatch>()
            && reader.reset(&state)
        {
            return;
        }
        state.reset_window();
    }
}

pub(crate) fn env_path(name: &str) -> Option<PathBuf> {
    // 移动端只用 Tauri 在应用沙盒内解析的数据与缓存目录。
    if cfg!(mobile) {
        return None;
    }
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn dev_shell_origin(dev_url: Option<&Url>) -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).ok()?;
    let configured = Url::parse(config["build"]["devUrl"].as_str()?).ok()?;
    let origin = configured.origin();
    (dev_url?.origin() == origin).then(|| origin.ascii_serialization())
}

fn configure_dev_origin(config: &mut tauri::Config, development: bool) -> Option<String> {
    let origin = development
        .then(|| dev_shell_origin(config.build.dev_url.as_ref()))
        .flatten();
    if origin.is_none() {
        config.build.dev_url = None;
    }
    origin
}

fn is_shell_url(url: &Url, dev_origin: Option<&str>) -> bool {
    let candidate = url.as_str().split(['?', '#']).next();
    candidate.is_some_and(|value| {
        [Some(APP_ORIGIN), dev_origin]
            .into_iter()
            .flatten()
            .any(|origin| matches!(value.strip_prefix(origin), Some("/" | "/index.html")))
    })
}

fn ipc_authorized(label: &str, headers: &HeaderMap, secret: &str) -> bool {
    label == MAIN && valid_key(headers, secret)
}

fn valid_key(headers: &HeaderMap, secret: &str) -> bool {
    let mut values = headers.get_all(IPC_HEADER).iter();
    values
        .next()
        .is_some_and(|value| value.as_bytes() == secret.as_bytes())
        && values.next().is_none()
}

fn initialization_script(secret: &str, smoke: bool, dev_origin: Option<&str>) -> String {
    let dev = serde_json::to_string(&dev_origin).expect("serialize development origin");
    let order = session_writes::ORDER_HEADER;
    // 预检超时后默认只显示书库。即使延迟的宿主稍后成功，也必须经重载重新选定渲染器。
    // 实际开书许可仍由同一代 Sessions 核验。
    let guard = if cfg!(chimera_mobile_reader) {
        r#"if (window.chimeraNativeReader !== 1 &&
                        ["open_book", "fork_session", "resolve_open_book"].includes(command))
                        return Promise.reject({code: "content_unavailable"});"#
    } else {
        ""
    };
    format!(
        r#"(() => {{
            const origin = location.protocol + "//" + location.host;
            if (window !== window.top || (origin !== "{APP_ORIGIN}" && origin !== {dev})
                || !["/", "/index.html"].includes(location.pathname)) return;
            let tabOrder = 0;
            Object.defineProperty(window, "chimeraInvoke", {{
                value: (command, args = {{}}) => {{
                    {guard}
                    const headers = {{ "{IPC_HEADER}": "{secret}" }};
                    if (command === "settings_merge" && args.patch?.["session.tabs"] !== undefined) {{
                        headers["{order}"] = String(++tabOrder);
                    }}
                    return window.__TAURI_INTERNALS__.invoke(command, args, {{ headers }});
                }}
            }});
            Object.defineProperty(window, "chimeraSmokeEnabled", {{ value: {smoke} }});
        }})();"#
    )
}

#[cfg(desktop)]
fn focus_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[cfg(mobile)]
#[tauri::mobile_entry_point]
fn mobile_main() {
    run().expect("Chimera 移动宿主启动失败");
}

#[cfg(any(mobile, test))]
fn configure_mobile_window(config: &mut tauri::Config) -> anyhow::Result<()> {
    let main = config
        .app
        .windows
        .iter_mut()
        .find(|window| window.label == MAIN)
        .context("缺少主窗口配置")?;
    // 主窗口必须在 setup 中安装导航与初始化脚本后创建。Wry 在移动端
    // 已忽略初始宽高，但仍会把桌面最小尺寸传给系统窗口。
    main.create = false;
    main.min_width = None;
    main.min_height = None;
    Ok(())
}

/// 启动应用及其本地协议工作线程。
pub fn run() -> anyhow::Result<()> {
    let smoke = Smoke::from_env();
    run_app(smoke.clone()).inspect_err(|_| {
        if let Some(smoke) = smoke {
            smoke.fail(format_args!("startup"));
        }
    })
}

fn run_app(smoke: Option<Arc<Smoke>>) -> anyhow::Result<()> {
    let mut context = tauri::generate_context!();
    #[cfg(mobile)]
    configure_mobile_window(context.config_mut())?;
    let dev_origin = configure_dev_origin(
        context.config_mut(),
        !cfg!(chimera_mobile_reader) && tauri::is_dev() && smoke.is_none(),
    );
    let sessions = Arc::new(Sessions::with_dev_origin(dev_origin.clone()));
    let pending = Arc::new(OpenRequests::default());
    let workers = CONTENT_ENABLED
        .then(|| WorkerQueue::start(sessions.clone(), smoke.clone()))
        .transpose()?;
    let secret = random_token()?;
    let script = initialization_script(&secret, smoke.is_some(), dev_origin.as_deref());
    #[cfg(chimera_mobile_reader)]
    let script = script + include_str!("reader_commands/bootstrap.js");

    #[cfg(target_os = "macos")]
    let preferences = desktop::Preferences::new(dev_origin.clone())?;
    #[cfg(target_os = "macos")]
    let script = desktop::identify(script, MAIN);

    macro_rules! handler {
        // ai_fetch_start 在上游授权完成后同步固定代次，不交给异步命令宏。
        (ai_fetch_start,$($name:ident),*) => { tauri::generate_handler![$(commands::$name),*] };
    }
    let invoke: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = app_commands!(handler);
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.manage(preferences.clone());
    #[cfg(target_os = "android")]
    let builder = builder.invoke_system(
        r#"
        (() => {
            const key = __INVOKE_KEY__;
            Object.defineProperty(window.__TAURI_INTERNALS__, 'postMessage', {
                value: ({ cmd, callback, error, payload, options }) => window.ipc.postMessage(
                    JSON.stringify({ cmd, callback, error, payload, __TAURI_INVOKE_KEY__: key,
                        options: { headers: options?.headers, customProtocolIpcBlocked: true } })
                )
            });
        })();
    "#,
    );

    #[cfg(desktop)]
    let builder = if smoke.is_some() {
        builder
    } else {
        let pending = pending.clone();
        builder
            .plugin(tauri_plugin_single_instance::init(move |app, args, cwd| {
                pending.args(args.iter().skip(1), Path::new(&cwd));
                focus_main(app);
            }))
            .plugin(tauri_plugin_deep_link::init())
            .plugin(
                tauri_plugin_window_state::Builder::default()
                    .with_denylist(&["preferences"])
                    .build(),
            )
    };

    let ipc_audit = smoke.clone();
    let smoke_events = smoke.clone();
    let setup_smoke = smoke.clone();
    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .register_asynchronous_uri_scheme_protocol("chm", move |context, request, responder| {
            let Some(workers) = &workers else {
                let mut response = protocol::empty(tauri::http::StatusCode::NOT_IMPLEMENTED);
                response.headers_mut().insert(
                    tauri::http::header::CONTENT_TYPE,
                    tauri::http::HeaderValue::from_static("text/plain; charset=utf-8"),
                );
                responder.respond(response);
                return;
            };
            workers.submit(context.webview_label(), request, move |response| {
                responder.respond(response)
            });
        })
        .invoke_handler(move |request| {
            let authorized = ipc_authorized(
                request.message.webview_ref().label(),
                request.message.headers(),
                &secret,
            );
            #[cfg(target_os = "macos")]
            let authorized = authorized
                || preferences.authorized(
                    request.message.webview_ref().label(),
                    request.message.command(),
                    request.message.headers(),
                );
            if let Some(smoke) = &ipc_audit {
                smoke.ipc(request.message.command(), authorized);
            }
            if !authorized {
                request.resolver.reject(ApiError::Forbidden);
                return true;
            }
            if request.message.command() == "ai_fetch_start" {
                commands::ai_fetch_start(request);
                return true;
            }
            #[cfg(chimera_mobile_reader)]
            let Some(request) = reader_commands::handle(request) else {
                return true;
            };
            invoke(request)
        })
        .setup(move |app| {
            let smoke = setup_smoke;
            let setup = || -> Result<(), Box<dyn std::error::Error>> {
                if !app.handle().remove_plugin("__TAURI_CHANNEL__") {
                    return Err("Tauri channel plugin registration changed".into());
                }
                let state = AppState::setup(app, sessions.clone(), pending.clone(), smoke.clone())?;
                #[cfg(desktop)]
                state
                    .pending
                    .args(std::env::args_os().skip(1), &std::env::current_dir()?);
                #[cfg(chimera_mobile_reader)]
                app.manage(reader_commands::Dispatch::new(sessions.clone())?);
                if smoke.is_none() {
                    let cleanup = state.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        commands::retry_credentials(&cleanup)
                    });
                }
                app.manage(state);
                let config = app
                    .config()
                    .app
                    .windows
                    .iter()
                    .find(|window| window.label == MAIN)
                    .context("缺少主窗口配置")?;
                let navigation_sessions = sessions.clone();
                let navigation_audit = smoke.clone();
                let builder = WebviewWindowBuilder::from_config(app, config)?;
                #[cfg(target_os = "macos")]
                let builder = desktop::overlay(builder);
                // 保留 Wry 默认参数。开发服务器仍使用原来的本机连接。
                #[cfg(windows)]
                let builder = if dev_origin.is_none() {
                    builder.additional_browser_args(concat!(
                        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection ",
                        "--autoplay-policy=no-user-gesture-required --dns-prefetch-disable ",
                        "--proxy-server=http://127.0.0.1:0 --proxy-bypass-list=<-loopback> ",
                        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp ",
                        "--host-resolver-rules=\"MAP * ~NOTFOUND\""
                    ))
                } else {
                    builder
                };
                #[cfg(desktop)]
                let builder =
                    builder.initialization_script_for_all_frames(protocol::OFFLINE_SCRIPT);
                let window = builder
                    .initialization_script(&script)
                    .on_navigation(move |url| {
                        // WebView2 只将顶层导航交给这个回调。WebKit 不传目标 frame。
                        let allowed = is_shell_url(url, dev_origin.as_deref())
                            || (!cfg!(windows)
                                && navigation_sessions.allows_navigation(url.as_str()));
                        if let Some(smoke) = &navigation_audit {
                            smoke.navigation(url, allowed);
                        }
                        allowed
                    })
                    .on_new_window(|_, _| NewWindowResponse::Deny)
                    .on_page_load(move |webview, payload| {
                        if payload.event() == PageLoadEvent::Started {
                            AppState::reset_main(&webview);
                        }
                        #[cfg(chimera_mobile_reader)]
                        if payload.event() == PageLoadEvent::Finished
                            && webview.label() == MAIN
                            && is_shell_url(payload.url(), None)
                        {
                            reader_commands::connect(webview.clone());
                        }
                        #[cfg(feature = "reader-network-smoke")]
                        if payload.event() == PageLoadEvent::Finished
                            && webview.label() == MAIN
                            && is_shell_url(payload.url(), None)
                        {
                            smoke::network::start(webview.clone());
                        }
                    })
                    .build()?;
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                window.with_webview(protocol::offline::install)?;
                #[cfg(all(feature = "smoke", target_os = "linux"))]
                if smoke.is_some() {
                    use webkit2gtk::{SecurityManagerExt, WebContextExt, WebViewExt};
                    window.with_webview(|webview| {
                        // Wry 将 scheme 登记为安全上下文。WebKitGTK 的冒烟 fetch 还需允许 CORS。
                        if let Some(manager) = webview
                            .inner()
                            .context()
                            .and_then(|context| context.security_manager())
                        {
                            manager.register_uri_scheme_as_cors_enabled("chm");
                        }
                    })?;
                }
                let _ = window;
                if let Some(smoke) = &smoke {
                    let (handle, smoke) = (app.handle().clone(), smoke.clone());
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(60));
                        if smoke.fail(format_args!("timeout")) {
                            handle.exit(1);
                        }
                    });
                }
                Ok(())
            };
            setup().inspect_err(|_| {
                if let Some(smoke) = &smoke {
                    smoke.fail(format_args!("setup"));
                }
            })
        })
        .build(context)?;

    let events = move |app: &AppHandle, event: RunEvent| match event {
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
        RunEvent::Opened { urls } => {
            if let Some(state) = app.try_state::<AppState>() {
                #[cfg(target_os = "ios")]
                ios::opened(app.clone(), state.pending.clone(), urls);
                #[cfg(not(target_os = "ios"))]
                for url in urls {
                    state.pending.url(url.as_str());
                }
            }
            #[cfg(desktop)]
            focus_main(app);
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => focus_main(app),
        #[cfg(target_os = "macos")]
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::CloseRequested { api, .. },
            ..
        } if label == "preferences" => {
            // 原生红灯也要等最后的偏好落盘。前端尚未挂载时直接关闭。
            if let Some(window) = app.get_webview_window(&label)
                && window.eval("if (window.dispatchEvent(new Event('chimera-close', {cancelable:true}))) window.chimeraInvoke('desktop_window', {action:'close'})").is_ok()
            {
                api.prevent_close();
            }
        }
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Destroyed,
            ..
        } if label == MAIN => {
            #[cfg(target_os = "macos")]
            if let Some(preferences) = app.get_webview_window("preferences") {
                let _ = preferences.close();
            }
            AppState::reset_main(app);
            if let Some(smoke) = &smoke_events
                && smoke.fail(format_args!("window-destroyed"))
            {
                app.exit(1);
            }
        }
        RunEvent::Exit => {
            if let Some(state) = app.try_state::<AppState>()
                && !state.session_writes.drain(Duration::from_secs(1))
            {
                eprintln!("退出时会话写入超时");
            }
            if let Some(smoke) = &smoke_events {
                smoke.fail(format_args!("event-loop-exit"));
            }
        }
        _ => {}
    };
    #[cfg(feature = "smoke")]
    if let Some(smoke) = smoke {
        let code = app.run_return(events);
        smoke.fail(format_args!("event-loop-return"));
        anyhow::ensure!(
            code == 0 && smoke.passed(),
            "冒烟未通过（事件循环退出码 {code}）"
        );
        return Ok(());
    }
    app.run(events);
    Ok(())
}
