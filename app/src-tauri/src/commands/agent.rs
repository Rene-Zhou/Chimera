//! 问答 IPC。短锁保护配置事务，凭据按提供方独立串行写入。
mod credentials;
mod network;
#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod tests;
mod tools;
mod vault_work;

use super::{Sitemap, blocking};
use crate::{ApiError, ApiResult, AppState, SCHEMA_VERSION};
use chimera_store::agent as db;
use credentials::{Secret, Vault};
pub(crate) use network::*;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use tauri::{State, WebviewWindow};
pub(crate) use tools::*;
use url::Url;

pub(crate) struct Agent {
    #[cfg(test)]
    before_body: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(test)]
    resolving: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    gate: Mutex<()>,
    work: Arc<vault_work::Work>,
    vault: Arc<dyn Vault>,
}

impl Default for Agent {
    fn default() -> Self {
        Self::new(Arc::new(credentials::System))
    }
}
impl Agent {
    fn new(vault: Arc<dyn Vault>) -> Self {
        Self {
            #[cfg(test)]
            before_body: Default::default(),
            #[cfg(test)]
            resolving: Default::default(),
            gate: Mutex::new(()),
            work: Default::default(),
            vault,
        }
    }
    fn lock(&self) -> ApiResult<std::sync::MutexGuard<'_, ()>> {
        self.gate.lock().map_err(|_| ApiError::Internal)
    }
}

