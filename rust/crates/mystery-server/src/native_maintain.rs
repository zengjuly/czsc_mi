//! W526：czsc_mi 本模块 Rust 化 · 批次 A —— 纯本地维护三件套。
//!
//! 对齐 Python 实现（对拍零差异目标）：
//! - audit       ← mystery/store/audit.py::audit_kline（只读 SQL）
//! - cleanup     ← mystery/services/retention.py::run_cleanup（dry/apply + VACUUM）
//! - sync-turnover ← mystery/services/sync_turnover.py（股本快照 → 换手派生 + ffill）
//!
//! 直连 SQLite（rusqlite），DB 路径来自 MYSTERY_DB_PATH（对拍时指向副本隔离）。

use chrono::{NaiveDate, Utc};
use rusqlite::{params, params_from_iter, types::Value as SqlValue, Connection};
use serde_json::{json, Map, Value};

fn db_path() -> String {
    std::env::var("MYSTERY_DB_PATH")
        .unwrap_or_else(|_| "/home/ubuntu/stock/data/db/mystery_cache.db".to_string())
}

fn now_iso() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn cutoff(days: i64) -> String {
    (Utc::now() - chrono::Duration::days(days))
        .format("%Y-%m-%d").to_string()
}

/// SQLite 值 → JSON（对齐 Python sqlite3 动态类型 + json.dumps）。
fn sv(v: &SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => json!(i),
        SqlValue::Real(f) => json!(f),
        SqlValue::Text(s) => json!(s),
        SqlValue::Blob(b) => json!(String::from_utf8_lossy(b).into_owned()),
    }
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1",
        params![name], |_| Ok(true),
    ).unwrap_or(false)
}

