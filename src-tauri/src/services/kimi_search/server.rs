//! 本地搜索代理的 HTTP 服务（仅监听 127.0.0.1）。

use axum::{
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::sync::OnceLock;
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::sync::{oneshot, Mutex};
use tokio::task::JoinHandle;

use super::backends;
use super::KimiSearchSettings;
use crate::database::Database;

const MAX_REQUEST_BYTES: usize = 16 * 1024;

struct RunningServer {
    port: u16,
    shutdown: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
}

static SERVER: OnceLock<Mutex<Option<RunningServer>>> = OnceLock::new();
static LAST_ERROR: OnceLock<std::sync::Mutex<Option<String>>> = OnceLock::new();

fn slot() -> &'static Mutex<Option<RunningServer>> {
    SERVER.get_or_init(|| Mutex::new(None))
}

fn last_error_slot() -> &'static std::sync::Mutex<Option<String>> {
    LAST_ERROR.get_or_init(|| std::sync::Mutex::new(None))
}

fn set_error(message: Option<String>) {
    if let Ok(mut guard) = last_error_slot().lock() {
        *guard = message;
    }
}

pub fn last_error() -> Option<String> {
    last_error_slot()
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

#[derive(Clone)]
struct ServerState {
    db: Arc<Database>,
    settings: Arc<KimiSearchSettings>,
    token: String,
}

pub async fn running_port() -> Option<u16> {
    slot().lock().await.as_ref().map(|server| server.port)
}

pub async fn stop() {
    let running = slot().lock().await.take();
    if let Some(mut server) = running {
        if let Some(shutdown) = server.shutdown.take() {
            let _ = shutdown.send(());
        }
        let _ = tokio::time::timeout(Duration::from_secs(3), server.task).await;
    }
}

pub async fn restart(db: Arc<Database>, settings: KimiSearchSettings) -> Result<u16, String> {
    stop().await;
    let token = settings
        .token
        .clone()
        .filter(|token| !token.trim().is_empty())
        .ok_or_else(|| "缺少本地搜索代理令牌".to_string())?;
    let port = settings.port;
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|error| {
            let message = format!("无法监听 127.0.0.1:{port}: {error}");
            set_error(Some(message.clone()));
            message
        })?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("读取监听地址失败: {error}"))?
        .port();
    let state = ServerState {
        db,
        settings: Arc::new(settings),
        token,
    };
    let app = router(state);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await
        {
            log::warn!("[KimiSearch] 本地代理停止: {error}");
        }
    });
    *slot().lock().await = Some(RunningServer {
        port,
        shutdown: Some(shutdown_tx),
        task,
    });
    set_error(None);
    Ok(port)
}

fn router(state: ServerState) -> Router {
    Router::new()
        .route("/search", post(search))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
        .with_state(state)
}

#[derive(Deserialize)]
struct KimiSearchRequest {
    #[serde(default)]
    text_query: String,
    #[serde(default, rename = "search_mode")]
    _search_mode: Option<String>,
}

async fn search(
    State(state): State<ServerState>,
    headers: HeaderMap,
    Json(request): Json<KimiSearchRequest>,
) -> Response {
    if !authorized(&headers, &state.token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": {"message": "invalid local search token"}})),
        )
            .into_response();
    }
    let query = request.text_query.trim();
    if query.is_empty() {
        return Json(json!({"search_results": []})).into_response();
    }
    match backends::search(&state.db, &state.settings, query).await {
        Ok(results) => {
            set_error(None);
            Json(json!({"search_results": results})).into_response()
        }
        Err(message) => {
            log::warn!("[KimiSearch] 搜索失败: {message}");
            set_error(Some(message.clone()));
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({"error": {"message": message}})),
            )
                .into_response()
        }
    }
}

pub(super) fn authorized(headers: &HeaderMap, token: &str) -> bool {
    let Some(value) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let Some(bearer) = value.strip_prefix("Bearer ") else {
        return false;
    };
    bearer.as_bytes().ct_eq(token.as_bytes()).into()
}
