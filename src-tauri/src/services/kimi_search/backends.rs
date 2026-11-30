//! 搜索后端适配：统一映射成 Kimi 的 `search_results` 结构。

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use url::Url;

use super::{Backend, DeepSeekConfig, KeySource, KimiSearchSettings};
use crate::app_config::AppType;
use crate::database::Database;

const SEARCH_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_TITLE_CHARS: usize = 512;
const MAX_SNIPPET_CHARS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
    pub snippet: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site_name: Option<String>,
}

pub(super) async fn search(
    db: &Database,
    settings: &KimiSearchSettings,
    query: &str,
) -> Result<Vec<SearchResult>, String> {
    let count = settings.max_results.clamp(1, 50) as usize;
    let results = match settings.backend {
        Backend::Deepseek => deepseek(db, &settings.deepseek, query, count).await?,
        Backend::Searxng => searxng(&settings.searxng.base_url, query, count).await?,
        Backend::Tavily => tavily(&settings.tavily.api_key, query, count).await?,
    };
    Ok(normalize(results, count))
}

fn normalize(results: Vec<SearchResult>, count: usize) -> Vec<SearchResult> {
    results
        .into_iter()
        .filter(|result| !result.url.trim().is_empty())
        .map(|mut result| {
            result.title = truncate(result.title.trim(), MAX_TITLE_CHARS);
            result.url = result.url.trim().to_string();
            result.snippet = truncate(result.snippet.trim(), MAX_SNIPPET_CHARS);
            result
        })
        .take(count)
        .collect()
}

fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        value.to_string()
    } else {
        value.chars().take(max).collect()
    }
}

async fn deepseek(
    db: &Database,
    config: &DeepSeekConfig,
    query: &str,
    count: usize,
) -> Result<Vec<SearchResult>, String> {
    let (base, api_key) = deepseek_credentials(db, config)?;
    let endpoint = deepseek_endpoint(&base)?;
    let body = json!({
        "query": query,
        "count": count,
        "need_content": false
    });
    let response = crate::proxy::http_client::get_for_url(&endpoint)
        .post(&endpoint)
        .bearer_auth(api_key)
        .json(&body)
        .timeout(SEARCH_TIMEOUT)
        .send()
        .await
        .map_err(|error| format!("DeepSeek 搜索请求失败: {error}"))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .map_err(|error| format!("DeepSeek 搜索响应读取失败: {error}"))?;
    if !status.is_success() {
        return Err(deepseek_error(status.as_u16(), &text));
    }
    let parsed: DeepSeekResponse = serde_json::from_str(&text)
        .map_err(|error| format!("DeepSeek 搜索响应格式无效: {error}"))?;
    Ok(parsed
        .results
        .into_iter()
        .map(|item| SearchResult {
            title: item.title,
            url: item.url,
            snippet: if item.snippet.trim().is_empty() {
                item.summary
            } else {
                item.snippet
            },
            date: item.date,
            site_name: item.site_name,
        })
        .collect())
}

