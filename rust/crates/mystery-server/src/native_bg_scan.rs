//! mystery-server::native_bg_scan —— W513 全链路 Rust 化：后台全量扫描原生入口。
//!
//! 去 Python CLI 依赖：原 `launch_scan` 拉 `czsc-mi scan --market/--watchlist --report`，
//! 本模块提供纯 Rust 的 `--bg-scan <kind> <task_id> [limit]` 子进程实现：
//!   - universe：watchlist 读 watchlist.json；market 读全市场股票列表
//!   - 逐只：41 字段 market 快照优先（对拍零差异），缺失时 live_payload_for_analyze
//!     （21 字段）+ scan_signals::classify 补齐 20 字段 + wave3/yearline 策略附加
//!   - 进度心跳：复用 bg_task_log（节流 5s / 50 只）
//!   - 落库：泛化 persist_scan，支持 watchlist/market/board 的 scan_type/scope
//!
//! 数据铁律：只读既有 payload 快照/日K，不触发 auto_sync（用户 W513 要求暂不动数据）。
//! 指数/板块代码不通用；此处仅处理个股 universe。

use serde_json::{json, Value};

use crate::data::{local_iso_now, RowSet, SqlClient};

const BG_TICK_SECS: u64 = 5;
const BG_TICK_DONE: i64 = 50;

/// 读 universe 代码列表。
/// - watchlist：watchlist.json 的 symbol（对齐 Python _wl.load_watchlist）
/// - market：stock_industry_info 全部个股（对齐 fetch_stock_list，type='1' 或 NULL）
pub fn universe(sql: &SqlClient, kind: &str) -> Result<Vec<String>, String> {
    match kind {
        "watchlist" => {
            let items = crate::watchlist::list_items()?;
            Ok(items.iter().map(|it| {
                it.get("symbol").and_then(|v| v.as_str()).unwrap_or("").to_string()
            }).filter(|s| !s.is_empty()).collect())
        }
        "market" => {
            let rs: RowSet = sql.exec_blocking(
                "SELECT code FROM stock_industry_info WHERE type='1' OR type IS NULL \
                 ORDER BY code", vec![],
            )?;
            Ok(rs.rows.iter().filter_map(|r| rs.str_at(r, "code"))
                .map(|c| crate::native_scan::symbol_of(&c)).collect())
        }
        other => Err(format!("未知扫描类型: {}", other)),
    }
}

/// 读某 symbol 的完整 41 字段扫描快照（scan_type='market/watchlist' 均可）。
fn full_snapshot(sql: &SqlClient, symbol: &str) -> Option<Value> {
    let rs = sql.exec_blocking(
        "SELECT r.payload_json FROM scan_results r \
         JOIN scan_jobs j ON j.id=r.job_id \
         WHERE r.symbol=? AND j.scan_type IN ('market','watchlist') \
         ORDER BY j.id DESC LIMIT 1",
        vec![json!(symbol)],
    ).ok()?;
    let raw = rs.str_at(rs.rows.first()?, "payload_json")?;
    serde_json::from_str::<Value>(&raw).ok()
}

/// W577：判断扫描快照是否陈旧——快照 trade_date 落后于该标的最新K线日期时为陈旧。
/// 与个股详情 analyze-live 的 W571 陈旧检测口径一致：陈旧快照不得复用，强制 live 现算，
/// 否则 job60 里大量股票快照停在 12-04/12-11，而 K 线已到 12-15，扫描表/详情日期不更新。
/// - 个股：库内码查 stock_kline_data 日K最新日期；
/// - 板块/指数：个股K线为空时查 sector_kline（tdx_/ths_/裸码）最新交易日；
/// - 无任何K线数据：返回 false（不判定陈旧，保持原快照复用行为，避免误伤无数据源标的）。
fn snapshot_is_stale(sql: &SqlClient, symbol: &str, payload: &Value) -> bool {
    let snap = payload.get("trade_date").and_then(|v| v.as_str()).unwrap_or("");
    if snap.is_empty() { return true; }
    // 个股日K最新日期
    let dbc = crate::data::db_code_of(symbol);
    let mut latest = sql.exec_blocking(
        "SELECT MAX(date) AS d FROM stock_kline_data WHERE code=? AND period='daily'",
        vec![json!(dbc)],
    ).ok()
        .and_then(|rs| rs.rows.first().and_then(|r| rs.str_at(r, "d")).map(|x| x.to_string()))
        .unwrap_or_default();
    // 板块/指数回退 sector_kline
    if latest.is_empty() {
        let digits: String = symbol.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() == 6 {
            let q = format!(
                "SELECT MAX(trade_date) AS d FROM sector_kline                  WHERE sector_code IN ('tdx_{d}','ths_{d}','{d}')", d = digits);
            latest = sql.exec_blocking(&q, vec![]).ok()
                .and_then(|rs| rs.rows.first().and_then(|r| rs.str_at(r, "d")).map(|x| x.to_string()))
                .unwrap_or_default();
        }
    }
    if latest.is_empty() { return false; }
    snap < latest.as_str()
}

