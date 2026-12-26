//! 只允许按已保存的服务列举模型，或用固定探测正文调用其中一个模型。
//! 诊断不创建对话、不申请来源授权，也不向 WebView 交付上游原文。
use super::*;
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

const MAX_MODELS: usize = 1024;
const MAX_PAGES: usize = 8;
const PAGE_BYTES: usize = 4 * 1024 * 1024;
const PROBE_BYTES: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Diagnostic {
    id: String,
    revision: String,
    model: Option<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Report {
    Models {
        status: u16,
        models: Vec<String>,
        truncated: bool,
    },
    Test {
        status: u16,
        ok: bool,
    },
}

fn parse(command: &str, body: &Value) -> ApiResult<Diagnostic> {
    let req = Diagnostic::deserialize(body).map_err(|_| ApiError::InvalidInput)?;
    match command {
        "ai_models_list" if body.is_object() && body.get("model").is_none() => Ok(req),
        "ai_model_test" if body.is_object() && req.model.is_some() => Ok(req),
        _ => Err(ApiError::InvalidInput),
    }
}

pub(crate) fn ai_diagnostic(invoke: tauri::ipc::Invoke) {
    use tauri::{Manager, ipc::InvokeBody};
    let state = invoke
        .message
        .webview_ref()
        .state::<AppState>()
        .inner()
        .clone();
    let epoch = match state.sessions.network.epoch() {
        Ok(epoch) => epoch,
        Err(error) => return invoke.resolver.reject(error),
    };
    let InvokeBody::Json(body) = invoke.message.payload() else {
        invoke.resolver.reject(ApiError::InvalidInput);
        return;
    };
    let Ok(req) = parse(invoke.message.command(), body) else {
        invoke.resolver.reject(ApiError::InvalidInput);
        return;
    };
    tauri::async_runtime::spawn(async move {
        match run(&state, req, epoch).await {
            Ok(report) => invoke.resolver.resolve(report),
            Err(error) => invoke.resolver.reject(error),
        }
    });
}

struct Registration<'a> {
    network: &'a Network,
    id: String,
    slot: Arc<Slot>,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.network
            .finish(&self.id, &self.slot, ApiError::RequestExpired);
    }
}

async fn run(state: &AppState, req: Diagnostic, epoch: Epoch) -> ApiResult<Report> {
    let network = &state.sessions.network;
    let id = new_id();
    let (slot, _) = network.register(&id, epoch, &[])?;
    let registration = Registration { network, id, slot };
    let id = registration.id.clone();
    let work = async {
        let s = state.clone();
        let (p, key, body) = blocking(move || {
            let p = target(&s, &id, epoch, &req.id, &req.revision, false)?;
            reject_token(&s, &p.input.base_url)?;
            let body = req
                .model
                .as_deref()
                .map(|model| probe(&p, model))
                .transpose()?;
            if let Some(text) = &body {
                reject_token(&s, text)?;
            }
            let (p, key) = read_credential(&s, &id, epoch, p)?;
            Ok((p, key, body))
        })
        .await?;
        let verify = || {
            let (s, rid, pid, revision) = (
                state.clone(),
                registration.id.clone(),
                p.id.clone(),
                p.revision.clone(),
            );
            blocking(move || target(&s, &rid, epoch, &pid, &revision, false).map(|_| ()))
        };
        let endpoint = p.input.endpoint;
        let path = if body.is_some() {
            endpoint.path()
        } else {
            "models"
        };
        let base = endpoint_url(&p, path)?;
        let mut url = base.clone();
        let mut models = Vec::new();
        let mut seen = HashSet::new();
        let mut cursors = HashSet::new();
        let mut remaining = RESPONSE;
        for page in 1..=MAX_PAGES {
            reject_token(state, url.as_str())?;
            let send = request_builder(
                state.clone(),
                url,
                endpoint,
                key.as_ref(),
                body.clone().map(Into::into),
                verify,
            )
            .await?;
            let response = send_request(send).await?;
            checked_headers(&response, key.as_ref())?;
            let status = response.status();
            let success = status.is_success();
            let status = status.as_u16();
            // 非成功响应只取状态码，服务器的错误信息可能含有凭据。
            let value = if success {
                let limit = if body.is_some() {
                    PROBE_BYTES
                } else {
                    PAGE_BYTES
                };
                read_json(response, key.as_ref(), &mut remaining, limit).await?
            } else {
                Value::Null
            };
            verify().await?;
            if body.is_some() {
                return Ok(Report::Test {
                    status,
                    ok: success && usable(endpoint, &value),
                });
            }
            if !success {
                return Ok(Report::Models {
                    status,
                    models: vec![],
                    truncated: false,
                });
            }
            let rows = model_rows(&value)?;
            let mut truncated = false;
            for row in rows {
                let Some(name) = model_id(row) else { continue };
                if !seen.insert(name.to_owned()) {
                    continue;
                }
                if models.len() == MAX_MODELS {
                    truncated = true;
                    break;
                }
                models.push(name.to_owned());
            }
            let more = value["has_more"] == true || value["hasMore"] == true;
            // 仅接受固定键的游标。不能把上游返回的 URL 当作请求目标。
            let cursor = if more {
                value["last_id"].as_str().map(|id| {
                    (
                        if endpoint == Endpoint::Messages {
                            "after_id"
                        } else {
                            "after"
                        },
                        id,
                    )
                })
            } else {
                value["nextPageToken"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|s| ("pageToken", s))
            };
            if !truncated
                && models.len() < MAX_MODELS
                && page < MAX_PAGES
                && let Some((param, cursor)) = cursor
                && safe_id(cursor)
                && cursors.insert(cursor.to_owned())
            {
                url = base.clone();
                url.query_pairs_mut().append_pair(param, cursor);
                continue;
            }
            truncated |= more
                || cursor.is_some()
                || !value["next"].is_null()
                || !value["next_cursor"].is_null();
            return Ok(Report::Models {
                status,
                models,
                truncated,
            });
        }
        Err(ApiError::Internal)
    };
    tokio::select! {
        biased;
        reason = registration.slot.stopped() => Err(reason),
        result = timeout(TOTAL, work) => result.map_err(|_| ApiError::Timeout)?,
    }
}

