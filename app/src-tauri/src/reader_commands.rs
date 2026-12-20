//! 仅供现有 invoke_handler 在主窗口授权通过后调用。只向移动端本地 main 追加权限。
//! Tauri 的异步命令宏会推迟参数提取；这里同步取得原窗口许可，后台才等待和响应。
//!
//! 移动端接入顺序：
//! 1. 移动宿主用 AppState 的同一 Arc<Sessions> 管理一份 Dispatch。
//!    主窗口重载先撤销旧租约，等后台 clear 和原生移除确认完成。预检开始即固定新窗口代次。
//!    原生视图线程借用唯一 Runtime<Native<P>>，核对隔离、离线规则、固定父页信道及随包
//!    bridge 后用原代次调用 ready。投递闭包只入队，原 owner 在视图线程消费 Task::run。
//!    原生时钟独立驱动 tick；退出时等 destroyed，后台 join 完成后才重建。
//! 2. 在 lib.rs 的 invoke_handler 已拒绝未授权请求后、调用原 invoke(request) 前，
//!    同步将请求交给 handle。None 表示已接手，Some 原样交回原分发器。首次捕获不能
//!    推迟到异步任务中。这里只核对 main 和会话归属，沿用上游授权，不另存密钥。
//! 3. 仅上述安装和本代预检均已成功，才可在可信本地 main 的顶层初始化脚本内、UI 启动前，
//!    通过 Object.defineProperty 给 window 定义值为数字 1 的 chimeraNativeReader
//!    自有属性（不可写、不可配置）。UI 仅启动时读取一次。未安装或未就绪时省略，
//!    不在书页、固定父页、子帧或其他窗口定义，也不能只凭 feature 或平台名称设置。

use crate::protocol::mobile::runtime::dispatch::{Pending, Request};
use crate::{ApiError, ApiResult, AppState, MAIN, Sessions};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Arc;
use tauri::Manager;
use tauri::ipc::{Invoke, InvokeBody, Response};

pub(crate) use crate::protocol::mobile::runtime::dispatch::Dispatch;

#[cfg(test)]
mod tests;

#[cfg(chimera_mobile_reader)]
impl Dispatch {
    pub(crate) fn reset(&self, state: &AppState) -> bool {
        if !self.owns(&state.sessions) {
            return false;
        }
        let state = state.clone();
        self.clear(move || state.reset_window());
        true
    }
}

// serde 也能把位置数组解成结构体。线格式只允许 overlays 使用数组。
// 在复制到有界队列之前限制字符串总量，容纳 512 Ki UTF-16 的主题和定位引用。
fn shape(value: &Value, budget: &mut usize) -> bool {
    match value {
        Value::Array(_) => false,
        Value::Object(fields) => fields.iter().all(|(key, value)| match key.as_str() {
            "overlays" => value
                .as_array()
                .is_some_and(|v| v.len() <= 16 && v.iter().all(|r| shape(r, budget))),
            // serde 的单元枚举也接受 {"next":null} 等外部标签。
            "kind" | "type" | "direction" => value.is_string() && shape(value, budget),
            _ => shape(value, budget),
        }),
        Value::String(text) => match budget.checked_sub(text.len()) {
            Some(remaining) => {
                *budget = remaining;
                true
            }
            None => false,
        },
        _ => true,
    }
}

fn parse<T: DeserializeOwned>(body: &InvokeBody) -> ApiResult<T> {
    let InvokeBody::Json(Value::Object(fields)) = body else {
        return Err(ApiError::InvalidInput);
    };
    let mut budget = 2 * 1024 * 1024;
    let request = fields
        .get("request")
        .filter(|value| fields.len() == 1 && value.is_object() && shape(value, &mut budget))
        .ok_or(ApiError::InvalidInput)?;
    T::deserialize(request).map_err(|_| ApiError::InvalidInput)
}

struct Command<'a> {
    label: &'a str,
    sessions: &'a Arc<Sessions>,
    reader: Option<&'a Dispatch>,
    body: &'a InvokeBody,
}

impl Command<'_> {
    fn submit<T: DeserializeOwned>(self, wrap: fn(T) -> Request) -> ApiResult<Pending> {
        if self.label != MAIN {
            return Err(ApiError::Forbidden);
        }
        let reader = self
            .reader
            .filter(|d| d.owns(self.sessions))
            .ok_or(ApiError::ContentUnavailable)?;
        reader.submit(|| parse(self.body).map(wrap))
    }
}

/// 挂载只在固定父页 attached 后返回预留身份。
fn reader_mount(call: Command<'_>) -> ApiResult<Pending> {
    call.submit(Request::Mount)
}

/// 更新的回执不替代原生布局确认。
fn reader_update(call: Command<'_>) -> ApiResult<Pending> {
    call.submit(Request::Update)
}

/// 单飞轮询属于窗口，无活动书页时仍可处理系统返回和保存。
fn reader_poll(call: Command<'_>) -> ApiResult<Pending> {
    call.submit(Request::Poll)
}

/// 只有原生移除确认后才返回卸载结果。
fn reader_unmount(call: Command<'_>) -> ApiResult<Pending> {
    call.submit(Request::Unmount)
}

fn handler(name: &str) -> Option<fn(Command<'_>) -> ApiResult<Pending>> {
    match name {
        "reader_mount" => Some(reader_mount),
        "reader_update" => Some(reader_update),
        "reader_poll" => Some(reader_poll),
        "reader_unmount" => Some(reader_unmount),
        _ => None,
    }
}

/// 仅用于已有授权检查之后。其余命令原样交还原分发器，不保存或转发 IPC 头。
#[cfg_attr(test, allow(dead_code))] // 测试不创建真实 WebView，直接驱动下层四个处理函数。
pub(crate) fn handle(invoke: Invoke) -> Option<Invoke> {
    let Some(handler) = handler(invoke.message.command()) else {
        return Some(invoke);
    };
    let window = invoke.message.webview_ref();
    let Some(state) = window.try_state::<AppState>() else {
        invoke.resolver.reject(ApiError::ContentUnavailable);
        return None;
    };
    let reader = window.try_state::<Dispatch>();
    let result = handler(Command {
        label: window.label(),
        sessions: &state.sessions,
        reader: reader.as_deref(),
        body: invoke.message.payload(),
    });
    match result {
        Ok(pending) => {
            tauri::async_runtime::spawn_blocking(move || {
                pending.finish(|result| match result {
                    Ok(json) => invoke.resolver.resolve(Response::new(json)),
                    Err(error) => invoke.resolver.reject(error),
                });
            });
        }
        Err(error) => invoke.resolver.reject(error),
    }
    None
}

/// 仅由本地 main 完成加载时触发。后台等撤销完成，不在视图线程轮询锁。
#[cfg(chimera_mobile_reader)]
pub(crate) fn connect(webview: tauri::WebviewWindow) {
    use crate::protocol::mobile::runtime::native;
    let sessions = webview.state::<AppState>().sessions.clone();
    let dispatch = webview.state::<Dispatch>().inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        for _ in 0..100 {
            if let Ok(generation) = dispatch.preflight_generation() {
                #[cfg(target_os = "android")]
                native::android::connect(webview, sessions, dispatch, generation);
                #[cfg(target_os = "ios")]
                native::ios::connect(webview, sessions, dispatch, generation);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
}
