use super::*;
use axum::{extract::State, routing::any, Json, Router};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::net::TcpListener;

#[derive(Clone)]
struct Mock {
    status: u16,
    body: Value,
}

async fn mock_search(path: &str, status: u16, body: Value) -> String {
    let app = Router::new()
        .route(
            path,
            any(|State(mock): State<Mock>| async move {
                (
                    axum::http::StatusCode::from_u16(mock.status).expect("status"),
                    Json(mock.body),
                )
            }),
        )
        .with_state(Mock { status, body });
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind mock");
    let address = listener.local_addr().expect("mock address");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{address}")
}

fn deepseek_settings(base: &str) -> KimiSearchSettings {
    KimiSearchSettings {
        deepseek: DeepSeekConfig {
            key_source: KeySource::Manual,
            api_key: "test-key".into(),
            base_url: base.into(),
            ..DeepSeekConfig::default()
        },
        ..KimiSearchSettings::default()
    }
}

fn deepseek_body() -> Value {
    json!({
        "results": [{
            "title": "Kimi Code",
            "url": "https://example.com/kimi",
            "snippet": "A coding agent.",
            "summary": "long summary",
            "date": "2026-01-02T03:04:05+00:00",
            "site_name": "Example"
        }]
    })
}

#[tokio::test]
#[serial_test::serial]
async fn kimi_contract_roundtrip_and_token_rejection() {
    let base = mock_search("/v1/tools/search", 200, deepseek_body()).await;
    let mut settings = deepseek_settings(&base);
    settings.port = 0;
    settings.token = Some("t".repeat(32));
    let token = settings.token.clone().unwrap();
    let db = Arc::new(Database::memory().expect("memory db"));
    let port = server::restart(db, settings).await.expect("start proxy");
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{port}/search");

    let response = client
        .post(&url)
        .bearer_auth(&token)
        .json(&json!({"text_query": "Kimi Code", "search_mode": "links"}))
        .send()
        .await
        .expect("call proxy");
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.expect("json");
    let result = &body["search_results"][0];
    assert_eq!(result["title"], "Kimi Code");
    assert_eq!(result["url"], "https://example.com/kimi");
    assert_eq!(result["snippet"], "A coding agent.");
    assert_eq!(result["site_name"], "Example");
    assert_eq!(result["date"], "2026-01-02T03:04:05+00:00");

    let unauthorized = client
        .post(&url)
        .bearer_auth("wrong-token")
        .json(&json!({"text_query": "Kimi Code"}))
        .send()
        .await
        .expect("call proxy");
    assert_eq!(unauthorized.status(), 401);

    server::stop().await;
}

#[tokio::test]
async fn deepseek_maps_results_and_falls_back_to_summary() {
    let body = json!({
        "results": [{
            "title": "  DeepSeek  ",
            "url": "https://api.deepseek.com",
            "snippet": "",
            "summary": "Long summary text",
            "date": null,
            "site_name": null
        }, {"title": "no url", "url": ""}]
    });
    let base = mock_search("/v1/tools/search", 200, body).await;
    let db = Database::memory().expect("memory db");
    let results = backends::search(&db, &deepseek_settings(&base), "q")
        .await
        .expect("search");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].title, "DeepSeek");
    assert_eq!(results[0].snippet, "Long summary text");
}

#[tokio::test]
async fn deepseek_errors_keep_status_and_message() {
    let body =
        json!({"error": {"message": "Insufficient Balance", "type": "invalid_request_error"}});
    let base = mock_search("/v1/tools/search", 402, body).await;
    let db = Database::memory().expect("memory db");
    let error = backends::search(&db, &deepseek_settings(&base), "q")
        .await
        .expect_err("402 must fail");
    assert!(error.contains("402"), "{error}");
    assert!(error.contains("Insufficient Balance"), "{error}");
}

#[test]
fn deepseek_endpoint_uses_origin_and_accepts_full_path() {
    assert_eq!(
        backends::deepseek_endpoint("https://api.deepseek.com/anthropic").unwrap(),
        "https://api.deepseek.com/v1/tools/search"
    );
    assert_eq!(
        backends::deepseek_endpoint("https://api.deepseek.com/v1/tools/search").unwrap(),
        "https://api.deepseek.com/v1/tools/search"
    );
    assert_eq!(
        backends::deepseek_endpoint("").unwrap(),
        "https://api.deepseek.com/v1/tools/search"
    );
}