async fn read_json(
    mut response: reqwest::Response,
    key: Option<&Secret>,
    remaining: &mut usize,
    limit: usize,
) -> ApiResult<Value> {
    let limit = limit.min(*remaining);
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(ApiError::ResponseTooLarge);
    }
    let mut bytes = Vec::new();
    let mut filter = EchoFilter::new(key);
    while let Some(chunk) = timeout(IDLE, response.chunk())
        .await
        .map_err(|_| ApiError::Timeout)?
        .map_err(|_| ApiError::StreamError)?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(ApiError::ResponseTooLarge);
        }
        for part in chunk.chunks(CHUNK) {
            filter.filter(part)?;
        }
        bytes.extend_from_slice(&chunk);
    }
    *remaining -= bytes.len();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    // JSON 转义可把同一密钥拆成多段，解码后再检查一次。
    if let Some(key) = key
        && echoes(&value, key.as_str())
    {
        return Err(ApiError::StreamError);
    }
    Ok(value)
}

fn echoes(value: &Value, key: &str) -> bool {
    match value {
        Value::String(s) => {
            s.contains(key)
                || (s.contains('%')
                    && percent_encoding::percent_decode_str(s)
                        .decode_utf8_lossy()
                        .contains(key))
        }
        Value::Array(a) => a.iter().any(|v| echoes(v, key)),
        Value::Object(o) => o
            .iter()
            .any(|(name, v)| name.contains(key) || echoes(v, key)),
        _ => false,
    }
}

fn no_error(value: &Value) -> bool {
    value["error"].is_null()
        && value["errors"].is_null()
        && value["type"] != "error"
        && value["success"] != false
        && value["ok"] != false
        && value["error_code"].is_null()
        && !["code", "status", "status_code"].iter().any(|name| {
            let field = &value[*name];
            field
                .as_u64()
                .or_else(|| field.as_str()?.parse().ok())
                .is_some_and(|n| n >= 400)
        })
        && !matches!(
            value["status"].as_str(),
            Some("failed" | "error" | "cancelled" | "canceled" | "queued" | "in_progress")
        )
}

