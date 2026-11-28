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
        // M3b：扫描结果 / 板块 / 自选 / 个股详情（全部只读）
        .route("/api/scan/jobs", get(scan_jobs_handler))
        .route("/api/scan/results", get(scan_results_handler))
        .route("/api/scan/payload", get(scan_payload_handler))
        .route("/api/sectors", get(sectors_handler))
        .route("/api/sector/stats", get(sector_stats_handler))
        .route("/api/sector/bars", get(sector_bars_handler))
        .route("/api/sector/stocks", get(sector_stocks_handler))
        .route("/api/sector/analysis", get(sector_analysis_handler))
        .route("/api/watch/rules", get(watch_rules_handler))
        .route("/api/watch/detail", get(watch_detail_handler))
        .route("/api/stock/detail", get(stock_detail_handler))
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

// ===========================================================================
// M3b：只读展示 API（扫描结果 / 板块 / 自选 / 个股详情）
// ===========================================================================

fn guard_sql(st: &AppState) -> Result<(), StatusCode> {
    if st.sql.enabled() { Ok(()) } else { Err(StatusCode::SERVICE_UNAVAILABLE) }
}

#[derive(Debug, Deserialize)]
struct ScanJobsQuery {
    #[serde(default = "default_jobs_n")]
    n: usize,
}
fn default_jobs_n() -> usize { 20 }