#[tokio::test]
async fn searxng_results_are_mapped() {
    let body = json!({
        "results": [{
            "title": "Searx result",
            "url": "https://example.org/page",
            "content": "Snippet",
            "publishedDate": "2026-02-03T00:00:00Z"
        }]
    });
    let base = mock_search("/search", 200, body).await;
    let settings = KimiSearchSettings {
        backend: Backend::Searxng,
        searxng: SearxngConfig { base_url: base },
        ..KimiSearchSettings::default()
    };
    let db = Database::memory().expect("memory db");
    let results = backends::search(&db, &settings, "q").await.expect("search");
    assert_eq!(results[0].snippet, "Snippet");
    assert_eq!(results[0].date.as_deref(), Some("2026-02-03T00:00:00Z"));
}

#[test]
fn deepseek_credentials_read_the_configured_kimi_provider() {
    let db = Database::memory().expect("memory db");
    {
        let conn = db.conn.lock().expect("lock");
        conn.execute(
            "INSERT INTO providers (id, app_type, name, settings_config) VALUES (?1, 'kimi', ?2, ?3)",
            rusqlite::params![
                "deepseek",
                "DeepSeek",
                json!({"provider": {"type": "openai", "base_url": "https://api.deepseek.com/anthropic", "api_key": "sk-db"}}).to_string()
            ],
        )
        .expect("insert provider");
    }
    let config = DeepSeekConfig {
        key_source: KeySource::Provider,
        provider_id: "deepseek".into(),
        ..DeepSeekConfig::default()
    };
    let (base, key) = backends::deepseek_credentials(&db, &config).expect("credentials");
    assert_eq!(base, "https://api.deepseek.com/anthropic");
    assert_eq!(key, "sk-db");
    assert_eq!(
        backends::deepseek_endpoint(&base).unwrap(),
        "https://api.deepseek.com/v1/tools/search"
    );
}

#[tokio::test]
#[serial_test::serial]
async fn apply_and_restore_rewrite_only_the_search_service() {
    let home = tempfile::tempdir().expect("home");
    let kimi_home = home.path().join(".kimi-code");
    std::fs::create_dir_all(&kimi_home).expect("kimi home");
    let _env = crate::test_support::EnvVars::new()
        .set("KIMI_CODE_HOME", &kimi_home)
        .set("CC_SWITCH_TEST_HOME", home.path());
    let path = kimi_home.join("config.toml");
    let initial = "# top\ndefault_model = 'm'\n[providers.m]\ntype='kimi'\nbase_url='https://api.kimi.com/coding/v1'\napi_key=''\n[services.moonshot_search]\nbase_url='https://api.kimi.com/coding/v1/search'\napi_key=''\n[services.moonshot_search.oauth]\nstorage='file'\nkey='oauth/kimi-code'\n[services.moonshot_fetch]\nbase_url='https://api.kimi.com/coding/v1/fetch'\napi_key=''\n";
    std::fs::write(&path, initial).expect("seed config");
    let original = crate::kimi_config::search_service(&path)
        .expect("read service")
        .expect("service exists");

    let db = Arc::new(Database::memory().expect("memory db"));
    let mut settings = KimiSearchSettings {
        port: 0,
        ..KimiSearchSettings::default()
    };
    let port = apply(&db, &mut settings).await.expect("apply");
    assert!(port > 0);
    let config = crate::kimi_config::read(&path).expect("read config");
    assert_eq!(
        config["services"]["moonshot_search"]["base_url"],
        proxy_base_url(port)
    );
    assert_eq!(
        config["services"]["moonshot_search"]["api_key"],
        settings.token.clone().expect("token")
    );
    assert!(config["services"]["moonshot_search"].get("oauth").is_none());
    assert_eq!(
        config["services"]["moonshot_fetch"]["base_url"],
        "https://api.kimi.com/coding/v1/fetch"
    );
    assert!(std::fs::read_to_string(&path)
        .expect("config text")
        .contains("# top"));

    restore(&mut settings).await.expect("restore");
    assert_eq!(
        crate::kimi_config::search_service(&path).expect("read service"),
        Some(original)
    );
    assert!(!settings.applied);
    assert!(server::running_port().await.is_none());
}

#[test]
#[serial_test::serial]
fn state_roundtrip_keeps_the_local_token() {
    let home = tempfile::tempdir().expect("temp home");
    let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
    let mut settings = KimiSearchSettings {
        port: 15724,
        ..Default::default()
    };
    let token = ensure_token(&mut settings);
    save(&settings).expect("save");
    let loaded = load().expect("load");
    assert_eq!(loaded.port, 15724);
    assert_eq!(loaded.token.as_deref(), Some(token.as_str()));
    let text = std::fs::read_to_string(state_path()).expect("state file");
    assert!(text.contains(&token));
}