#[derive(Deserialize, Serialize, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Endpoint {
    Chat,
    Responses,
    Messages,
}
impl Endpoint {
    fn name(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Responses => "responses",
            Self::Messages => "messages",
        }
    }
    fn path(self) -> &'static str {
        match self {
            Self::Chat => "chat/completions",
            _ => self.name(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ProviderInput {
    name: String,
    endpoint: Endpoint,
    base_url: String,
    model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    preset: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Provider {
    revision: String,
    origin: String,
    key_status: KeyStatus,
    id: String,
    #[serde(flatten)]
    input: ProviderInput,
    host: String,
    insecure: bool,
    has_key: bool,
}
#[derive(Clone, Copy, Serialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
enum KeyStatus {
    Present,
    Missing,
    Unavailable,
    Pending,
}

impl Provider {
    fn status(&mut self, status: KeyStatus) {
        self.key_status = status;
        self.has_key = status == KeyStatus::Present;
    }
    fn new(id: String, mut input: ProviderInput) -> ApiResult<Self> {
        let raw = &input.base_url;
        let invalid = ApiError::InvalidInput;
        if input.name.trim().is_empty()
            || input.name.chars().count() > 80
            || input.model.trim().is_empty()
            || input.model.chars().count() > 200
            || input
                .preset
                .as_ref()
                .is_some_and(|v| v.len() > 64 || !v.is_ascii())
            || raw.len() > crate::MAX_LINK
            || raw.contains(['\\', '?', '#'])
            || raw.chars().any(|c| c.is_whitespace() || c.is_control())
            || raw
                .split_once("://")
                .and_then(|(_, rest)| rest.split('/').next())
                .is_none_or(|a| a.is_empty() || a.contains('@'))
        {
            return Err(invalid);
        }
        let url = Url::parse(raw).map_err(|_| invalid)?;
        if !matches!(url.scheme(), "https" | "http")
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port() == Some(0)
        {
            return Err(invalid);
        }
        let insecure = url.scheme() == "http";
        if insecure && network::literal(&url).is_some_and(|ip| !network::local(ip)) {
            return Err(ApiError::EndpointDenied);
        }
        let host = url[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
        input.base_url = url.as_str().trim_end_matches('/').to_owned();
        Ok(Self {
            revision: String::new(),
            origin: url.origin().ascii_serialization(),
            key_status: KeyStatus::Unavailable,
            id,
            input,
            host,
            insecure,
            has_key: false,
        })
    }
    fn account(&self) -> ApiResult<String> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        use sha2::{Digest, Sha256};
        Ok(format!(
            "{}-{}",
            self.id,
            URL_SAFE_NO_PAD.encode(Sha256::digest(self.origin.as_bytes()))
        ))
    }
    fn load((p, revision): (db::Provider, String)) -> ApiResult<Self> {
        let endpoint = match p.endpoint.as_str() {
            "chat" => Endpoint::Chat,
            "responses" => Endpoint::Responses,
            "messages" => Endpoint::Messages,
            _ => return Err(ApiError::Storage),
        };
        let mut provider = Self::new(
            p.id,
            ProviderInput {
                name: p.name,
                endpoint,
                base_url: p.base_url,
                model: p.model,
                preset: p.preset,
            },
        )?;
        provider.revision = revision;
        Ok(provider)
    }
}

fn provider(state: &AppState, id: &str) -> ApiResult<Provider> {
    Provider::load(
        state
            .store
            .ai_provider_snapshots()?
            .into_iter()
            .find(|(p, _)| p.id == id)
            .ok_or(ApiError::ProviderNotConfigured)?,
    )
}

#[derive(Serialize)]
pub(crate) struct Config {
    schema_version: u32,
    #[serde(flatten)]
    settings: db::Settings,
    providers: Vec<Provider>,
}

fn snapshot(state: &AppState) -> ApiResult<Config> {
    let mut providers = Vec::new();
    for row in state.store.ai_provider_snapshots()? {
        let mut p = Provider::load(row)?;
        p.status(state.agent.work.cached(&p.account()?));
        providers.push(p);
    }
    Ok(Config {
        schema_version: SCHEMA_VERSION,
        settings: state.store.ai_settings()?,
        providers,
    })
}

pub(crate) fn retry_credentials(state: &AppState) {
    vault_work::cleanup(state)
}

fn config(state: &AppState) -> ApiResult<Config> {
    retry_credentials(state);
    let result = {
        let _lock = state.agent.lock()?;
        snapshot(state)?
    };
    vault_work::refresh(&state.agent, &result.providers);
    // 查询期间可能发生配置变更，不返回已经失效的设置和地址。
    let _lock = state.agent.lock()?;
    snapshot(state)
}

fn confirmed(state: &AppState, id: &str, revision: &str) -> ApiResult<Provider> {
    let p = provider(state, id)?;
    if p.revision != revision {
        return Err(ApiError::ProviderChanged);
    }
    Ok(p)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Patch {
    #[serde(default, deserialize_with = "boolean")]
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "super::present_note")]
    active_provider: Option<Option<String>>,
    #[serde(default, deserialize_with = "boolean")]
    confirm_before_send: Option<bool>,
}
fn boolean<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    bool::deserialize(d).map(Some)
}

fn configure(state: &AppState, patch: Patch) -> ApiResult<Config> {
    let _lock = state.agent.lock()?;
    if patch.enabled.is_none()
        && patch.active_provider.is_none()
        && patch.confirm_before_send.is_none()
    {
        return Err(ApiError::InvalidInput);
    }
    let mut settings = state.store.ai_settings()?;
    if let Some(enabled) = patch.enabled {
        settings.enabled = enabled;
    }
    if let Some(active) = patch.active_provider {
        if let Some(id) = &active {
            provider(state, id)?;
        }
        settings.active_provider = active;
    }
    if let Some(confirm) = patch.confirm_before_send {
        settings.confirm_before_send = confirm;
    }
    let mut result = snapshot(state)?;
    state.store.set_ai_settings(&settings)?;
    if result.settings.enabled != settings.enabled {
        state.sessions.network.enable_changed();
    }
    state.sessions.network.changed();
    result.settings = settings;
    Ok(result)
}

fn save(state: &AppState, id: Option<String>, input: ProviderInput) -> ApiResult<Provider> {
    let mut p = Provider::new(id.clone().unwrap_or_else(new_id), input)?;
    let lease = state.agent.work.reserve(p.id.clone())?;
    let old = id.as_deref().map(|id| provider(state, id)).transpose()?;
    let account = p.account()?;
    if let Some(old) = old.as_ref().filter(|old| old.origin != p.origin) {
        let previous = old.account()?;
        let vault = state.agent.vault.clone();
        // 系统调用超时后仍可能结束，只有按时收到清理确认的调用方才能提交配置。
        vault_work::mutate(lease.clone(), previous, KeyStatus::Missing, move |name| {
            vault.clear(name)
        })?;
        let _lock = state.agent.lock()?;
        confirmed(state, &p.id, &old.revision)?;
        p.status(KeyStatus::Missing);
        return commit_provider(state, p, account);
    }
    let _lock = state.agent.lock()?;
    if let Some(old) = old {
        confirmed(state, &p.id, &old.revision)?;
        p.status(state.agent.work.cached(&account));
    } else {
        if state.store.ai_provider_snapshots()?.len() >= 50 {
            return Err(ApiError::InvalidInput);
        }
        p.status(KeyStatus::Missing);
    }
    commit_provider(state, p, account)
}

fn commit_provider(state: &AppState, mut p: Provider, account: String) -> ApiResult<Provider> {
    let ProviderInput {
        name,
        endpoint,
        base_url,
        model,
        preset,
    } = &p.input;
    p.revision = state.store.save_ai_provider_revision(&db::Provider {
        id: p.id.clone(),
        name: name.clone(),
        endpoint: endpoint.name().into(),
        base_url: base_url.clone(),
        model: model.clone(),
        preset: preset.clone(),
    })?;
    state.sessions.network.changed();
    state.agent.work.remember(account, p.key_status);
    Ok(p)
}

fn remove(state: &AppState, id: &str) -> ApiResult<Config> {
    let mut result = {
        let _lock = state.agent.lock()?;
        let mut config = snapshot(state)?;
        let account = provider(state, id)?.account()?;
        state.store.retire_ai_provider(id, &account)?;
        state.sessions.network.changed();
        config.providers.retain(|p| p.id != id);
        config
    };
    if result.settings.active_provider.as_deref() == Some(id) {
        result.settings.active_provider = None;
    }
    retry_credentials(state);
    Ok(result)
}
fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

async fn change<T: Send + 'static>(
    window: WebviewWindow,
    state: &AppState,
    work: impl FnOnce(&AppState) -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    let state = state.clone();
    let result = blocking(move || work(&state)).await;
    #[cfg(target_os = "macos")]
    if result.is_ok() || matches!(result, Err(ApiError::CredentialPending)) {
        crate::desktop::notify_change(&window);
    }
    let _ = window;
    result
}