/// 通用查询：把 SELECT 结果按列取成 Vec<Vec<Value>>（owned，规避生命周期）。
fn q2v(
    conn: &Connection, sql: &str, p: Vec<SqlValue>, ncols: usize, limit: usize,
) -> Result<Vec<Vec<Value>>, String> {
    let mut st = conn.prepare(sql).map_err(|e| e.to_string())?;
    let mapped = st.query_map(params_from_iter(p), |r| {
        let mut row = Vec::with_capacity(ncols);
        for i in 0..ncols {
            row.push(sv(&r.get::<_, SqlValue>(i)?));
        }
        Ok(row)
    }).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for (i, item) in mapped.enumerate() {
        if limit > 0 && i >= limit { break; }
        out.push(item.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

// ==========================================================================
// audit —— 只读数据质量审计
// ==========================================================================
pub fn audit(args: &[&str]) -> Result<Value, String> {
    let period = args.iter().position(|s| *s == "--period")
        .and_then(|i| args.get(i + 1)).copied().unwrap_or("daily");
    let sample_limit: usize = args.iter().position(|s| *s == "--sample-limit")
        .and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok())
        .unwrap_or(50);
    let path = db_path();
    let conn = Connection::open_with_flags(
        &path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ).map_err(|e| format!("open db: {}", e))?;

    let mut checks = Map::new();
    let mut samples = Map::new();

    // 1. 重复主键
    {
        let all = q2v(&conn,
            "SELECT code, substr(date,1,10) d, period, COUNT(*) c \
             FROM stock_kline_data WHERE period=?1 \
             GROUP BY code, d, period HAVING c>1",
            vec![SqlValue::Text(period.to_string())], 4, 0)?;
        checks.insert("duplicate_pk".into(), json!(all.len()));
        samples.insert("duplicate_pk".into(), json!(slice_n(&all, sample_limit)));
    }
    // 2. 空/非正收盘价
    {
        let all = q2v(&conn,
            "SELECT code, substr(date,1,10) d, close FROM stock_kline_data \
             WHERE period=?1 AND (close IS NULL OR close<=0)",
            vec![SqlValue::Text(period.to_string())], 3, 0)?;
        checks.insert("null_or_nonpos_close".into(), json!(all.len()));
        samples.insert("null_or_nonpos_close".into(), json!(slice_n(&all, sample_limit)));
    }
    // 3. OHLC 逻辑错误
    {
        let all = q2v(&conn,
            "SELECT code, substr(date,1,10) d, open, high, low, close \
             FROM stock_kline_data WHERE period=?1 AND (\
             high < low OR high < open OR high < close OR low > open \
             OR low > close OR open<=0 OR low<=0 OR high<=0)",
            vec![SqlValue::Text(period.to_string())], 6, 0)?;
        checks.insert("invalid_ohlc".into(), json!(all.len()));
        samples.insert("invalid_ohlc".into(), json!(slice_n(&all, sample_limit)));
    }
    // 4. 量>0 但额缺失
    {
        let all = q2v(&conn,
            "SELECT code, substr(date,1,10) d, volume, amount \
             FROM stock_kline_data WHERE period=?1 AND volume>0 \
             AND (amount IS NULL OR amount<=0)",
            vec![SqlValue::Text(period.to_string())], 4, 0)?;
        checks.insert("volume_no_amount".into(), json!(all.len()));
        samples.insert("volume_no_amount".into(), json!(slice_n(&all, sample_limit)));
    }
    // 5. 总行数
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM stock_kline_data WHERE period=?1",
        params![period], |r| r.get(0),
    ).map_err(|e| e.to_string())?;

    // 6. 交易日跳空（同票相邻日期差 >7 天）
    {
        let raw = q2v(&conn,
            "SELECT code, substr(date,1,10) d FROM stock_kline_data \
             WHERE period=?1 ORDER BY code, d",
            vec![SqlValue::Text(period.to_string())], 2, 0)?;
        let mut gaps: Vec<Vec<Value>> = Vec::new();
        let mut prev: Option<(String, String)> = None;
        for row in raw {
            let code = row[0].as_str().unwrap_or("").to_string();
            let d = row[1].as_str().unwrap_or("").to_string();
            if let Some((pc, pd)) = &prev {
                if pc == &code {
                    let delta = date_diff_days(&d, pd);
                    if delta > 7 {
                        gaps.push(vec![json!(code), json!(pd), json!(d), json!(delta)]);
                    }
                }
            }
            prev = Some((code, d));
        }
        checks.insert("date_gaps_gt_7d".into(), json!(gaps.len()));
        samples.insert("date_gaps_gt_7d".into(), json!(slice_n(&gaps, sample_limit)));
    }

    // 7. 换手缺失（W81，只查最新交易日）
    let latest: Option<String> = conn.query_row(
        "SELECT MAX(substr(date,1,10)) FROM stock_kline_data WHERE period=?1",
        params![period], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    let latest_s = latest.clone().unwrap_or_default();
    checks.insert("latest_trade_date".into(), json!(latest_s));
    if let Some(lat) = &latest {
        let (n_day, n_zero): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), SUM(CASE WHEN (turn IS NULL OR turn<=0) \
             AND volume>0 THEN 1 ELSE 0 END) FROM stock_kline_data \
             WHERE period=?1 AND substr(date,1,10)=?2",
            params![period, lat], |r| {
                let a: i64 = r.get(0)?;
                let b: Option<i64> = r.get(1)?;
                Ok((a, b.unwrap_or(0)))
            },
        ).map_err(|e| e.to_string())?;
        let ratio = if n_day > 0 { n_zero as f64 / n_day as f64 } else { 0.0 };
        checks.insert("turnover_zero_recent".into(), json!(n_zero));
        checks.insert("turnover_zero_ratio".into(), json!(round4(ratio)));
        checks.insert("turnover_missing_likely".into(), json!(n_day > 0 && ratio > 0.5));
        let zr = q2v(&conn,
            "SELECT code, turn FROM stock_kline_data \
             WHERE period=?1 AND substr(date,1,10)=?2 \
             AND (turn IS NULL OR turn<=0) AND volume>0 ORDER BY code LIMIT ?3",
            vec![SqlValue::Text(period.to_string()), SqlValue::Text(lat.clone()),
                 SqlValue::Integer(sample_limit as i64)], 2, 0)?;
        samples.insert("turnover_zero_recent".into(), json!(zr));
    }

    Ok(json!({
        "db_path": path,
        "period": period,
        "row_count": total,
        "checks": Value::Object(checks),
        "samples": Value::Object(samples),
    }))
}

fn slice_n(v: &[Vec<Value>], n: usize) -> Vec<Vec<Value>> {
    v.iter().take(n).cloned().collect()
}

fn date_diff_days(a: &str, b: &str) -> i64 {
    let da = NaiveDate::parse_from_str(&a[..a.len().min(10)], "%Y-%m-%d");
    let db = NaiveDate::parse_from_str(&b[..b.len().min(10)], "%Y-%m-%d");
    match (da, db) {
        (Ok(x), Ok(y)) => (x - y).num_days(),
        _ => 0,
    }
}