pub(super) fn deepseek_credentials(
    db: &Database,
    config: &DeepSeekConfig,
) -> Result<(String, String), String> {
    if config.key_source == KeySource::Manual {
        let api_key = config.api_key.trim();
        if api_key.is_empty() {
            return Err("未配置 DeepSeek API Key".into());
        }
        let base = if config.base_url.trim().is_empty() {
            "https://api.deepseek.com".to_string()
        } else {
            config.base_url.trim().to_string()
        };
        return Ok((base, api_key.to_string()));
    }

    let provider_id = config.provider_id.trim();
    let providers = db
        .get_all_providers(&AppType::Kimi)
        .map_err(|error| error.to_string())?;
    let provider = providers.get(provider_id).ok_or_else(|| {
        format!("找不到已配置的 Kimi 供应商 '{provider_id}'，请先在 Kimi Code 里添加 DeepSeek")
    })?;
    let api_key = provider
        .settings_config
        .pointer("/provider/api_key")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if api_key.is_empty() {
        return Err(format!("供应商 '{}' 没有 API Key", provider.name));
    }
    let base = if config.base_url.trim().is_empty() {
        provider
            .settings_config
            .pointer("/provider/base_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    } else {
        config.base_url.trim().to_string()
    };
    Ok((base, api_key))
}

/// `https://api.deepseek.com/anthropic` → `https://api.deepseek.com/v1/tools/search`
pub(super) fn deepseek_endpoint(base: &str) -> Result<String, String> {
    let trimmed = base.trim();
    if trimmed.is_empty() {
        return Ok("https://api.deepseek.com/v1/tools/search".into());
    }
    let trimmed = trimmed.trim_end_matches('/');
    if trimmed.ends_with("/v1/tools/search") {
        return Ok(trimmed.to_string());
    }
    let url = Url::parse(trimmed).map_err(|error| format!("DeepSeek 地址无效: {error}"))?;
    let host = url.host_str().ok_or("DeepSeek 地址缺少主机名")?;
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    Ok(format!("{}://{host}{port}/v1/tools/search", url.scheme()))
}

fn deepseek_error(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|message| !message.trim().is_empty())
        .unwrap_or_else(|| body.trim().chars().take(200).collect());
    format!("DeepSeek 搜索失败（HTTP {status}）: {detail}")
}

async fn searxng(base_url: &str, query: &str, count: usize) -> Result<Vec<SearchResult>, String> {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("未配置 SearXNG 地址".into());
    }
    let mut url = Url::parse(&format!("{base}/search"))
        .map_err(|error| format!("SearXNG 地址无效: {error}"))?;
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("format", "json");
    let response = crate::proxy::http_client::get_for_url(url.as_str())
        .get(url)
        .timeout(SEARCH_TIMEOUT)
        .send()
        .await
        .map_err(|error| format!("SearXNG 请求失败: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("SearXNG 搜索失败（HTTP {}）", status.as_u16()));
    }
    let parsed: SearxngResponse = response
        .json()
        .await
        .map_err(|error| format!("SearXNG 响应格式无效: {error}"))?;
    Ok(parsed
        .results
        .into_iter()
        .take(count)
        .map(|item| SearchResult {
            title: item.title,
            url: item.url,
            snippet: item.content,
            date: item.published_date,
            site_name: None,
        })
        .collect())
}

async fn tavily(api_key: &str, query: &str, count: usize) -> Result<Vec<SearchResult>, String> {
    let api_key = api_key.trim();
    if api_key.is_empty() {
        return Err("未配置 Tavily API Key".into());
    }
    let body = json!({
        "api_key": api_key,
        "query": query,
        "max_results": count,
        "search_depth": "basic",
        "include_answer": false
    });
    let response = crate::proxy::http_client::get_for_url("https://api.tavily.com/search")
        .post("https://api.tavily.com/search")
        .json(&body)
        .timeout(SEARCH_TIMEOUT)
        .send()
        .await
        .map_err(|error| format!("Tavily 请求失败: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("Tavily 搜索失败（HTTP {}）", status.as_u16()));
    }
    let parsed: TavilyResponse = response
        .json()
        .await
        .map_err(|error| format!("Tavily 响应格式无效: {error}"))?;
    Ok(parsed
        .results
        .into_iter()
        .take(count)
        .map(|item| SearchResult {
            title: item.title,
            url: item.url,
            snippet: item.content,
            date: item.published_date,
            site_name: None,
        })
        .collect())
}

#[derive(Deserialize)]
struct DeepSeekResponse {
    #[serde(default)]
    results: Vec<DeepSeekItem>,
}

#[derive(Deserialize)]
struct DeepSeekItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    snippet: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    site_name: Option<String>,
}

#[derive(Deserialize)]
struct SearxngResponse {
    #[serde(default)]
    results: Vec<SearxngItem>,
}

#[derive(Deserialize)]
struct SearxngItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    content: String,
    #[serde(default, rename = "publishedDate")]
    published_date: Option<String>,
}

#[derive(Deserialize)]
struct TavilyResponse {
    #[serde(default)]
    results: Vec<TavilyItem>,
}

#[derive(Deserialize)]
struct TavilyItem {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    published_date: Option<String>,
}
