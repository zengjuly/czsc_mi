//! mystery-server：Axum 后端（M1 骨架）。
//! 提供 REST API + SSE 占位，静态托管 Leptos WASM 前端产物。
//! 环境变量：MYSTERY_RUST_PORT（默认 18620）、MYSTERY_WEB_DIR（前端静态目录）。

use axum::{
    extract::{Query, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{net::SocketAddr, path::PathBuf};
use tower_http::{cors::CorsLayer, services::ServeDir};

mod analysis;
mod data;

use data::SqlClient;

#[derive(Clone)]
struct AppState {
    started_at: String,
    web_dir: PathBuf,
    sql: SqlClient,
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
        sql: SqlClient::from_env(),
    };

    let api = Router::new()
        .route("/api/health", get(health))
        .route("/api/series", post(series))
        .route("/api/indices", get(indices))
        .route("/api/analysis", get(analysis_handler))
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
        "sql_enabled": st.sql.enabled(),
        "sql_url": st.sql.url_display(),
        "sql_configured": true,
    }))
}

#[derive(Debug, Deserialize)]
struct AnalysisQuery {
    code: String,
    #[serde(default = "default_bars")]
    bars: usize,
}

fn default_bars() -> usize { 300 }

/// 指数清单（真实库只读）。
async fn indices(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    if !st.sql.enabled() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let rs = st.sql.indices().await.map_err(|e| {
        eprintln!("[indices] {}", e);
        StatusCode::BAD_GATEWAY
    })?;
    let mut items: Vec<Value> = rs.rows.iter().map(|r| {
        json!({
            "code": rs.str_at(r, "code").unwrap_or_default(),
            "date": rs.str_at(r, "date").unwrap_or_default(),
            "close": rs.f64_at(r, "close").unwrap_or(0.0),
        })
    }).collect();
    items.sort_by(|a, b| a["code"].as_str().cmp(&b["code"].as_str()));
    Ok(Json(json!({"ok": true, "n": items.len(), "items": items})))
}

/// 单标的实时分析（真实 K 线 + mystery-core 计算）。
async fn analysis_handler(
    State(st): State<AppState>,
    Query(q): Query<AnalysisQuery>,
) -> Result<Json<Value>, StatusCode> {
    if !st.sql.enabled() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    if q.code.is_empty() || q.bars < 30 || q.bars > 2000 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let rs = st.sql.daily_bars(&q.code, q.bars).await.map_err(|e| {
        eprintln!("[analysis] {}", e);
        StatusCode::BAD_GATEWAY
    })?;
    let result = analysis::analyze_daily(&rs, &q.code).map_err(|e| {
        eprintln!("[analysis] {}", e);
        StatusCode::UNPROCESSABLE_ENTITY
    })?;
    Ok(Json(json!({"ok": true, "data": result})))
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