fn round4(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

// ==========================================================================
// cleanup —— 历史数据清理（dry-run / apply）
// ==========================================================================
pub fn cleanup(args: &[&str]) -> Result<Value, String> {
    let apply = args.iter().any(|s| *s == "--apply");
    let scan_days = env_i64("MYSTERY_CLEAN_SCAN_DAYS", 30);
    let replay_days = env_i64("MYSTERY_CLEAN_REPLAY_DAYS", 180);
    let cache_days = env_i64("MYSTERY_CLEAN_CACHE_DAYS", 30);
    let kline_cap = env_i64("MYSTERY_CLEAN_KLINE_CAP", 2000);
    let vacuum_ratio = env_f64("MYSTERY_CLEAN_VACUUM_RATIO", 0.15);
    let path = db_path();
    let started = now_db_sec();

    let mut conn = Connection::open(&path).map_err(|e| format!("open db: {}", e))?;
    conn.busy_timeout(std::time::Duration::from_secs(60)).ok();

    let mut result = Map::new();
    result.insert("applied".into(), json!(apply));
    result.insert("db".into(), json!(path));
    result.insert("started_at".into(), json!(started));

    let tx = if apply {
        conn.transaction().map_err(|e| e.to_string())?
    } else {
        // dry-run 也用事务包裹（只读），统一从 tx 取连接
        conn.transaction().map_err(|e| e.to_string())?
    };

    // 1. scan history
    let cut_scan = cutoff(scan_days);
    let cut_replay = cutoff(replay_days);
    let jobs: Vec<(i64, Option<String>, Option<String>)> = {
        let mut st = tx.prepare(
            "SELECT id, scan_type, substr(CAST(started_at AS TEXT),1,10) d FROM scan_jobs",
        ).map_err(|e| e.to_string())?;
        let collected: Vec<(i64, Option<String>, Option<String>)> =
            st.query_map([], |r| Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))).map_err(|e| e.to_string())?
                .filter_map(|x| x.ok()).collect();
        collected
    };
    let mut del_ids: Vec<i64> = jobs.into_iter().filter_map(|(id, stype, d)| {
        let d = d?;
        if d.is_empty() { return None; }
        let limit = if stype.as_deref().unwrap_or("").starts_with("replay") {
            &cut_replay
        } else { &cut_scan };
        if &d < limit { Some(id) } else { None }
    }).collect();
    del_ids.sort();
    let n_jobs = del_ids.len();

    let count_results = |ids: &[i64], tx: &Connection| -> i64 {
        let mut total = 0i64;
        for chunk in ids.chunks(400) {
            let ph = vec!["?"; chunk.len()].join(",");
            let sql = format!("SELECT COUNT(*) FROM scan_results WHERE job_id IN ({})", ph);
            let mut st = match tx.prepare(&sql) { Ok(s) => s, Err(_) => continue };
            let p = params_from_iter(chunk.iter().copied().map(|x| SqlValue::Integer(x)));
            total += st.query_row(p, |r| r.get::<_, i64>(0)).unwrap_or(0);
        }
        total
    };
    let n_results = count_results(&del_ids, &tx);
    if apply && !del_ids.is_empty() {
        for chunk in del_ids.chunks(400) {
            let ph = vec!["?"; chunk.len()].join(",");
            for tbl in ["scan_results", "scan_jobs"] {
                let sql = format!("DELETE FROM {} WHERE job_id IN ({})", tbl, ph);
                // scan_jobs 用 id 列
                let sql = if tbl == "scan_jobs" {
                    format!("DELETE FROM scan_jobs WHERE id IN ({})", ph)
                } else { sql };
                let mut st = tx.prepare(&sql).map_err(|e| e.to_string())?;
                let p = params_from_iter(chunk.iter().copied().map(|x| SqlValue::Integer(x)));
                st.execute(p).map_err(|e| e.to_string())?;
            }
        }
    }
    let orphan: i64 = tx.query_row(
        "SELECT COUNT(*) FROM scan_results WHERE job_id NOT IN (SELECT id FROM scan_jobs)",
        [], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    if apply && orphan > 0 {
        tx.execute("DELETE FROM scan_results WHERE job_id NOT IN (SELECT id FROM scan_jobs)", [])
            .map_err(|e| e.to_string())?;
    }
    result.insert("scan".into(), json!({
        "scan_jobs_expired": n_jobs,
        "scan_results_expired": n_results,
        "scan_results_orphan": orphan,
        "cutoff_scan": cut_scan,
        "cutoff_replay": cut_replay,
    }));

    // 2. analysis_cache / chan_cache
    let cut = cutoff(cache_days);
    let mut cache = Map::new();
    for table in ["analysis_cache", "chan_cache"] {
        if !table_exists(&tx, table) { cache.insert(table.into(), json!(0)); continue; }
        let sql = format!("SELECT COUNT(*) FROM {} WHERE substr(CAST(trade_date AS TEXT),1,10) < ?1", table);
        let n: i64 = tx.query_row(&sql, params![cut], |r| r.get(0)).map_err(|e| e.to_string())?;
        cache.insert(table.into(), json!(n));
        if apply && n > 0 {
            let sql = format!("DELETE FROM {} WHERE substr(CAST(trade_date AS TEXT),1,10) < ?1", table);
            tx.execute(&sql, params![cut]).map_err(|e| e.to_string())?;
        }
    }
    cache.insert("cutoff_cache".into(), json!(cut));
    result.insert("cache".into(), Value::Object(cache));

    // 3. 冗余日K：每票 daily 超 cap 删最旧
    let kline = if kline_cap <= 0 {
        json!({"kline_cap": 0, "kline_over_codes": 0, "kline_rows": 0})
    } else {
        let over: Vec<(String, i64)> = {
            let mut st = tx.prepare(
                "SELECT code, COUNT(*)-?1 n FROM stock_kline_data WHERE period='daily' \
                 GROUP BY code HAVING COUNT(*) > ?1",
            ).map_err(|e| e.to_string())?;
            let collected: Vec<(String, i64)> =
                st.query_map(params![kline_cap], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
                    .map_err(|e| e.to_string())?
                    .filter_map(|x| x.ok()).collect();
            collected
        };
        let total: i64 = over.iter().map(|(_, n)| *n).sum();
        let mut deleted = 0i64;
        if apply {
            for (code, _) in &over {
                let cur = tx.execute(
                    "DELETE FROM stock_kline_data WHERE code=?1 AND period='daily' \
                     AND date <= (SELECT date FROM stock_kline_data WHERE code=?1 \
                     AND period='daily' ORDER BY date DESC LIMIT 1 OFFSET ?2)",
                    params![code, kline_cap],
                ).map_err(|e| e.to_string())?;
                deleted += cur as i64;
            }
        }
        json!({
            "kline_cap": kline_cap,
            "kline_over_codes": over.len(),
            "kline_rows": if apply { deleted } else { total },
        })
    };
    result.insert("kline".into(), kline);

    tx.commit().map_err(|e| e.to_string())?;

    // 4. VACUUM（apply 且阈值满足）
    let vacuum = maybe_vacuum(&mut conn, apply, vacuum_ratio);
    result.insert("vacuum".into(), vacuum);
    result.insert("ok".into(), json!(true));
    result.insert("finished_at".into(), json!(now_db_sec()));
    Ok(Value::Object(result))
}

fn maybe_vacuum(conn: &mut Connection, apply: bool, threshold: f64) -> Value {
    if !apply { return json!({"vacuum": false, "reason": "dry-run"}); }
    if threshold >= 1.0 { return json!({"vacuum": false, "reason": "disabled"}); }
    let pc: i64 = conn.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap_or(0);
    let fc: i64 = conn.query_row("PRAGMA freelist_count", [], |r| r.get(0)).unwrap_or(0);
    let ratio = if pc > 0 { fc as f64 / pc as f64 } else { 0.0 };
    if threshold > 0.0 && ratio < threshold {
        return json!({"vacuum": false, "reason": "below_threshold", "freelist_ratio": round4(ratio)});
    }
    match conn.execute_batch("VACUUM") {
        Ok(_) => json!({"vacuum": true, "reason": "threshold_met", "freelist_ratio": round4(ratio)}),
        Err(e) => json!({"vacuum": false, "reason": "error", "error": e.to_string()}),
    }
}

fn now_db_sec() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

// ==========================================================================
// sync-turnover —— 换手派生（策略 A 当日 + 策略 B 回填 + 近端 ffill）
// ==========================================================================
pub fn sync_turnover(args: &[&str]) -> Result<Value, String> {
    let trade_date: String = args.iter().position(|s| *s == "--date")
        .and_then(|i| args.get(i + 1)).map(|s| s.to_string())
        .unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
    let backfill_days: i64 = args.iter().position(|s| *s == "--backfill-days")
        .and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let path = db_path();
    let mut conn = Connection::open(&path).map_err(|e| format!("open db: {}", e))?;
    conn.busy_timeout(std::time::Duration::from_secs(60)).ok();

    let mut qa = Map::new();
    qa.insert("trade_date".into(), json!(trade_date.clone()));

    // 股本快照缓存：(thscode, as_of_max) -> Option<float_shares>
    let mut snap_cache: std::collections::HashMap<(String, String), Option<f64>> =
        std::collections::HashMap::new();
    let mut get_snap = |thscode: &str, max_date: &str| -> Option<f64> {
        let key = (thscode.to_string(), max_date.to_string());
        if let Some(v) = snap_cache.get(&key) { return *v; }
        let v: Option<f64> = conn.query_row(
            "SELECT float_shares FROM float_share_snapshot \
             WHERE thscode=?1 AND as_of<=?2 ORDER BY as_of DESC LIMIT 1",
            params![thscode, max_date], |r| r.get::<_, Option<f64>>(0),
        ).ok().flatten();
        snap_cache.insert(key, v);
        v
    };
    let set_turn = |conn: &Connection, code: &str, date: &str, turn: f64, source: &str| -> Result<(), String> {
        conn.execute(
            "UPDATE stock_kline_data SET turn=?1, turn_source=?2 \
             WHERE code=?3 AND period='daily' AND date=?4 AND turn IS NULL",
            params![turn, source, code, date],
        ).map_err(|e| e.to_string())?;
        Ok(())
    };

    // 1. 当日空 turn 行 → calc_float
    let rows: Vec<(String, String, f64)> = {
        let mut st = conn.prepare(
            "SELECT code, substr(date,1,10) d, volume FROM stock_kline_data \
             WHERE period='daily' AND date=?1 AND turn IS NULL AND volume > 0",
        ).map_err(|e| e.to_string())?;
        let collected: Vec<(String, String, f64)> = st.query_map(params![&trade_date], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?))
        }).map_err(|e| e.to_string())?
            .filter_map(|x| x.ok()).collect();
        collected
    };
    qa.insert("null_rows".into(), json!(rows.len()));
    let mut calc_float = 0i64;
    let mut dropped = 0i64;
    let mut no_shares = 0i64;
    for (code, d, volume) in &rows {
        let ths = to_thscode(code);
        let snap = get_snap(&ths, &trade_date);
        match snap {
            None => no_shares += 1,
            Some(shares) => match derived_turn(Some(*volume), Some(shares), "share") {
                Some(t) => { set_turn(&conn, code, d, t, "calc_float")?; calc_float += 1; }
                None => dropped += 1,
            },
        }
    }

    // 2. 策略 B：回填窗口
    let mut backfill_range = 0i64;
    let mut skipped_before_asof = 0i64;
    if backfill_days > 0 {
        let start = (NaiveDate::parse_from_str(&trade_date, "%Y-%m-%d")
            .map_err(|e| format!("bad date: {}", e))?
            - chrono::Duration::days(backfill_days)).format("%Y-%m-%d").to_string();
        let bf: Vec<(String, String, f64)> = {
            let mut st = conn.prepare(
                "SELECT code, substr(date,1,10) d, volume FROM stock_kline_data \
                 WHERE period='daily' AND date>=?1 AND date<?2 \
                 AND turn IS NULL AND volume > 0 ORDER BY code, date",
            ).map_err(|e| e.to_string())?;
            let collected: Vec<(String, String, f64)> = st.query_map(params![&start, &trade_date], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?))
            }).map_err(|e| e.to_string())?
                .filter_map(|x| x.ok()).collect();
            collected
        };
        backfill_range = bf.len() as i64;
        for (code, d, volume) in &bf {
            let ths = to_thscode(code);
            let snap = get_snap(&ths, d);
            match snap {
                None => skipped_before_asof += 1,
                Some(shares) => match derived_turn(Some(*volume), Some(shares), "share") {
                    Some(t) => { set_turn(&conn, code, d, t, "calc_float")?; calc_float += 1; }
                    None => dropped += 1,
                },
            }
        }
    }
    qa.insert("calc_float".into(), json!(calc_float));
    qa.insert("dropped".into(), json!(dropped));
    qa.insert("no_shares".into(), json!(no_shares));
    qa.insert("backfill_range".into(), json!(backfill_range));
    qa.insert("skipped_before_asof".into(), json!(skipped_before_asof));

    // 3. 近端窗口 ≤5 日连续洞 → ffill（每票独立）
    let ffill_filled = ffill_recent_gaps(&conn, &trade_date)?;
    qa.insert("ffill_filled".into(), json!(ffill_filled));

    // 4. 覆盖率 QA（对齐 Python db.turnover_coverage + turnover_qa_stats）
    let (coverage, stats) = turnover_qa(&conn, &trade_date)?;
    qa.insert("coverage".into(), coverage);
    let n_symbols = stats.get("n_symbols").cloned().unwrap_or(json!(0));
    let n_with_shares = stats.get("n_with_shares").cloned().unwrap_or(json!(0));
    let rows_n = stats.get("rows").and_then(|v| v.as_i64()).unwrap_or(0);
    let by_source = stats.get("by_source").cloned().unwrap_or(json!({}));
    let turn_null = by_source.get("null").cloned().unwrap_or(json!(0));
    let null_n = turn_null.as_i64().unwrap_or(0);
    qa.insert("turn_20_coverage".into(), stats.get("coverage").cloned().unwrap_or(Value::Null));
    qa.insert("n_symbols".into(), n_symbols);
    qa.insert("n_with_shares".into(), n_with_shares);
    qa.insert("turn_null_rows".into(), turn_null);
    qa.insert("chip_low_unknown_rate".into(),
        if rows_n > 0 { json!(round4(null_n as f64 / rows_n as f64)) } else { Value::Null });
    qa.insert("turn_source".into(), by_source);

    Ok(Value::Object(qa))
}

