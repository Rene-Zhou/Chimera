//! 问答 IPC。凭据处理、配置变更与载入请求参数共用一把锁，网络 I/O 不持锁。
mod credentials;
mod network;
#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod tests;
mod tools;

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
    network: Network,
    gate: Mutex<()>,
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
            network: Default::default(),
            gate: Mutex::new(()),
            vault,
        }
    }
    pub(crate) fn reset(&self) {
        self.network.cancel_all()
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
    id: String,
    #[serde(flatten)]
    input: ProviderInput,
    host: String,
    insecure: bool,
    has_key: bool,
}
impl Provider {
    fn new(id: String, mut input: ProviderInput) -> ApiResult<Self> {
        let raw = &input.base_url;
        let invalid = ApiError::InvalidInput;
        if input.name.trim().is_empty()
            || input.name.chars().count() > 80
            || input.model.trim().is_empty()
            || input.model.chars().count() > 200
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
        let origin = Url::parse(&self.input.base_url)
            .map_err(|_| ApiError::InvalidInput)?
            .origin()
            .ascii_serialization();
        Ok(format!(
            "{}-{}",
            self.id,
            URL_SAFE_NO_PAD.encode(Sha256::digest(origin.as_bytes()))
        ))
    }
    fn load(p: db::Provider) -> ApiResult<Self> {
        let endpoint = match p.endpoint.as_str() {
            "chat" => Endpoint::Chat,
            "responses" => Endpoint::Responses,
            "messages" => Endpoint::Messages,
            _ => return Err(ApiError::Storage),
        };
        Self::new(
            p.id,
            ProviderInput {
                name: p.name,
                endpoint,
                base_url: p.base_url,
                model: p.model,
                preset: p.preset,
            },
        )
    }
}

fn provider(state: &AppState, id: &str) -> ApiResult<Provider> {
    Provider::load(
        state
            .store
            .ai_providers()?
            .into_iter()
            .find(|p| p.id == id)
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

fn config(state: &AppState) -> ApiResult<Config> {
    let mut providers = vec![];
    for row in state.store.ai_providers()? {
        let mut p = Provider::load(row)?;
        p.has_key = state.agent.vault.get(&p.account()?)?.is_some();
        providers.push(p);
    }
    Ok(Config {
        schema_version: SCHEMA_VERSION,
        settings: state.store.ai_settings()?,
        providers,
    })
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
    state.store.set_ai_settings(&settings)?;
    if !settings.enabled {
        state.agent.reset();
    }
    config(state)
}
fn save(state: &AppState, id: Option<String>, input: ProviderInput) -> ApiResult<Provider> {
    let _lock = state.agent.lock()?;
    let old = id.as_deref().map(|id| provider(state, id)).transpose()?;
    let mut p = Provider::new(id.unwrap_or_else(new_id), input)?;
    let account = p.account()?;
    if let Some(old) = old {
        let previous = old.account()?;
        if previous != account {
            state.agent.vault.clear(&previous)?;
        } else {
            p.has_key = state.agent.vault.get(&account)?.is_some();
        }
    }
    let ProviderInput {
        name,
        endpoint,
        base_url,
        model,
        preset,
    } = &p.input;
    state.store.save_ai_provider(&db::Provider {
        id: p.id.clone(),
        name: name.clone(),
        endpoint: endpoint.name().into(),
        base_url: base_url.clone(),
        model: model.clone(),
        preset: preset.clone(),
    })?;
    Ok(p)
}
fn remove(state: &AppState, id: &str) -> ApiResult<Config> {
    let _lock = state.agent.lock()?;
    state.agent.vault.clear(&provider(state, id)?.account()?)?;
    state.store.remove_ai_provider(id)?;
    config(state)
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
    if result.is_ok() {
        crate::desktop::notify_change(&window);
    }
    let _ = window;
    result
}

#[tauri::command]
pub(crate) async fn ai_config_get(state: State<'_, AppState>) -> ApiResult<Config> {
    let state = state.inner().clone();
    blocking(move || {
        let _lock = state.agent.lock()?;
        config(&state)
    })
    .await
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
    change(window, &state, move |s| save(s, id, provider)).await
}
#[tauri::command]
pub(crate) async fn ai_provider_remove(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<Config> {
    change(window, &state, move |s| remove(s, &id)).await
}

fn store_key(state: &AppState, id: &str, host: &str, secret: Secret) -> ApiResult<()> {
    let _lock = state.agent.lock()?;
    let p = provider(state, id)?;
    if p.host != host {
        return Err(ApiError::InvalidInput);
    }
    let secret = secret.trimmed()?;
    state.agent.vault.set(&p.account()?, &secret)
}

#[tauri::command]
pub(crate) async fn ai_key_set(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
    host: String,
    key: Secret,
) -> ApiResult<()> {
    change(window, &state, move |s| store_key(s, &id, &host, key)).await
}
#[tauri::command]
pub(crate) async fn ai_key_clear(
    window: WebviewWindow,
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<()> {
    change(window, &state, move |s| {
        let _lock = s.agent.lock()?;
        s.agent.vault.clear(&provider(s, &id)?.account()?)
    })
    .await
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
#[tauri::command]
pub(crate) async fn conversations_list(state: State<'_, AppState>) -> ApiResult<Vec<db::Summary>> {
    let store = state.store.clone();
    blocking(move || Ok(store.conversations()?)).await
}
#[tauri::command]
pub(crate) async fn conversation_create(
    state: State<'_, AppState>,
    title: String,
    scope: db::Scope,
) -> ApiResult<db::Summary> {
    let store = state.store.clone();
    blocking(move || Ok(store.create_conversation(&new_id(), &title, scope, now())?)).await
}
#[tauri::command]
pub(crate) async fn conversation_get(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<db::Conversation> {
    let store = state.store.clone();
    blocking(move || store.conversation(&id)?.ok_or(ApiError::NotFound)).await
}
#[tauri::command]
pub(crate) async fn conversation_append(
    state: State<'_, AppState>,
    id: String,
    content: String,
) -> ApiResult<i64> {
    let store = state.store.clone();
    blocking(move || match store.append_message(&id, &content, now())? {
        db::Append::Missing => Err(ApiError::NotFound),
        db::Append::Full => Err(ApiError::InvalidInput),
        db::Append::Saved(seq) => Ok(seq),
    })
    .await
}
#[tauri::command]
pub(crate) async fn conversation_rename(
    state: State<'_, AppState>,
    id: String,
    title: String,
) -> ApiResult<()> {
    let store = state.store.clone();
    blocking(move || {
        store
            .rename_conversation(&id, &title, now())?
            .then_some(())
            .ok_or(ApiError::NotFound)
    })
    .await
}
#[tauri::command]
pub(crate) async fn conversation_remove(state: State<'_, AppState>, id: String) -> ApiResult<()> {
    let store = state.store.clone();
    blocking(move || {
        store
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
    change(window, &state, |s| Ok(s.store.clear_conversations()?)).await
}
