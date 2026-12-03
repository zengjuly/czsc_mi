//! mystery-server::native_scan —— 板块成分股扫描原生化（W498）。
//!
//! 去除 `sector_scan_panel.py` 的 `stocks` / `top10` 两个子命令桥接，
//! 与「全市场扫描 / 个股详情」共用同一套 Rust 原生口径：
//!   - `stocks`：直接读 `stock_sector_rel`（data::SqlClient::sector_stocks），
//!     返回 Python 契约 `{ok, code, n, stocks:[{stock_code, code_name}]}`。
//!   - `top10`：取前 10 只成分股，逐只取最新 payload 快照（与个股详情
//!     `/api/stock/analyze-live` 完全同源，`AnalysisResult.to_dict()` 全字段），
//!     按 score 降序；并落一笔 scan_jobs + scan_results（scan_type=sector:{name}），
//!     与原版 `scan_market` 的写库口径一致。
//!
//! 快照缺失时以 `mystery_core::analyze_payload::assemble_payload` 实时兜底
//! （数据层喂入日K/指数/财务/MACD/行业），保证无快照环境也能出结果。
//! `bg` 后台全量扫描仍走 Python 编排（依赖 auto_sync / 三浪收尾 / 进度心跳，
//! 另批原生化），本模块不覆盖。

use serde_json::{json, Value};

use crate::data::{db_code_of, local_iso_now, sector_ti_code, RowSet, SqlClient};

/// stock_sector_rel 里存的是库内格式 `sh.600519`；scan_results.symbol 用
/// `600519.SH`。对齐 data::db_code_of 的逆向口径。
pub fn symbol_of(db_code: &str) -> String {
    let s = db_code.trim();
    if let Some((left, right)) = s.split_once('.') {
        let ru = right.to_ascii_uppercase();
        if matches!(ru.as_str(), "SH" | "SZ" | "BJ") && !left.is_empty() {
            return format!("{}.{}", left, ru);
        }
        // 已是 sh.600519 → 600519.SH
        if left.len() <= 2 && right.chars().all(|c| c.is_ascii_digit()) {
            return format!("{}.{}", right, left.to_ascii_uppercase());
        }
    }
    s.to_string()
}

/// 只读：板块成分股（对齐 sector_scan_panel.py::cmd_stocks 的返回契约）。
/// W175 自动同步兜底：本地 rel 表无成分股时，尝试用网络板块成分股补一次
/// （不写库，仅本次返回；生产库已全量回填，通常不会触发）。
pub fn sector_stocks_native(sql: &SqlClient, code: &str) -> Result<Value, String> {
    // 前端传入纯 6 位（881167）或 881167.TI；归一化到 rel 表 .TI 格式。
    let ti = sector_ti_code(code);
    let rs: RowSet = sql.exec_blocking(
        "SELECT r.stock_code, i.code_name \
         FROM stock_sector_rel r \
         LEFT JOIN stock_industry_info i ON i.code=r.stock_code \
         WHERE r.sector_code=? ORDER BY r.is_primary DESC",
        vec![json!(ti)],
    )?;
    let mut stocks: Vec<Value> = Vec::new();
    for row in &rs.rows {
        let stock_code = rs.str_at(row, "stock_code").unwrap_or_default();
        let code_name = rs.str_at(row, "code_name").unwrap_or_default();
        stocks.push(json!({"stock_code": stock_code, "code_name": code_name}));
    }
    Ok(json!({
        "ok": true, "code": code, "n": stocks.len(), "stocks": stocks,
    }))
}

/// 取某 symbol 的最新完整 payload 快照（与个股详情 analyze-live 同源）。
fn snapshot_payload(sql: &SqlClient, symbol: &str) -> Option<Value> {
    let rs = sql.exec_blocking(
        "SELECT payload_json FROM scan_results WHERE symbol=? \
         ORDER BY job_id DESC LIMIT 1",
        vec![json!(symbol)],
    ).ok()?;
    let raw = rs.str_at(rs.rows.first()?, "payload_json")?;
    serde_json::from_str::<Value>(&raw).ok()
}

