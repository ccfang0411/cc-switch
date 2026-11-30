//! Kimi Code 搜索代理：把 Kimi 的 `moonshot_search` 契约转接到可配置的搜索后端。
//!
//! Kimi Code 的搜索服务读取 `[services.moonshot_search]` 的 `base_url`，用
//! `Authorization: Bearer <api_key>` 发 `{"text_query","search_mode"}`，并期望
//! `{"search_results":[{title,url,snippet,date,site_name}]}`。这里在 127.0.0.1 上
//! 复刻该契约，后端默认走 DeepSeek Search API，因此不需要 Moonshot 订阅。

mod backends;
mod server;
#[cfg(test)]
mod tests;

pub use backends::SearchResult;
pub use server::{last_error, running_port};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

use crate::database::Database;
use crate::error::AppError;

/// 本地状态文件（令牌、原服务快照、后端配置）；只存本机，不进云同步。
const STATE_FILE: &str = "kimi-search.json";
pub const DEFAULT_PORT: u16 = 15723;
pub const DEFAULT_MAX_RESULTS: u8 = 10;
const MIN_TOKEN_LEN: usize = 32;

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn default_max_results() -> u8 {
    DEFAULT_MAX_RESULTS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    #[default]
    Deepseek,
    Searxng,
    Tavily,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum KeySource {
    /// 每次请求时从数据库里读已配置的 Kimi 供应商密钥，不在本地另存。
    #[default]
    Provider,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekConfig {
    #[serde(default)]
    pub key_source: KeySource,
    #[serde(default = "default_provider_id")]
    pub provider_id: String,
    #[serde(default)]
    pub api_key: String,
    /// 空表示从供应商的 `base_url` 推导（`https://api.deepseek.com`）。
    #[serde(default)]
    pub base_url: String,
}

impl Default for DeepSeekConfig {
    fn default() -> Self {
        Self {
            key_source: KeySource::Provider,
            provider_id: default_provider_id(),
            api_key: String::new(),
            base_url: String::new(),
        }
    }
}

fn default_provider_id() -> String {
    "deepseek".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearxngConfig {
    #[serde(default)]
    pub base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TavilyConfig {
    #[serde(default)]
    pub api_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KimiSearchSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub backend: Backend,
    #[serde(default = "default_max_results")]
    pub max_results: u8,
    #[serde(default)]
    pub deepseek: DeepSeekConfig,
    #[serde(default)]
    pub searxng: SearxngConfig,
    #[serde(default)]
    pub tavily: TavilyConfig,
    /// 本地 Bearer 令牌；只在状态文件和代理内使用，不回传前端。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// 应用代理前的 `[services.moonshot_search]`；`Null` 表示当时不存在。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    original_search: Option<Value>,
    #[serde(default)]
    pub applied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    applied_base_url: Option<String>,
}

impl Default for KimiSearchSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_PORT,
            backend: Backend::Deepseek,
            max_results: DEFAULT_MAX_RESULTS,
            deepseek: DeepSeekConfig::default(),
            searxng: SearxngConfig::default(),
            tavily: TavilyConfig::default(),
            token: None,
            original_search: None,
            applied: false,
            applied_base_url: None,
        }
    }
}

pub fn state_path() -> PathBuf {
    crate::config::get_app_config_dir().join(STATE_FILE)
}

pub fn load() -> Result<KimiSearchSettings, AppError> {
    let path = state_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(KimiSearchSettings::default())
        }
        Err(error) => return Err(AppError::io(&path, error)),
    };
    serde_json::from_str(&text)
        .map_err(|error| AppError::Config(format!("Kimi search settings are invalid: {error}")))
}

pub fn save(settings: &KimiSearchSettings) -> Result<(), AppError> {
    let path = state_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| AppError::io(parent, error))?;
    }
    let mut text = serde_json::to_string_pretty(settings)
        .map_err(|error| AppError::Config(error.to_string()))?;
    text.push('\n');
    crate::config::atomic_write_private(&path, text.as_bytes())
}

/// 缺令牌或令牌太短时生成一个；返回可直接写进 Kimi 配置的令牌。
pub fn ensure_token(settings: &mut KimiSearchSettings) -> String {
    if settings.token.as_deref().map(str::len).unwrap_or(0) < MIN_TOKEN_LEN {
        settings.token = Some(uuid::Uuid::new_v4().simple().to_string());
    }
    settings.token.clone().expect("token was just ensured")
}

pub fn proxy_base_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/search")
}

pub fn validate(settings: &KimiSearchSettings) -> Result<(), String> {
    if settings.port != 0 && settings.port < 1024 {
        return Err("端口需在 1024-65535 之间".into());
    }
    if !(1..=50).contains(&settings.max_results) {
        return Err("结果数需在 1-50 之间".into());
    }
    if settings.backend == Backend::Searxng && settings.searxng.base_url.trim().is_empty() {
        return Err("请填写 SearXNG 地址".into());
    }
    if settings.backend == Backend::Tavily && settings.tavily.api_key.trim().is_empty() {
        return Err("请填写 Tavily API Key".into());
    }
    Ok(())
}

/// 启动代理并把 Kimi 的搜索服务指向它；返回实际监听端口。
pub async fn apply(
    db: &std::sync::Arc<Database>,
    settings: &mut KimiSearchSettings,
) -> Result<u16, String> {
    validate(settings)?;
    ensure_token(settings);
    settings.enabled = true;
    let port = server::restart(db.clone(), settings.clone()).await?;
    settings.port = port;
    let path = crate::kimi_config::config_path();
    if settings.original_search.is_none() {
        settings.original_search = Some(
            crate::kimi_config::search_service(&path)
                .map_err(|e| e.to_string())?
                .unwrap_or(Value::Null),
        );
    }
    let base = proxy_base_url(port);
    crate::kimi_config::set_search_service(
        &path,
        &base,
        settings.token.as_deref().unwrap_or_default(),
    )
    .map_err(|error| error.to_string())?;
    settings.applied = true;
    settings.applied_base_url = Some(base);
    save(settings).map_err(|error| error.to_string())?;
    Ok(port)
}

/// 恢复应用前的搜索服务并停掉代理。
pub async fn restore(settings: &mut KimiSearchSettings) -> Result<(), String> {
    let path = crate::kimi_config::config_path();
    if let Some(original) = settings.original_search.clone() {
        let original = if original.is_null() {
            None
        } else {
            Some(original)
        };
        crate::kimi_config::restore_search_service(&path, original.as_ref())
            .map_err(|error| error.to_string())?;
    }
    settings.applied = false;
    settings.enabled = false;
    settings.applied_base_url = None;
    settings.original_search = None;
    server::stop().await;
    save(settings).map_err(|error| error.to_string())
}

/// 启动时按已保存的设置拉起代理（不重新写 Kimi 配置）。
pub async fn auto_start(db: std::sync::Arc<Database>) -> Result<(), String> {
    let settings = load().map_err(|error| error.to_string())?;
    if settings.enabled {
        server::restart(db, settings).await?;
    }
    Ok(())
}

pub async fn restart_server(
    db: std::sync::Arc<Database>,
    settings: KimiSearchSettings,
) -> Result<u16, String> {
    server::restart(db, settings).await
}

pub async fn stop_server() {
    server::stop().await;
}

pub async fn search_now(
    db: &Database,
    settings: &KimiSearchSettings,
    query: &str,
) -> Result<Vec<SearchResult>, String> {
    backends::search(db, settings, query).await
}