fn model_rows(value: &Value) -> ApiResult<&[Value]> {
    if !no_error(value) {
        return Err(ApiError::StreamError);
    }
    value["data"]
        .as_array()
        .or_else(|| value["models"].as_array())
        .or_else(|| value.as_array())
        .map(Vec::as_slice)
        .ok_or(ApiError::StreamError)
}

fn safe_id(id: &str) -> bool {
    if id.trim().is_empty() || id.chars().any(char::is_control) || id.chars().count() > 200 {
        return false;
    }
    let lower = percent_encoding::percent_decode_str(id)
        .decode_utf8_lossy()
        .to_ascii_lowercase();
    // 常见密钥前缀只匹配词首，避免误删 task-model 一类合法名称。
    if lower
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .any(|word| word.starts_with("sk-") || word.starts_with("sk_") || word.starts_with("aiza"))
    {
        return false;
    }
    ![
        "bearer ",
        "authorization:",
        "x-api-key",
        "api_key=",
        "api-key=",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

fn model_id(row: &Value) -> Option<&str> {
    let id = row
        .as_str()
        .or_else(|| row["id"].as_str())
        .or_else(|| row["name"].as_str())
        .or_else(|| row["model"].as_str())?;
    safe_id(id).then(|| id.trim())
}

fn probe(p: &Provider, model: &str) -> ApiResult<String> {
    let model = p
        .input
        .models
        .iter()
        .find(|item| !model.is_empty() && item.id == model)
        .ok_or(ApiError::EndpointDenied)?
        .id
        .as_str();
    const PROMPT: &str = "Reply OK";
    let messages = json!([{"role":"user","content":PROMPT}]);
    let body = match p.input.endpoint {
        Endpoint::Responses => {
            json!({"model":model,"input":PROMPT,"max_output_tokens":16,"store":false})
        }
        Endpoint::Messages => json!({"model":model,"messages":messages,"max_tokens":16}),
        Endpoint::Chat => {
            let name = model
                .rsplit('/')
                .next()
                .unwrap_or(model)
                .to_ascii_lowercase();
            let modern = p.host == "api.openai.com"
                || name.starts_with("gpt-")
                || name
                    .strip_prefix('o')
                    .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()));
            let parameter = if modern {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            json!({"model":model,"messages":messages,(parameter):16})
        }
    };
    Ok(body.to_string())
}

fn text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn usable(endpoint: Endpoint, value: &Value) -> bool {
    if !no_error(value) {
        return false;
    }
    match endpoint {
        Endpoint::Chat => {
            let choice = &value["choices"][0];
            let msg = &choice["message"];
            no_error(choice)
                && no_error(msg)
                && msg["role"] == "assistant"
                && (choice["finish_reason"].is_null()
                    || matches!(choice["finish_reason"].as_str(), Some("stop" | "length")))
                && (text(&msg["content"])
                    || (choice["finish_reason"] == "length"
                        && (text(&msg["reasoning_content"])
                            || text(&msg["reasoning"])
                            || value["usage"]["completion_tokens_details"]["reasoning_tokens"]
                                .as_u64()
                                .is_some_and(|n| n > 0))))
        }
        Endpoint::Responses => {
            let Some(output) = value["output"].as_array() else {
                return false;
            };
            let limited = value["status"] == "incomplete"
                && value["incomplete_details"]["reason"] == "max_output_tokens";
            (limited || value["status"] == "completed")
                && (output.iter().any(|item| {
                    item["type"] == "message"
                        && item["role"] == "assistant"
                        && no_error(item)
                        && item["content"].as_array().is_some_and(|blocks| {
                            blocks
                                .iter()
                                .any(|b| b["type"] == "output_text" && text(&b["text"]))
                        })
                }) || (limited
                    && value["usage"]["output_tokens_details"]["reasoning_tokens"]
                        .as_u64()
                        .is_some_and(|n| n > 0)))
        }
        Endpoint::Messages => {
            value["type"] == "message"
                && value["role"] == "assistant"
                && (value["stop_reason"].is_null()
                    || matches!(
                        value["stop_reason"].as_str(),
                        Some("end_turn" | "max_tokens" | "stop_sequence")
                    ))
                && value["content"].as_array().is_some_and(|blocks| {
                    blocks
                        .iter()
                        .any(|b| b["type"] == "text" && text(&b["text"]))
                })
        }
    }
}