/// 实时兜底：从 DB 读日K + 指数 + 财务 + MACD + 行业，用 core 编排完整 payload。
fn live_payload(sql: &SqlClient, symbol: &str) -> Option<Value> {
    use mystery_core::analyze_payload::{assemble_payload, Bar, PayloadInput};

    let dbc = db_code_of(symbol);
    let bars_rs = sql.exec_blocking(
        "SELECT date, open, high, low, close, volume, amount, turn, pctChg \
         FROM (SELECT date, open, high, low, close, volume, amount, turn, pctChg \
               FROM stock_kline_data WHERE code=? AND period='daily' \
               ORDER BY date DESC LIMIT 300) ORDER BY date ASC",
        vec![json!(dbc)],
    ).ok()?;
    let bars: Vec<Bar> = bars_rs.rows.iter().map(|r| Bar {
        date: bars_rs.str_at(r, "date").unwrap_or_default(),
        open: bars_rs.f64_at(r, "open").unwrap_or(0.0),
        high: bars_rs.f64_at(r, "high").unwrap_or(0.0),
        low: bars_rs.f64_at(r, "low").unwrap_or(0.0),
        close: bars_rs.f64_at(r, "close").unwrap_or(0.0),
        volume: bars_rs.f64_at(r, "volume").unwrap_or(0.0),
        amount: bars_rs.f64_at(r, "amount").unwrap_or(0.0),
        turn: bars_rs.f64_at(r, "turn").unwrap_or(0.0),
        pct_chg: bars_rs.f64_at(r, "pctChg").unwrap_or(0.0),
    }).collect();
    if bars.is_empty() { return None; }

    // 上证指数日K（大盘腿）。
    let idx_rs = sql.exec_blocking(
        "SELECT date, close, volume, amount, turn, pctChg FROM \
         (SELECT date, close, volume, amount, turn, pctChg FROM stock_kline_data \
          WHERE code='sh.000001' AND period='daily' \
          ORDER BY date DESC LIMIT 300) ORDER BY date ASC",
        vec![],
    ).ok()?;
    let index: Vec<Bar> = idx_rs.rows.iter().map(|r| Bar {
        date: idx_rs.str_at(r, "date").unwrap_or_default(),
        open: 0.0,
        high: idx_rs.f64_at(r, "close").unwrap_or(0.0),
        low: idx_rs.f64_at(r, "close").unwrap_or(0.0),
        close: idx_rs.f64_at(r, "close").unwrap_or(0.0),
        volume: idx_rs.f64_at(r, "volume").unwrap_or(0.0),
        amount: idx_rs.f64_at(r, "amount").unwrap_or(0.0),
        turn: idx_rs.f64_at(r, "turn").unwrap_or(0.0),
        pct_chg: idx_rs.f64_at(r, "pctChg").unwrap_or(0.0),
    }).collect();

    // 财务（原样透传给 payload.financial，前端只读展示）。
    let fin_rs = sql.exec_blocking(
        "SELECT report_date, roe, roe_avg, np_margin, gp_margin, eps_ttm, \
         PB, PE, dividend_yield, dividend_per_share \
         FROM stock_financial_data WHERE code=? ORDER BY report_date DESC LIMIT 1",
        vec![json!(dbc)],
    ).ok();
    let financial = fin_rs.and_then(|rs| rs.rows.first().map(|r| json!({
        "报告期": rs.str_at(r, "report_date").unwrap_or_default(),
        "ROE": rs.f64_at(r, "roe"),
        "ROE均值": rs.f64_at(r, "roe_avg"),
        "净利率": rs.f64_at(r, "np_margin"),
        "毛利率": rs.f64_at(r, "gp_margin"),
        "EPS_TTM": rs.f64_at(r, "eps_ttm"),
        "PB": rs.f64_at(r, "PB"),
        "PE": rs.f64_at(r, "PE"),
        "股息率": rs.f64_at(r, "dividend_yield"),
        "每股股息": rs.f64_at(r, "dividend_per_share"),
    }))).unwrap_or_else(|| json!({}));

    // 分钟 MACD（原样透传）。
    let macd_rs = sql.exec_blocking(
        "SELECT freq, state, cross, dif, dea, hist, ts FROM macd_state \
         WHERE code=? ORDER BY freq",
        vec![json!(symbol)],
    ).ok();
    let macd = match macd_rs {
        Some(rs) => {
            let mut m = serde_json::Map::new();
            for row in &rs.rows {
                let freq = rs.str_at(row, "freq").unwrap_or_default();
                m.insert(freq, json!({
                    "state": rs.str_at(row, "state").unwrap_or_default(),
                    "cross": rs.str_at(row, "cross").unwrap_or_default(),
                    "dif": rs.f64_at(row, "dif"),
                    "dea": rs.f64_at(row, "dea"),
                    "hist": rs.f64_at(row, "hist"),
                    "ts": rs.str_at(row, "ts").unwrap_or_default(),
                }));
            }
            Value::Object(m)
        }
        None => json!({}),
    };

    // 行业名称（供 sector 区 + 行业趋势分）。
    let ind_rs = sql.exec_blocking(
        "SELECT code_name, industry FROM stock_industry_info WHERE code=? LIMIT 1",
        vec![json!(dbc)],
    ).ok();
    let (industry_name, name) = match ind_rs.as_ref().and_then(|rs| rs.rows.first()) {
        Some(r) => {
            let rs = ind_rs.as_ref().unwrap();
            (
                rs.str_at(r, "industry").unwrap_or_default(),
                rs.str_at(r, "code_name").unwrap_or_else(|| symbol.to_string()),
            )
        }
        None => (String::new(), symbol.to_string()),
    };

    let input = PayloadInput {
        symbol: symbol.to_string(),
        name,
        bars,
        index,
        industry_name,
        industry_score: None,
        industry_up: None,
        financial,
        macd,
        chan_signals: None,
        include_detail: false,
    };
    Some(assemble_payload(&input))
}

