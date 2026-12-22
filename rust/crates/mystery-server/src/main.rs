//! mystery-server：Axum 后端（M1 骨架）。
//! 提供 REST API + SSE 占位，静态托管 Leptos WASM 前端产物。
//! 环境变量：MYSTERY_RUST_PORT（默认 18620）、MYSTERY_WEB_DIR（前端静态目录）。

use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, Response, StatusCode},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{net::SocketAddr, path::PathBuf, sync::OnceLock};
use tower_http::{cors::CorsLayer, services::ServeDir};

mod analysis;
mod auth;
mod chan_plot;
mod data;
mod pinyin;
mod scan_table;
mod resonance;
mod cron;
mod watchlist;
mod native_data;
mod native_config;
mod native_watchlist;
mod native_tdx;
mod native_watch_check;
mod native_report;
mod native_sql_gateway;
mod native_accum;
mod native_sector;
mod native_scan;
mod native_bg_scan;
mod native_market_detail;
mod native_scan_report;
mod native_maintain;
mod native_sync;
mod native_cli_orch;
mod native_liquidity; // W546: liquidity CLI
mod native_industry; // W548: 个股主板块归属单表 + 板块源解耦
mod native_hk_index; // W549: 港股指数跟踪（ETF 行情映射）

mod native_minute_macd;
mod native_mifav;
mod native_rebuild;
mod native_notify;
mod tdx_industries;

/// 测试专用：设置 MYSTERY_WATCHLIST 等环境变量的测试必须串行，避免并发竞争。
#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use data::SqlClient;

#[derive(Clone)]
struct AppState {
    started_at: String,
    web_dir: PathBuf,
    sql: SqlClient,
    /// M3c：写操作总开关（MYSTERY_WRITE_ENABLED=1），默认关闭。
    write_enabled: bool,
    /// 扫描 CLI 路径（默认生产 venv 的 czsc-mi）。
    cli_path: String,
    /// 生产库路径（注入后台 CLI）。
    db_path: String,
    /// 后台扫描日志目录。
    log_dir: PathBuf,
    /// 原版 Python 项目根目录（缠论图脚本 + flag override 用）。
    repo_dir: PathBuf,
}

impl AppState {
    fn write_guard(&self) -> Result<(), StatusCode> {
        if self.write_enabled { Ok(()) } else { Err(StatusCode::FORBIDDEN) }
    }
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
    // W526：czsc_mi 本模块维护类 CLI（替代 Python czsc-mi 子命令）。
    // 用法：mystery-server --cli <audit|cleanup|sync-turnover> [args...]
    {
        let a: Vec<String> = std::env::args().collect();
        if a.len() >= 2 && a[1] == "--cli" {
            let sub: Vec<&str> = a[2..].iter().map(|s| s.as_str()).collect();
            let handled = if let Some(r) = native_sync::run(&sub) { Some(r) }
                          else if let Some(r) = native_minute_macd::run(&sub) { Some(r) }
                          else if let Some(r) = native_mifav::run(&sub) { Some(r) }
                          else if let Some(r) = native_rebuild::run(&sub) { Some(r) }
                          else if let Some(r) = native_notify::run(&sub) { Some(r) }
                          // W546：流动性清扫+结构突破+回踩确认 CLI
                          else if sub.first().copied() == Some("liquidity") { Some(native_liquidity::run(&sub[1..])) }
                          // W548：个股主板块归属单表回填
                          else if sub.first().copied() == Some("industry-backfill") { Some(native_industry::run(&sub[1..])) }
                          // W591：按 job_id 从 scan_results 重建并刷新历史报告（展示层修复后刷新用）
                          else if sub.first().copied() == Some("regen-report") {
                              let jid = sub.get(1).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
                              if jid <= 0 { Some(Err("用法: regen-report <job_id>".into())) }
                              else {
                                  let s = SqlClient::from_env();
                                  Some(native_scan_report::regen_report(&s, jid))
                              }
                          }
                          // E-2（W537）：编排层子命令（scan/watch/daily），在 native_maintain 之前拦截。
                          else if let Some(r) = native_cli_orch::run(&sub) { Some(r) }
                          else { native_maintain::run(&sub) };
            match handled {
                Some(Ok(v)) => println!("{}", serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())),
                Some(Err(e)) => { eprintln!("[cli] {}", e); std::process::exit(1); }
                None => { eprintln!("[cli] 未知子命令: {:?}", sub.first()); std::process::exit(2); }
            }
            return;
        }
    }

    // W499：bg 后台扫描子进程模式（systemd-run 拉起本二进制，不启 HTTP server）。
    // 用法：mystery-server --bg-sector <code> <name> <task_id> --bg-task-id <task_id>
    // 与 `launch_sector_scan` 对齐；--bg-task-id 供 stop_task_process 的 pkill 兜底。
    if let Some(result) = maybe_run_bg_sector() {
        match result {
            Ok(v) => println!("{}", v),
            Err(e) => { eprintln!("[bg-sector] {}", e); std::process::exit(1); }
        }
        return;
    }

    // W503：个股分析原生现算诊断 CLI（对拍/排障用，不启 HTTP server）。
    // 用法：mystery-server --analyze-live-native <symbol> [include_detail=1]
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--analyze-live-native" {
        let symbol = args[2].trim().to_string();
        let detail = args.get(3).map(|s| s != "0").unwrap_or(true);
        let sql = crate::data::SqlClient::from_env();
        match native_scan::live_payload_for_analyze(&sql, &symbol, detail) {
            Some(v) => println!("{}", serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())),
            None => { eprintln!("[analyze-live-native] 无日K数据: {}", symbol); std::process::exit(1); }
        }
        return;
    }

    // W506：指数/板块研判原生现算诊断 CLI（对拍/排障用，不启 HTTP server）。
    // 用法：mystery-server --market-detail-native <index|sector> <code> [name]
    if args.len() >= 4 && args[1] == "--market-detail-native" {
        let kind = args[2].trim().to_string();
        let code = args[3].trim().to_string();
        let name = args.get(4).map(|s| s.trim().to_string()).unwrap_or_default();
        if !matches!(kind.as_str(), "index" | "sector") {
            eprintln!("[market-detail-native] kind 须为 index|sector"); std::process::exit(1);
        }
        let sql = crate::data::SqlClient::from_env();
        println!("{}", serde_json::to_string(
            &native_market_detail::market_detail(&sql, &kind, &code, &name)
        ).unwrap_or_else(|_| "{}".into()));
        return;
    }

    // W535：日报报告只读生成 CLI（不写库、不发通知，仅写 MYSTERY_OUTPUT_DIR）。
    // 用法：mystery-server --report-dry [limit]
    if args.len() >= 2 && args[1] == "--report-dry" {
        let limit = args.get(2).and_then(|s| s.parse::<usize>().ok()).unwrap_or(5);
        let sql = crate::data::SqlClient::from_env();
        let (rows, failed) = crate::native_bg_scan::build_scan_rows(&sql, "watchlist", Some(limit))
            .unwrap_or_else(|e| { eprintln!("[report-dry] {}", e); std::process::exit(1); });
        match crate::native_scan_report::write_report(&sql, 0, &rows, "watchlist") {
            Ok(v) => println!("{}", serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())),
            Err(e) => { eprintln!("[report-dry] write_report: {}", e); std::process::exit(1); }
        }
        let _ = failed;
        return;
    }

    // W535：日报「行业板块」sheet 只读对拍 CLI（不写库、不发通知，安全）。
    // 用法：mystery-server --sector-rows-dry
    // 输出 sector_rows() 的全部行（通达信经典 56 行业全景），供端到端验证。
    if args.len() >= 2 && args[1] == "--sector-rows-dry" {
        let sql = crate::data::SqlClient::from_env();
        let rows = crate::native_scan_report::sector_rows(&sql, &[]);
        println!("{}", serde_json::to_string(&json!({
            "ok": true, "n": rows.len(), "rows": rows
        })).unwrap_or_else(|_| "{}".into()));
        return;
    }

    // W513：后台扫描只读对拍 CLI（不落库、不写台账，安全）。
    // 用法：mystery-server --bg-scan-dry <watchlist|market> [limit]
    if args.len() >= 3 && args[1] == "--bg-scan-dry" {
        let kind = args[2].trim().to_string();
        let limit = args.get(3).and_then(|s| s.parse::<usize>().ok());
        let sql = crate::data::SqlClient::from_env();
        match native_bg_scan::build_scan_rows(&sql, &kind, limit) {
            Ok((rows, failed)) => {
                println!("{}", serde_json::to_string(&json!({
                    "ok": true, "kind": kind, "n": rows.len(), "failed": failed,
                    "rows": rows,
                })).unwrap_or_else(|_| "{}".into()));
            }
            Err(e) => { eprintln!("[bg-scan-dry] {}", e); std::process::exit(1); }
        }
        return;
    }

    // W513：后台全量扫描原生诊断 CLI（对拍/排障用，不启 HTTP server）。
    // 用法：mystery-server --bg-scan <watchlist|market> <task_id> [limit]
    if args.len() >= 4 && args[1] == "--bg-scan" {
        let kind = args[2].trim().to_string();
        let task_id = args[3].trim().to_string();
        // W516：兼容 --bg-task-id <id> 终止标记（launch_scan 透传，供 pkill 兜底）；
        // limit 仅从第 5 个参数中取纯数字，跳过 --bg-task-id 标记。
        let limit = args.get(4).and_then(|s| s.parse::<usize>().ok());
        if let Some(pos) = args.iter().position(|s| s == "--bg-task-id") {
            if let Some(mark) = args.get(pos + 1) {
                if mark != &task_id {
                    eprintln!("[bg-scan] task_id 终止标记不一致");
                    std::process::exit(1);
                }
            }
        }
        let sql = crate::data::SqlClient::from_env();
        match native_bg_scan::bg_scan(&sql, &kind, &task_id, limit) {
            Ok(v) => println!("{}", serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())),
            Err(e) => { eprintln!("[bg-scan] {}", e); std::process::exit(1); }
        }
        return;
    }

    // W508：自选股原生子命令诊断 CLI（对拍/排障用，不启 HTTP server）。
    // 用法：mystery-server --watchlist-native <subcommand> [args...]
    // 输出与 Python 桥接同构的单行 JSON；环境变量隔离数据目录。
    if args.len() >= 2 && args[1] == "--watchlist-native" {
        let sub: Vec<&str> = args[2..].iter().map(|s| s.as_str()).collect();
        match native_watchlist::run_watchlist(&sub) {
            Ok(Some(v)) => println!("{}", serde_json::to_string(&v).unwrap_or_else(|_| "{}".into())),
            Ok(None) => { eprintln!("[watchlist-native] 子命令回退Python（不应发生）"); std::process::exit(2); }
            Err(e) => { eprintln!("[watchlist-native] {}", e); std::process::exit(1); }
        }
        return;
    }

    // W521：SQL-over-HTTP 网关子命令（替代 Python sql_server.py，Rust server 自身数据源）。
    // 用法：mystery-server --sql-gateway
    // 环境变量：MYSTERY_DB_PATH / MYSTERY_SQL_TOKEN / MYSTERY_SQL_PORT / MYSTERY_SQL_BIND / MYSTERY_SQL_MAX_ROWS
    if args.len() >= 2 && args[1] == "--sql-gateway" {
        let db_path = std::env::var("MYSTERY_DB_PATH")
            .unwrap_or_else(|_| "/home/ubuntu/stock/data/db/mystery_cache.db".to_string());
        let token = std::env::var("MYSTERY_SQL_TOKEN").unwrap_or_default();
        let port: u16 = std::env::var("MYSTERY_SQL_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(18610);
        let bind = std::env::var("MYSTERY_SQL_BIND").unwrap_or_else(|_| "127.0.0.1".to_string());
        let max_rows: usize = std::env::var("MYSTERY_SQL_MAX_ROWS").ok().and_then(|s| s.parse().ok()).unwrap_or(200000);
        native_sql_gateway::run_gateway(db_path, token, port, bind, max_rows).await;
        return;
    }

    let port: u16 = std::env::var("MYSTERY_RUST_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(18620);
    let web_dir = PathBuf::from(
        std::env::var("MYSTERY_WEB_DIR").unwrap_or_else(|_| "./web-dist".to_string()),
    );
    let write_enabled = std::env::var("MYSTERY_WRITE_ENABLED")
        .map(|v| v == "1").unwrap_or(false);
    let cli_path = std::env::var("MYSTERY_CLI_PATH")
        .unwrap_or_else(|_| "/home/ubuntu/stock/venv/bin/czsc-mi".to_string());
    let db_path = std::env::var("MYSTERY_DB_PATH")
        .unwrap_or_else(|_| "/home/ubuntu/stock/data/db/mystery_cache.db".to_string());
    let log_dir = PathBuf::from(std::env::var("MYSTERY_LOG_DIR")
        .unwrap_or_else(|_| format!("{}/.local/state/czsc-mi", std::env::var("HOME").unwrap_or_else(|_| "/home/ubuntu".into()))));
    // 原版项目根（缠论图脚本 + flag override 用；可 env 覆盖）。
    let repo_dir = PathBuf::from(std::env::var("MYSTERY_REPO_DIR")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi".to_string()));
    let state = AppState {
        started_at: chrono_like_now(),
        web_dir,
        sql: SqlClient::from_env(),
        write_enabled,
        cli_path,
        db_path,
        log_dir,
        repo_dir,
    };

    let api = Router::new()
        // W249：登录鉴权（凭据文件存在时自动启用，白名单见 auth.rs）
        .route("/api/auth/login", post(auth::login_handler))
        .route("/api/auth/status", get(auth::status_handler))
        .route("/api/health", get(health))
        // W227：本地 plotly.js（缠论图去外网 CDN，消除用户端 15s 卡顿；随源码部署不受 trunk 清空影响）
        .route("/api/plotly.js", get(plotly_js_handler))
        .route("/api/series", post(series))
        .route("/api/indices", get(indices))
        .route("/api/analysis", get(analysis_handler))
        // M3b：扫描结果 / 板块 / 自选 / 个股详情（全部只读）
        .route("/api/scan/jobs", get(scan_jobs_handler))
        .route("/api/scan/results", get(scan_results_handler))
        .route("/api/scan/table", get(scan_table_handler))
        .route("/api/scan/reports", get(scan_reports_handler))
        // W231：扫描报告详情的板块分析页（各大指数/行业板块/三振诊断）。
        .route("/api/scan/report-context", get(scan_report_context_handler))
        .route("/api/sector/strength", get(sector_strength_handler))
        .route("/api/sector/strength/tdx", get(sector_strength_tdx_handler))
        // W539：板块钻取页通达信经典 56 行业清单（口径同日报/强度表）
        .route("/api/sector/tdx/list", get(sector_tdx_list_handler))
        .route("/api/system/status", get(system_status_handler))
        .route("/api/scan/payload", get(scan_payload_handler))
        // W263：网络板块信息层（injoyai/tdx 经通达信协议直取，非 tdx_local）
        .route("/api/tdx/sectors", get(tdx_sectors_handler))
        .route("/api/tdx/sector/stocks", get(tdx_sector_stocks_handler))
        .route("/api/tdx/stock/industry", get(tdx_stock_industry_handler))
        .route("/api/sectors", get(sectors_handler))
        .route("/api/sector/search", get(sector_search_handler))
        .route("/api/sector/stats", get(sector_stats_handler))
        .route("/api/sector/bars", get(sector_bars_handler))
        .route("/api/sector/stocks", get(sector_stocks_handler))
        .route("/api/sector/analysis", get(sector_analysis_handler))
        // W254：指数/板块研判详情（复用原版 analyze_index/analyze_sector）
        .route("/api/market/detail", get(market_detail_handler))
        // W223：板块成分股扫描快捷入口（对齐原版板块钻取页两个按钮）
        .route("/api/sector/scan/stocks", get(sector_scan_stocks_handler))
        .route("/api/sector/scan/top10", post(sector_scan_top10_handler))
        .route("/api/sector/scan/bg", post(sector_scan_bg_handler))
        .route("/api/watch/rules", get(watch_rules_handler))
        .route("/api/watch/detail", get(watch_detail_handler))
        .route("/api/stock/detail", get(stock_detail_handler))
        .route("/api/stock/search", get(stock_search_handler))
        .route("/api/search/all", get(unified_search_handler))
        // M3c：后台任务编排（写操作，受 MYSTERY_WRITE_ENABLED 保护）
        .route("/api/task/start", post(task_start_handler))
        .route("/api/task/stop", post(task_stop_handler))
        .route("/api/task/list", get(task_list_handler))
        .route("/api/task/delete", post(task_delete_handler))
        .route("/api/scan/job/delete", post(scan_job_delete_handler))
        // P1-d：数据维护（八类重建，写操作受 MYSTERY_WRITE_ENABLED 保护）
        .route("/api/rebuild/targets", get(rebuild_targets_handler))
        .route("/api/rebuild/start", post(rebuild_start_handler))
        // P2-a：定时任务管理（读只读；写操作受 MYSTERY_WRITE_ENABLED 保护）
        .route("/api/cron/list", get(cron_list_handler))
        .route("/api/cron/toggle", post(cron_toggle_handler))
        .route("/api/cron/add", post(cron_add_handler))
        .route("/api/cron/remove", post(cron_remove_handler))
        // P2-b：自选股分级（W192）
        .route("/api/watchlist/items", get(watchlist_items_handler))
        .route("/api/watchlist/priority", post(watchlist_priority_handler))
        // P3：个股页完整明细（自动取最新 job 的 payload）
        .route("/api/stock/full", get(stock_full_handler))
        .route("/api/stock/analyze-live", get(stock_analyze_live_handler))
        // W547：流动性清扫+结构突破+回踩确认（个股分析详情区块）
        .route("/api/stock/liquidity", get(stock_liquidity_handler))
        // W217：缠论交互图（复用原版 CzscAdapter.plot_html 生成自包含 HTML）
        .route("/api/stock/chan-image", get(chan_image_handler))
        // W218：运行时配置覆盖层网页读写（5组，复用原版函数原子写）
        .route("/api/config/overview", get(config_overview_handler))
        .route("/api/config/save", post(config_save_handler))
        .route("/api/config/reset", post(config_reset_handler))
        // W219：自选股管理（导入/导出/板块同步/持仓/增删；读只读、写受 write_guard 保护）
        .route("/api/watchlist/overview", get(wl_overview_handler))
        .route("/api/watchlist/export", get(wl_export_handler))
        .route("/api/watchlist/import", post(wl_import_handler))
        .route("/api/watchlist/import-tdx", post(wl_import_tdx_handler))
        .route("/api/watchlist/sync-boards", post(wl_sync_boards_handler))
        .route("/api/watchlist/refresh-board-names", post(wl_refresh_boards_handler))
        .route("/api/watchlist/hold", post(wl_hold_handler))
        // W253：批量修改自选股子目录（board add/remove/replace）
        .route("/api/watchlist/board", post(wl_board_handler))
        .route("/api/watchlist/add", post(wl_add_handler))
        .route("/api/watchlist/remove", post(wl_remove_handler))
        // W557：批量移出自选股（写操作受 write_guard 保护，一次落盘+备份）
        .route("/api/watchlist/remove-batch", post(wl_remove_batch_handler))
        // W220：观测条件规则 CRUD（读走 /api/watch/rules|detail；写受 write_guard 保护）
        .route("/api/watch/rule/add", post(wr_add_handler))
        .route("/api/watch/rule/update", post(wr_update_handler))
        .route("/api/watch/rule/delete", post(wr_delete_handler))
        .route("/api/watch/rule/check", post(wr_check_handler))
        // W226：动态作用域解析（全部自选股 / 子目录，只读）
        .route("/api/watch/resolve", get(wr_resolve_handler))
        .route("/api/watch/boards", get(wr_boards_handler))
        // W222：个股评论 CRUD（原版个股详情页底部功能，复用原版 MysteryDB）。
        .route("/api/comment/list", get(comment_list_handler))
        .route("/api/comment/add", post(comment_add_handler))
        .route("/api/comment/update", post(comment_update_handler))
        .route("/api/comment/delete", post(comment_delete_handler))
        .layer(axum::middleware::from_fn(auth::auth_middleware))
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
        "write_enabled": st.write_enabled,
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
    // 8 只宽基指数中文名（对齐原版 index_analysis.MAJOR_INDEXES 口径）。
    let names: std::collections::HashMap<&str, &str> = [
        ("sh.000001", "上证指数"), ("sz.399001", "深证成指"), ("sz.399006", "创业板指"),
        ("sh.000300", "沪深300"), ("sh.000016", "上证50"), ("sh.000905", "中证500"),
        ("sh.000688", "科创50"), ("sh.000852", "中证1000"),
    ].into_iter().collect();
    let mut items: Vec<Value> = rs.rows.iter().map(|r| {
        let code = rs.str_at(r, "code").unwrap_or_default();
        json!({
            "code": code.clone(),
            "name": names.get(code.as_str()).unwrap_or(&"").to_string(),
            "date": rs.str_at(r, "date").unwrap_or_default(),
            "close": rs.f64_at(r, "close").unwrap_or(0.0),
        })
    }).collect();
    // W549：追加港股指数跟踪（用对应 ETF 行情驱动，如恒生科技指数→159742）。
    let hk = native_hk_index::index_items(&st.sql).await;
    items.extend(hk);
    // 按 MAJOR_INDEXES 原始顺序展示（上证→深成→创业板→…），港股指数排末尾。
    let order = ["sh.000001","sz.399001","sz.399006","sh.000300","sh.000016","sh.000905","sh.000688","sh.000852"];
    items.sort_by_key(|it| {
        let c = it["code"].as_str().unwrap_or("");
        order.iter().position(|x| *x == c).unwrap_or(99)
    });
    Ok(Json(json!({"ok": true, "n": items.len(), "items": items})))
}

/// W227：8 只宽基指数代码→中文名（对齐原版 MAJOR_INDEXES，供 indices/unified search 共用）。
fn major_index_names() -> &'static [(&'static str, &'static str)] {
    &[
        ("sh.000001", "上证指数"), ("sz.399001", "深证成指"), ("sz.399006", "创业板指"),
        ("sh.000300", "沪深300"), ("sh.000016", "上证50"), ("sh.000905", "中证500"),
        ("sh.000688", "科创50"), ("sh.000852", "中证1000"),
    ]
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

/// 百分号编码（UTF-8 字节），用于中文文件名下载链接。
fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'/' | b'?' | b'&' | b'=') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// W230：从原版覆盖层 JSON 读开关生效值（env > override 文件 > 默认）。
/// 与 Python runtime_settings.chan_options_effective / candle_options_effective 同口径。
fn flag_effective(repo_dir: &std::path::Path, env_key: &str, ov_file: &str, default: bool) -> bool {
    if let Ok(v) = std::env::var(env_key) {
        if !v.is_empty() {
            return matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes");
        }
    }
    let ov = repo_dir.join("data").join(ov_file);
    if let Ok(txt) = std::fs::read_to_string(&ov) {
        if let Ok(obj) = serde_json::from_str::<Value>(&txt) {
            if let Some(val) = obj.get(env_key) {
                let sv = val.as_str().unwrap_or("").trim().to_ascii_lowercase();
                if !sv.is_empty() {
                    return matches!(sv.as_str(), "1" | "true" | "on" | "yes");
                }
            }
        }
    }
    default
}

/// P1-c：系统状态（对齐原版 view_system 只读信息块）。
async fn system_status_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let env_or = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    let kline_latest = match st.sql.query(
        "SELECT MAX(date) AS d FROM stock_kline_data", vec![]).await {
        Ok(rs) => rs.as_items().first().and_then(|x| x.get("d")).and_then(|v| v.as_str())
            .unwrap_or("").to_string(),
        Err(_) => String::new(),
    };
    let cfg = json!({
        "MYSTERY_DB_PATH": st.db_path,
        "rust服务": format!("0.0.0.0:{}", env_or("MYSTERY_RUST_PORT", "18620")),
        "CLI路径": st.cli_path,
        "写操作": if st.write_enabled { "启用" } else { "只读" },
        "chan开关": if flag_effective(&st.repo_dir, "MYSTERY_CHAN_ENABLED", "chan_override.json", true) { "开" } else { "关" },
        "混合分开关": if flag_effective(&st.repo_dir, "MYSTERY_CHAN_SCORE", "chan_override.json", false) { "开" } else { "关（默认）" },
        "K线形态开关": if flag_effective(&st.repo_dir, "MYSTERY_CANDLE_ENABLED", "candlestick_override.json", true) { "开" } else { "关" },
        "rule_ver": "mystery-1.22.30-compat-patgate",
        "库内kline最新日": if kline_latest.is_empty() { "空".to_string() } else { kline_latest },
        "SQL通道": st.sql.url_display(),
        "行情降级顺序": "db → ths_official → tdx_api → tdx_local",
    });
    Ok(Json(json!({"ok": true, "config": cfg})))
}