/// 扫描任务列表。
async fn scan_jobs_handler(
    State(st): State<AppState>, Query(q): Query<ScanJobsQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let n = q.n.min(200);
    let rs = st.sql.scan_jobs(n).await.map_err(|e| { eprintln!("[scan/jobs] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "n": rs.rows.len(), "items": rs.as_items()})))
}

#[derive(Debug, Deserialize)]
struct ScanResultsQuery {
    job_id: i64,
    #[serde(default)]
    signal: String,
    #[serde(default = "default_min_score")]
    min_score: f64,
    #[serde(default = "default_results_n")]
    n: usize,
}
fn default_min_score() -> f64 { 0.0 }
fn default_results_n() -> usize { 200 }

/// 某次扫描的结果（信号过滤 + 最低分 + 限量）。
async fn scan_results_handler(
    State(st): State<AppState>, Query(q): Query<ScanResultsQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.job_id <= 0 || q.n == 0 || q.n > 2000 { return Err(StatusCode::BAD_REQUEST); }
    let sig = match q.signal.as_str() {
        "true_resonance" | "vap_atr" | "chip_low" => Some(q.signal.as_str()),
        _ => None,
    };
    let rs = st.sql.scan_results(q.job_id, sig, q.min_score, q.n).await
        .map_err(|e| { eprintln!("[scan/results] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "job_id": q.job_id, "n": rs.rows.len(), "items": rs.as_items()})))
}

#[derive(Debug, Deserialize)]
struct ScanPayloadQuery { job_id: i64, symbol: String }

/// 单条扫描结果完整 payload（个股详情）。
async fn scan_payload_handler(
    State(st): State<AppState>, Query(q): Query<ScanPayloadQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.job_id <= 0 || q.symbol.is_empty() { return Err(StatusCode::BAD_REQUEST); }
    let rs = st.sql.scan_payload(q.job_id, &q.symbol).await
        .map_err(|e| { eprintln!("[scan/payload] {}", e); StatusCode::BAD_GATEWAY })?;
    let payload = rs.rows.first()
        .and_then(|r| rs.str_at(r, "payload_json"))
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    Ok(Json(json!({"ok": true, "job_id": q.job_id, "symbol": q.symbol, "payload": payload})))
}

/// 板块清单。
async fn sectors_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let rs = st.sql.sectors().await.map_err(|e| { eprintln!("[sectors] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "n": rs.rows.len(), "items": rs.as_items()})))
}

/// 板块概览补数（成分股数 + K线最新日期）。
async fn sector_stats_handler(
    State(st): State<AppState>, Query(q): Query<CodeQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.code.is_empty() { return Err(StatusCode::BAD_REQUEST); }
    let rs = st.sql.sector_stats(&q.code).await
        .map_err(|e| { eprintln!("[sector/stats] {}", e); StatusCode::BAD_GATEWAY })?;
    let item = rs.as_items().into_iter().next().unwrap_or(Value::Null);
    Ok(Json(json!({"ok": true, "code": q.code, "stats": item})))
}

#[derive(Debug, Deserialize)]
struct SectorBarsQuery {
    code: String,
    #[serde(default = "default_bars")]
    n: usize,
}

/// 板块 K 线。
async fn sector_bars_handler(
    State(st): State<AppState>, Query(q): Query<SectorBarsQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.code.is_empty() || q.n < 30 || q.n > 2000 { return Err(StatusCode::BAD_REQUEST); }
    let rs = st.sql.sector_bars(&q.code, q.n).await
        .map_err(|e| { eprintln!("[sector/bars] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "code": q.code, "n": rs.rows.len(), "items": rs.as_items()})))
}

#[derive(Debug, Deserialize)]
struct CodeQuery { code: String }

/// 板块成分股。
async fn sector_stocks_handler(
    State(st): State<AppState>, Query(q): Query<CodeQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.code.is_empty() { return Err(StatusCode::BAD_REQUEST); }
    let rs = st.sql.sector_stocks(&q.code).await
        .map_err(|e| { eprintln!("[sector/stocks] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "code": q.code, "n": rs.rows.len(), "items": rs.as_items()})))
}

/// 板块实时分析（复用 core 指标 + 展示层，口径同个股）。
async fn sector_analysis_handler(
    State(st): State<AppState>, Query(q): Query<SectorBarsQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.code.is_empty() || q.n < 30 || q.n > 2000 { return Err(StatusCode::BAD_REQUEST); }
    let rs = st.sql.sector_bars(&q.code, q.n).await
        .map_err(|e| { eprintln!("[sector/analysis bars] {}", e); StatusCode::BAD_GATEWAY })?;
    let result = analysis::analyze_daily(&rs, &q.code).map_err(|e| {
        eprintln!("[sector/analysis] {}", e); StatusCode::UNPROCESSABLE_ENTITY
    })?;
    Ok(Json(json!({"ok": true, "data": result})))
}

/// 自选规则列表（含条件/标的数量）。
async fn watch_rules_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let rs = st.sql.watch_rules().await
        .map_err(|e| { eprintln!("[watch/rules] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "n": rs.rows.len(), "items": rs.as_items()})))
}

#[derive(Debug, Deserialize)]
struct WatchDetailQuery { id: i64 }

/// 单条规则详情（条件 + 标的）。
async fn watch_detail_handler(
    State(st): State<AppState>, Query(q): Query<WatchDetailQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.id <= 0 { return Err(StatusCode::BAD_REQUEST); }
    let cond = st.sql.watch_conditions(q.id).await
        .map_err(|e| { eprintln!("[watch/detail cond] {}", e); StatusCode::BAD_GATEWAY })?;
    let tgt = st.sql.watch_targets(q.id).await
        .map_err(|e| { eprintln!("[watch/detail tgt] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "id": q.id, "conditions": cond.as_items(), "targets": tgt.as_items()})))
}

/// 个股详情聚合：财务 + 行业 + 板块 + 分钟MACD。
/// code 接受库内格式 sh.600519 或 600519.SH（内部自动归一）。
async fn stock_detail_handler(
    State(st): State<AppState>, Query(q): Query<CodeQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.code.is_empty() { return Err(StatusCode::BAD_REQUEST); }
    let db_code = data::db_code_of(&q.code);
    let fin = st.sql.stock_financial(&db_code).await
        .map_err(|e| { eprintln!("[stock/detail fin] {}", e); StatusCode::BAD_GATEWAY })?;
    let ind = st.sql.stock_industry(&db_code).await
        .map_err(|e| { eprintln!("[stock/detail ind] {}", e); StatusCode::BAD_GATEWAY })?;
    let sec = st.sql.stock_sectors(&db_code).await
        .map_err(|e| { eprintln!("[stock/detail sec] {}", e); StatusCode::BAD_GATEWAY })?;
    // macd_state 用 600519.SH 格式
    let macd = st.sql.macd_states(&q.code).await
        .map_err(|e| { eprintln!("[stock/detail macd] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({
        "ok": true,
        "code": q.code,
        "db_code": db_code,
        "financial": fin.as_items().into_iter().next().unwrap_or(Value::Null),
        "industry": ind.as_items().into_iter().next().unwrap_or(Value::Null),
        "sectors": sec.as_items(),
        "macd": macd.as_items(),
    })))
}