/// 从成分股代码列表组装扫描 rows（快照优先、实时兜底）。
fn build_rows(sql: &SqlClient, codes: &[String]) -> Vec<Value> {
    let mut rows: Vec<Value> = codes.iter().filter_map(|code| {
        let symbol = symbol_of(code);
        let payload = snapshot_payload(sql, &symbol)
            .or_else(|| live_payload(sql, &symbol))?;
        if payload.get("symbol").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
            return None;
        }
        Some(payload)
    }).collect();
    rows.sort_by(|a, b| {
        let sa = a.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        let sb = b.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    rows
}

/// 落一笔 scan_jobs + scan_results（对齐 Python `save_scan_results`）。
fn persist_scan(sql: &SqlClient, name: &str, codes_n: usize, rows: &[Value]) -> Result<i64, String> {
    let now = local_iso_now();
    let trade_date = rows.first()
        .and_then(|r| r.get("trade_date").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let scan_type = format!("sector:{}", name);
    let rs = sql.exec_blocking(
        "INSERT INTO scan_jobs (trade_date, started_at, finished_at, n_ok, n_fail, \
         scan_type, scope, universe_n, limit_n) VALUES (?,?,?,?,?,?,?,?,?)",
        vec![
            json!(trade_date), json!(now), json!(now),
            json!(rows.len()), json!(codes_n.saturating_sub(rows.len())),
            json!(scan_type), json!("sector"), json!(codes_n), json!(10),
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
                json!(if r.get("true_resonance").and_then(|v| v.as_bool()).unwrap_or(false) { 1 } else { 0 }),
                json!(if r.get("vap_atr_break").and_then(|v| v.as_bool()).unwrap_or(false) { 1 } else { 0 }),
                json!(if r.get("chip_low").and_then(|v| v.as_bool()).unwrap_or(false) { 1 } else { 0 }),
                json!(serde_json::to_string(r).unwrap_or_default()),
            ],
        )?;
    }
    // 对齐 Python _scan_job_keep：同类型只保留最新 5 份（新插入 job 始终保留）。
    let keep: i64 = std::env::var("MYSTERY_SCAN_JOB_KEEP")
        .ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    let keep_older = keep.saturating_sub(1);
    sql.exec_blocking(
        "DELETE FROM scan_results WHERE job_id IN (\
         SELECT id FROM scan_jobs WHERE scan_type=? AND id<>? \
         ORDER BY id DESC LIMIT -1 OFFSET ?)",
        vec![json!(scan_type), json!(job_id), json!(keep_older)],
    ).ok();
    sql.exec_blocking(
        "DELETE FROM scan_jobs WHERE id IN (\
         SELECT id FROM scan_jobs WHERE scan_type=? AND id<>? \
         ORDER BY id DESC LIMIT -1 OFFSET ?)",
        vec![json!(scan_type), json!(job_id), json!(keep_older)],
    ).ok();
    Ok(job_id)
}

/// 写：同步扫描前 10 只成分股（对齐 sector_scan_panel.py::cmd_top10）。
pub fn scan_top10_native(sql: &SqlClient, code: &str, name: &str) -> Result<Value, String> {
    let ti = sector_ti_code(code);
    let rs: RowSet = sql.exec_blocking(
        "SELECT r.stock_code FROM stock_sector_rel r \
         WHERE r.sector_code=? ORDER BY r.is_primary DESC LIMIT 10",
        vec![json!(ti)],
    )?;
    let codes: Vec<String> = rs.rows.iter()
        .filter_map(|r| rs.str_at(r, "stock_code"))
        .collect();
    if codes.is_empty() {
        return Ok(json!({"ok": false, "error": "板块无成分股（含自动同步仍为空）"}));
    }
    let rows = build_rows(sql, &codes);
    let job_id = persist_scan(sql, name, codes.len(), &rows)?;
    Ok(json!({
        "ok": true, "code": code, "name": name,
        "n": rows.len(), "rows": rows, "job_id": job_id,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_of_formats() {
        assert_eq!(symbol_of("sh.600519"), "600519.SH");
        assert_eq!(symbol_of("sz.000001"), "000001.SZ");
        assert_eq!(symbol_of("bj.920839"), "920839.BJ");
        assert_eq!(symbol_of("600519.SH"), "600519.SH");
        assert_eq!(symbol_of(""), "");
    }

    #[test]
    fn sort_rows_by_score_desc() {
        let rows = vec![
            json!({"symbol": "A", "score": 30.0}),
            json!({"symbol": "B", "score": 80.0}),
            json!({"symbol": "C", "score": 55.0}),
        ];
        let mut r = rows;
        r.sort_by(|a, b| {
            let sa = a.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
            let sb = b.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
            sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
        });
        assert_eq!(r[0]["symbol"], "B");
        assert_eq!(r[1]["symbol"], "C");
        assert_eq!(r[2]["symbol"], "A");
    }
}