/// P1-b：板块强度表（对齐原版 `_sector_strength_table`）。
/// 遍历 active 板块，按板块 K 线算强度分 + 近5/10/20日涨跌，按强度分降序。
async fn sector_strength_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let meta = st.sql.sectors().await
        .map_err(|e| { eprintln!("[sector/strength meta] {}", e); StatusCode::BAD_GATEWAY })?;
    let klines = st.sql.sector_kline_recent().await
        .map_err(|e| { eprintln!("[sector/strength kline] {}", e); StatusCode::BAD_GATEWAY })?;
    // 按 ths_ 规范化的 sector_code 分组：close/amount/trade_date 序列
    use std::collections::HashMap;
    let mut by: HashMap<String, (Vec<f64>, Vec<f64>)> = HashMap::new();
    for item in klines.as_items() {
        let code = item.get("sector_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let close = item.get("close").and_then(|v| v.as_f64());
        let amount = item.get("amount").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if let Some(c) = close {
            let pair = by.entry(code).or_insert_with(|| (Vec::new(), Vec::new()));
            pair.0.push(c);
            pair.1.push(amount);
        }
    }
    let mut items: Vec<Value> = Vec::new();
    for m in meta.as_items() {
        let raw = m.get("sector_code").and_then(|v| v.as_str()).unwrap_or("");
        let name = m.get("sector_name").and_then(|v| v.as_str()).unwrap_or("");
        if name.is_empty() { continue; }
        // 规范化到 ths_ 前缀（sector_meta 已是 ths_ 格式；.TI 格式兼容）
        let ths = if raw.starts_with("ths_") { raw.to_string() } else { format!("ths_{}", raw.split('.').next().unwrap_or(raw)) };
        let disp = raw.to_string(); // 保留 meta 原始 code 格式（原版 get_sector_meta 混合 ths_/.TI）
        let (closes, amounts) = match by.get(&ths) { Some(v) => (v.0.as_slice(), v.1.as_slice()), None => (&[][..], &[][..]) };
        let score = if closes.is_empty() { json!(null) } else { json!(mystery_core::sector_strength::industry_score(closes, amounts)) };
        let c5 = mystery_core::sector_strength::change_pct(closes, 5).map(|v| json!(v)).unwrap_or(Value::Null);
        let c10 = mystery_core::sector_strength::change_pct(closes, 10).map(|v| json!(v)).unwrap_or(Value::Null);
        let c20 = mystery_core::sector_strength::change_pct(closes, 20).map(|v| json!(v)).unwrap_or(Value::Null);
        items.push(json!({"板块": name, "代码": disp, "强度分": score,
                          "近5日%": c5, "近10日%": c10, "近20日%": c20}));
    }
    items.sort_by(|a, b| {
        let sa = a.get("强度分").and_then(|v| v.as_f64());
        let sb = b.get("强度分").and_then(|v| v.as_f64());
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    let n = items.len();
    Ok(Json(json!({"ok": true, "n": n, "items": items})))
}

/// W262：通达信标准行业板块强度表（34 个二级行业，tdx_880xxx / source_type=tdx_api）。
/// 信息走 tdzs.cfg 映射（同步时写入 sector_name），行情走 tdx_api 容器 880 指数——
/// 严格符合 W260 铁律：不碰同花顺 ths_/.TI，避免代码碰撞串味。
/// 复用 mystery_core::sector_strength 的同一套评分口径（对齐原版 industry_score）。
async fn sector_strength_tdx_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let klines = st.sql.industry_kline_recent().await
        .map_err(|e| { eprintln!("[sector/strength/tdx kline] {}", e); StatusCode::BAD_GATEWAY })?;
    use std::collections::HashMap;
    // code -> (name, closes, amounts)
    let mut by: HashMap<String, (String, Vec<f64>, Vec<f64>)> = HashMap::new();
    for item in klines.as_items() {
        let code = item.get("sector_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if code.is_empty() { continue; }
        let name = item.get("sector_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if let Some(c) = item.get("close").and_then(|v| v.as_f64()) {
            let amt = item.get("amount").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let e = by.entry(code).or_insert_with(|| (name, Vec::new(), Vec::new()));
            e.1.push(c);
            e.2.push(amt);
        }
    }
    let mut items: Vec<Value> = Vec::new();
    for (code, (name, closes, amounts)) in by.iter() {
        if name.is_empty() || closes.is_empty() { continue; }
        let score = mystery_core::sector_strength::industry_score(closes, amounts);
        let c5 = mystery_core::sector_strength::change_pct(closes, 5);
        let c10 = mystery_core::sector_strength::change_pct(closes, 10);
        let c20 = mystery_core::sector_strength::change_pct(closes, 20);
        // 展示代码用 880xxx（去掉 tdx_ 前缀），符合通达信口径
        let disp = code.strip_prefix("tdx_").unwrap_or(code);
        items.push(json!({
            "板块": name,
            "代码": format!("tdx_{}", disp),
            "指数代码": disp,
            "T码": "",
            "强度分": score,
            "近5日%": c5.map(|v| json!(v)).unwrap_or(Value::Null),
            "近10日%": c10.map(|v| json!(v)).unwrap_or(Value::Null),
            "近20日%": c20.map(|v| json!(v)).unwrap_or(Value::Null),
            "最新收盘": closes.last().copied().unwrap_or(0.0),
        }));
    }
    items.sort_by(|a, b| {
        let sa = a.get("强度分").and_then(|v| v.as_f64());
        let sb = b.get("强度分").and_then(|v| v.as_f64());
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    let n = items.len();
    Ok(Json(json!({"ok": true, "n": n, "source": "tdx_api:880", "items": items})))
}

/// W539：板块钻取页通达信经典 56 行业清单（口径与日报「行业板块」sheet、板块强度表一致）。
/// 返回字段对齐前端板块清单：sector_code=tdx_880xxx / sector_name / parent_type=一级归口 /
/// initials=首字母。零外部依赖，清单编译进二进制。
async fn sector_tdx_list_handler() -> Result<Json<Value>, StatusCode> {
    let items: Vec<Value> = tdx_industries::list().iter().map(|(name, code, l1)| {
        json!({
            "sector_code": tdx_industries::kline_code(code),
            "sector_name": name,
            "parent_type": l1,
            "initials": pinyin::initials(name).to_lowercase(),
            "index_code": code,
        })
    }).collect();
    Ok(Json(json!({"ok": true, "n": items.len(), "source": "tdx_classic_56", "items": items})))
}

/// P0-3：列出生产 output 目录的扫描报告 Excel（复用 Python 生成的 4-sheet/65+ 列文件）。
/// 返回 {items:[{name, job_id, date, size_kb, url}], n}；url 指向 nginx /reports/ 静态直链。
async fn scan_reports_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let out_dir_str = std::env::var("MYSTERY_OUTPUT_DIR")
        .unwrap_or_else(|_| "/home/ubuntu/stock/output".into());
    let out_dir = std::path::Path::new(&out_dir_str);
    let mut items: Vec<Value> = Vec::new();
    let mut has_job_report = false;
    if let Ok(rd) = std::fs::read_dir(out_dir) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().to_string();
            // 扫描报告_job{id}_{yyyymmdd}.xlsx
            if !name.starts_with("扫描报告_job") || !name.ends_with(".xlsx") { continue; }
            let rest = name.trim_start_matches("扫描报告_job");
            let job_id = rest.split('_').next().and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
            let date_part = rest.split('_').nth(1).unwrap_or("").trim_end_matches(".xlsx").to_string();
            let size_kb = ent.metadata().map(|m| m.len() / 1024).unwrap_or(0);
            let url = format!("/reports/{}", pct_encode(&name));
            items.push(json!({"name": name, "job_id": job_id, "date": date_part,
                              "size_kb": size_kb, "url": url}));
            has_job_report = true;
        }
    }
    // W265：对齐 Python W162 `_daily_report_path()` —— 生产 cron 日报落盘用
    // 「每日股票分析报告_YYYYMMDD.xlsx」（不含 job_id），并无 job 专属报告。
    // 台账/详情页按 job_id 匹配不到时，返回最新一份正式日报作为通用 Excel，
    // 前端据此渲染下载链接，避免「Excel 报告中没有板块分析」。
    if !has_job_report {
        let mut daily: Vec<_> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(out_dir) {
            for ent in rd.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if name.starts_with("每日股票分析报告_") && name.ends_with(".xlsx")
                    && !name.contains("回放") {
                    daily.push(ent);
                }
            }
        }
        if let Some(ent) = daily.into_iter().max_by_key(|e| {
            e.metadata().ok().and_then(|m| m.modified().ok())
        }) {
            let name = ent.file_name().to_string_lossy().to_string();
            let date_part = name.trim_start_matches("每日股票分析报告_")
                .trim_end_matches(".xlsx").to_string();
            let size_kb = ent.metadata().map(|m| m.len() / 1024).unwrap_or(0);
            let url = format!("/reports/{}", pct_encode(&name));
            items.push(json!({"name": name, "job_id": 0, "date": date_part,
                              "size_kb": size_kb, "url": url, "fallback": true}));
        }
    }
    items.sort_by(|a, b| b.get("date").and_then(|v| v.as_str()).cmp(&a.get("date").and_then(|v| v.as_str())));
    let n = items.len();
    let _ = &st;
    Ok(Json(json!({"ok": true, "n": n, "items": items})))
}