/// 覆盖率 QA：对齐 Python turnover_coverage(days=20) + turnover_qa_stats(window=33)。
fn turnover_qa(conn: &Connection, trade_date: &str) -> Result<(Value, Map<String, Value>), String> {
    // --- coverage：以库内最新日期为锚，回退 (20*1.7+3)=37 天 ---
    let anchor: Option<String> = conn.query_row(
        "SELECT MAX(date) FROM stock_kline_data WHERE period='daily'", [], |r| r.get(0),
    ).map_err(|e| e.to_string())?;
    let coverage = if let Some(a) = &anchor {
        let start = (NaiveDate::parse_from_str(a, "%Y-%m-%d").map_err(|e| e.to_string())?
            - chrono::Duration::days(37)).format("%Y-%m-%d").to_string();
        let raw = q2v(conn,
            "SELECT COALESCE(turn_source,'null') src, COUNT(*) n, \
             SUM(CASE WHEN turn>0 AND turn<80 THEN 1 ELSE 0 END) w \
             FROM stock_kline_data WHERE period='daily' AND date>=?1 AND date<=?2 \
             GROUP BY 1",
            vec![SqlValue::Text(start.clone()), SqlValue::Text(a.clone())], 3, 0)?;
        let mut total = 0i64; let mut with_turn = 0i64; let mut by_src = Map::new();
        for r in raw {
            let n = r[1].as_i64().unwrap_or(0);
            let w = r[2].as_i64().unwrap_or(0);
            total += n; with_turn += w;
            by_src.insert(r[0].as_str().unwrap_or("null").to_string(), json!(n));
        }
        json!({
            "anchor": a, "window_start": start, "rows": total, "with_turn": with_turn,
            "coverage": if total > 0 { json!(round4(with_turn as f64 / total as f64)) } else { Value::Null },
            "by_source": Value::Object(by_src),
        })
    } else {
        json!({"anchor": Value::Null, "rows": 0, "with_turn": 0,
               "coverage": Value::Null, "by_source": {}})
    };

    // --- qa_stats：窗口 [trade_date-33, trade_date]，universe 过滤 type='1' or null ---
    let start33 = (NaiveDate::parse_from_str(trade_date, "%Y-%m-%d").map_err(|e| e.to_string())?
        - chrono::Duration::days(33)).format("%Y-%m-%d").to_string();
    let raw = q2v(conn,
        "SELECT code, COALESCE(turn_source,'null') src, COUNT(*) n, \
         SUM(CASE WHEN turn>0 AND turn<80 THEN 1 ELSE 0 END) w \
         FROM stock_kline_data WHERE period='daily' AND date>=?1 AND date<=?2 \
         AND code IN (SELECT code FROM stock_industry_info WHERE type='1' OR type IS NULL) \
         GROUP BY code, 2",
        vec![SqlValue::Text(start33.clone()), SqlValue::Text(trade_date.to_string())], 4, 0)?;
    let mut by_code: std::collections::BTreeMap<String, (i64, i64)> =
        std::collections::BTreeMap::new();
    let mut by_source = Map::new();
    for r in raw {
        let code = r[0].as_str().unwrap_or("").to_string();
        let src = r[1].as_str().unwrap_or("null").to_string();
        let n = r[2].as_i64().unwrap_or(0);
        let w = r[3].as_i64().unwrap_or(0);
        let e = by_code.entry(code).or_insert((0, 0));
        e.0 += n; e.1 += w;
        by_source.insert(src.clone(), json!(by_source.get(&src).and_then(|v| v.as_i64()).unwrap_or(0) + n));
    }
    // n_symbols / rows / with_turn / n_symbols_full
    let mut rows = 0i64; let mut with_turn = 0i64; let mut n_full = 0i64;
    for (_, (n, w)) in &by_code {
        rows += n; with_turn += w;
        if *n > 0 && w == n { n_full += 1; }
    }
    // n_with_shares：as_of<=trade_date 的快照票，db code → 600001.SH 后匹配
    let snaps = q2v(conn,
        "SELECT thscode, MAX(as_of) FROM float_share_snapshot WHERE as_of<=?1 GROUP BY thscode",
        vec![SqlValue::Text(trade_date.to_string())], 2, 0)?;
    let snap_dot: std::collections::HashSet<String> = snaps.iter()
        .filter_map(|r| r.get(0).and_then(|v| v.as_str()).map(|s| s.to_string()))
        .collect();
    let targets_count = by_code.len();
    let n_with_shares = by_code.keys().filter(|c| {
        let d = to_thscode(c); // sh.600001 → 600001.SH
        snap_dot.contains(&d)
    }).count();
    let mut stats = Map::new();
    stats.insert("as_of".into(), json!(trade_date));
    stats.insert("window_start".into(), json!(start33));
    stats.insert("n_symbols".into(), json!(targets_count));
    stats.insert("n_with_shares".into(), json!(n_with_shares));
    stats.insert("rows".into(), json!(rows));
    stats.insert("with_turn".into(), json!(with_turn));
    stats.insert("coverage".into(),
        if rows > 0 { json!(round4(with_turn as f64 / rows as f64)) } else { Value::Null });
    stats.insert("by_source".into(), Value::Object(by_source));
    stats.insert("n_symbols_full".into(), json!(n_full));
    Ok((coverage, stats))
}

