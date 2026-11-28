//! mystery-server：Axum 后端（M1 骨架）。
//! 提供 REST API + SSE 占位，静态托管 Leptos WASM 前端产物。
//! 环境变量：MYSTERY_RUST_PORT（默认 18620）、MYSTERY_WEB_DIR（前端静态目录）。

use axum::{
    extract::State,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{net::SocketAddr, path::PathBuf};
use tower_http::{cors::CorsLayer, services::ServeDir};

#[derive(Clone)]
struct AppState {
    started_at: String,
    web_dir: PathBuf,
}

#[derive(Debug, Deserialize)]
struct SeriesReq {
    values: Vec<f64>,
    #[serde(default = "default_period")]
    period: usize,
}

fn default_period() -> usize {
    20
}

#[derive(Debug, Serialize)]
struct SeriesResp {
    sma: Vec<Option<f64>>,
    ema: Vec<f64>,
}

#[tokio::main]
async fn main() {
    let port: u16 = std::env::var("MYSTERY_RUST_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(18620);
    let web_dir = PathBuf::from(
        std::env::var("MYSTERY_WEB_DIR").unwrap_or_else(|_| "./web-dist".to_string()),
    );
    let state = AppState {
        started_at: chrono_like_now(),
        web_dir,
    };

    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/series", post(series))
        .with_state(state.clone());

    // trunk 产物把 wasm/js/css 直接放在 dist/ 根目录，故将整个 web_dir 作为静态服务。
    // API 路由在上层优先匹配；其余路径（含 /）由 ServeDir 处理，找不到文件时回退 index.html。
    let static_files = ServeDir::new(&state.web_dir).fallback(
        tower_http::services::ServeFile::new(state.web_dir.join("index.html")),
    );
    let app = Router::new()
        .merge(api)
        .fallback_service(static_files)
        .layer(CorsLayer::permissive());

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    println!("mystery-server listening on http://{}", addr);
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("bind failed");
    axum::serve(listener, app)
        .await
        .expect("server failed");
}

fn chrono_like_now() -> String {
    // 避免额外依赖：用系统时间字符串
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix:{}", secs)
}

async fn health(State(st): State<AppState>) -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "mystery-server",
        "engine": "rust/axum",
        "started_at": st.started_at,
        "core_version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn series(
    State(_st): State<AppState>,
    Json(req): Json<SeriesReq>,
) -> Result<Json<SeriesResp>, StatusCode> {
    if req.values.is_empty() || req.values.len() > 100_000 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let sma = mystery_core::sma(&req.values, req.period);
    let ema = mystery_core::ema(&req.values, req.period);
    Ok(Json(SeriesResp { sma, ema }))
}