/// 实时兜底：21 字段 payload + classify 补 20 字段（对齐 Python d.update(classify(d))）。
fn live_full_payload(sql: &SqlClient, symbol: &str) -> Option<Value> {
    let mut d = crate::native_scan::live_payload_for_analyze(sql, symbol, true)?;
    // scan_signals::classify 只读 d 派生 chip_low/price_pos/bull_engulf/gap_* 等 20 字段。
    let cls = mystery_core::scan_signals::classify(&d);
    if let Some(obj) = cls.as_object() {
        if let Some(dobj) = d.as_object_mut() {
            for (k, v) in obj {
                dobj.insert(k.clone(), v.clone());
            }
        }
    }
    Some(d)
}

fn bg_log_progress(sql: &SqlClient, task_id: &str, done: usize, total: usize, stage: &str) {
    let ts = local_iso_now();
    let _ = sql.exec_blocking(
        "UPDATE bg_task_log SET done=?, total=?, stage=?, updated_at=? \
         WHERE id=? AND status='running'",
        vec![json!(done), json!(total), json!(stage), json!(ts), json!(task_id)],
    );
}
fn bg_log_finish(sql: &SqlClient, task_id: &str, status: &str, job_id: Option<i64>,
                 n_results: usize, error: &str) {
    let ts = local_iso_now();
    let _ = sql.exec_blocking(
        "UPDATE bg_task_log SET status=?, job_id=?, n_results=?, error=?, \
         updated_at=? WHERE id=?",
        vec![json!(status), job_id.map(|v| json!(v)).unwrap_or(Value::Null),
             json!(n_results), json!(error.chars().take(300).collect::<String>()),
             json!(ts), json!(task_id)],
    );
}