fn ffill_recent_gaps(conn: &Connection, trade_date: &str) -> Result<i64, String> {
    const WINDOW: i64 = 35;
    const MAX_GAP: usize = 5;
    let rows: Vec<(String, String, Option<f64>)> = {
        let mut st = conn.prepare(
            "SELECT code, substr(date,1,10), turn FROM stock_kline_data \
             WHERE period='daily' AND date<=?1 \
             AND date>=date(?1, '-35 day') ORDER BY code, date",
        ).map_err(|e| e.to_string())?;
        let collected: Vec<(String, String, Option<f64>)> = st.query_map(params![trade_date], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<f64>>(2)?))
        }).map_err(|e| e.to_string())?
            .filter_map(|x| x.ok()).collect();
        collected
    };
    let mut by_code: std::collections::BTreeMap<String, Vec<(String, Option<f64>)>> =
        std::collections::BTreeMap::new();
    for (code, d, t) in rows {
        by_code.entry(code).or_default().push((d, t));
    }
    let ok = |t: Option<f64>| -> bool { matches!(t, Some(x) if x > 0.0 && x < 80.0) };
    let mut filled = 0i64;
    for (_code, series) in by_code.iter() {
        if !series.iter().any(|(_, t)| ok(*t)) { continue; }
        let seq: Vec<(String, Option<f64>)> = series.iter()
            .map(|(d, t)| (d.clone(), if ok(*t) { *t } else { None })).collect();
        let (out, filled_dates) = ffill_gaps(&seq, MAX_GAP);
        let filled_set: std::collections::HashSet<&str> =
            filled_dates.iter().map(|s| s.as_str()).collect();
        let mut prev: Option<f64> = None;
        for (idx, (d, t)) in series.iter().enumerate() {
            if ok(*t) { prev = *t; }
            else if filled_set.contains(d.as_str()) {
                if let Some(p) = prev {
                    conn.execute(
                        "UPDATE stock_kline_data SET turn=?1, turn_source='ffill' \
                         WHERE code=?2 AND period='daily' AND date=?3 AND turn IS NULL",
                        params![p, _code, d],
                    ).map_err(|e| e.to_string())?;
                    filled += 1;
                }
            }
            let _ = out.get(idx); // 保证 out 被消费（对齐 Python 的填充序列语义）
        }
    }
    Ok(filled)
}

