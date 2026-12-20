//! 只保存每个 WKURLSchemeTask 的等待端和弱流。注册表授权始终由 Source 复核。
use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::task::Poll as Read;
use tauri::http::StatusCode;

struct Task {
    pending: Arc<Mutex<Pending>>,
    stream: Stream,
}

static TASKS: Mutex<BTreeMap<Key, Task>> = Mutex::new(BTreeMap::new());

pub(super) fn discard(binding: Binding) {
    if let Ok(mut tasks) = TASKS.lock() {
        tasks.retain(|key, _| key.binding() != binding);
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    method: String,
    uri: String,
    range: Option<String>,
}

fn headers(response: Response<()>, out: &mut [u8]) -> Option<i32> {
    let headers = response
        .headers()
        .iter()
        .map(|(name, value)| Some((name.as_str(), value.to_str().ok()?)))
        .collect::<Option<BTreeMap<_, _>>>()?;
    abi::encode(
        serde_json::json!({"status":response.status().as_u16(),"headers":headers}),
        out,
    )
}

fn submit(key: Key, req: Request, out: &mut [u8]) -> Option<i32> {
    let response = with_host(|host| {
        let source = host
            .native_port()
            .source(key.binding())
            .ok_or(UNAVAILABLE)?;
        Ok(source.submit(key.number, &req.method, &req.uri, req.range.as_deref()))
    })
    .ok()
    .unwrap_or(Err(StatusCode::FORBIDDEN));
    match response {
        Ok((pending, stream)) => {
            TASKS.lock().ok()?.insert(
                key,
                Task {
                    pending: Arc::new(Mutex::new(pending)),
                    stream,
                },
            );
            Some(0)
        }
        Err(status) => headers(crate::protocol::empty(status).map(|_| ()), out),
    }
}

pub(super) fn call(key: Key, op: u32, bytes: &mut [u8], len: usize) -> Option<i32> {
    if op == 21 {
        if abi::is_main() {
            return None;
        }
        let pending = TASKS.lock().ok()?.get(&key)?.pending.clone();
        // 等待期间只保留通知接收端，不持有表锁、流或服务。
        pending
            .try_lock()
            .ok()?
            .wait_ready(Duration::from_secs(5))
            .ok()?;
        return Some(0);
    }
    if !abi::is_main() || key.number == 0 {
        return None;
    }
    if op == 20 {
        return submit(key, serde_json::from_slice(&bytes[..len]).ok()?, bytes);
    }
    let mut tasks = TASKS.lock().ok()?;
    match op {
        22 => {
            let response = tasks.get(&key)?.stream.claim_head()?;
            drop(tasks);
            headers(response, bytes)
        }
        23 => match tasks.get(&key)?.stream.read_chunk(bytes)? {
            Read::Pending => Some(abi::PENDING),
            Read::Ready(n) => i32::try_from(n).ok(),
        },
        24 | 25 => {
            let task = tasks.remove(&key);
            drop(tasks);
            if op == 24
                && let Some(task) = task
            {
                task.stream.cancel();
            }
            Some(0)
        }
        _ => None,
    }
}