/// P0-2：扫描结果展示表（全 ~66 列派生，对齐原版 _scan_table_data）。
/// 返回 {columns:[{name,type}], rows:[[...]], n}；前端据此渲染冻结/链接/筛选/排序。
async fn scan_table_handler(
    State(st): State<AppState>, Query(q): Query<ScanResultsQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.job_id <= 0 || q.n == 0 || q.n > 3000 { return Err(StatusCode::BAD_REQUEST); }
    // P1-a：W193/W99 为 payload 层门闩筛选，不能用 SQL 标量表列
    let adv = match q.signal.as_str() {
        "all_but_market" | "market_mismatch" => Some(q.signal.as_str()),
        _ => None,
    };
    let sql_sig = match q.signal.as_str() {
        "true_resonance" | "vap_atr" | "chip_low" => Some(q.signal.as_str()),
        _ => None,
    };
    // 高级筛选需拉全量再过滤（不受 SQL LIMIT 过早截断）
    let fetch_n = if adv.is_some() { 20000 } else { q.n };
    let rs = st.sql.scan_payloads(q.job_id, sql_sig, q.min_score, fetch_n).await
        .map_err(|e| { eprintln!("[scan/table] {}", e); StatusCode::BAD_GATEWAY })?;
    let items = rs.as_items();
    // W542-3：与 rows 平行的拼音首字母数组（小写），供前端筛选框做首字母匹配；
    // 不改变 build_row 的 66 列金标结构，仅新增一个响应字段。
    let mut initials: Vec<String> = Vec::new();
    // W591：个股行「指数研判」列用大盘（上证指数）研判兜底，整列不再全为「—」。
    let market_judge = native_market_detail::market_judge_value(&st.sql);
    let selected: Vec<Value> = items.iter().filter_map(|item| {
        let payload = item.get("payload_json")?;
        let keep = match adv {
            Some("all_but_market") => resonance::all_but_market(payload),
            Some("market_mismatch") => resonance::only_market_mismatch(payload),
            _ => true,
        };
        if !keep { return None; }
        Some(payload.clone())
    }).enumerate().take(q.n).map(|(_, payload)| payload).collect();
    let mut rows: Vec<Value> = Vec::with_capacity(selected.len());
    // W593：历史 job 的 scan_results payload 无「妖股观测」，展示层兜底现算；
    // 限前 400 行，避免全市场 5586 行表格接口执行 2×N 次 SQL 拖慢响应。
    for (i, mut payload) in selected.into_iter().enumerate() {
        if i < 400 && payload.get("妖股观测").is_none() {
            let sym = payload.get("symbol").and_then(|v| v.as_str()).unwrap_or("").to_string();
            native_scan::attach_yaogu_observe(&st.sql, &sym, &mut payload);
        }
        // W564：扫描表「所属板块」统一通达信标准行业口径。
        // 优先取 stock_primary_industry 的 tdx_classic_56 主行业（与板块强度表同源），
        // 避免历史快照 sector.行业名称 残留同花顺口径（如 化学制药/零售/汽车零部件）。
        let raw_board = payload.get("sector").and_then(|s| s.get("行业名称"))
            .and_then(|v| v.as_str()).unwrap_or("");
        let sym = payload.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
        let board = if let Some((_sc, nm, src)) = native_industry::resolve(&st.sql, sym) {
            if src == native_industry::SOURCE_TDX { nm } else { raw_board.to_string() }
        } else { raw_board.to_string() };
        let name = payload.get("name").and_then(|v| v.as_str()).unwrap_or("");
        initials.push(pinyin::initials(name).to_lowercase());
        rows.push(Value::Array(scan_table::build_row_with_market(&payload, i + 1, &board, &market_judge)));
    }
    Ok(Json(json!({
        "ok": true, "job_id": q.job_id, "n": rows.len(),
        "columns": scan_table::columns_meta(), "rows": rows,
        "initials": initials,
    })))
}