fn ffill_gaps(
    series: &[(String, Option<f64>)], max_gap: usize,
) -> (Vec<(String, Option<f64>)>, Vec<String>) {
    let mut out = series.to_vec();
    let mut filled = Vec::new();
    let mut i = 0usize;
    while i < out.len() && out[i].1.is_none() { i += 1; }
    while i < out.len() {
        if out[i].1.is_some() { i += 1; continue; }
        let mut j = i;
        while j < out.len() && out[j].1.is_none() { j += 1; }
        let gap = j - i;
        if gap <= max_gap && i > 0 {
            let prev = out[i - 1].1;
            for k in i..j {
                out[k] = (out[k].0.clone(), prev);
                filled.push(out[k].0.clone());
            }
        }
        i = j;
    }
    (out, filled)
}

fn derived_turn(volume: Option<f64>, float_shares: Option<f64>, unit: &str) -> Option<f64> {
    let mut v = volume?;
    let s = float_shares?;
    if v <= 0.0 || s <= 0.0 { return None; }
    if unit == "lot" { v *= 100.0; }
    let turn = v / s * 100.0;
    if turn > 0.0 && turn < 80.0 { Some(round4(turn)) } else { None }
}

fn to_thscode(code: &str) -> String {
    let s = code.replace('.', "");
    let p = s.get(0..2).unwrap_or("").to_ascii_lowercase();
    if matches!(p.as_str(), "sh" | "sz" | "bj") {
        format!("{}.{}", &s[2..], p.to_ascii_uppercase())
    } else {
        code.to_ascii_uppercase()
    }
}

