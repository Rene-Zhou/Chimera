//! 问答 IPC。短锁保护配置事务，凭据按提供方独立串行写入。
mod credentials;
mod network;
#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod tests;
mod tokens;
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
use tokens::reject_token;
pub(crate) use tools::*;
use url::Url;

pub(crate) struct Agent {
    membership: Mutex<std::sync::Weak<network::Membership>>,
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
            membership: Default::default(),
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
pub(crate) struct ProviderInput<M = Option<Vec<db::AiModel>>> {
    name: String,
    endpoint: Endpoint,
    base_url: String,
    model: String,
    models: M,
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
    input: ProviderInput<Vec<db::AiModel>>,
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
            input: ProviderInput {
                name: input.name,
                endpoint: input.endpoint,
                base_url: input.base_url,
                models: input
                    .models
                    .unwrap_or_else(|| db::AiModel::single(&input.model)),
                model: input.model,
                preset: input.preset,
            },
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
    fn load(row: db::ProviderSnapshot) -> ApiResult<Self> {
        let db::ProviderSnapshot {
            provider: p,
            models,
            revision,
        } = row;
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
                models: Some(models),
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
            .ai_provider_snapshot(id)?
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
    let (settings, rows) = state.store.ai_config_snapshot()?;
    let mut providers = Vec::with_capacity(rows.len());
    for row in rows {
        let mut p = Provider::load(row)?;
        p.status(state.agent.work.cached(&p.account()?));
        providers.push(p);
    }
    Ok(Config {
        schema_version: SCHEMA_VERSION,
        settings,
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

fn provider_at_revision(state: &AppState, id: &str, revision: &str) -> ApiResult<Provider> {
    let p = provider(state, id)?;
    if p.revision != revision {
        return Err(ApiError::ProviderChanged);
    }
    Ok(p)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Patch {
    #[serde(default, deserialize_with = "present")]
    enabled: Option<bool>,
    #[serde(default, deserialize_with = "super::present_note")]
    active_provider: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    selection: Option<Selection>,
    #[serde(default, deserialize_with = "present")]
    favorite: Option<Favorite>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    id: String,
    revision: String,
    model: String,
    #[serde(default, deserialize_with = "present")]
    effort: Option<db::AiEffort>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Favorite {
    id: String,
    revision: String,
    model: String,
    favorite: bool,
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn configure(state: &AppState, patch: Patch) -> ApiResult<Config> {
    let _lock = state.agent.lock()?;
    if patch.selection.is_some() || patch.favorite.is_some() {
        if patch.enabled.is_some() || patch.active_provider.is_some() {
            return Err(ApiError::InvalidInput);
        }
        let (id, revision, model, effort, favorite) = match (patch.selection, patch.favorite) {
            (Some(s), None) => (s.id, s.revision, s.model, s.effort, None),
            (None, Some(f)) => (f.id, f.revision, f.model, None, Some(f.favorite)),
            _ => return Err(ApiError::InvalidInput),
        };
        // 与换地址、写 Key 使用同一服务的占用，避免在清理旧凭据期间改变版本。
        let _lease = state.agent.work.reserve(id.clone())?;
        let mut p = provider_at_revision(state, &id, &revision)?;
        let item = p
            .input
            .models
            .iter_mut()
            .find(|m| m.id == model)
            .ok_or(ApiError::InvalidInput)?;
        if let Some(value) = favorite {
            item.favorite = value;
        } else {
            p.input.model = model;
            if let Some(effort) = effort {
                item.effort = effort;
            }
        }
        commit_provider(state, &mut p, Some(&revision), favorite.is_none())?;
        return snapshot(state);
    }
    if patch.enabled.is_none() && patch.active_provider.is_none() {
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
    let mut result = snapshot(state)?;
    state.store.set_ai_settings(&settings)?;
    if result.settings.enabled != settings.enabled {
        state.sessions.network.enable_changed();
    }
    state.sessions.network.changed();
    result.settings = settings;
    Ok(result)
}

fn save_checked(
    state: &AppState,
    id: Option<String>,
    revision: Option<String>,
    mut input: ProviderInput,
) -> ApiResult<Provider> {
    if id.is_none() && revision.is_some() {
        return Err(ApiError::InvalidInput);
    }
    fn normalize(value: &mut String) -> ApiResult<()> {
        if value.chars().any(char::is_control) {
            return Err(ApiError::InvalidInput);
        }
        if value.len() != value.trim().len() {
            *value = value.trim().to_owned();
        }
        Ok(())
    }
    normalize(&mut input.model)?;
    if let Some(models) = &mut input.models {
        if models.len() > 256 {
            return Err(ApiError::InvalidInput);
        }
        for m in models {
            normalize(&mut m.id)?;
        }
    }
    let mut p = Provider::new(id.clone().unwrap_or_else(new_id), input)?;
    if !db::AiModel::valid_list(&p.input.models, &p.input.model) {
        return Err(ApiError::InvalidInput);
    }
    let lease = state.agent.work.reserve(p.id.clone())?;
    let old = id.as_deref().map(|id| provider(state, id)).transpose()?;
    let expected = old.as_ref().map(|p| p.revision.as_str());
    if revision.is_some() && revision.as_deref() != expected {
        return Err(ApiError::ProviderChanged);
    }
    let account = p.account()?;
    if let Some(old) = old.as_ref().filter(|old| old.origin != p.origin) {
        let previous = old.account()?;
        let vault = state.agent.vault.clone();
        // 系统调用超时后仍可能结束，只有按时收到清理确认的调用方才能提交配置。
        vault_work::mutate(lease.clone(), previous, KeyStatus::Missing, move |name| {
            vault.clear(name)
        })?;
        p.status(KeyStatus::Missing);
    } else if old.is_some() {
        p.status(state.agent.work.cached(&account));
    } else {
        p.status(KeyStatus::Missing);
    }
    let _lock = state.agent.lock()?;
    commit_provider(state, &mut p, expected, false)?;
    state.agent.work.remember(account, p.key_status);
    Ok(p)
}

fn commit_provider(
    state: &AppState,
    p: &mut Provider,
    expected: Option<&str>,
    activate: bool,
) -> ApiResult<()> {
    let input = &p.input;
    let row = db::Provider {
        id: p.id.clone(),
        name: input.name.clone(),
        endpoint: input.endpoint.name().into(),
        base_url: input.base_url.clone(),
        model: input.model.clone(),
        preset: input.preset.clone(),
    };
    p.revision = state
        .store
        .save_ai_provider_models(&row, &input.models, expected, activate)
        .map_err(|e| match e {
            chimera_store::StoreError::Format(_) => ApiError::InvalidInput,
            _ => ApiError::Storage,
        })?
        .ok_or(ApiError::ProviderChanged)?;
    state.sessions.network.changed();
    Ok(())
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
    revision: Option<String>,
    provider: ProviderInput,
) -> ApiResult<Provider> {
    credential_change(window, &state, id.clone(), move |s| {
        save_checked(s, id, revision, provider)
    })
    .await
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
    let p = provider_at_revision(state, id, revision)?;
    let secret = secret.trimmed()?;
    let state = state.clone();
    vault_work::mutate(lease, p.account()?, KeyStatus::Present, move |name| {
        provider_at_revision(&state, &p.id, &p.revision)?;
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

fn create(state: &AppState, epoch: &str, title: &str, scope: db::Scope) -> ApiResult<db::Summary> {
    check_title(state, title)?;
    let history = &state.history;
    let current = history.epoch.lock().map_err(|_| ApiError::Storage)?;
    if current.as_deref() != Some(epoch) {
        return Err(ApiError::HistoryCleared);
    }
    Ok(history
        .open()?
        .create_conversation(&new_id(), title, scope, now())?)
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
    let state = state.inner().clone();
    blocking(move || create(&state, &epoch, &title, scope)).await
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
    let state = state.inner().clone();
    blocking(move || rename(&state, &id, &title)).await
}

fn check_title(state: &AppState, title: &str) -> ApiResult<()> {
    if !db::valid_title(title) {
        return Err(ApiError::InvalidInput);
    }
    reject_token(state, title)
}

fn rename(state: &AppState, id: &str, title: &str) -> ApiResult<()> {
    check_title(state, title)?;
    state
        .history
        .open()?
        .rename_conversation(id, title, now())?
        .then_some(())
        .ok_or(ApiError::NotFound)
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
    let epoch = change(window.clone(), &state, clear_history).await?;
    #[cfg(target_os = "macos")]
    crate::desktop::notify_history_cleared(&window, &epoch);
    let _ = epoch;
    Ok(())
}