/// W231：扫描报告详情「板块分析页」——复用生产 Excel 三个分析 sheet。
/// 原版 ?scan_job=ID 详情页在结果表上方展示「各大指数研判/行业板块研判/六门闩诊断」，
/// 数据与用户下载的 Excel 同源。这里通过桥接脚本读该 job 最新 xlsx 的三个 sheet，
/// 原样转成 {columns,rows} 返回，保证网页所见 = Excel 下载所见，零口径偏差。
async fn scan_report_context_handler(
    State(st): State<AppState>, Query(q): Query<ScanResultsQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.job_id <= 0 { return Err(StatusCode::BAD_REQUEST); }
    // W233：原生 calamine 读 xlsx（口径对齐 report_context_panel.py）。
    let v = tokio::task::spawn_blocking(move || native_report::context(q.job_id))
        .await.map_err(|e| { eprintln!("[report-context join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;
    Ok(Json(v))
}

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

/// 板块清单。kind=industry 仅行业（881/884），kind=concept 仅概念（885/886），默认全部。
#[derive(Debug, Deserialize)]
struct SectorsQuery { #[serde(default)] kind: String }

fn sector_is_industry(base_code: &str) -> bool {
    base_code.starts_with("881") || base_code.starts_with("884")
}
fn sector_is_concept(base_code: &str) -> bool {
    base_code.starts_with("885") || base_code.starts_with("886")
}

/// W255：板块是否具备 K 线（可分析）。sector_meta 中 has_kline=1 才保留；
/// 缺失该字段（兼容旧数据/其它调用）时保守放行，避免误删。
fn sector_has_kline(it: &Value) -> bool {
    it.get("has_kline").and_then(|v| v.as_i64()).map(|n| n == 1).unwrap_or(true)
}

#[cfg(test)]
mod sector_kline_filter_tests {
    use super::*;
    #[test]
    fn filters_no_kline_sectors() {
        let with = json!({"sector_code":"881155.TI","base_code":"881155","has_kline":1});
        let without = json!({"sector_code":"881102.TI","base_code":"881102","has_kline":0});
        let legacy = json!({"sector_code":"884006.TI","base_code":"884006"}); // 无字段：保守放行
        assert!(sector_has_kline(&with));
        assert!(!sector_has_kline(&without));
        assert!(sector_has_kline(&legacy));
        // 模拟 /api/sectors kind=industry 过滤：无 K 线被剔除
        let all = vec![with, without, legacy];
        let kept: Vec<_> = all.iter().filter(|it| sector_has_kline(it)).collect();
        assert_eq!(kept.len(), 2);
    }
}

async fn sectors_handler(
    State(st): State<AppState>, Query(q): Query<SectorsQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let rs = st.sql.sectors().await.map_err(|e| { eprintln!("[sectors] {}", e); StatusCode::BAD_GATEWAY })?;
    let items: Vec<Value> = rs.as_items().into_iter().filter(|it| {
        // W255：去除无 K 线的板块（有 meta 但拿不到 K 线，无法分析详情）
        if !sector_has_kline(it) { return false; }
        let bc = it.get("base_code").and_then(|v| v.as_str()).unwrap_or("");
        match q.kind.as_str() {
            "industry" => sector_is_industry(bc),
            "concept" => sector_is_concept(bc),
            _ => true,
        }
    }).collect();
    Ok(Json(json!({"ok": true, "n": items.len(), "items": items})))
}

// ===== W263：网络板块信息层 handlers（injoyai/tdx，非 tdx_local）=====
#[derive(Debug, Deserialize)]
struct TdxSectorsQuery { #[serde(default)] kind: String }

async fn tdx_sectors_handler(
    State(st): State<AppState>, Query(q): Query<TdxSectorsQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let rs = st.sql.tdx_network_sectors(&q.kind).await
        .map_err(|e| { eprintln!("[tdx/sectors] {}", e); StatusCode::BAD_GATEWAY })?;
    let items = rs.as_items();
    Ok(Json(json!({"ok": true, "n": items.len(), "source": "injoyai_tdx", "items": items})))
}

#[derive(Debug, Deserialize)]
struct TdxSectorStocksQuery { #[serde(default)] sector: String }

async fn tdx_sector_stocks_handler(
    State(st): State<AppState>, Query(q): Query<TdxSectorStocksQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.sector.is_empty() {
        return Ok(Json(json!({"ok": true, "n": 0, "source": "injoyai_tdx", "items": []})));
    }
    let rs = st.sql.tdx_network_sector_stocks(&q.sector).await
        .map_err(|e| { eprintln!("[tdx/sector/stocks] {}", e); StatusCode::BAD_GATEWAY })?;
    let items = rs.as_items();
    Ok(Json(json!({"ok": true, "n": items.len(), "source": "injoyai_tdx", "items": items})))
}

#[derive(Debug, Deserialize)]
struct TdxStockIndustryQuery { #[serde(default)] code: String }

async fn tdx_stock_industry_handler(
    State(st): State<AppState>, Query(q): Query<TdxStockIndustryQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let rs = st.sql.tdx_network_stock_industry(&q.code).await
        .map_err(|e| { eprintln!("[tdx/stock/industry] {}", e); StatusCode::BAD_GATEWAY })?;
    let items = rs.as_items();
    Ok(Json(json!({"ok": true, "source": "injoyai_tdx", "data": items.first().cloned().unwrap_or(Value::Null)})))
}

/// W222：板块拼音首字母检索。原版 Streamlit selectbox 用 decorate_option 后缀
/// 「名称（代码） · PY」，输入首字母即可命中；Rust 复用同一 pinyin::initials 口径。
#[derive(Debug, Deserialize)]
struct SectorSearchQuery {
    #[serde(default)] q: String,
    #[serde(default)] kind: String,
    #[serde(default = "default_sector_search_limit")] limit: usize,
}
fn default_sector_search_limit() -> usize { 12 }

async fn sector_search_handler(
    State(st): State<AppState>, Query(q): Query<SectorSearchQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let kw = q.q.trim().to_lowercase();
    // W539：kind=tdx → 通达信经典 56 行业检索（口径同钻取页主清单），不走同花顺 sectors 表。
    if q.kind.as_str() == "tdx" {
        let mut items: Vec<Value> = tdx_industries::list().iter().map(|(name, code, l1)| {
            json!({
                "sector_code": tdx_industries::kline_code(code),
                "sector_name": name,
                "parent_type": l1,
                "initials": pinyin::initials(name).to_lowercase(),
            })
        }).filter(|it| {
            let name = it.get("sector_name").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            let code = it.get("sector_code").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            let py = it.get("initials").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
            kw.is_empty() || name.contains(&kw) || code.contains(&kw) || py.contains(&kw)
        }).collect();
        items.truncate(q.limit);
        return Ok(Json(json!({"ok": true, "n": items.len(), "source": "tdx_classic_56", "items": items})));
    }
    let rs = st.sql.sectors().await
        .map_err(|e| { eprintln!("[sector/search] {}", e); StatusCode::BAD_GATEWAY })?;
    let mut items: Vec<Value> = Vec::new();
    for mut it in rs.as_items() {
        // W255：无 K 线板块不参与联想（搜到了也无法分析）
        if !sector_has_kline(&it) { continue; }
        let bc = it.get("base_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let kind_ok = match q.kind.as_str() {
            "industry" => sector_is_industry(&bc),
            "concept" => sector_is_concept(&bc),
            _ => true,
        };
        if !kind_ok { continue; }
        let name = it.get("sector_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let code = it.get("sector_code").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let py = pinyin::initials(&name).to_lowercase();
        let hit = kw.is_empty()
            || name.to_lowercase().contains(&kw)
            || code.to_lowercase().contains(&kw)
            || py.contains(&kw);
        if !hit { continue; }
        if let Some(m) = it.as_object_mut() { m.insert("initials".to_string(), Value::String(py.to_uppercase())); }
        items.push(it);
        if items.len() >= q.limit.max(1) { break; }
    }
    Ok(Json(json!({"ok": true, "n": items.len(), "items": items})))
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

/// P0-1 首字母搜索查询参数。
#[derive(Debug, Deserialize)]
struct StockSearchQuery {
    q: String,
    #[serde(default = "default_search_limit")]
    limit: usize,
}
fn default_search_limit() -> usize { 20 }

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

#[derive(Debug, Deserialize)]
struct MarketDetailQuery {
    kind: String,
    code: String,
    #[serde(default)]
    name: String,
}

/// W254：指数/板块研判详情。复用原版 analyze_index / analyze_sector（口径零偏差）。
/// kind=index|sector；code 仅允许字母数字点（防注入）。板块研判较重（含相关性矩阵），
/// 用 spawn_blocking 隔离。
async fn market_detail_handler(
    State(st): State<AppState>, Query(q): Query<MarketDetailQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if !matches!(q.kind.as_str(), "index" | "sector") || q.code.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if q.code.len() > 24 || q.name.len() > 64
        // W564：放行 tdx_ 前缀下划线（通达信标准行业 tdx_880xxx）
        || !q.code.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') {
        return Err(StatusCode::BAD_REQUEST);
    }
    // sh.000300 → 000300.SH（原版 analyze_index 内部走 normalize_symbol，两种都识别，
    // 但统一成 600xxx.SH 口径，展示名稳定）。
    let code = {
        let parts: Vec<&str> = q.code.split('.').collect();
        if parts.len() == 2 && matches!(parts[0].to_ascii_lowercase().as_str(), "sh" | "sz" | "bj")
            && parts[1].chars().all(|c| c.is_ascii_digit()) {
            format!("{}.{}", parts[1], parts[0].to_ascii_uppercase())
        } else { q.code.clone() }
    };
    // W506：去 market_detail_panel.py 桥接，改原生研判（纯价格/形态/吸筹/强度分/
    // 相关个股），与 Python 金标 7 例全字段 diff=0。较重的相关性计算用 spawn_blocking 隔离。
    let sql = st.sql.clone();
    let kind = q.kind.clone();
    let name = q.name.clone();
    let code_for_native = code.clone();
    let out = tokio::task::spawn_blocking(move || {
        native_market_detail::market_detail(&sql, &kind, &code_for_native, &name)
    }).await.map_err(|e| { eprintln!("[market/detail join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;
    Ok(Json(out))
}

// ===========================================================================
// W223：板块成分股扫描快捷入口（对齐原版板块钻取页两个按钮）
// 原版 Top10 = 同步 scan_market(universe=成分股[:10], scan_type=sector:{name})；
// 原版后台全部 = _bg_launch(fn=scan_market(universe=全部成分股)) + bg_task_log 台账。
// Rust CLI 的 --board 是 tdx 自选板块口径，不能混用，故桥接脚本直调原版 service。
// ===========================================================================

/// 板块代码归一化：前端 /api/sectors 返回 `881155.TI`（带 .TI 后缀），
/// 原版 get_sector_stocks 用纯 6 位数字。取 `.` 前部分，校验纯 6 位数字。
/// 返回 Some(纯数字) 表示合法，None 表示非法（防注入）。
fn normalize_sector_code(code: &str) -> Option<String> {
    let base = code.split('.').next().unwrap_or("");
    if base.len() == 6 && base.bytes().all(|b| b.is_ascii_digit()) {
        Some(base.to_string())
    } else {
        None
    }
}

/// 板块代码须为 6 位数字或 `6位数字.TI` 等带后缀格式（防注入）。
fn valid_sector_code(code: &str) -> bool {
    normalize_sector_code(code).is_some()
}

/// 板块名称合法性：非空、≤40 字、无换行/制表符。
fn valid_sector_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 40
        && !name.chars().any(|c| c == '\r' || c == '\n' || c == '\t')
}

#[derive(Debug, Deserialize)]
struct SectorScanQuery { code: String }

#[derive(Debug, Deserialize)]
struct SectorScanReq { code: String, name: String }

/// 只读：板块成分股（含 W175 自动同步兜底），供前端确认股票池。
async fn sector_scan_stocks_handler(
    State(st): State<AppState>, Query(q): Query<SectorScanQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let code = normalize_sector_code(&q.code).ok_or(StatusCode::BAD_REQUEST)?;
    // W498：原生读板块成分股（去 sector_scan_panel.py stocks 桥接）。
    let v = tokio::task::spawn_blocking(move || {
        native_scan::sector_stocks_native(&st.sql, &code)
            .map_err(|e| { eprintln!("[sector/scan/stocks native] {}", e); StatusCode::BAD_GATEWAY })
    }).await.map_err(|e| { eprintln!("[sector/scan/stocks join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

/// 写：同步扫描板块前 10 只成分股，出结果表（对齐原版「分析板块成分股 Top10」）。
async fn sector_scan_top10_handler(
    State(st): State<AppState>, Json(req): Json<SectorScanReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    guard_sql(&st)?;
    if !valid_sector_name(&req.name) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let code = normalize_sector_code(&req.code).ok_or(StatusCode::BAD_REQUEST)?;
    let name = req.name.clone();
    // W498：原生快照编排（去 sector_scan_panel.py top10 桥接）。
    // 用最新 payload 快照组装 rows，与个股详情同源；写 scan_jobs/scan_results 台账。
    let v = tokio::task::spawn_blocking(move || {
        native_scan::scan_top10_native(&st.sql, &code, &name)
            .map_err(|e| { eprintln!("[sector/scan/top10 native] {}", e); StatusCode::BAD_GATEWAY })
    }).await.map_err(|e| { eprintln!("[sector/scan/top10 join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

/// 写：后台扫描全部成分股（systemd-run 独立进程 + bg_task_log 台账）。
async fn sector_scan_bg_handler(
    State(st): State<AppState>, Json(req): Json<SectorScanReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    guard_sql(&st)?;
    if !valid_sector_name(&req.name) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let code = normalize_sector_code(&req.code).ok_or(StatusCode::BAD_REQUEST)?;
    let task_id = data::new_task_id();
    let label = format!("板块:{}({})", req.name, code);
    let ts = data::local_iso_now();
    // 台账留痕（scan_type=sector:{name}，与原版 _bg_launch 一致）。
    let scan_type = format!("sector:{}", req.name);
    st.sql.log_task_start(&task_id, &label, &scan_type, &ts).await
        .map_err(|e| { eprintln!("[sector/scan/bg ledger] {}", e); StatusCode::BAD_GATEWAY })?;

    // W499：拉起本二进制的 --bg-sector 子进程（原生全量扫描，去 Python 桥接）。
    // W562：用稳健路径，避免热更新后 (deleted) 路径导致子进程 exit 127。
    let exe = self_exe_path();
    let dbp = st.db_path.clone();
    let log_dir = st.log_dir.clone();
    let tid = task_id.clone();
    let launch_code = code.clone();
    let name = req.name.clone();
    let launch = tokio::task::spawn_blocking(move || {
        launch_sector_scan(&exe, &launch_code, &name, &dbp, &log_dir, &tid)
    }).await.map_err(|e| { eprintln!("[sector/scan/bg join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;
    if let Err(e) = &launch {
        eprintln!("[sector/scan/bg launch] {}", e);
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    Ok(Json(json!({
        "ok": true, "task_id": task_id, "code": code, "name": req.name,
        "label": label, "launched_at": ts, "detail": launch.unwrap(),
    })))
}

/// W499：systemd-run 拉起本二进制的 `--bg-sector` 子进程（原生全量扫描）。
/// 对齐原 launch_sector_scan 的 unit 命名 / 日志路径 / 环境透传 / pkill 兜底。
fn launch_sector_scan(
    exe: &PathBuf, code: &str, name: &str,
    dbp: &str, log_dir: &PathBuf, task_id: &str,
) -> Result<Value, String> {
    use std::process::Command;
    let unit = format!("czsc-mi-scan-{}", task_id);
    let log_file = log_dir.join(format!("scan_sector_{}.log", task_id));
    // 附加 --bg-task-id 标记：让 stop_task_process 的 pkill -f 'bg-task-id {id}'
    // 兜底能命中本二进制子进程（systemd unit stop 为主，pkill 为跨进程兜底）。
    let inner = format!(
        "exec {} --bg-sector {} {} {} --bg-task-id {} >> {} 2>&1",
        shell_quote(&exe.to_string_lossy()),
        shell_quote(code), shell_quote(name), shell_quote(task_id), task_id,
        shell_quote(&log_file.to_string_lossy())
    );
    let mut cmd = Command::new("systemd-run");
    cmd.arg("--user")
        .arg(format!("--unit={}", unit))
        .arg("--collect")
        .arg(format!("--setenv=MYSTERY_DB_PATH={}", dbp))
        // W499：子进程走 SQL 网关写 scan_jobs/scan_results/bg_task_log，
        // 需显式透传 SQL 连接参数（对齐 server 主进程的 from_env）。
        .arg("--setenv=MYSTERY_SQL_ENABLED=1");
    for key in [
        "MYSTERY_SQL_URL", "MYSTERY_SQL_TOKEN", "MYSTERY_TZ_HOURS",
        "MYSTERY_SQL_API", "MYSTERY_LOCAL_DB_PATTERNS", "XDG_RUNTIME_DIR",
    ] {
        if let Ok(v) = std::env::var(key) {
            if !v.is_empty() { cmd.arg(format!("--setenv={}={}", key, v)); }
        }
    }
    if std::env::var("XDG_RUNTIME_DIR").unwrap_or_default().is_empty() {
        cmd.arg(format!("--setenv=XDG_RUNTIME_DIR=/run/user/{}", libc_getuid()));
    }
    cmd.arg("/bin/bash").arg("-c").arg(&inner);
    let out = cmd.output().map_err(|e| format!("spawn systemd-run: {}", e))?;
    if !out.status.success() {
        return Err(format!("systemd-run failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(json!({
        "mode": "systemd-run", "unit": unit, "engine": "native-rust",
        "log": log_file.to_string_lossy(),
        "stdout": String::from_utf8_lossy(&out.stdout).trim().to_string(),
    }))
}

/// W499：解析 `--bg-sector` 子进程参数并执行原生全量扫描。
/// 返回 None 表示非子进程模式（正常启动 HTTP server）。
/// 参数：`--bg-sector <code> <name> <task_id> [--bg-task-id <task_id>]`
fn maybe_run_bg_sector() -> Option<Result<Value, String>> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) != Some("--bg-sector") {
        return None;
    }
    if args.len() < 5 {
        return Some(Err("usage: --bg-sector <code> <name> <task_id>".into()));
    }
    let code = args[2].clone();
    let name = args[3].clone();
    let task_id = args[4].clone();
    // 与 Python cmd_bg 一致：task_id 须为 8 位 hex；--bg-task-id 终止标记一致性校验。
    if task_id.len() != 8 || !task_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(Err(format!("非法 task_id: {}", task_id)));
    }
    if args.len() >= 7 && args[5] == "--bg-task-id" && args[6] != task_id {
        return Some(Err("task_id 终止标记不一致".into()));
    }
    let sql = SqlClient::from_env();
    Some(native_scan::bg_sector_scan(&sql, &code, &name, &task_id))
}

/// 自选规则列表（含条件/标的数量 + W226 动态作用域解析）。
/// W226 起改走桥接脚本 list：复用原版 list_rules 口径，并附带 dynamic_scopes
/// 供前端折叠展示「全部自选股（动态 N 只）」；items 契约（n_cond/n_target）由脚本补齐。
async fn watch_rules_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_watch_rules(&st.sql, &["list"]).map_err(|e| {
            eprintln!("[watch/rules native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[watch/rules join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    let items = v.get("data").and_then(|d| d.as_array()).cloned().unwrap_or_default();
    let n = items.len();
    Ok(Json(json!({"ok": true, "n": n, "items": items})))
}

#[derive(Debug, Deserialize)]
struct WatchDetailQuery { id: i64 }

/// 单条规则详情（条件 + 标的）。
async fn watch_detail_handler(
    State(st): State<AppState>, Query(q): Query<WatchDetailQuery>,
) -> Result<Json<Value>, StatusCode> {
    if q.id <= 0 { return Err(StatusCode::BAD_REQUEST); }
    // W226：走桥接脚本 detail，复用原版 list_rules + dynamic_scopes（口径零偏差）
    let id = q.id.to_string();
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_watch_rules(&st.sql, &["detail", &id]).map_err(|e| {
            eprintln!("[watch/detail native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[watch/detail join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    let d = v.get("data").cloned().unwrap_or(Value::Null);
    Ok(Json(json!({
        "ok": true,
        "id": q.id,
        "name": d.get("name").cloned().unwrap_or(Value::Null),
        "logic": d.get("logic").cloned().unwrap_or(Value::Null),
        "reason": d.get("reason").cloned().unwrap_or(Value::Null),
        "enabled": d.get("enabled").cloned().unwrap_or(Value::Null),
        "notify": d.get("notify").cloned().unwrap_or(Value::Null),
        "conditions": d.get("conditions").cloned().unwrap_or(json!([])),
        "targets": d.get("targets").cloned().unwrap_or(json!([])),
        "dynamic_scopes": d.get("dynamic_scopes").cloned().unwrap_or(json!([])),
    })))
}

/// P0-1 股票首字母搜索：中文名 / 代码 / 拼音首字母子串匹配。
/// 全市场候选首次请求时加载并缓存（OnceLock），后续零 DB 往返。
/// 对齐原版 W104：gzmt→贵州茅台、bd→半导体、tcl→TCL科技。
async fn stock_search_handler(
    State(st): State<AppState>, Query(q): Query<StockSearchQuery>,
) -> Result<Json<Value>, StatusCode> {
    if !st.sql.enabled() { return Err(StatusCode::SERVICE_UNAVAILABLE); }
    let kw = q.q.trim();
    if kw.is_empty() { return Ok(Json(json!({"ok": true, "n": 0, "items": []}))); }

    static CACHE: OnceLock<Vec<(String, String, String)>> = OnceLock::new();
    let items = match CACHE.get() {
        Some(v) => v,
        None => {
            let rs = st.sql.stock_candidates().await.map_err(|e| {
                eprintln!("[stock/search] load candidates failed: {}", e);
                StatusCode::BAD_GATEWAY
            })?;
            let mut v = Vec::with_capacity(rs.rows.len());
            for r in &rs.rows {
                let code = rs.str_at(r, "code").unwrap_or_default();
                let name = rs.str_at(r, "name").unwrap_or_default();
                if code.is_empty() || name.is_empty() { continue; }
                let py = pinyin::initials(&name);
                v.push((code, name, py));
            }
            let _ = CACHE.set(v); // 并发下最多重复加载一次，无害
            CACHE.get().unwrap()
        }
    };

    let kw_up = kw.to_ascii_uppercase();
    let mut hits: Vec<Value> = items.iter()
        .filter(|(code, name, py)| {
            code.to_ascii_uppercase().contains(&kw_up)
                || name.to_ascii_uppercase().contains(&kw_up)
                || py.contains(&kw_up)
        })
        .take(q.limit.max(1).min(100))
        .map(|(code, name, py)| json!({"code": code, "name": name, "initials": py}))
        .collect();
    // 代码/名称精确前缀优先，其余按首字母长度（短名优先）
    hits.sort_by_key(|v| {
        let n = v["name"].as_str().unwrap_or("");
        let c = v["code"].as_str().unwrap_or("");
        let py = v["initials"].as_str().unwrap_or("");
        let rank = if c.eq_ignore_ascii_case(kw) || n.eq_ignore_ascii_case(kw) { 0 }
                   else if n.to_ascii_uppercase().starts_with(&kw_up) || py.starts_with(&kw_up) { 1 }
                   else { 2 };
        (rank, py.len(), n.to_string())
    });
    let n = hits.len();
    Ok(Json(json!({"ok": true, "q": kw, "n": n, "items": hits})))
}

/// W227：统一标的分析搜索（个股 + 大盘指数 + 板块，带 kind 标注）。
/// 复用原版候选源：stock_candidates / indices(白名单) / sectors；首字母联想口径对齐各单搜接口。
async fn unified_search_handler(
    State(st): State<AppState>, Query(q): Query<StockSearchQuery>,
) -> Result<Json<Value>, StatusCode> {
    if !st.sql.enabled() { return Err(StatusCode::SERVICE_UNAVAILABLE); }
    let kw = q.q.trim();
    if kw.is_empty() { return Ok(Json(json!({"ok": true, "n": 0, "items": []}))); }
    let kw_up = kw.to_ascii_uppercase();
    let kw_low = kw.to_ascii_lowercase();
    let limit = q.limit.max(1).min(100);

    static STOCK_CACHE: OnceLock<Vec<(String, String, String)>> = OnceLock::new();
    let stocks = match STOCK_CACHE.get() {
        Some(v) => v,
        None => {
            let rs = st.sql.stock_candidates().await.map_err(|e| {
                eprintln!("[unified/search stock] {}", e); StatusCode::BAD_GATEWAY
            })?;
            let mut v = Vec::with_capacity(rs.rows.len());
            for r in &rs.rows {
                let code = rs.str_at(r, "code").unwrap_or_default();
                let name = rs.str_at(r, "name").unwrap_or_default();
                if code.is_empty() || name.is_empty() { continue; }
                let py = pinyin::initials(&name);
                v.push((code, name, py));
            }
            let _ = STOCK_CACHE.set(v);
            STOCK_CACHE.get().unwrap()
        }
    };

    let mut hits: Vec<Value> = Vec::new();
    // 个股（代码/名称/首字母）——W549：跳过已配置的跟踪 ETF，避免与 ETF 分支重复。
    for (code, name, py) in stocks.iter() {
        if native_hk_index::is_tracking_etf(code) { continue; }
        if code.to_ascii_uppercase().contains(&kw_up)
            || name.to_ascii_uppercase().contains(&kw_up)
            || py.contains(&kw_up) {
            hits.push(json!({"code": code, "name": name, "initials": py, "kind": "stock"}));
        }
    }
    // 大盘指数（8 只白名单）
    for (code, name) in major_index_names() {
        let py = pinyin::initials(name);
        if code.to_ascii_uppercase().contains(&kw_up)
            || name.to_ascii_uppercase().contains(&kw_up)
            || py.contains(&kw_up) {
            hits.push(json!({"code": code, "name": name, "initials": py, "kind": "index"}));
        }
    }
    // W549：港股指数跟踪 ETF（恒生科技指数→159742 等）；kind=etf 供条件标的联想写 sec_type。
    for m in native_hk_index::entries() {
        if !m.enabled { continue; }
        let name = &m.index_name;
        let py = pinyin::initials(name);
        if name.to_ascii_uppercase().contains(&kw_up)
            || m.index_code.to_ascii_uppercase().contains(&kw_up)
            || m.etf_code.to_ascii_lowercase().contains(&kw_low)
            || m.etf_name.contains(&kw)
            || py.contains(&kw_up) {
            hits.push(json!({
                "code": m.etf_code, "name": name, "initials": py,
                "kind": "etf", "sec_type": "etf",
                "etf_code": m.etf_code, "etf_name": m.etf_name,
                "index_code": m.index_code
            }));
        }
    }
    // 板块（sector_meta，仅行业/概念活跃项）
    if let Ok(rs) = st.sql.sectors().await {
        for r in &rs.rows {
            // W255：无 K 线板块不进入全局搜索（搜到了也分析不出详情）
            if rs.f64_at(r, "has_kline").map(|n| n < 1.0).unwrap_or(false) { continue; }
            let name = rs.str_at(r, "sector_name").unwrap_or_default();
            let code = rs.str_at(r, "sector_code").unwrap_or_default();
            if name.is_empty() || code.is_empty() { continue; }
            let py = pinyin::initials(&name);
            if name.to_ascii_lowercase().contains(&kw_low)
                || code.to_ascii_lowercase().contains(&kw_low)
                || py.contains(&kw_up) {
                hits.push(json!({"code": code, "name": name, "initials": py, "kind": "sector"}));
            }
        }
    }
    // W564：合并通达信经典 56 行业（tdx_880xxx），修复「完整研判搜不到通达信板块」。
    // 权威清单 tdx_classic_56 与板块强度表/日报/钻取同源；code 用 tdx_ 前缀，
    // sector_kline_code()/sector_bars()/analyze_sector_native()/related_stocks() 全链路已支持。
    // 注意：此处不需要 has_kline 过滤——清单本身即每日同步的 56 个行业指数。
    for (name, code6, l1) in tdx_industries::list().iter() {
        let py = pinyin::initials(name);
        let tdx_code = tdx_industries::kline_code(code6);
        if name.to_ascii_lowercase().contains(&kw_low)
            || code6.contains(&kw_low)
            || tdx_code.to_ascii_lowercase().contains(&kw_low)
            || py.contains(&kw_up) {
            hits.push(json!({"code": tdx_code, "name": name, "initials": py,
                             "kind": "sector", "source": "tdx_classic_56", "parent": l1}));
        }
    }
    // 排序：精确匹配 > 前缀 > 包含；指数/板块优先展示（分类更明确）
    hits.sort_by_key(|v| {
        let name = v["name"].as_str().unwrap_or("");
        let code = v["code"].as_str().unwrap_or("");
        let py = v["initials"].as_str().unwrap_or("");
        let rank = if name.eq_ignore_ascii_case(kw) || code.eq_ignore_ascii_case(kw) { 0 }
                   else if name.to_ascii_uppercase().starts_with(&kw_up) || py.starts_with(&kw_up) { 1 }
                   else { 2 };
        (rank, py.len(), name.to_string())
    });
    hits.truncate(limit);
    let n = hits.len();
    Ok(Json(json!({"ok": true, "q": kw, "n": n, "items": hits})))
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
    // W568：macd_state 用 600519.SH 格式；前端指数传 sh.000001 / ETF 传 513130，
    // 统一归一到点后缀展示格式再查（个股 600519.SH 原样不变）。
    let macd_code = data::display_code_of(&q.code);
    let macd = st.sql.macd_states(&macd_code).await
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

// ===========================================================================
// M3c：后台任务编排（写操作，受 MYSTERY_WRITE_ENABLED 保护）
// 底层仍调用现有 Python CLI（systemd-run --user），不重写扫描引擎。
// ===========================================================================

// ===========================================================================
// P1-d：数据维护 —— 八类重建（对齐 Python data_rebuild.REBUILD_TARGETS）
// ===========================================================================
/// (target, label, desc, slow, after_close) — 顺序与 Python 一致。
const REBUILD_TARGETS: &[(&str, &str, &str, bool, bool)] = &[
    ("indexes",   "大盘指数日K", "8 只宽基指数日K（上证/深成/创业板等）强制重拉", false, false),
    ("stocks",    "个股证券列表", "刷新全市场证券主数据缓存（tickers-list）", false, false),
    ("sectors",   "板块成分+K线", "全量板块成分股与板块指数日K", true, false),
    ("daily",     "个股日K", "全市场个股日K强制全量重灌（耗时长）", true, false),
    ("weekly",    "个股周K", "全市场个股周K强制全量重灌", true, false),
    ("monthly",   "个股月K", "全市场个股月K强制全量重灌", true, false),
    ("min30",     "30分钟K（含60m）", "自选股 30m K 全量重建 + 60m 聚合重建", true, false),
    ("financial", "财务估值(PE/PB/股息)", "全市场 PE/PB/股息率批量重算写库（建议收盘后）", true, true),
];

/// 只读：返回八类重建目标元数据（供前端分组渲染）。
async fn rebuild_targets_handler() -> Result<Json<Value>, StatusCode> {
    let items: Vec<Value> = REBUILD_TARGETS.iter().map(|(t, label, desc, slow, after)| {
        json!({"target": t, "label": label, "desc": desc, "slow": slow, "after_close": after})
    }).collect();
    Ok(Json(json!({"ok": true, "n": items.len(), "items": items})))
}

#[derive(Debug, Deserialize)]
struct RebuildStartReq {
    target: String,
    #[serde(default)]
    days: Option<i64>,
    #[serde(default)]
    skip_dividend: bool,
}

/// 写操作：校验 target 后拉起独立 `czsc-mi rebuild --target X` CLI 进程 + 台账。
async fn rebuild_start_handler(
    State(st): State<AppState>,
    Json(req): Json<RebuildStartReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    guard_sql(&st)?;
    let meta = REBUILD_TARGETS.iter().find(|(t, _, _, _, _)| *t == req.target);
    let (_, label, _, _, _) = match meta {
        Some(m) => *m,
        None => return Err(StatusCode::BAD_REQUEST),
    };
    // target 已白名单校验；days 限界对齐原版 Web（30..2000）
    let days = match req.days {
        Some(d) if (30..=2000).contains(&d) => Some(d),
        Some(_) => return Err(StatusCode::BAD_REQUEST),
        None => None,
    };
    let task_id = data::new_task_id();
    let label = format!("重建·{}", label);
    let ts = data::local_iso_now();
    let scan_type = format!("rebuild:{}", req.target);

    st.sql.log_task_start(&task_id, &label, &scan_type, &ts).await
        .map_err(|e| { eprintln!("[rebuild/start ledger] {}", e); StatusCode::BAD_GATEWAY })?;

    let cli = st.cli_path.clone();
    let dbp = st.db_path.clone();
    let log_dir = st.log_dir.clone();
    let tid = task_id.clone();
    let target = req.target.clone();
    let skip_div = req.skip_dividend;
    let launch = tokio::task::spawn_blocking(move || {
        launch_rebuild(&cli, &dbp, &log_dir, &tid, &target, days, skip_div)
    }).await.map_err(|e| { eprintln!("[rebuild/start join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;

    if let Err(e) = &launch {
        eprintln!("[rebuild/start launch] {}", e);
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    Ok(Json(json!({
        "ok": true, "task_id": task_id, "target": req.target, "label": label,
        "launched_at": ts, "detail": launch.unwrap(),
    })))
}

/// systemd-run 拉起 Rust 原生重建 CLI `mystery-server --cli rebuild --target X --bg-task-id id`。
fn launch_rebuild(
    cli: &str, dbp: &str, log_dir: &PathBuf, task_id: &str,
    target: &str, days: Option<i64>, skip_dividend: bool,
) -> Result<Value, String> {
    use std::process::Command;
    let unit = format!("czsc-mi-scan-{}", task_id);
    let log_file = log_dir.join(format!("rebuild_{}_{}.log", target, task_id));
    // W533：切 Rust 原生入口——默认用本二进制（current_exe），env 可覆盖；`cli` 参数保留兼容签名。
    let native_cli = std::env::var("MYSTERY_NATIVE_CLI").unwrap_or_else(|_| {
        let p = self_exe_path();
        if p.is_file() { p.to_string_lossy().to_string() } else { cli.to_string() }
    });
    let mut inner = format!(
        "exec {} --cli rebuild --target {} --bg-task-id {}",
        shell_quote(&native_cli), shell_quote(target), shell_quote(task_id)
    );
    if let Some(d) = days { inner.push_str(&format!(" --days {}", d)); }
    if target == "financial" && skip_dividend { inner.push_str(" --skip-dividend"); }
    inner.push_str(&format!(" >> {} 2>&1", shell_quote(&log_file.to_string_lossy())));

    let mut cmd = Command::new("systemd-run");
    cmd.arg("--user")
        .arg(format!("--unit={}", unit))
        .arg("--collect")
        .arg(format!("--setenv=MYSTERY_DB_PATH={}", dbp))
        .arg(format!("--property=WorkingDirectory={}", std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/home/ubuntu/stock/czsc_mi")).to_string_lossy()))
        .arg("/bin/bash").arg("-c").arg(&inner);
    for key in ["MYSTERY_SQL_API", "MYSTERY_SQL_TOKEN", "MYSTERY_LOCAL_DB_PATTERNS", "XDG_RUNTIME_DIR"] {
        if let Ok(v) = std::env::var(key) {
            if !v.is_empty() { cmd.arg(format!("--setenv={}={}", key, v)); }
        }
    }
    if std::env::var("XDG_RUNTIME_DIR").unwrap_or_default().is_empty() {
        let uid = libc_getuid();
        cmd.arg(format!("--setenv=XDG_RUNTIME_DIR=/run/user/{}", uid));
    }
    let out = cmd.output().map_err(|e| format!("spawn systemd-run: {}", e))?;
    if !out.status.success() {
        return Err(format!("systemd-run failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(json!({
        "mode": "systemd-run", "unit": unit,
        "log": log_file.to_string_lossy(),
        "stdout": String::from_utf8_lossy(&out.stdout).trim().to_string(),
    }))
}

// ===========================================================================
// P2-a：定时任务管理 handlers（对齐 Python cron_manager）
// ===========================================================================
/// 只读：列出当前用户 crontab 任务（含 enabled/job_id/友好名/分类）。
async fn cron_list_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let _ = &st;
    let content = cron::crontab_list().map_err(|e| { eprintln!("[cron/list] {}", e); StatusCode::BAD_GATEWAY })?;
    let jobs = cron::parse_crontab(&content);
    let n = jobs.len();
    Ok(Json(json!({"ok": true, "n": n, "items": jobs})))
}

#[derive(Debug, Deserialize)]
struct CronToggleReq { job_id: String, enabled: bool }

/// 写：启停单条任务（注释/取消注释目标行）。
async fn cron_toggle_handler(
    State(st): State<AppState>, Json(req): Json<CronToggleReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    let changed = cron::set_enabled(&req.job_id, req.enabled)
        .map_err(|e| { eprintln!("[cron/toggle] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "job_id": req.job_id, "enabled": req.enabled, "changed": changed})))
}

#[derive(Debug, Deserialize)]
struct CronAddReq { schedule: String, command: String, #[serde(default)] comment: String }

/// 写：追加一条任务。
async fn cron_add_handler(
    State(st): State<AppState>, Json(req): Json<CronAddReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    let job = cron::add_job(&req.schedule, &req.command, &req.comment)
        .map_err(|e| { eprintln!("[cron/add] {}", e); StatusCode::BAD_REQUEST })?;
    Ok(Json(json!({"ok": true, "job": job})))
}

#[derive(Debug, Deserialize)]
struct CronRemoveReq { job_id: String }

/// 写：删除一条任务（连同紧邻说明注释）。
async fn cron_remove_handler(
    State(st): State<AppState>, Json(req): Json<CronRemoveReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    let changed = cron::remove_job(&req.job_id)
        .map_err(|e| { eprintln!("[cron/remove] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "job_id": req.job_id, "changed": changed})))
}

// ===========================================================================
// P2-b：自选股分级 handlers（对齐 Python watchlist tier_of / set_priority）
// ===========================================================================
/// 只读：自选股条目（含 priority/tier，对齐 W192 五档）。
async fn watchlist_items_handler(State(_st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let mut items = watchlist::list_items()
        .map_err(|e| { eprintln!("[watchlist/items] {}", e); StatusCode::BAD_GATEWAY })?;
    // W553：每项补拼音首字母（小写），供前端按名称/首字母做部分匹配筛选。
    // 口径复用 pinyin::initials（与全市场扫描 W542-3、统一搜索 W247 一致）；
    // 名称为空的条目 initials 为空串，前端可继续按代码匹配。
    for it in &mut items {
        if let Some(obj) = it.as_object_mut() {
            let name = obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let py = pinyin::initials(name).to_lowercase();
            obj.insert("initials".to_string(), Value::String(py));
        }
    }
    let n = items.len();
    Ok(Json(json!({"ok": true, "n": n, "items": items})))
}

#[derive(Debug, Deserialize)]
struct WatchlistPriorityReq { priority: i64, codes: Vec<String> }

/// 写：复用原版 CLI `czsc-mi watchlist priority`（不直接改 json）。
async fn watchlist_priority_handler(
    State(st): State<AppState>, Json(req): Json<WatchlistPriorityReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    guard_sql(&st)?;
    let cli = st.cli_path.clone();
    let priority = req.priority;
    let codes = req.codes.clone();
    let result = tokio::task::spawn_blocking(move || {
        watchlist::set_priority(&cli, priority, &codes)
    }).await.map_err(|e| { eprintln!("[watchlist/priority join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;
    let v = result.map_err(|e| { eprintln!("[watchlist/priority] {}", e); StatusCode::BAD_REQUEST })?;
    Ok(Json(v))
}

// ===========================================================================
// P3：个股页完整明细 —— 自动取该 symbol 最新 job 的 payload。
// ===========================================================================
#[derive(Debug, Deserialize)]
struct StockFullQuery { symbol: String }

async fn stock_full_handler(
    State(st): State<AppState>, Query(q): Query<StockFullQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if q.symbol.trim().is_empty() { return Err(StatusCode::BAD_REQUEST); }
    let rs = st.sql.latest_payload(&q.symbol).await
        .map_err(|e| { eprintln!("[stock/full] {}", e); StatusCode::BAD_GATEWAY })?;
    let row = rs.rows.first();
    let payload = row.and_then(|r| rs.str_at(r, "payload_json"))
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    let found = !payload.is_null();
    // W225：用原版纯函数现算吸筹研判挂到 payload（口径零偏差，避免前端只有文本）。
    // 增强失败不影响主 payload —— 降级返回原始 payload。
    let payload = if found {
        // W233：原生移植 accumulation_from_result，免 fork Python（口径零偏差）。
        let mut payload = native_accum::enrich(&payload);
        // W254：一级行业板块兜底（生产库 is_primary 缺回填 → 行业未知）。
        native_sector::enrich(&mut payload, &st.sql);
        payload
    } else { payload };
    Ok(Json(json!({
        "ok": true, "symbol": q.symbol, "found": found,
        "payload": payload,
    })))
}

/// W252：个股分析实时完整 payload。
/// 复用原版 analyze_one_stock 现算 8 区（口径与扫描快照零偏差），
/// 消除"必须先跑一次全量扫描才能看完整明细"的依赖。
/// 先尝试扫描快照（快），未命中则实时计算兜底。
#[derive(Debug, Deserialize)]
struct LiquidityQuery {
    symbol: String,
    #[serde(default = "default_liquidity_style")]
    style: String,
    #[serde(default = "default_liquidity_days")]
    days: usize,
}
fn default_liquidity_style() -> String { "balanced".to_string() }
fn default_liquidity_days() -> usize { 220 }

/// W547：个股分析详情——流动性结构分析（宽松展示形态 + 严格风控标注）。
async fn stock_liquidity_handler(
    State(st): State<AppState>, Query(q): Query<LiquidityQuery>,
) -> Result<Json<Value>, StatusCode> {
    if q.symbol.trim().is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    guard_sql(&st)?;
    let sql = st.sql.clone();
    let symbol = q.symbol.clone();
    let style = q.style.clone();
    let days = q.days.clamp(40, 2000);
    let out = tokio::task::spawn_blocking(move || {
        native_liquidity::analyze_for_detail(&sql, &symbol, &style, days)
    }).await.map_err(|e| { eprintln!("[liquidity join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;
    Ok(Json(out))
}

async fn stock_analyze_live_handler(
    State(st): State<AppState>, Query(q): Query<StockFullQuery>,
) -> Result<Json<Value>, StatusCode> {
    if q.symbol.trim().is_empty() { return Err(StatusCode::BAD_REQUEST); }
    if st.sql.enabled() {
        if let Ok(rs) = st.sql.latest_payload(&q.symbol).await {
            if let Some(payload) = rs.rows.first()
                .and_then(|r| rs.str_at(r, "payload_json"))
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            {
                if !payload.is_null() {
                    let mut payload = payload;
                    // W571：快照 trade_date 若落后于该股日K最新日期，说明快照陈旧（如平安银行
                    // 快照停在 12-04，而 K 线已到 12-11）。此时不返回快照，落入下方 live 实时现算，
                    // 让日期/价格/指标（含 MA250/MA610 差距）全部一致且最新，避免"日期旧价格旧"。
                    let snap_date = payload.get("trade_date").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let dbc = crate::data::db_code_of(&q.symbol);
                    let kline_latest = st.sql.exec_blocking(
                        "SELECT MAX(date) FROM stock_kline_data WHERE code=? AND period='daily'",
                        vec![serde_json::json!(dbc)],
                    ).ok()
                        .and_then(|rs| rs.rows.first().and_then(|r| r.first()).and_then(|v| v.as_str()).map(|s| s.to_string()))
                        .unwrap_or_default();
                    let snap_stale = !kline_latest.is_empty()
                        && (snap_date.is_empty() || snap_date.as_str() < kline_latest.as_str());
                    if snap_stale {
                        eprintln!("[analyze-live] 快照陈旧 symbol={} snap={} kline={} → live重算",
                            q.symbol, snap_date, kline_latest);
                    } else {
                    // W548：幂等补齐三浪/250——板块扫描/top10 写的快照可能未挂这两区。
                    native_bg_scan::attach_strategies(&st.sql, &mut payload);
                    let mut payload = native_accum::enrich(&payload);
                    // W254：一级行业板块兜底（生产库 is_primary 缺回填 → 行业未知）。
                    native_sector::enrich(&mut payload, &st.sql);
                    // W548：为 sector 补「行业代码 + 板块源」，并对通达信口径同步名称
                    // （历史快照的「行业名称」是同花顺名，与通达信代码口径不一致）。
                    if let Some(obj) = payload.get_mut("sector").and_then(|v| v.as_object_mut()) {
                        if let Some((sc, nm, src)) = native_industry::resolve(&st.sql, &q.symbol) {
                            obj.insert("行业代码".into(), json!(sc));
                            obj.insert("板块源".into(), json!(src));
                            if src == native_industry::SOURCE_TDX {
                                obj.insert("行业名称".into(), json!(nm));
                            }
                        }
                    }
                    // W592：快照/live 两条路径统一附加「妖股/首板观测」字段
                    native_scan::attach_yaogu_observe(&st.sql, &q.symbol, &mut payload);
                    return Ok(Json(json!({
                        "ok": true, "symbol": q.symbol, "found": true,
                        "source": "snapshot", "payload": payload,
                    })));
                    } // end else (snapshot fresh)
                }
            }
        }
    }
    // W503：快照未命中或陈旧 → 原生实时现算兜底（去 analyze_live_panel.py 桥接）。
    // live_payload_for_analyze 用 W489 已对拍的 assemble_payload 产 8 区 payload，
    // 并挂 accumulation + 一级行业兜底，与脚本现算/扫描快照同构。
    let sql = st.sql.clone();
    let symbol = q.symbol.clone();
    let symbol_task = symbol.clone();
    let payload = tokio::task::spawn_blocking(move || {
        native_scan::live_payload_for_analyze(&sql, &symbol_task, true)
    }).await.map_err(|e| { eprintln!("[analyze-live join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;
    match payload {
        Some(payload) => Ok(Json(json!({
            "ok": true, "symbol": symbol, "found": true,
            "source": "live", "payload": payload,
        }))),
        None => Ok(Json(json!({
            "ok": false, "symbol": symbol, "found": false,
            "source": "live", "error": "无日K数据或实时分析失败",
        }))),
    }
}

#[derive(Debug, Deserialize)]
struct TaskStartReq {
    /// market = 全市场扫描；watchlist = 自选股扫描。
    kind: String,
    #[serde(default)]
    label: String,
}

/// 启动后台扫描任务：写台账 + systemd-run 拉起独立 CLI。
async fn task_start_handler(
    State(st): State<AppState>,
    Json(req): Json<TaskStartReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    guard_sql(&st)?;
    let kind = match req.kind.as_str() {
        "market" | "watchlist" => req.kind.as_str(),
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    let task_id = data::new_task_id();
    let label = if req.label.is_empty() {
        format!("Rust-API {} scan", if kind == "market" { "market" } else { "watchlist" })
    } else { req.label.clone() };
    let ts = data::local_iso_now();

    // 1) 台账留痕（INSERT OR REPLACE）
    st.sql.log_task_start(&task_id, &label, kind, &ts).await
        .map_err(|e| { eprintln!("[task/start ledger] {}", e); StatusCode::BAD_GATEWAY })?;

    // 2) systemd-run 拉起独立 CLI（spawn_blocking 避免阻塞 tokio）
    // W516：全链路 Rust——不再拉 Python CLI，直接拉本二进制的 --bg-scan 子进程。
    // W562：用稳健路径，避免热更新后 (deleted) 路径导致子进程 exit 127。
    let exe = self_exe_path();
    let dbp = st.db_path.clone();
    let log_dir = st.log_dir.clone();
    let tid = task_id.clone();
    let k = kind.to_string();
    let launch = tokio::task::spawn_blocking(move || {
        launch_scan(&exe, &dbp, &log_dir, &tid, &k)
    }).await.map_err(|e| { eprintln!("[task/start join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;

    if let Err(e) = &launch {
        eprintln!("[task/start launch] {}", e);
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    Ok(Json(json!({
        "ok": true, "task_id": task_id, "kind": kind, "label": label,
        "launched_at": ts, "detail": launch.unwrap(),
    })))
}

/// W516：全链路 Rust——systemd-run 拉起本二进制的 `--bg-scan` 子进程。
/// 对齐 Python launch_scan 的 unit 命名 / 日志路径 / 环境透传 / pkill 兜底，
/// 但引擎从 `czsc-mi scan --report` 切换为纯 Rust `--bg-scan`（含报告+通知）。
fn launch_scan(exe: &PathBuf, dbp: &str, log_dir: &PathBuf, task_id: &str, kind: &str)
    -> Result<Value, String>
{
    use std::process::Command;
    let unit = format!("czsc-mi-scan-{}", task_id);
    let log_file = log_dir.join(format!("scan_{}.log", task_id));
    // --bg-task-id 标记：与 stop_task_process 的 pkill -f 'bg-task-id {id}' 兜底对齐。
    let inner = format!(
        "exec {} --bg-scan {} {} --bg-task-id {} >> {} 2>&1",
        shell_quote(&exe.to_string_lossy()),
        shell_quote(kind), shell_quote(task_id), task_id,
        shell_quote(&log_file.to_string_lossy())
    );
    let mut cmd = Command::new("systemd-run");
    cmd.arg("--user")
        .arg(format!("--unit={}", unit))
        .arg("--collect")
        .arg(format!("--setenv=MYSTERY_DB_PATH={}", dbp))
        .arg("--setenv=MYSTERY_SQL_ENABLED=1")
        .arg(format!("--property=WorkingDirectory={}", std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/home/ubuntu/czsc_rust_dev/rust")).to_string_lossy()))
        .arg("/bin/bash").arg("-c").arg(&inner);
    // 透传 SQL 网关 + 报告输出 + 飞书环境变量（对齐 launch_sector_scan / W124/W191）。
    for key in [
        "MYSTERY_SQL_URL", "MYSTERY_SQL_TOKEN", "MYSTERY_TZ_HOURS",
        "MYSTERY_SQL_API", "MYSTERY_LOCAL_DB_PATTERNS", "XDG_RUNTIME_DIR",
        "MYSTERY_OUTPUT_DIR", "MYSTERY_WEB_BASE_URL",
        "FEISHU_WEBHOOK_SCAN", "FEISHU_WEBHOOK", "MYSTERY_SERVER_NAME",
    ] {
        if let Ok(v) = std::env::var(key) {
            if !v.is_empty() { cmd.arg(format!("--setenv={}={}", key, v)); }
        }
    }
    if std::env::var("XDG_RUNTIME_DIR").unwrap_or_default().is_empty() {
        let uid = libc_getuid();
        cmd.arg(format!("--setenv=XDG_RUNTIME_DIR=/run/user/{}", uid));
    }
    let out = cmd.output().map_err(|e| format!("spawn systemd-run: {}", e))?;
    if !out.status.success() {
        return Err(format!("systemd-run failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(json!({
        "mode": "systemd-run", "unit": unit, "engine": "native-rust",
        "log": log_file.to_string_lossy(),
        "stdout": String::from_utf8_lossy(&out.stdout).trim().to_string(),
    }))
}

/// W562：当前进程可执行文件的稳健路径。
/// 热更新二进制后，旧进程 current_exe() 在 Linux 上返回 ".../mystery-server (deleted)"
/// （仍是 Ok），拼进 systemd-run 的 exec 会因文件不存在而 exit 127，导致后台扫描卡在 0/0。
/// 故：env 显式覆盖优先；否则仅当 current_exe 指向真实存在的文件才采用；
/// 含 " (deleted)" 或文件不存在时回退到固定发布路径。
pub(crate) fn self_exe_path() -> PathBuf {
    if let Ok(p) = std::env::var("MYSTERY_SERVER_BIN") {
        if !p.trim().is_empty() { return PathBuf::from(p); }
    }
    if let Ok(p) = std::env::current_exe() {
        if exe_path_is_valid(&p) { return p; }
    }
    PathBuf::from("/home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server")
}

/// 判断 current_exe 路径是否可作为子进程 exec 目标：不含 " (deleted)" 且文件真实存在。
pub(crate) fn exe_path_is_valid(p: &PathBuf) -> bool {
    !p.to_string_lossy().contains(" (deleted)") && p.is_file()
}

/// 极简 shell 单引号包裹（对齐 shlex.quote 的常规场景：无单引号路径）。
fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) {
        s.to_string()
    } else if !s.contains('\'') {
        format!("'{}'", s)
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(unix)]
fn libc_getuid() -> u32 {
    // 避免引入 libc 依赖：读 /proc/self/status 的 Uid 行。
    std::fs::read_to_string("/proc/self/status").ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Uid:"))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok()))
        .unwrap_or(1000)
}
#[cfg(not(unix))]
fn libc_getuid() -> u32 { 1000 }

#[derive(Debug, Deserialize)]
struct TaskStopReq { task_id: String }

/// 终止后台任务：systemd stop + pkill + 台账标记 interrupted。
async fn task_stop_handler(
    State(st): State<AppState>,
    Json(req): Json<TaskStopReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if !valid_task_id(&req.task_id) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let tid = req.task_id.clone();
    let stop = tokio::task::spawn_blocking(move || stop_task_process(&tid))
        .await.map_err(|e| { eprintln!("[task/stop join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;

    let ts = data::local_iso_now();
    let note = "用户终止（Rust Web API）";
    let ledger = st.sql.mark_task_interrupted(&req.task_id, note, &ts).await
        .map_err(|e| { eprintln!("[task/stop ledger] {}", e); StatusCode::BAD_GATEWAY })?;

    Ok(Json(json!({
        "ok": true, "task_id": req.task_id, "process": stop, "ledger_marked": ledger,
    })))
}

/// task_id 安全校验（W507 修复）：原生任务为 8 位 hex，历史台账亦存在
/// 人工写入的非 hex id（如 `w499t001`），前端台账对两者都渲染终止/删除按钮，
/// 故校验放宽为安全字符集 `^[A-Za-z0-9_-]{1,64}$`：
/// - 兼容 8 位 hex 及历史台账 id；
/// - 不含 shell 元字符、`pkill -f` 正则元字符（`.`/`*`/`+`/`?`/`/`/空白等），
///   且 `stop_task_process` 用 `Command::arg` 逐参数传递，无命令注入风险。
fn valid_task_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 执行 systemctl stop + pkill -f（对齐 Python task_control.stop_task）。
fn stop_task_process(task_id: &str) -> Value {
    use std::process::Command;
    let unit = format!("czsc-mi-scan-{}", task_id);
    let uid_env = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let use_user = !uid_env.is_empty() || std::env::var("USER").map(|u| u != "root").unwrap_or(false);

    // 1) systemd is-active → stop
    let systemd = if use_user {
        let active = Command::new("systemctl").arg("--user").arg("is-active").arg(&unit)
            .output().map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "active")
            .unwrap_or(false);
        if active {
            match Command::new("systemctl").arg("--user").arg("stop").arg(&unit).output() {
                Ok(o) if o.status.success() => "stopped",
                _ => "failed",
            }
        } else { "inactive" }
    } else { "skipped" };

    // 2) pkill -f 'bg-task-id {id}'（task_id 已 hex 校验）
    // 放宽前缀：原版 CLI 命令行含 `czsc-mi scan ... --bg-task-id`，W223 板块扫描
    // 脚本命令行同样附加 `--bg-task-id {id}`，两者都能被此模式命中，保证终止兜底。
    let pat = format!("bg-task-id {}", task_id);
    let pkill = match Command::new("pkill").arg("-f").arg(&pat).output() {
        Ok(o) if o.status.success() || o.status.code() == Some(1) => "ok",
        _ => "failed",
    };
    json!({"systemd": systemd, "pkill": pkill})
}

#[derive(Debug, Deserialize)]
struct TaskListQuery {
    #[serde(default = "default_jobs_n")]
    limit: usize,
}

/// 任务台账列表（只读，对齐 Python bg_task_log.recent）。
async fn task_list_handler(
    State(st): State<AppState>, Query(q): Query<TaskListQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    let limit = q.limit.min(200);
    let rs = st.sql.scan_tasks(limit).await
        .map_err(|e| { eprintln!("[task/list] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "n": rs.rows.len(), "items": rs.as_items()})))
}

/// W496：删除后台编排台账记录（写操作受写开关保护；拒删运行中任务）。
#[derive(Debug, Deserialize)]
struct TaskDeleteReq { task_id: String }

async fn task_delete_handler(
    State(st): State<AppState>,
    Json(req): Json<TaskDeleteReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    guard_sql(&st)?;
    if !valid_task_id(&req.task_id) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let n = st.sql.delete_task(&req.task_id).await
        .map_err(|e| { eprintln!("[task/delete] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "task_id": req.task_id, "deleted": n})))
}

/// W496：删除历史扫描 job 及其结果（写操作受写开关保护）。
#[derive(Debug, Deserialize)]
struct ScanJobDeleteReq { job_id: i64 }

async fn scan_job_delete_handler(
    State(st): State<AppState>,
    Json(req): Json<ScanJobDeleteReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    guard_sql(&st)?;
    if req.job_id <= 0 {
        return Err(StatusCode::BAD_REQUEST);
    }
    let n = st.sql.delete_scan_job(req.job_id).await
        .map_err(|e| { eprintln!("[scan/job/delete] {}", e); StatusCode::BAD_GATEWAY })?;
    Ok(Json(json!({"ok": true, "job_id": req.job_id, "deleted": n})))
}

// ===========================================================================
// W217：缠论交互图 —— 复用原版 CzscAdapter.plot_html 生成自包含 plotly HTML。
// 数据/算法与原版完全一致（同源），不在 Rust WASM 重算；Rust server 以 ubuntu
// 用户 fork 生产 venv 的 python（对 db 可写，与原版 web 进程同身份），把 HTML
// 返回前端 iframe 渲染。白名单校验 symbol/freq，防命令注入；timeout 兜底。
// ===========================================================================

/// symbol 白名单：内部格式 600872.SH / 000001.SZ / 830001.BJ / 指数 sh.000001 等。
/// 仅允许字母数字 + 单个点，长度 6~12，杜绝注入。
fn valid_chan_symbol(s: &str) -> bool {
    if s.is_empty() || s.len() > 12 || s.len() < 5 { return false; }
    let mut dots = 0usize;
    for c in s.chars() {
        if c == '.' { dots += 1; if dots > 1 { return false; } }
        else if !c.is_ascii_alphanumeric() { return false; }
    }
    dots == 1
}

/// freq 白名单：对齐原版 K线周期选择（日/周/月）。
fn valid_chan_freq(f: &str) -> bool {
    matches!(f, "1d" | "1w" | "1M")
}

#[derive(Debug, Deserialize)]
struct ChanImageQuery {
    symbol: String,
    #[serde(default = "default_chan_freq")]
    freq: String,
    /// W227：refresh=1 强制跳过缓存重新生成（数据重建后用）。
    #[serde(default)]
    refresh: String,
}
fn default_chan_freq() -> String { "1d".to_string() }

/// 只读生成缠论 HTML（不写台账、不受 write_guard 限制——纯展示计算）。
/// 返回 Content-Type: text/html 的自包含文档（plotly.js 走 CDN）。
async fn chan_image_handler(
    State(st): State<AppState>, Query(q): Query<ChanImageQuery>,
) -> Result<axum::response::Html<String>, StatusCode> {
    guard_sql(&st)?;
    if !valid_chan_symbol(&q.symbol) || !valid_chan_freq(&q.freq) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let sym = q.symbol.clone();
    let freq = q.freq.clone();
    let refresh = q.refresh == "1";
    // W236：原生生成（去 Python fork）。查日 K → 重采样 → czsc 缠论 → plotly HTML。
    let key = format!("{}|{}", sym, freq);
    let now = now_secs();
    let cache = CHAN_CACHE.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    if !refresh {
        if let Ok(c) = cache.lock() {
            if let Some(entry) = c.iter().find(|e| e.0 == key) {
                if now.saturating_sub(entry.1) < CHAN_TTL_SECS {
                    return Ok(axum::response::Html(entry.2.clone()));
                }
            }
        }
    }
    // W239 修复：前端 payload.symbol 是内部标准格式 000001.SZ，而数据库 code 是
    // sz.000001（小写前缀）。必须经 db_code_of 转换，否则查库 0 行 → 404。
    // 与 stock/detail handler 的 db_code 口径一致。
    let db_code = data::db_code_of(&sym);
    // 取全量日 K（1200 根，保证 MA610/周月重采样有暖机），降采样到 400 尾窗在绘图内完成。
    let rs = st.sql.daily_bars(&db_code, 1200).await.map_err(|e| {
        eprintln!("[chan-image daily_bars] {}", e); StatusCode::BAD_GATEWAY
    })?;
    let daily = chan_plot::bars_from_rows(&rs.columns, &rs.rows);
    let series = chan_plot::resample(&daily, &freq);
    if series.len() < 30 { return Err(StatusCode::NOT_FOUND); }
    let freq_label = match freq.as_str() { "1w" => "周线", "1M" => "月线", _ => "日线" };
    let partial = if freq == "1w" || freq == "1M" { "，含未完成周/月" } else { "" };
    let min_bi = std::env::var("CZSC_MIN_BI_LEN").ok()
        .and_then(|v| v.parse::<usize>().ok()).unwrap_or(7);
    let html = chan_plot::plot_html(&series, &sym, freq_label, 400, min_bi, partial)
        .map_err(|e| { eprintln!("[chan-image plot] {}", e); StatusCode::INTERNAL_SERVER_ERROR })?;
    if let Ok(mut c) = cache.lock() {
        if let Some(entry) = c.iter_mut().find(|e| e.0 == key) {
            entry.1 = now; entry.2 = html.clone();
        } else {
            c.push((key.clone(), now, html.clone()));
            if c.len() > CHAN_CACHE_MAX { c.remove(0); }
        }
    }
    Ok(axum::response::Html(html))
}

/// W227：缠论 HTML 缓存（TTL 300s）。K线日更，重复点开无需每次 fork Python 重算 1.2s。
/// key=symbol|freq；带 LRU 上限 200 条，超出清理最旧。
static CHAN_CACHE: OnceLock<std::sync::Mutex<Vec<(String, u64, String)>>> = OnceLock::new();
const CHAN_TTL_SECS: u64 = 300;
const CHAN_CACHE_MAX: usize = 200;

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default().as_secs()
}

/// W236：缠论图已原生化（chan_plot + czsc-core Rust），原 gen_chan_html
/// 的 Python fork 实现已移除。W227 的 plotly.js 本地化由 chan_plot::wrap_html
/// 直接输出同源 `/api/plotly.js`，不再需要字符串替换。

/// W227：本地 plotly.js（缠论交互图依赖）。随源码部署，不受 trunk 清空 dist 影响。
/// W543-1：4.6MB 裸传公网约 2.6s，是缠论图「出图慢」主因（nginx gzip_types 未含 JS）。
/// 这里做 Accept-Encoding 内容协商：客户端支持 gzip 时直接返回随源码预压缩的
/// plotly.min.js.gz（1.4MB，-70%），并带 Vary 头避免 CDN/浏览器缓存串味。
async fn plotly_js_handler(
    headers: axum::http::HeaderMap,
) -> Result<Response<Body>, StatusCode> {
    let accept = headers.get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok()).unwrap_or("");
    let use_gzip = accept.to_ascii_lowercase().contains("gzip");
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
    let (file, gz) = if use_gzip {
        (dir.join("plotly.min.js.gz"), true)
    } else {
        (dir.join("plotly.min.js"), false)
    };
    let bytes = tokio::fs::read(&file).await.map_err(|e| {
        eprintln!("[plotly.js] read {} failed: {}", file.display(), e);
        StatusCode::NOT_FOUND
    })?;
    let mut builder = Response::builder()
        .header(header::CONTENT_TYPE, "application/javascript; charset=utf-8")
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .header(header::VARY, "Accept-Encoding");
    if gz {
        builder = builder.header(header::CONTENT_ENCODING, "gzip");
    }
    Ok(builder.body(Body::from(bytes)).unwrap())
}

#[cfg(test)]
mod chan_image_tests {
    use super::*;
    #[test]
    fn symbol_whitelist() {
        assert!(valid_chan_symbol("600872.SH"));
        assert!(valid_chan_symbol("000001.SZ"));
        assert!(valid_chan_symbol("sh.000001"));
        assert!(!valid_chan_symbol(""));
        assert!(!valid_chan_symbol("600872"));        // 无点
        assert!(!valid_chan_symbol("a.b.c"));         // 多点
        assert!(!valid_chan_symbol("600872.SH;rm"));  // 注入
        assert!(!valid_chan_symbol("600872.SH "));    // 空格
        assert!(!valid_chan_symbol("../etc/passwd"));
    }
    #[test]
    fn freq_whitelist() {
        assert!(valid_chan_freq("1d"));
        assert!(valid_chan_freq("1w"));
        assert!(valid_chan_freq("1M"));
        assert!(!valid_chan_freq("1m"));
        assert!(!valid_chan_freq("1D"));
        assert!(!valid_chan_freq("1d;drop"));
        assert!(!valid_chan_freq(""));
    }
}

// ===========================================================================
// W218：运行时配置覆盖层网页读写（5 组）—— 复用原版函数，口径零偏差。
// 桥接脚本 scripts/config_panel.py 调用原版 runtime_settings/analyze 的
// *_options_display / save_*_override / clear_*_override；Rust 只做白名单分发、
// write_guard 保护、备份目录注入。字段元数据由原版单一来源驱动，前端据此渲染。
// ===========================================================================

/// group 白名单：仅允许原版 5 组配置覆盖层。
fn valid_config_group(g: &str) -> bool {
    matches!(g, "resonance" | "wave3" | "candle" | "sector" | "yearline" | "chan" | "minute" | "yearline_filter")
}

/// 只读：聚合 5 组配置的 fields/display/defaults/exists。
async fn config_overview_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let v = tokio::task::spawn_blocking(move || {
        let meta = native_config::load_meta().map_err(|e| {
            eprintln!("[config/meta] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })?;
        Ok::<Value, StatusCode>(native_config::overview(&meta))
    })
        .await.map_err(|e| { eprintln!("[config/overview join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct ConfigSaveReq {
    group: String,
    opts: Value,
}

/// 写：保存某组配置（原版原子写），写前备份到 log_dir/config_backups。
async fn config_save_handler(
    State(st): State<AppState>, Json(req): Json<ConfigSaveReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if !valid_config_group(&req.group) || !req.opts.is_object() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let backup_dir = st.log_dir.join("config_backups").to_string_lossy().to_string();
    let opts_str = req.opts.to_string();
    let group = req.group.clone();
    let st2 = st.clone();
    let v = tokio::task::spawn_blocking(move || {
        let meta = native_config::load_meta().map_err(|e| {
            eprintln!("[config/meta] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })?;
        native_config::save(&meta, &group, &req.opts, &backup_dir).map_err(|e| {
            eprintln!("[config/save native] {}", e); StatusCode::BAD_REQUEST
        })
    }).await.map_err(|e| { eprintln!("[config/save join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct ConfigResetReq { group: String }

/// 写：一键还原某组配置（删除覆盖层），写前备份。
async fn config_reset_handler(
    State(st): State<AppState>, Json(req): Json<ConfigResetReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if !valid_config_group(&req.group) { return Err(StatusCode::BAD_REQUEST); }
    let backup_dir = st.log_dir.join("config_backups").to_string_lossy().to_string();
    let group = req.group.clone();
    let st2 = st.clone();
    let v = tokio::task::spawn_blocking(move || {
        let meta = native_config::load_meta().map_err(|e| {
            eprintln!("[config/meta] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })?;
        native_config::reset(&meta, &group, &backup_dir).map_err(|e| {
            eprintln!("[config/reset native] {}", e); StatusCode::BAD_REQUEST
        })
    }).await.map_err(|e| { eprintln!("[config/reset join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

// ===========================================================================
// W219/W508：自选股管理（导入/导出/板块同步/持仓/增删）—— 对齐原版网页 stock.py
// 全链路 Rust 原生：native_watchlist（JSON CRUD）+ native_tdx（.blk 子命令）；
// write_guard 保护、写前自动备份 watchlist.json。原 Python 桥接已下线。
// ===========================================================================

/// W508：自选股管理全链路原生化——去掉 Python 桥接回退。
/// 全部 10 个子命令由 native_watchlist（含 native_tdx）直接处理，无子进程。
/// 保留函数名与签名以最小化 11 个 handler 调用点改动；`_st` 仅占位。
fn run_watchlist_script(_st: &AppState, args: &[&str]) -> Result<Value, StatusCode> {
    match native_watchlist::run_watchlist(args) {
        Ok(Some(v)) => Ok(v),
        Ok(None) => {
            eprintln!("[wl-native] 子命令无原生实现 args={:?}", args);
            Err(StatusCode::BAD_REQUEST)
        }
        Err(e) => {
            eprintln!("[wl-native] {} args={:?}", e, args);
            Err(StatusCode::BAD_REQUEST)
        }
    }
}

fn wl_backup_dir(st: &AppState) -> String {
    st.log_dir.join("watchlist_backups").to_string_lossy().to_string()
}

/// 只读：聚合已同步板块/可用板块/只数/持仓数。
async fn wl_overview_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let v = tokio::task::spawn_blocking(move || run_watchlist_script(&st, &["overview"]))
        .await.map_err(|e| { eprintln!("[wl/overview join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

/// 只读：导出自选（json/csv/txt/ths/tdx）。
async fn wl_export_handler(
    State(st): State<AppState>, Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    let fmt = q.get("fmt").cloned().unwrap_or_else(|| "json".to_string());
    if !valid_wl_export_fmt(&fmt) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let v = tokio::task::spawn_blocking(move || run_watchlist_script(&st, &["export", &fmt]))
        .await.map_err(|e| { eprintln!("[wl/export join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct WlImportReq { fmt: String, mode: String, text: String }

/// 写：导入自选（base64 文本），写前备份。
async fn wl_import_handler(
    State(st): State<AppState>, Json(req): Json<WlImportReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if !valid_wl_import_fmt(&req.fmt) || !valid_wl_mode(&req.mode) {
        return Err(StatusCode::BAD_REQUEST);
    }
    // 文本转 base64，避免注入/参数拼接；大小上限 2MB。
    if req.text.len() > 2_000_000 { return Err(StatusCode::PAYLOAD_TOO_LARGE); }
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(req.text.as_bytes());
    let bk = wl_backup_dir(&st);
    let fmt = req.fmt.clone(); let mode = req.mode.clone();
    // W558：一次查全表建 symbol→name 映射，导入时回填空名称（对齐 W544 单只加入口径）。
    // 查库失败不阻断导入（best-effort，name 留空由前端兜底显示代码）。
    let names_b64 = {
        let mut map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        if let Ok(rs) = st.sql.exec_blocking("SELECT code, code_name FROM stock_industry_info", vec![]) {
            for row in &rs.rows {
                if row.len() >= 2 {
                    if let (Some(code), Some(nm)) = (row[0].as_str(), row[1].as_str()) {
                        if !code.is_empty() && !nm.is_empty() {
                            map.insert(crate::native_scan::symbol_of(code), nm.to_string());
                        }
                    }
                }
            }
        }
        let js = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string());
        base64::engine::general_purpose::STANDARD.encode(js.as_bytes())
    };
    let v = tokio::task::spawn_blocking(move || {
        run_watchlist_script(&st, &["import", &fmt, &mode, &b64, &bk, &names_b64])
    }).await.map_err(|e| { eprintln!("[wl/import join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

/// 写：从通达信 zxg.blk 导入，写前备份。
async fn wl_import_tdx_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    let bk = wl_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || run_watchlist_script(&st, &["import-tdx", &bk]))
        .await.map_err(|e| { eprintln!("[wl/import-tdx join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct WlSyncBoardsReq {
    #[serde(default)]
    boards: Option<Vec<String>>,
    #[serde(default)]
    force_full: bool,
    #[serde(default)]
    dry_run: bool,
}

/// 写（dry_run 只读）：同步自选板块，写前备份。
async fn wl_sync_boards_handler(
    State(st): State<AppState>, Json(req): Json<WlSyncBoardsReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if let Some(bs) = &req.boards {
        if bs.len() > 200 || bs.iter().any(|b| b.len() > 64 || b.contains('\n')) {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    let boards_json = serde_json::to_string(&req.boards).unwrap_or_else(|_| "null".to_string());
    let force = if req.force_full { "true" } else { "false" };
    let dry = if req.dry_run { "true" } else { "false" };
    let bk = wl_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        run_watchlist_script(&st, &["sync-boards", &boards_json, force, dry, &bk])
    }).await.map_err(|e| { eprintln!("[wl/sync join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

/// 写：刷新板块展示名，写前备份。
async fn wl_refresh_boards_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    let bk = wl_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || run_watchlist_script(&st, &["refresh-board-names", &bk]))
        .await.map_err(|e| { eprintln!("[wl/refresh join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct WlHoldReq { codes: Vec<String>, held: bool }

/// 写：批量标记持仓，写前备份。
async fn wl_hold_handler(
    State(st): State<AppState>, Json(req): Json<WlHoldReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if req.codes.len() > 2000 || req.codes.iter().any(|c| c.len() > 16 || c.contains('\n')) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let codes_json = serde_json::to_string(&req.codes).unwrap_or_else(|_| "[]".to_string());
    let onoff = if req.held { "on" } else { "off" };
    let bk = wl_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        run_watchlist_script(&st, &["hold", &codes_json, onoff, &bk])
    }).await.map_err(|e| { eprintln!("[wl/hold join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct WlBoardReq { codes: Vec<String>, boards: Vec<String>, mode: String }

/// W253 写：批量修改自选股子目录（board），写前备份。mode=add/remove/replace。
async fn wl_board_handler(
    State(st): State<AppState>, Json(req): Json<WlBoardReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if req.codes.len() > 2000 || req.codes.iter().any(|c| c.len() > 20 || c.contains('\n')) {
        return Err(StatusCode::BAD_REQUEST);
    }
    if req.boards.len() > 100 || req.boards.iter().any(|b| b.len() > 64 || b.contains('\n')) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let codes_json = serde_json::to_string(&req.codes).unwrap_or_else(|_| "[]".to_string());
    let boards_json = serde_json::to_string(&req.boards).unwrap_or_else(|_| "[]".to_string());
    let mode = if matches!(req.mode.as_str(), "add" | "remove" | "replace") {
        req.mode.clone()
    } else { "add".to_string() };
    let bk = wl_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        run_watchlist_script(&st, &["board", &codes_json, &boards_json, &mode, &bk])
    }).await.map_err(|e| { eprintln!("[wl/board join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct WlAddReq { code: String, #[serde(default)] name: String, #[serde(default)] source: String }

/// 写：加入自选，写前备份。
async fn wl_add_handler(
    State(st): State<AppState>, Json(req): Json<WlAddReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    let code = req.code.clone();
    if !valid_wl_code(&code) {
        return Err(StatusCode::BAD_REQUEST);
    }
    // W544：个股详情页加入自选时 name 为空串 —— 后端兜底按代码查 stock_industry_info.code_name，
    // 避免 watchlist.json 落库空 name 导致列表不显示名称（覆盖所有写入口，非仅前端）。
    let mut name = req.name.clone();
    if name.trim().is_empty() {
        let dbc = crate::data::db_code_of(&code);
        if let Ok(rs) = st.sql.exec_blocking(
            "SELECT code_name FROM stock_industry_info WHERE code=? LIMIT 1",
            vec![serde_json::json!(dbc)],
        ) {
            if let Some(n) = rs.rows.first().and_then(|r| r.first()).and_then(|v| v.as_str()) {
                name = n.to_string();
            }
        }
        if name.trim().is_empty() {
            // 再兜底查 stock_meta（native_tdx 口径）
            if let Ok(rs) = st.sql.exec_blocking(
                "SELECT name FROM stock_meta WHERE code=? LIMIT 1",
                vec![serde_json::json!(dbc)],
            ) {
                if let Some(n) = rs.rows.first().and_then(|r| r.first()).and_then(|v| v.as_str()) {
                    name = n.to_string();
                }
            }
        }
        if name.trim().is_empty() {
            // W559：最后兜底读全量名称缓存（A股/基金/债券/通达信证券表，纯数字代码 key）。
            // 由外部源脚本生成，Rust 只读文件无网络依赖；缺失/损坏静默降级。
            let p = std::env::var("MYSTERY_NAME_CACHE")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|_| crate::native_watchlist::watchlist_path_for_backup().with_file_name("name_cache.json"));
            // W570：剥离 tdx_/ths_ 等前缀与 .SH/.SZ 后缀，取纯数字代码查缓存。
            // 板块代码 tdx_880360 / ths_880422 → 880360 / 880422；指数 399006.SZ → 399006。
            let raw = code.split('.').next().unwrap_or(&code);
            let digits: String = raw.chars().skip_while(|c| !c.is_ascii_digit()).collect();
            if let Ok(txt) = std::fs::read_to_string(&p) {
                if let Ok(map) = serde_json::from_str::<std::collections::HashMap<String, String>>(&txt) {
                    if let Some(n) = map.get(&digits) {
                        if !n.trim().is_empty() { name = n.trim().to_string(); }
                    }
                }
            }
        }
    }
    let source = if matches!(req.source.as_str(), "tdx_local" | "manual" | "scan") {
        req.source.clone()
    } else { "manual".to_string() };
    let bk = wl_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        run_watchlist_script(&st, &["add", &code, &name, &source, &bk])
    }).await.map_err(|e| { eprintln!("[wl/add join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct WlRemoveReq { code: String }

/// 写：移出自选，写前备份。
async fn wl_remove_handler(
    State(st): State<AppState>, Json(req): Json<WlRemoveReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    let code = req.code.clone();
    if !valid_wl_code(&code) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let bk = wl_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || run_watchlist_script(&st, &["remove", &code, &bk]))
        .await.map_err(|e| { eprintln!("[wl/remove join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[derive(Debug, Deserialize)]
struct WlRemoveBatchReq { codes: Vec<String> }

/// W557：批量移出自选，写前备份一次（对齐 /api/watchlist/board 的 codes 白名单口径）。
async fn wl_remove_batch_handler(
    State(st): State<AppState>, Json(req): Json<WlRemoveBatchReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if req.codes.is_empty() { return Ok(Json(json!({"ok":true,"data":{"total":0,"removed":0,"requested":0,"symbols":[]},"backup":[],"error":""}))); }
    if req.codes.len() > 1000 || !req.codes.iter().all(|c| valid_wl_code(c)) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let codes_json = serde_json::to_string(&req.codes).map_err(|_| StatusCode::BAD_REQUEST)?;
    let bk = wl_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || run_watchlist_script(&st, &["remove-batch", &codes_json, &bk]))
        .await.map_err(|e| { eprintln!("[wl/remove-batch join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

// W219：格式/安全白名单纯函数（供单测与 handler 共用）。
fn valid_wl_export_fmt(f: &str) -> bool {
    matches!(f, "json" | "csv" | "txt" | "ths" | "tdx")
}
fn valid_wl_import_fmt(f: &str) -> bool {
    matches!(f, "auto" | "json" | "csv" | "txt" | "ths" | "tdx")
}
fn valid_wl_mode(m: &str) -> bool {
    matches!(m, "merge" | "replace")
}
fn valid_wl_code(c: &str) -> bool {
    !c.is_empty() && c.len() <= 16
        && c.chars().all(|x| x.is_ascii_alphanumeric() || x == '.' || x == '_')
        && !c.starts_with('.') && !c.ends_with('.')
}

// ===========================================================================
// W220：观测条件规则 CRUD。桥接脚本 scripts/watch_rules_panel.py 复用原版
// MysteryDB.add_rule/update_rule/delete_rule（口径零偏差 + W161 规则同步），
// Rust 只做白名单分发、write_guard 保护、备份目录注入、payload base64 编码。
// ===========================================================================

fn wr_backup_dir(st: &AppState) -> String {
    st.log_dir.join("watch_rules_backups").to_string_lossy().to_string()
}

#[derive(Debug, Deserialize)]
struct WrCondReq {
    metric: String,
    period: String,
    op: String,
    #[serde(default)] n: Option<i64>,
    #[serde(default)] n2: Option<i64>,
    #[serde(default)] signal: Option<i64>,
    #[serde(default)] threshold: Option<f64>,
    #[serde(default)] note: String,
}
#[derive(Debug, Deserialize)]
struct WrTargetReq {
    symbol: String,
    #[serde(default)] name: String,
    #[serde(default)] sec_type: String,
}
#[derive(Debug, Deserialize)]
struct WrRuleReq {
    #[serde(default)] symbol: String,
    #[serde(default)] name: String,
    #[serde(default)] logic: String,
    #[serde(default)] reason: String,
    #[serde(default)] enabled: bool,
    #[serde(default)] notify: bool,
    #[serde(default)] conditions: Vec<WrCondReq>,
    #[serde(default)] targets: Vec<WrTargetReq>,
}
#[derive(Debug, Deserialize)]
struct WrUpdateReq { id: i64, #[serde(flatten)] rule: WrRuleReq }
#[derive(Debug, Deserialize)]
struct WrDeleteReq { id: i64 }

fn valid_wr_metric(m: &str) -> bool { matches!(m, "ma" | "macd" | "bias") }
fn valid_wr_period(p: &str) -> bool { matches!(p, "daily" | "weekly" | "30m" | "60m") }
fn valid_wr_logic(l: &str) -> bool { matches!(l.to_ascii_uppercase().as_str(), "AND" | "OR") }
fn valid_wr_op(metric: &str, op: &str) -> bool {
    match metric {
        "ma" => matches!(op, "above" | "below" | "golden" | "death"),
        "macd" => matches!(op, "golden" | "death" | "above_zero" | "below_zero"),
        "bias" => matches!(op, "gt" | "lt"),
        _ => false,
    }
}
fn valid_wr_symbol(s: &str) -> bool {
    !s.is_empty() && s.len() <= 16
        && s.chars().all(|x| x.is_ascii_alphanumeric() || x == '.' || x == '_')
        && !s.starts_with('.') && !s.ends_with('.')
}
// W226：动态作用域标记。all=全部自选股（symbol=ALL_WATCHLIST）；
// board=子目录（symbol=BOARD_DIR，目录名放 name 字段，允许中文）。
fn valid_wr_sec_type(t: &str, symbol: &str) -> bool {
    matches!(t, "stock" | "index" | "sector" | "etf")
        || (t == "all" && symbol == "ALL_WATCHLIST")
        || (t == "board" && symbol.starts_with("BOARD_DIR"))
}

/// 把请求校验后规范化为桥接脚本 payload（base64），拒绝任何非法枚举/注入。
fn wr_encode_payload(req: &WrRuleReq) -> Result<String, StatusCode> {
    use base64::Engine;
    if req.targets.is_empty() || req.targets.len() > 1000 {
        return Err(StatusCode::BAD_REQUEST);
    }
    if req.name.len() > 200 || req.reason.len() > 2000 || req.conditions.len() > 8 {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !valid_wr_logic(&req.logic) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let targets: Vec<Value> = req.targets.iter().map(|t| {
        serde_json::json!({
            "symbol": t.symbol,
            "name": t.name.chars().take(80).collect::<String>(),
            "sec_type": if valid_wr_sec_type(&t.sec_type, &t.symbol) { &t.sec_type } else { "stock" },
        })
    }).collect();
    for t in &req.targets {
        if !valid_wr_symbol(&t.symbol) || !valid_wr_sec_type(&t.sec_type, &t.symbol) {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    let mut conds: Vec<Value> = Vec::new();
    for c in &req.conditions {
        if !valid_wr_metric(&c.metric) || !valid_wr_period(&c.period) || !valid_wr_op(&c.metric, &c.op) {
            return Err(StatusCode::BAD_REQUEST);
        }
        if c.note.len() > 500 {
            return Err(StatusCode::BAD_REQUEST);
        }
        if let Some(n) = c.n { if !(2..=2000).contains(&n) { return Err(StatusCode::BAD_REQUEST); } }
        if let Some(n2) = c.n2 { if !(2..=2000).contains(&n2) { return Err(StatusCode::BAD_REQUEST); } }
        if let Some(s) = c.signal { if !(2..=200).contains(&s) { return Err(StatusCode::BAD_REQUEST); } }
        if let Some(th) = c.threshold { if !th.is_finite() || th.abs() > 1000.0 { return Err(StatusCode::BAD_REQUEST); } }
        conds.push(serde_json::json!({
            "metric": c.metric, "period": c.period, "op": c.op,
            "n": c.n, "n2": c.n2, "signal": c.signal,
            "threshold": c.threshold,
            "note": c.note.chars().take(500).collect::<String>(),
        }));
    }
    let head = if req.targets.len() == 1 { req.targets[0].symbol.clone() } else { "MULTI".to_string() };
    let payload = serde_json::json!({
        "symbol": head,
        "name": req.name,
        "logic": req.logic.to_ascii_uppercase(),
        "reason": req.reason,
        "enabled": req.enabled,
        "notify": req.notify,
        "targets": targets,
        "conditions": conds,
    }).to_string();
    Ok(base64::engine::general_purpose::STANDARD.encode(payload.as_bytes()))
}

/// 写：新增观测规则。
async fn wr_add_handler(
    State(st): State<AppState>, Json(req): Json<WrRuleReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    let b64 = wr_encode_payload(&req)?;
    let bk = wr_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_watch_rules(&st.sql, &["add", &b64, &bk]).map_err(|e| {
            eprintln!("[wr/add native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[wr/add join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

/// 写：更新观测规则（字段白名单由桥接脚本 update_rule 保证）。
async fn wr_update_handler(
    State(st): State<AppState>, Json(req): Json<WrUpdateReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if req.id <= 0 { return Err(StatusCode::BAD_REQUEST); }
    let b64 = wr_encode_payload(&req.rule)?;
    let id = req.id.to_string();
    let bk = wr_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_watch_rules(&st.sql, &["update", &id, &b64, &bk]).map_err(|e| {
            eprintln!("[wr/update native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[wr/update join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

/// 写：删除观测规则。
async fn wr_delete_handler(
    State(st): State<AppState>, Json(req): Json<WrDeleteReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if req.id <= 0 { return Err(StatusCode::BAD_REQUEST); }
    let id = req.id.to_string();
    let bk = wr_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_watch_rules(&st.sql, &["delete", &id, &bk]).map_err(|e| {
            eprintln!("[wr/delete native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[wr/delete join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[cfg(test)]
mod wl_tests {
    use super::*;
    #[test]
    fn export_fmt_whitelist() {
        for f in ["json", "csv", "txt", "ths", "tdx"] { assert!(valid_wl_export_fmt(f)); }
        for f in ["", "JSON", "json;rm", "../x", "xlsx", "auto"] { assert!(!valid_wl_export_fmt(f)); }
    }
    #[test]
    fn import_fmt_mode_whitelist() {
        assert!(valid_wl_import_fmt("auto"));
        assert!(valid_wl_import_fmt("tdx"));
        assert!(!valid_wl_import_fmt("evil"));
        assert!(valid_wl_mode("merge"));
        assert!(valid_wl_mode("replace"));
        assert!(!valid_wl_mode("drop"));
    }
    #[test]
    fn code_injection_guard() {
        assert!(valid_wl_code("600872.SH"));
        assert!(valid_wl_code("000100.SZ"));
        assert!(!valid_wl_code(""));
        assert!(!valid_wl_code("600872.SH;rm -rf /"));
        assert!(!valid_wl_code("60 0872"));
        assert!(!valid_wl_code("../etc/passwd"));
    }
}

#[cfg(test)]
mod config_group_tests {
    use super::*;
    #[test]
    fn group_whitelist() {
        assert!(valid_config_group("resonance"));
        assert!(valid_config_group("wave3"));
        assert!(valid_config_group("candle"));
        assert!(valid_config_group("sector"));
        assert!(valid_config_group("yearline"));
        assert!(!valid_config_group(""));
        assert!(!valid_config_group("resonance;rm"));
        assert!(!valid_config_group("../evil"));
        assert!(!valid_config_group("RESONANCE"));
    }
}

/// 写：手动触发观测检测（对齐原版「运行观测检测」，会更新 last_hit/hit_count + 可发飞书）。
#[derive(Debug, Deserialize)]
struct WrCheckReq { #[serde(default = "default_notify")] notify: bool }
fn default_notify() -> bool { true }

async fn wr_check_handler(
    State(st): State<AppState>, Json(req): Json<WrCheckReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    // W237：原生求值（去 watch_rules_panel.py check 桥接）。
    let notify = req.notify;
    let v = tokio::task::spawn_blocking(move || {
        native_watch_check::evaluate_all(&st.sql, notify).map_err(|e| {
            eprintln!("[wr/check native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[wr/check join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

// W226：动态作用域只读解析。kind=all → 当前全部自选股；kind=board + name → 子目录成分股。
#[derive(Debug, Deserialize)]
struct WrResolveQuery { #[serde(default = "default_resolve_kind")] kind: String, #[serde(default)] name: String }
fn default_resolve_kind() -> String { "all".to_string() }

async fn wr_resolve_handler(
    State(st): State<AppState>, Query(q): Query<WrResolveQuery>,
) -> Result<Json<Value>, StatusCode> {
    let kind = if matches!(q.kind.as_str(), "all" | "board" | "boards") {
        q.kind.clone()
    } else { "all".to_string() };
    // 子目录名白名单：截断防超长注入（中文目录名允许）
    let name = q.name.chars().take(80).collect::<String>();
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_watch_rules(&st.sql, &["resolve", &kind, &name]).map_err(|e| {
            eprintln!("[wr/resolve native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[wr/resolve join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

// W226：列出所有已同步子目录及成分数（供前端下拉选择 board 动态作用域）。
async fn wr_boards_handler(State(st): State<AppState>) -> Result<Json<Value>, StatusCode> {
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_watch_rules(&st.sql, &["resolve", "boards"]).map_err(|e| {
            eprintln!("[wr/boards native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[wr/boards join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[cfg(test)]
mod wr_tests {
    use super::*;
    #[test]
    fn enum_whitelist() {
        assert!(valid_wr_metric("ma") && valid_wr_metric("macd") && valid_wr_metric("bias"));
        assert!(!valid_wr_metric("MA") && !valid_wr_metric("evil"));
        assert!(valid_wr_period("daily") && valid_wr_period("30m"));
        assert!(!valid_wr_period("1min") && !valid_wr_period(""));
        assert!(valid_wr_logic("and") && valid_wr_logic("OR"));
        assert!(!valid_wr_logic("XOR") && !valid_wr_logic(""));
    }
    #[test]
    fn op_per_metric_whitelist() {
        assert!(valid_wr_op("ma", "golden") && valid_wr_op("ma", "above"));
        assert!(!valid_wr_op("ma", "above_zero")); // macd 专属算子不能用于 ma
        assert!(valid_wr_op("macd", "above_zero") && valid_wr_op("bias", "gt"));
        assert!(!valid_wr_op("bias", "golden"));
        assert!(!valid_wr_op("evil", "gt"));
    }
    #[test]
    fn symbol_injection_guard() {
        assert!(valid_wr_symbol("600872.SH") && valid_wr_symbol("000001.SZ"));
        assert!(!valid_wr_symbol("600872.SH;rm -rf /"));
        assert!(!valid_wr_symbol("../etc/passwd"));
        assert!(!valid_wr_symbol("") && !valid_wr_symbol(".SH"));
    }
    #[test]
    fn dynamic_sec_type_whitelist() {
        // W226：动态作用域标记放行，普通 sec_type 仍受约束
        assert!(valid_wr_sec_type("all", "ALL_WATCHLIST"));
        assert!(valid_wr_sec_type("board", "BOARD_DIR"));
        assert!(valid_wr_sec_type("stock", "600872.SH"));
        assert!(!valid_wr_sec_type("all", "600872.SH"));   // all 必须配 ALL_WATCHLIST
        assert!(!valid_wr_sec_type("board", "600872.SH")); // board 必须配 BOARD_DIR*
        assert!(!valid_wr_sec_type("all_watchlist", "ALL_WATCHLIST"));
        assert!(valid_wr_symbol("ALL_WATCHLIST") && valid_wr_symbol("BOARD_DIR"));
    }
    #[test]
    fn payload_rejects_illegal_enum() {
        let bad = WrRuleReq {
            symbol: "".into(), name: "x".into(), logic: "AND".into(), reason: "".into(),
            enabled: true, notify: false,
            targets: vec![WrTargetReq { symbol: "600872.SH".into(), name: "".into(), sec_type: "".into() }],
            conditions: vec![WrCondReq {
                metric: "ma".into(), period: "daily".into(), op: "above_zero".into(),
                n: Some(20), n2: None, signal: None, threshold: None, note: "".into(),
            }],
        };
        assert!(wr_encode_payload(&bad).is_err()); // ma + above_zero 非法组合
    }
    #[test]
    fn payload_accepts_valid_rule() {
        let good = WrRuleReq {
            symbol: "".into(), name: "测试".into(), logic: "and".into(), reason: "理由".into(),
            enabled: true, notify: true,
            targets: vec![WrTargetReq { symbol: "600872.SH".into(), name: "中炬高新".into(), sec_type: "stock".into() }],
            conditions: vec![WrCondReq {
                metric: "macd".into(), period: "daily".into(), op: "golden".into(),
                n: Some(12), n2: Some(26), signal: Some(9), threshold: None, note: "金叉".into(),
            }],
        };
        let b64 = wr_encode_payload(&good).expect("valid payload");
        assert!(!b64.is_empty());
    }
}

// ===========================================================================
// W222：个股评论 CRUD。原版个股详情页底部「个股评论」在原版网页/CLI 均有
// add/list/update/delete；Rust 复用原版 MysteryDB（comment_panel.py）实现同源写入，
// 表级 JSON 备份 + write_guard + 参数白名单，口径零偏差。
// ===========================================================================

fn valid_comment_symbol(s: &str) -> bool { valid_wr_symbol(s) }
fn valid_comment_content(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= 2000
}
fn comment_b64(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

#[derive(Debug, Deserialize)]
struct CommentListQuery { symbol: String }

#[derive(Debug, Deserialize)]
struct CommentAddReq { symbol: String, content: String }

#[derive(Debug, Deserialize)]
struct CommentUpdateReq { id: i64, content: String }

#[derive(Debug, Deserialize)]
struct CommentDeleteReq { id: i64 }

fn comment_backup_dir(st: &AppState) -> String {
    st.log_dir.join("comment_backups").to_string_lossy().to_string()
}

async fn comment_list_handler(
    State(st): State<AppState>, Query(q): Query<CommentListQuery>,
) -> Result<Json<Value>, StatusCode> {
    guard_sql(&st)?;
    if !valid_comment_symbol(&q.symbol) { return Err(StatusCode::BAD_REQUEST); }
    let sym = q.symbol.clone();
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_comment(&st.sql, &["list", &sym]).map_err(|e| {
            eprintln!("[cmt/list native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[cmt/list join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

async fn comment_add_handler(
    State(st): State<AppState>, Json(req): Json<CommentAddReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if !valid_comment_symbol(&req.symbol) || !valid_comment_content(&req.content) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let sym = req.symbol.clone();
    let content = comment_b64(&req.content);
    let bk = comment_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_comment(&st.sql, &["add", &sym, &content, &bk]).map_err(|e| {
            eprintln!("[cmt/add native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[cmt/add join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

async fn comment_update_handler(
    State(st): State<AppState>, Json(req): Json<CommentUpdateReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if req.id <= 0 || !valid_comment_content(&req.content) { return Err(StatusCode::BAD_REQUEST); }
    let id = req.id.to_string();
    let content = comment_b64(&req.content);
    let bk = comment_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_comment(&st.sql, &["update", &id, &content, &bk]).map_err(|e| {
            eprintln!("[cmt/update native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[cmt/update join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

async fn comment_delete_handler(
    State(st): State<AppState>, Json(req): Json<CommentDeleteReq>,
) -> Result<Json<Value>, StatusCode> {
    st.write_guard()?;
    if req.id <= 0 { return Err(StatusCode::BAD_REQUEST); }
    let id = req.id.to_string();
    let bk = comment_backup_dir(&st);
    let v = tokio::task::spawn_blocking(move || {
        native_data::run_comment(&st.sql, &["delete", &id, &bk]).map_err(|e| {
            eprintln!("[cmt/delete native] {}", e); StatusCode::INTERNAL_SERVER_ERROR
        })
    }).await.map_err(|e| { eprintln!("[cmt/delete join] {}", e); StatusCode::INTERNAL_SERVER_ERROR })??;
    Ok(Json(v))
}

#[cfg(test)]
mod cmt_tests {
    use super::*;
    #[test]
    fn comment_symbol_guard() {
        assert!(valid_comment_symbol("600872.SH"));
        assert!(!valid_comment_symbol("600872.SH;rm -rf /"));
        assert!(!valid_comment_symbol("../etc/passwd"));
    }
    #[test]
    fn comment_content_guard() {
        assert!(valid_comment_content("看多"));
        assert!(!valid_comment_content("   "));
        assert!(!valid_comment_content(&"x".repeat(2001)));
    }
}

#[cfg(test)]
mod sector_scan_tests {
    use super::*;
    #[test]
    fn sector_code_guard() {
        assert!(valid_sector_code("881155"));
        assert!(valid_sector_code("885300"));
        assert!(valid_sector_code("881155.TI")); // /api/sectors 返回格式
        assert_eq!(normalize_sector_code("881155.TI"), Some("881155".to_string()));
        assert_eq!(normalize_sector_code("884020.TI"), Some("884020".to_string()));
        assert!(!valid_sector_code("881155;rm"));
        assert!(!valid_sector_code("88115"));
        assert!(!valid_sector_code("sh600519"));
    }
    #[test]
    fn sector_name_guard() {
        assert!(valid_sector_name("银行"));
        assert!(valid_sector_name(" Semiconductor Sector "));
        assert!(!valid_sector_name(""));
        assert!(!valid_sector_name("银行\n--report"));
        assert!(!valid_sector_name(&"x".repeat(41)));
    }
    #[test]
    fn sector_scan_shell_quote() {
        assert_eq!(shell_quote("881155"), "881155");
        assert_eq!(shell_quote("银行"), "'银行'");
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    /// W239：缠论图 symbol（内部 000001.SZ 格式）→ 数据库 code（sz.000001）转换。
    /// 前端 /api/stock/full 的 payload.symbol 是内部格式，查 daily_bars 必须先转换。
    #[test]
    fn chan_symbol_to_db_code() {
        assert_eq!(data::db_code_of("000001.SZ"), "sz.000001");
        assert_eq!(data::db_code_of("600519.SH"), "sh.600519");
        assert_eq!(data::db_code_of("920002.BJ"), "bj.920002");
        // 已是库内格式时原样返回
        assert_eq!(data::db_code_of("sz.000001"), "sz.000001");
        assert_eq!(data::db_code_of("sh.600519"), "sh.600519");
    }

    /// W507：task_id 校验放宽后须兼容历史非 hex 台账 id，同时拒绝注入字符。
    #[test]
    fn valid_task_id_compat_and_safe() {
        // 原生 8 位 hex 任务
        assert!(valid_task_id("a1b2c3d4"));
        assert!(valid_task_id("01234567"));
        // 历史人工写入的非 hex 台账 id（如 W499 验证记录）
        assert!(valid_task_id("w499t001"));
        assert!(valid_task_id("w499_t-001"));
        // 注入 / 危险字符一律拒绝
        assert!(!valid_task_id(""));
        assert!(!valid_task_id("a b c d"));
        assert!(!valid_task_id("../../etc"));
        assert!(!valid_task_id("a;b"));
        assert!(!valid_task_id("a$(id)"));
        assert!(!valid_task_id("a\nb"));
        // 长度上限
        assert!(valid_task_id(&"x".repeat(64)));
        assert!(!valid_task_id(&"x".repeat(65)));
    }
}

#[cfg(test)]
mod tests_w562_exe_path {
    use super::*;

    #[test]
    fn exe_path_is_valid_rejects_deleted_and_missing() {
        // 热更新后 Linux current_exe 返回带 (deleted) 后缀的路径，必须判为无效
        assert!(!exe_path_is_valid(&PathBuf::from(
            "/home/ubuntu/czsc_rust_dev/rust/target/release/mystery-server (deleted)"
        )));
        // 不存在的路径判为无效
        assert!(!exe_path_is_valid(&PathBuf::from("/nonexistent/mystery-server")));
        // 真实存在的文件判为有效（用当前测试二进制自身）
        let real = std::env::current_exe().unwrap();
        assert!(exe_path_is_valid(&real));
    }
}
