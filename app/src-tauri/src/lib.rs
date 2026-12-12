//! Chimera 的 Tauri 宿主。

mod book;
mod commands;
mod open_requests;
mod protocol;
mod search;
include!("command_names.rs");

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use chimera_locator::BookId;
use chimera_store::Store;
use serde::Serialize;
use tauri::http::HeaderMap;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{App, AppHandle, Manager, RunEvent, WebviewWindowBuilder};
use url::Url;

use crate::open_requests::OpenRequests;
use crate::protocol::{Sessions, WorkerQueue, random_token};

const SCHEMA_VERSION: u32 = 1;
const MAIN: &str = "main";
const IPC_HEADER: &str = "x-chimera-main";
const APP_ORIGIN: &str = if cfg!(any(windows, target_os = "android")) {
    "http://tauri.localhost"
} else {
    "tauri://localhost"
};
const MAX_LINK: usize = 16 * 1024;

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

#[derive(Clone)]
struct AppState {
    store: Arc<Store>,
    db_path: Option<PathBuf>,
    library_writes: Arc<Mutex<()>>,
    index_root: PathBuf,
    v1_dir: Option<PathBuf>,
    sessions: Arc<Sessions>,
    jobs: Arc<search::Jobs>,
    pending: Arc<OpenRequests>,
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
        let db_path = if smoke.is_some() {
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
        Ok(Self {
            store: Arc::new(store),
            db_path,
            library_writes: Arc::new(Mutex::new(())),
            index_root,
            v1_dir,
            sessions,
            jobs: Arc::new(search::Jobs::default()),
            pending,
            smoke,
        })
    }

    fn save_book(&self, mut book: chimera_store::Book) -> ApiResult<chimera_store::Book> {
        let _guard = self.library_writes.lock().map_err(|_| ApiError::Internal)?;
        if let Some(saved) = self
            .store
            .books()?
            .into_iter()
            .find(|saved| saved.id == book.id)
        {
            book.added_at = saved.added_at;
            book.last_opened_at = book.last_opened_at.or(saved.last_opened_at);
        }
        self.store.upsert_book(&book)?;
        Ok(book)
    }

    fn remove_book(&self, book: &BookId) -> ApiResult<()> {
        let _guard = self.library_writes.lock().map_err(|_| ApiError::Internal)?;
        // 现有 Store 没有删除方法；此处沿用其迁移定义的外键级联。
        let path = self.db_path.as_deref().ok_or(ApiError::Forbidden)?;
        let remove = || -> rusqlite::Result<()> {
            let conn = rusqlite::Connection::open_with_flags(
                path,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
            )?;
            conn.busy_timeout(Duration::from_secs(5))?;
            conn.pragma_update(None, "foreign_keys", true)?;
            conn.execute("DELETE FROM books WHERE id = ?1", [book.as_str()])?;
            Ok(())
        };
        remove().map_err(|_| ApiError::Storage)
    }
}

struct Smoke {
    a: PathBuf,
    b: PathBuf,
    benchmark: Option<PathBuf>,
}

impl Smoke {
    fn from_env() -> Option<Arc<Self>> {
        if !cfg!(debug_assertions)
            || std::env::var_os("CHIMERA_SMOKE").as_deref() != Some("1".as_ref())
        {
            return None;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/chm-built/chmcmd");
        Some(Arc::new(Self {
            a: root.join("cross-book-a.chm"),
            b: root.join("cross-book-b.chm"),
            benchmark: env_path("CHIMERA_BENCHMARK_CHM").filter(|path| path.is_file()),
        }))
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn is_shell_url(url: &Url) -> bool {
    let candidate = url.as_str().split(['?', '#']).next();
    candidate
        .is_some_and(|value| matches!(value.strip_prefix(APP_ORIGIN), Some("/" | "/index.html")))
}

fn ipc_authorized(label: &str, headers: &HeaderMap, secret: &str) -> bool {
    let mut values = headers.get_all(IPC_HEADER).iter();
    label == MAIN
        && values
            .next()
            .is_some_and(|value| value.as_bytes() == secret.as_bytes())
        && values.next().is_none()
}

fn initialization_script(secret: &str, smoke: bool) -> String {
    format!(
        r#"(() => {{
            if (window !== window.top || location.protocol + "//" + location.host !== "{APP_ORIGIN}"
                || !["/", "/index.html"].includes(location.pathname)) return;
            Object.defineProperty(window, "chimeraInvoke", {{
                value: (command, args = {{}}) => window.__TAURI_INTERNALS__.invoke(
                    command, args, {{ headers: {{ "{IPC_HEADER}": "{secret}" }} }}
                )
            }});
            Object.defineProperty(window, "chimeraSmokeEnabled", {{ value: {smoke} }});
        }})();"#
    )
}

fn focus_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// 启动应用及其本地协议工作线程。
pub fn run() -> anyhow::Result<()> {
    let sessions = Arc::new(Sessions::default());
    let pending = Arc::new(OpenRequests::default());
    let smoke = Smoke::from_env();
    let workers = WorkerQueue::start(sessions.clone(), smoke.is_some())?;
    let secret = random_token()?;
    let script = initialization_script(&secret, smoke.is_some());

    macro_rules! handler {
        ($($name:ident),*) => { tauri::generate_handler![$(commands::$name),*] };
    }
    let invoke: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = app_commands!(handler);
    let builder = tauri::Builder::default();

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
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
            .plugin(tauri_plugin_window_state::Builder::default().build())
    };

    let app = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .register_asynchronous_uri_scheme_protocol("chm", move |context, request, responder| {
            workers.submit(context.webview_label(), request, responder);
        })
        .invoke_handler(move |request| {
            if !ipc_authorized(
                request.message.webview_ref().label(),
                request.message.headers(),
                &secret,
            ) {
                request.resolver.reject(ApiError::Forbidden);
                return true;
            }
            invoke(request)
        })
        .setup(move |app| {
            let state = AppState::setup(app, sessions.clone(), pending.clone(), smoke.clone())?;
            let cwd = std::env::current_dir()?;
            state.pending.args(std::env::args_os().skip(1), &cwd);
            app.manage(state);
            let config = app
                .config()
                .app
                .windows
                .iter()
                .find(|window| window.label == MAIN)
                .context("缺少主窗口配置")?;
            let page_load = sessions.clone();
            WebviewWindowBuilder::from_config(app, config)?
                .initialization_script(script)
                .on_navigation(move |url| {
                    is_shell_url(url) || Sessions::allows_navigation(url.as_str())
                })
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_page_load(move |_, payload| {
                    if payload.event() == PageLoadEvent::Started && is_shell_url(payload.url()) {
                        page_load.clear();
                    }
                })
                .build()?;
            if smoke.is_some() {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(30));
                    println!("CHIMERA_SMOKE FAIL timeout");
                    handle.exit(1);
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!())?;

    app.run(|app, event| match event {
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "android"))]
        RunEvent::Opened { urls } => {
            if let Some(state) = app.try_state::<AppState>() {
                for url in urls {
                    state.pending.url(&url);
                }
            }
            focus_main(app);
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => focus_main(app),
        RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::Destroyed,
            ..
        } if label == MAIN => {
            app.state::<AppState>().sessions.clear();
        }
        _ => {}
    });
    Ok(())
}