async fn credential_change<T: Send + 'static>(
    window: WebviewWindow,
    state: &AppState,
    id: Option<String>,
    work: impl FnOnce(&AppState) -> ApiResult<T> + Send + 'static,
) -> ApiResult<T> {
    let result = change(window.clone(), state, work).await;
    #[cfg(target_os = "macos")]
    if matches!(result, Err(ApiError::CredentialPending))
        && let Some(id) = id.as_deref()
    {
        use tauri::Manager;
        let app = window.app_handle().clone();
        state.agent.work.on_completion(
            id,
            Box::new(move || crate::desktop::notify_credentials(&app)),
        );
    }
    let _ = id;
    result
}

#[tauri::command]
pub(crate) async fn ai_config_get(state: State<'_, AppState>) -> ApiResult<Config> {
    let state = state.inner().clone();
    blocking(move || config(&state)).await
}
#[tauri::command]
pub(crate) async fn ai_config_set(
    window: WebviewWindow,
    state: State<'_, AppState>,
    patch: Patch,
) -> ApiResult<Config> {
    change(window, &state, move |s| configure(s, patch)).await
}
#[tauri::command]
pub(crate) async fn ai_provider_save(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: Option<String>,
    provider: ProviderInput,
) -> ApiResult<Provider> {
    credential_change(window, &state, id.clone(), move |s| save(s, id, provider)).await
}
#[tauri::command]
pub(crate) async fn ai_provider_remove(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<Config> {
    change(window, &state, move |s| remove(s, &id)).await
}

fn store_key(state: &AppState, id: &str, revision: &str, secret: Secret) -> ApiResult<()> {
    let lease = state.agent.work.reserve(id.to_owned())?;
    let p = confirmed(state, id, revision)?;
    let secret = secret.trimmed()?;
    let state = state.clone();
    vault_work::mutate(lease, p.account()?, KeyStatus::Present, move |name| {
        confirmed(&state, &p.id, &p.revision)?;
        state.agent.vault.set(name, &secret)
    })
}

#[tauri::command]
pub(crate) async fn ai_key_set(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
    revision: String,
    key: Secret,
) -> ApiResult<()> {
    credential_change(window, &state, Some(id.clone()), move |s| {
        store_key(s, &id, &revision, key)
    })
    .await
}
#[tauri::command]
pub(crate) async fn ai_key_clear(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<()> {
    credential_change(window, &state, Some(id.clone()), move |s| clear_key(s, &id)).await
}

fn clear_key(state: &AppState, id: &str) -> ApiResult<()> {
    let lease = state.agent.work.reserve(id.to_owned())?;
    let account = provider(state, id)?.account()?;
    let vault = state.agent.vault.clone();
    vault_work::mutate(lease, account, KeyStatus::Missing, move |name| {
        vault.clear(name)
    })
}

pub(crate) fn history_directory(root: &std::path::Path) -> ApiResult<std::path::PathBuf> {
    #[cfg(target_os = "android")]
    let root = credentials::android::no_backup_dir(root)?;
    let dir = root.join("agent-history");
    std::fs::create_dir_all(&dir).map_err(|_| ApiError::Storage)?;
    #[cfg(target_os = "ios")]
    credentials::apple::exclude_backup(&dir)?;
    Ok(dir)
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
#[derive(Serialize)]
pub(crate) struct HistoryList {
    epoch: String,
    items: Vec<db::Summary>,
}

fn list(history: &crate::LocalHistory) -> ApiResult<HistoryList> {
    let mut epoch = history.epoch.lock().map_err(|_| ApiError::Storage)?;
    Ok(HistoryList {
        epoch: epoch.get_or_insert_with(new_id).clone(),
        items: history.open()?.conversations()?,
    })
}

fn create(
    history: &crate::LocalHistory,
    epoch: &str,
    title: &str,
    scope: db::Scope,
) -> ApiResult<db::Summary> {
    let current = history.epoch.lock().map_err(|_| ApiError::Storage)?;
    if current.as_deref() != Some(epoch) {
        return Err(ApiError::HistoryCleared);
    }
    Ok(history
        .open()?
        .create_conversation(&new_id(), title, scope, now())?)
}

fn clear_history(history: &crate::LocalHistory) -> ApiResult<()> {
    let mut epoch = history.epoch.lock().map_err(|_| ApiError::Storage)?;
    history.open()?.clear_conversations()?;
    *epoch = Some(new_id());
    Ok(())
}

#[tauri::command]
pub(crate) async fn conversations_list(state: State<'_, AppState>) -> ApiResult<HistoryList> {
    let history = state.history.clone();
    blocking(move || list(&history)).await
}
#[tauri::command]
pub(crate) async fn conversation_create(
    state: State<'_, AppState>,
    epoch: String,
    title: String,
    scope: db::Scope,
) -> ApiResult<db::Summary> {
    if !db::valid_title(&title) {
        return Err(ApiError::InvalidInput);
    }
    let history = state.history.clone();
    blocking(move || create(&history, &epoch, &title, scope)).await
}
#[tauri::command]
pub(crate) async fn conversation_get(
    state: State<'_, AppState>,
    id: String,
    before: Option<i64>,
) -> ApiResult<db::Conversation> {
    if before.is_some_and(|n| !(1..=501).contains(&n)) {
        return Err(ApiError::InvalidInput);
    }
    let history = state.history.clone();
    blocking(move || {
        history
            .open()?
            .conversation_page(&id, before)?
            .ok_or(ApiError::NotFound)
    })
    .await
}
#[tauri::command]
pub(crate) async fn conversation_append(
    state: State<'_, AppState>,
    id: String,
    content: String,
) -> ApiResult<i64> {
    let state = state.inner().clone();
    blocking(move || append(&state, &id, &content)).await
}

fn append(state: &AppState, id: &str, content: &str) -> ApiResult<i64> {
    if content.len() > 1024 * 1024 {
        return Err(ApiError::InvalidInput);
    }
    reject_token(state, content)?;
    match state.history.open()?.append_message(id, content, now())? {
        db::Append::Missing => Err(ApiError::NotFound),
        db::Append::Full => Err(ApiError::InvalidInput),
        db::Append::Saved(seq) => Ok(seq),
    }
}
#[tauri::command]
pub(crate) async fn conversation_rename(
    state: State<'_, AppState>,
    id: String,
    title: String,
) -> ApiResult<()> {
    if !db::valid_title(&title) {
        return Err(ApiError::InvalidInput);
    }
    let history = state.history.clone();
    blocking(move || {
        history
            .open()?
            .rename_conversation(&id, &title, now())?
            .then_some(())
            .ok_or(ApiError::NotFound)
    })
    .await
}
#[tauri::command]
pub(crate) async fn conversation_remove(state: State<'_, AppState>, id: String) -> ApiResult<()> {
    let history = state.history.clone();
    blocking(move || {
        history
            .open()?
            .remove_conversation(&id)?
            .then_some(())
            .ok_or(ApiError::NotFound)
    })
    .await
}
#[tauri::command]
pub(crate) async fn conversations_clear(
    window: WebviewWindow,
    state: State<'_, AppState>,
) -> ApiResult<()> {
    change(window.clone(), &state, |s| clear_history(&s.history)).await?;
    #[cfg(target_os = "macos")]
    crate::desktop::notify_history_cleared(&window);
    Ok(())
}

// 凭证只含 ASCII。按原始文本扫描所有键和值，不能先转成 Value 丢掉重名字段。
// 同时接受不透明的会话文本，不要求解析或重写 StoredMessage。
fn reject_token(state: &AppState, text: &str) -> ApiResult<()> {
    if state.sessions.query_has_token(text)? {
        return Err(ApiError::InvalidInput);
    }
    if !text.contains("\\u00") {
        return Ok(());
    }
    let mut decoded = String::with_capacity(text.len());
    let mut tail = text;
    while let Some((before, after)) = tail.split_once("\\u00") {
        // 工具结果可能已经被序列化为嵌套的 JSON 字符串。
        decoded.push_str(before.trim_end_matches('\\'));
        if let Some(ascii) = after
            .get(..2)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            .filter(u8::is_ascii)
        {
            decoded.push(ascii as char);
            tail = &after[2..];
        } else {
            decoded.push_str("\\u00");
            tail = after;
        }
    }
    decoded.push_str(tail);
    if state.sessions.query_has_token(&decoded)? {
        return Err(ApiError::InvalidInput);
    }
    Ok(())
}