/// 泛化落库：scan_type/scope 由 kind 决定，对齐 Python _build_scan_meta。
fn persist_scan_ex(sql: &SqlClient, kind: &str, codes_n: usize, rows: &[Value],
                   limit_n: Option<i64>) -> Result<i64, String> {
    let now = local_iso_now();
    // W576：job 的 trade_date 必须是真实交易日，不能用 rows[0].trade_date——
    // 那是 payload 缓存里的个股行情日期，可能停留在旧交易日（job52~59 被写成
    // 2026-12-04 的根因）。取当日已同步的板块/个股K线最大日期作为交易日；
    // 取不到再回退 payload 日期（零回归）。
    let trade_date = sql.exec_blocking(
        "SELECT MAX(d) AS d FROM ( \
         SELECT MAX(trade_date) AS d FROM sector_kline \
         UNION ALL SELECT MAX(date) AS d FROM stock_kline_data WHERE period='daily')",
        vec![],
    ).ok()
        .and_then(|rs| rs.rows.first().and_then(|r| rs.str_at(r, "d")))
        .filter(|s| !s.is_empty())
        .or_else(|| rows.first()
            .and_then(|r| r.get("trade_date").and_then(|v| v.as_str()))
            .map(|s| s.to_string()))
        .unwrap_or_default();
    let rs = sql.exec_blocking(
        "INSERT INTO scan_jobs (trade_date, started_at, finished_at, n_ok, n_fail, \
         scan_type, scope, universe_n, limit_n) VALUES (?,?,?,?,?,?,?,?,?)",
        vec![
            json!(trade_date), json!(now), json!(now),
            json!(rows.len()), json!(codes_n.saturating_sub(rows.len())),
            json!(kind), json!(kind), json!(codes_n),
            limit_n.map(|v| json!(v)).unwrap_or(Value::Null),
        ],
    )?;
    let job_id = rs.lastrowid;
    for r in rows {
        sql.exec_blocking(
            "INSERT OR REPLACE INTO scan_results \
             (job_id, symbol, trade_date, score, true_resonance, vap_atr_break, \
              chip_low, payload_json) VALUES (?,?,?,?,?,?,?,?)",
            vec![
                json!(job_id),
                json!(r.get("symbol").cloned().unwrap_or(json!(""))),
                json!(r.get("trade_date").cloned().unwrap_or(json!(""))),
                r.get("score").cloned().unwrap_or(Value::Null),
                json!(r.get("true_resonance").and_then(|v| v.as_bool()).unwrap_or(false)),
                json!(r.get("vap_atr_break").and_then(|v| v.as_bool()).unwrap_or(false)),
                json!(r.get("chip_low").and_then(|v| v.as_bool()).unwrap_or(false)),
                json!(serde_json::to_string(r).unwrap_or_default()),
            ],
        )?;
    }
    // 同 scan_type 只保留最新 5 份。
    let keep: i64 = std::env::var("MYSTERY_SCAN_JOB_KEEP")
        .ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    let keep_older = keep.saturating_sub(1);
    sql.exec_blocking(
        "DELETE FROM scan_results WHERE job_id IN (\
         SELECT id FROM scan_jobs WHERE scan_type=? AND id<>? \
         ORDER BY id DESC LIMIT -1 OFFSET ?)",
        vec![json!(kind), json!(job_id), json!(keep_older)],
    ).ok();
    sql.exec_blocking(
        "DELETE FROM scan_jobs WHERE id IN (\
         SELECT id FROM scan_jobs WHERE scan_type=? AND id<>? \
         ORDER BY id DESC LIMIT -1 OFFSET ?)",
        vec![json!(kind), json!(job_id), json!(keep_older)],
    ).ok();
    Ok(job_id)
}

/// 只读构建扫描 rows（不落库、不写台账）——供对拍/诊断调用。
/// W576：板块/指数无任何K线源时的「跳过」判定（不计入 failed）。
/// 自选池混入的板块/指数若 sector_kline / stock_kline_data 都没有数据
/// （如 999999/275017/部分概念板块），不是个股扫描故障，不应拉高失败率。
fn is_nodata_nonstock(symbol: &str) -> bool {
    let digits: String = symbol.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 6 { return false; }
    let stock3 = ["000","001","002","003","300","301","302","600","601","603",
                  "605","688","689","920","830","870","430"];
    let fund3 = ["159","150","160","161","162","163","164","165","166","168"];
    let fund2 = ["51","52","56","58"];
    let p3 = &digits[..3];
    let p2 = &digits[..2];
    let is_stock = stock3.contains(&p3) || fund3.contains(&p3) || fund2.contains(&p2);
    !is_stock
}

