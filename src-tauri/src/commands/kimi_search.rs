//! Kimi Code 搜索代理的设置与操作命令。

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::services::kimi_search::{self, Backend, KeySource, KimiSearchSettings, SearchResult};
use crate::store::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KimiSearchView {
    pub enabled: bool,
    pub port: u16,
    pub backend: Backend,
    pub max_results: u8,
    pub deepseek_key_source: KeySource,
    pub deepseek_provider_id: String,
    pub deepseek_api_key_set: bool,
    pub deepseek_base_url: String,
    pub searxng_base_url: String,
    pub tavily_api_key_set: bool,
    pub running: bool,
    pub running_port: Option<u16>,
    pub config_applied: bool,
    pub config_path: String,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KimiSearchInput {
    pub enabled: bool,
    pub port: u16,
    pub backend: Backend,
    pub max_results: u8,
    pub deepseek_key_source: KeySource,
    pub deepseek_provider_id: String,
    /// `None` 保留原值；`Some("")` 清空；`Some(key)` 覆盖。
    #[serde(default)]
    pub deepseek_api_key: Option<String>,
    pub deepseek_base_url: String,
    pub searxng_base_url: String,
    #[serde(default)]
    pub tavily_api_key: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KimiSearchTestResult {
    pub ok: bool,
    pub elapsed_ms: u64,
    pub results: Vec<SearchResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

async fn view(settings: KimiSearchSettings) -> KimiSearchView {
    let running_port = kimi_search::running_port().await;
    KimiSearchView {
        enabled: settings.enabled,
        port: settings.port,
        backend: settings.backend,
        max_results: settings.max_results,
        deepseek_key_source: settings.deepseek.key_source,
        deepseek_provider_id: settings.deepseek.provider_id,
        deepseek_api_key_set: !settings.deepseek.api_key.trim().is_empty(),
        deepseek_base_url: settings.deepseek.base_url,
        searxng_base_url: settings.searxng.base_url,
        tavily_api_key_set: !settings.tavily.api_key.trim().is_empty(),
        running: running_port.is_some(),
        running_port,
        config_applied: settings.applied,
        config_path: crate::kimi_config::config_path().display().to_string(),
        error: kimi_search::last_error(),
    }
}

fn load() -> Result<KimiSearchSettings, String> {
    kimi_search::load().map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn get_kimi_search_settings() -> Result<KimiSearchView, String> {
    Ok(view(load()?).await)
}

#[tauri::command]
pub async fn save_kimi_search_settings(
    state: State<'_, AppState>,
    input: KimiSearchInput,
) -> Result<KimiSearchView, String> {
    let mut settings = load()?;
    settings.enabled = input.enabled;
    settings.port = input.port;
    settings.backend = input.backend;
    settings.max_results = input.max_results;
    settings.deepseek.key_source = input.deepseek_key_source;
    settings.deepseek.provider_id = input.deepseek_provider_id.trim().to_string();
    if let Some(api_key) = input.deepseek_api_key {
        settings.deepseek.api_key = api_key.trim().to_string();
    }
    settings.deepseek.base_url = input.deepseek_base_url.trim().to_string();
    settings.searxng.base_url = input.searxng_base_url.trim().to_string();
    if let Some(api_key) = input.tavily_api_key {
        settings.tavily.api_key = api_key.trim().to_string();
    }

    if settings.enabled {
        kimi_search::validate(&settings)?;
        kimi_search::ensure_token(&mut settings);
        if settings.applied {
            // 已写入过 Kimi 配置：端口或令牌变化时同步重写，避免配置指向旧端口。
            kimi_search::apply(&state.db, &mut settings).await?;
        } else {
            settings.port = kimi_search::restart_server(state.db.clone(), settings.clone()).await?;
        }
    } else if settings.applied {
        // 关掉代理却还留着代理地址会让 Kimi 搜索连接失败；顺手恢复官方配置。
        kimi_search::restore(&mut settings).await?;
    } else {
        kimi_search::stop_server().await;
    }
    kimi_search::save(&settings).map_err(|error| error.to_string())?;
    Ok(view(settings).await)
}

#[tauri::command]
pub async fn test_kimi_search(
    state: State<'_, AppState>,
    query: Option<String>,
) -> Result<KimiSearchTestResult, String> {
    let settings = load()?;
    let query = query
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "DeepSeek V4 release".to_string());
    let started = std::time::Instant::now();
    match kimi_search::search_now(&state.db, &settings, &query).await {
        Ok(results) => Ok(KimiSearchTestResult {
            ok: true,
            elapsed_ms: started.elapsed().as_millis() as u64,
            results,
            error: None,
        }),
        Err(error) => Ok(KimiSearchTestResult {
            ok: false,
            elapsed_ms: started.elapsed().as_millis() as u64,
            results: Vec::new(),
            error: Some(error),
        }),
    }
}

#[tauri::command]
pub async fn apply_kimi_search_config(
    state: State<'_, AppState>,
) -> Result<KimiSearchView, String> {
    let mut settings = load()?;
    kimi_search::apply(&state.db, &mut settings).await?;
    Ok(view(settings).await)
}

#[tauri::command]
pub async fn restore_kimi_search_config() -> Result<KimiSearchView, String> {
    let mut settings = load()?;
    kimi_search::restore(&mut settings).await?;
    Ok(view(settings).await)
}