fn env_i64(k: &str, d: i64) -> i64 {
    std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d)
}
fn env_f64(k: &str, d: f64) -> f64 {
    std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d)
}

// ==========================================================================
// 分发入口
// ==========================================================================
/// 返回 None 表示子命令不属于本模块。
pub fn run(args: &[&str]) -> Option<Result<Value, String>> {
    match args.first().copied()? {
        "audit" => Some(audit(&args[1..])),
        "cleanup" => Some(cleanup(&args[1..])),
        "sync-turnover" => Some(sync_turnover(&args[1..])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_derived_turn() {
        assert_eq!(derived_turn(Some(1000.0), Some(10000.0), "share"), Some(10.0));
        assert_eq!(derived_turn(Some(1000.0), Some(1000000.0), "lot"), Some(10.0)); // 1000手*100/100万股=10%
        assert_eq!(derived_turn(Some(1000.0), Some(10000.0), "lot"), None); // 1000% 越界
        assert_eq!(derived_turn(Some(0.0), Some(10000.0), "share"), None);
        assert_eq!(derived_turn(None, Some(10000.0), "share"), None);
    }

    #[test]
    fn test_to_thscode() {
        assert_eq!(to_thscode("sh.600519"), "600519.SH");
        assert_eq!(to_thscode("sh600519"), "600519.SH");
        assert_eq!(to_thscode("sz.000001"), "000001.SZ");
    }

    #[test]
    fn test_ffill_gaps() {
        let s = vec![
            ("d1".into(), Some(1.0)),
            ("d2".into(), None),
            ("d3".into(), None),
            ("d4".into(), Some(2.0)),
        ];
        let (out, filled) = ffill_gaps(&s, 5);
        assert_eq!(filled.len(), 2);
        assert_eq!(out[1].1, Some(1.0));
        assert_eq!(out[2].1, Some(1.0));
    }
}