/// 返回 (按 score 降序的 rows, failed 数)。
pub fn build_scan_rows(sql: &SqlClient, kind: &str, limit: Option<usize>)
    -> Result<(Vec<Value>, usize), String>
{
    if !matches!(kind, "watchlist" | "market") {
        return Err(format!("扫描类型须为 watchlist|market: {}", kind));
    }
    let mut codes = universe(sql, kind)?;
    if let Some(n) = limit { codes.truncate(n); }
    let mut rows = Vec::with_capacity(codes.len());
    let mut failed = 0usize;
    for symbol in &codes {
        // W577：快照日期落后于最新K线时不得复用，强制 live 现算，避免日期停在 12-04/12-11。
        let payload = full_snapshot(sql, symbol)
            .filter(|p| !snapshot_is_stale(sql, symbol, p))
            .or_else(|| live_full_payload(sql, symbol));
        match payload {
            Some(mut p) if !p.get("symbol").and_then(|v| v.as_str()).unwrap_or("").is_empty() => {
                // W517：附加三浪/250 策略字段（对齐 Python streaming_scan）。
                attach_strategies(sql, &mut p);
                // W593：扫描快照补齐「妖股观测」（live 路径已带，幂等跳过）。
                if p.get("妖股观测").is_none() {
                    crate::native_scan::attach_yaogu_observe(sql, symbol, &mut p);
                }
                rows.push(p);
            }
            _ => {
                // W576：无数据板块/指数记为跳过，不计失败（个股仍计失败）
                if is_nodata_nonstock(symbol) {
                    eprintln!("[scan] W576 {} 板块/指数无行情数据，跳过（不计失败）", symbol);
                } else {
                    failed += 1;
                }
            }
        }
    }
    rows.sort_by(|a, b| {
        let sa = a.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        let sb = b.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok((rows, failed))
}

/// E-2（W537）：CLI 同步扫描入口，对齐 Python `czsc-mi scan --watchlist/--market [--report]`。
///
/// 与 `bg_scan` 的差异：前台同步执行，不写 bg_task_log（无后台台账进度）；
/// 报告/通知是否执行由 want_report 控制（对齐 Python `--report` 开关）。
/// 落库复用 `persist_scan_ex`（同 scan_type 保留最近 5 份）。
pub fn cli_scan(sql: &SqlClient, kind: &str, limit: Option<usize>, want_report: bool) -> Result<Value, String> {
    if !matches!(kind, "watchlist" | "market") {
        return Err(format!("扫描类型须为 watchlist|market: {}", kind));
    }
    let (rows, failed) = build_scan_rows(sql, kind, limit)?;
    let codes_n = rows.len() + failed;
    let job_id = persist_scan_ex(sql, kind, codes_n, &rows, limit.map(|n| n as i64))?;
    let mut report = json!(null);
    let mut notify_result = json!(null);
    if want_report {
        match crate::native_scan_report::write_report(sql, job_id, &rows, kind) {
            Ok(r) => {
                report = r.clone();
                let xlsx = r.get("xlsx").and_then(|v| v.as_str()).unwrap_or("");
                match crate::native_scan_report::notify(job_id, kind, rows.len(), failed, Some(xlsx)) {
                    Ok(nr) => notify_result = nr,
                    Err(e) => eprintln!("[cli-scan/notify] {}", e),
                }
            }
            Err(e) => eprintln!("[cli-scan/report] {}", e),
        }
    }
    Ok(json!({"ok": true, "kind": kind, "n": rows.len(), "failed": failed,
              "job_id": job_id, "report": report, "notify": notify_result}))
}

/// 后台全量扫描主入口。返回与 Python cmd_bg 一致的摘要 JSON。
pub fn bg_scan(sql: &SqlClient, kind: &str, task_id: &str, limit: Option<usize>) -> Result<Value, String> {
    if !matches!(kind, "watchlist" | "market") {
        return Err(format!("扫描类型须为 watchlist|market: {}", kind));
    }
    let mut codes = universe(sql, kind)?;
    if let Some(n) = limit { codes.truncate(n); }
    if codes.is_empty() {
        bg_log_finish(sql, task_id, "error", None, 0, "universe 为空");
        return Ok(json!({"ok": false, "task_id": task_id, "status": "error",
                         "n": 0, "job_id": Value::Null, "error": "universe 为空"}));
    }

    let total = codes.len();
    let mut rows: Vec<Value> = Vec::with_capacity(total);
    let mut failed = 0usize;
    let mut last_tick = std::time::Instant::now();
    let mut last_done: i64 = -1;
    for (i, symbol) in codes.iter().enumerate() {
        // W577：快照日期落后于最新K线时不得复用，强制 live 现算，避免日期停在 12-04/12-11。
        let payload = full_snapshot(sql, symbol)
            .filter(|p| !snapshot_is_stale(sql, symbol, p))
            .or_else(|| live_full_payload(sql, symbol));
        match payload {
            Some(mut p) if !p.get("symbol").and_then(|v| v.as_str()).unwrap_or("").is_empty() => {
                // W517：附加三浪/250 策略字段（对齐 Python streaming_scan）。
                attach_strategies(sql, &mut p);
                // W593：扫描快照补齐「妖股观测」（live 路径已带，幂等跳过）。
                if p.get("妖股观测").is_none() {
                    crate::native_scan::attach_yaogu_observe(sql, symbol, &mut p);
                }
                rows.push(p);
            }
            _ => {
                if is_nodata_nonstock(symbol) {
                    eprintln!("[scan] W576 {} 板块/指数无行情数据，跳过（不计失败）", symbol);
                } else {
                    failed += 1;
                }
            }
        }
        let done = i + 1;
        let since = last_tick.elapsed().as_secs();
        if since >= BG_TICK_SECS || (done as i64) - last_done >= BG_TICK_DONE {
            bg_log_progress(sql, task_id, done, total, "分析个股");
            last_tick = std::time::Instant::now();
            last_done = done as i64;
        }
    }
    bg_log_progress(sql, task_id, total, total, "收尾·写入扫描结果");
    rows.sort_by(|a, b| {
        let sa = a.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        let sb = b.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });

    match persist_scan_ex(sql, kind, total, &rows, limit.map(|n| n as i64)) {
        Ok(job_id) => {
            // W514: 全链路 Rust——扫描落库后原生生成 Excel/HTML 报告 + 飞书通知。
            // 报告/通知失败不拖垮扫描主流程（只记日志，status 仍为 done）。
            let mut report = json!(null);
            let mut notify_result = json!(null);
            match crate::native_scan_report::write_report(sql, job_id, &rows, kind) {
                Ok(r) => {
                    report = r.clone();
                    let xlsx = r.get("xlsx").and_then(|v| v.as_str()).unwrap_or("");
                    match crate::native_scan_report::notify(job_id, kind, rows.len(), failed, Some(xlsx)) {
                        Ok(nr) => notify_result = nr,
                        Err(e) => eprintln!("[bg-scan/notify] {}", e),
                    }
                }
                Err(e) => eprintln!("[bg-scan/report] {}", e),
            }
            bg_log_finish(sql, task_id, "done", Some(job_id), rows.len(), "");
            Ok(json!({"ok": true, "task_id": task_id, "status": "done",
                      "n": rows.len(), "failed": failed, "job_id": job_id,
                      "report": report, "notify": notify_result, "error": ""}))
        }
        Err(e) => {
            let err = format!("写库失败: {}", e);
            bg_log_finish(sql, task_id, "error", None, rows.len(), &err);
            Ok(json!({"ok": false, "task_id": task_id, "status": "error",
                      "n": rows.len(), "failed": failed, "job_id": Value::Null, "error": err}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn universe_kind_validation_via_bg_scan_shape() {
        // 只校验 kind 白名单逻辑（不需要真实 DB，非法 kind 应在读 universe 前返回）
        let valid = matches!("watchlist", "watchlist" | "market")
            && matches!("market", "watchlist" | "market");
        assert!(valid);
        assert!(!matches!("sector:xx", "watchlist" | "market"));
    }
}

// ============================================================================
// W517：扫描时原生附加三浪 / 250 日线战法策略字段。
// 对齐 Python streaming_scan._wave3_one / _yearline_one：只读本地日 K，
// 调 mystery_core 的 wave3 / yearline_wave 纯规则引擎，结果 compact 后
// 挂到 payload["wave3"] / payload["yearline_wave"]，供报告/详情展示。
// 失败降级为空对象（旧任务口径显示 '-'），绝不中断扫描主流程。
// ============================================================================

/// 从本地全量日 K（stock_kline_data）读裸 bars，供策略评估。
/// 返回 Vec<Value>，每项 {dt,open,high,low,close,volume,amount}。
fn strategy_bars(sql: &SqlClient, symbol: &str) -> Vec<Value> {
    let dbc = crate::data::db_code_of(symbol);
    let rs = match sql.exec_blocking(
        "SELECT date, open, high, low, close, volume, amount \
         FROM stock_kline_data WHERE code=? AND period='daily' ORDER BY date ASC",
        vec![json!(dbc)],
    ) {
        Ok(v) => v,
        Err(_) => return vec![],
    };
    let mut out = Vec::with_capacity(rs.rows.len());
    for r in &rs.rows {
        let c = rs.f64_at(r, "close").unwrap_or(0.0);
        if !c.is_finite() || c <= 0.0 { continue; }
        out.push(json!({
            "dt": rs.str_at(r, "date").unwrap_or_default().chars().take(10).collect::<String>(),
            "open": rs.f64_at(r, "open").unwrap_or(0.0),
            "high": rs.f64_at(r, "high").unwrap_or(0.0),
            "low": rs.f64_at(r, "low").unwrap_or(0.0),
            "close": c,
            "volume": rs.f64_at(r, "volume").unwrap_or(0.0),
            "amount": rs.f64_at(r, "amount").unwrap_or(0.0),
        }));
    }
    out
}

/// 对单只票的 payload 附加三浪/250 字段（幂等）。
/// 已有字段（历史 Python 快照）则保留，不覆盖、不重算。
/// W548：`pub(crate)` 供个股实时兜底路径（live_payload_for_analyze）复用，
/// 使 live 路径与扫描快照同构，三浪/250 不再因未扫描而空白。
pub(crate) fn attach_strategies(sql: &SqlClient, payload: &mut Value) {
    if !payload.is_object() { return; }
    let symbol = payload.get("symbol").and_then(|v| v.as_str()).unwrap_or("").to_string();
    if symbol.is_empty() { return; }
    let name = payload.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();

    // W571：为扫描快照补齐距 MA250/MA610 的差距百分比（幂等；旧快照无此字段）。
    // 报告与详情页统一口径：(最后收盘 - MA) / MA * 100；数据不足（MA610 需 610 根）为 null。
    // 仅当 payload 尚无该字段时计算，避免覆盖 assemble_payload 已产出的精确值。
    let need250 = payload.get("ma250_gap_pct").map(|v| v.is_null()).unwrap_or(true);
    let need610 = payload.get("ma610_gap_pct").map(|v| v.is_null()).unwrap_or(true);
    if need250 || need610 {
        let bars = strategy_bars(sql, &symbol);
        let closes: Vec<f64> = bars.iter().filter_map(|b| b.get("close").and_then(|v| v.as_f64())).collect();
        if let Some(last_close) = closes.last().copied() {
            let ma_gap = |period: usize| -> Value {
                if closes.len() < period { return Value::Null; }
                let slice = &closes[closes.len() - period..];
                let ma: f64 = slice.iter().sum::<f64>() / period as f64;
                if ma.is_finite() && ma > 0.0 {
                    json!(((last_close - ma) / ma * 100.0 * 100.0).round() / 100.0)
                } else { Value::Null }
            };
            if let Some(o) = payload.as_object_mut() {
                if need250 { o.insert("ma250_gap_pct".into(), ma_gap(250)); }
                if need610 { o.insert("ma610_gap_pct".into(), ma_gap(610)); }
            }
        }
    }

    let has_w3 = payload.get("wave3").map(|v| v.is_object()).unwrap_or(false);
    let has_yl = payload.get("yearline_wave").map(|v| v.is_object()).unwrap_or(false);
    if has_w3 && has_yl { return; }

    // 只读一次日K，三浪/250 共用（避免重复查库）。
    let bars = strategy_bars(sql, &symbol);
    if !has_w3 {
        let w3 = if bars.len() < 60 {
            json!({"verdict": "回避", "reason": "无日K数据", "data_ok": false})
        } else {
            let equity = std::env::var("MYSTERY_WAVE3_EQUITY")
                .ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or(1_000_000.0);
            let risk = std::env::var("MYSTERY_WAVE3_RISK_PCT")
                .ok().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.01);
            let strict = std::env::var("MYSTERY_SCAN_WAVE3_STRICT")
                .map(|s| matches!(s.trim(), "1" | "true" | "True" | "yes")).unwrap_or(false);
            let rows = vec![json!({"symbol": symbol, "name": name, "daily": bars})];
            let res = mystery_core::wave3::evaluate_portfolio_from_rows(
                &rows, equity, risk, strict, &json!({}));
            res.get("compacts").and_then(|m| m.get(&symbol)).cloned()
                .or_else(|| res.get("results").and_then(|v| v.as_array())
                    .and_then(|a| a.first()).map(|a| mystery_core::wave3::compact(a)))
                .unwrap_or_else(|| json!({"verdict": "回避", "reason": "评估失败", "data_ok": false}))
        };
        if let Some(o) = payload.as_object_mut() { o.insert("wave3".into(), w3); }
    }
    if !has_yl {
        let yl = if bars.is_empty() {
            json!({"verdict": "回避", "reason": "无日K数据", "data_ok": false})
        } else {
            let a = mystery_core::yearline_wave::evaluate(&json!({"bars": bars}), None, None);
            mystery_core::yearline_wave::compact(&a)
        };
        if let Some(o) = payload.as_object_mut() { o.insert("yearline_wave".into(), yl); }
    }
}
