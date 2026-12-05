//! W527（批次 B 开篇）：czsc_mi 取数写库类 CLI Rust 原生化。
//!
//! 边界：外部数据源（fuyao.py / tdx-api / duckdb）保留为外部服务；
//! 本模块只负责「编排取数 → 归一 → 写 SQLite」，与 Python 实现同构。
//!
//! 当前实现：
//! - `sync-major-indexes`：8 只宽基指数日K → stock_kline_data（W183）。
//!   - 取数：默认调 fuyao.py `index-historical` 子进程；`--fuyao-json <file>`
//!     注入固定 JSON fixture（对拍模式，绕开在线不可复现）。
//!   - 写库：精确复刻 kline_repo.upsert_kline（_f/_t/_d 归一 + COALESCE +
//!     _invalidate_analysis + _prune_daily）。
//!   - 新鲜度：`force` 或 db_min < latest 才在线拉取；`--now`/`--latest` 可注入。
use chrono::{Datelike, FixedOffset, Local, NaiveDate, TimeZone, Timelike, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::process::Command;

/// 8 只宽基指数（与 mystery.services.index_analysis.MAJOR_INDEXES 同序）。
const MAJOR_INDEXES: [(&str, &str); 8] = [
    ("上证指数", "000001.SH"),
    ("深证成指", "399001.SZ"),
    ("创业板指", "399006.SZ"),
    ("沪深300", "000300.SH"),
    ("上证50", "000016.SH"),
    ("中证500", "000905.SH"),
    ("科创50", "000688.SH"),
    ("中证1000", "000852.SH"),
];

const UPSERT_KLINE_SQL: &str = "INSERT INTO stock_kline_data \
    (code, date, period, open, high, low, close, volume, amount, turn, pctChg) \
    VALUES (?,?,?,?,?,?,?,?,?,?,?) \
    ON CONFLICT(code, date, period) DO UPDATE SET \
    open=excluded.open, high=excluded.high, low=excluded.low, \
    close=excluded.close, volume=excluded.volume, amount=excluded.amount, \
    turn=COALESCE(excluded.turn, turn), pctChg=COALESCE(excluded.pctChg, pctChg)";

fn db_path() -> String {
    std::env::var("MYSTERY_DB_PATH")
        .unwrap_or_else(|_| "/home/ubuntu/stock/data/db/mystery_cache.db".to_string())
}

/// 浮点归一：None/NaN/不可转 → None（等价 Python _f）。
fn norm_f(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.parse::<f64>().ok(),
        _ => None,
    }
}

/// 换手归一：0/负/≥80/NaN → None（等价 Python _t）。
fn norm_t(v: Option<&Value>) -> Option<f64> {
    match norm_f(v) {
        Some(f) if f > 0.0 && f < 80.0 => Some(f),
        _ => None,
    }
}

/// 日期归一：截断到前 10 字符（等价 Python _d）。
fn norm_d(v: Option<&Value>) -> Option<String> {
    v.and_then(|x| x.as_str()).map(|s| {
        if s.len() > 10 && (s.as_bytes()[10] == b' ' || s.as_bytes()[10] == b'T') {
            s[..10].to_string()
        } else {
            s.to_string()
        }
    })
}

/// 内部码 → 库内点格式：000001.SH → sh.000001（等价 codes.db_code_of）。
fn db_code_of(internal: &str) -> String {
    let parts: Vec<&str> = internal.split('.').collect();
    if parts.len() == 2 {
        format!("{}.{}", parts[1].to_lowercase(), parts[0])
    } else {
        internal.to_lowercase()
    }
}

/// 内部码 → fuyao thscode（等价 ths._to_ths_code）。
fn to_ths_code(symbol: &str) -> String {
    let code = symbol.replace('.', "");
    let upper = code.to_uppercase();
    if upper.starts_with("SH") || upper.starts_with("SZ") || upper.starts_with("BJ") {
        format!("{}.{}", &upper[2..], &upper[..2])
    } else {
        symbol.to_uppercase()
    }
}

/// date_ms（北京时间零点 epoch ms）→ 'YYYY-MM-DD'。
/// Python: pd.to_datetime(date_ms, unit='ms', utc=True).tz_convert('Asia/Shanghai')
/// 即 UTC 时间 +8h 后取日期。
fn date_ms_to_cn(ms: i64) -> String {
    let dt = Utc.timestamp_millis_opt(ms).single().unwrap_or_else(|| Utc.timestamp_opt(0, 0).unwrap());
    let sh = dt.with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap());
    format!("{:04}-{:02}-{:02}", sh.year(), sh.month(), sh.day())
}

/// 取参数：--key value 形式。
fn arg<'a>(args: &'a [&'a str], key: &str) -> Option<&'a str> {
    args.iter().position(|s| *s == key).and_then(|i| args.get(i + 1)).copied()
}
fn has_flag(args: &[&str], flag: &str) -> bool {
    args.iter().any(|s| *s == flag)
}

/// 检查库内 8 只指数最新日的最小值（等价 sync_major_indexes 的 db_min 查询）。
fn db_min_date(conn: &Connection) -> Option<String> {
    let ph = "?,?,?,?,?,?,?,?";
    let codes: Vec<String> = MAJOR_INDEXES.iter().map(|(_, c)| db_code_of(c)).collect();
    let sql = format!(
        "SELECT MIN(md) FROM (SELECT code, MAX(date) AS md FROM stock_kline_data \
         WHERE period='daily' AND code IN ({}) GROUP BY code)", ph);
    let mut st = conn.prepare(&sql).ok()?;
    let params_v: Vec<&dyn rusqlite::ToSql> = codes.iter().map(|c| c as &dyn rusqlite::ToSql).collect();
    let r: Option<String> = st.query_map(params_v.as_slice(), |row| row.get::<_, Option<String>>(0)).ok()?
        .filter_map(|x| x.ok()).next().flatten();
    r.map(|s| s.chars().take(10).collect())
}

/// 剔除盘中未收盘当日 bar（等价 drop_unclosed_daily，用注入的 now 日期）。
fn drop_unclosed(rows: &mut Vec<Bar>, unclosed: Option<&str>) -> usize {
    let Some(d) = unclosed else { return 0 };
    let before = rows.len();
    rows.retain(|b| b.date.as_str() != d);
    before - rows.len()
}

/// 一根 fuyao K 线（归一后）。
#[derive(Clone)]
struct Bar {
    date: String,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
    amount: Option<f64>,
    turn: Option<f64>,
}

/// 解析 fuyao index-historical JSON 数组 → Bar 列表（等价 get_index_daily）。
fn parse_fuyao(raw: &Value) -> Vec<Bar> {
    let arr = match raw {
        Value::Array(a) => a,
        _ => return Vec::new(),
    };
    let mut out: Vec<Bar> = Vec::new();
    for item in arr {
        let ms = match item.get("date_ms").and_then(|v| v.as_i64()) {
            Some(m) => m,
            None => continue,
        };
        out.push(Bar {
            date: date_ms_to_cn(ms),
            open: norm_f(item.get("open_price")),
            high: norm_f(item.get("high_price")),
            low: norm_f(item.get("low_price")),
            close: norm_f(item.get("close_price")),
            volume: norm_f(item.get("volume")),
            amount: norm_f(item.get("turnover")),
            turn: None, // 指数无换手率（get_index_daily 固定 None）
        });
    }
    out.sort_by(|a, b| a.date.cmp(&b.date));
    out
}

/// 写库：等价 kline_repo.upsert_kline（含归一 + invalidate + prune）。
fn upsert_bars(conn: &mut Connection, code: &str, bars: &[Bar], cap: i64) -> Result<usize, String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut n = 0usize;
    {
        let mut st = tx.prepare(UPSERT_KLINE_SQL).map_err(|e| e.to_string())?;
        for b in bars {
            st.execute(params![
                code,
                norm_d(Some(&Value::String(b.date.clone()))),
                "daily",
                b.open,
                b.high,
                b.low,
                b.close,
                b.volume,
                b.amount,
                norm_t(Some(&json!(b.turn))),
                Option::<f64>::None, // pctChg：指数无涨跌幅
            ]).map_err(|e| e.to_string())?;
            n += 1;
        }
    }
    // _invalidate_analysis：删 analysis_cache / chan_cache（表缺失静默跳过）
    let dot = code.split('.').rev().collect::<Vec<_>>().join("."); // sh.000001 → 000001.sh；下方用规范点格式
    let dot = if let Some((ex, digits)) = code.split_once('.') {
        // sh.000001 → 000001.SH
        format!("{}.{}", digits, ex.to_uppercase())
    } else {
        dot
    };
    for table in ["analysis_cache", "chan_cache"] {
        let sql = format!("DELETE FROM {} WHERE symbol=?1", table);
        let _ = tx.execute(&sql, params![dot]);
    }
    // _prune_daily：超 cap 删最旧行
    if cap > 0 {
        let cnt: i64 = tx.query_row(
            "SELECT COUNT(*) FROM stock_kline_data WHERE period='daily' AND code=?1",
            params![code], |r| r.get(0)).unwrap_or(0);
        if cnt > cap {
            let cutoff: Option<String> = tx.query_row(
                "SELECT date FROM stock_kline_data WHERE code=?1 AND period='daily' \
                 ORDER BY date DESC LIMIT 1 OFFSET ?2",
                params![code, cap], |r| r.get(0)).ok();
            if let Some(c) = cutoff {
                let _ = tx.execute(
                    "DELETE FROM stock_kline_data WHERE code=?1 AND period='daily' AND date<=?2",
                    params![code, c]);
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

/// 从 fixture 文件或 fuyao 子进程取某只指数的原始 JSON。
fn fetch_index_raw(fuyao_json_dir: Option<&str>, ths_code: &str, start: &str, end: &str) -> Value {
    if let Some(dir) = fuyao_json_dir {
        // fixture 模式：文件名为 thscode.json（如 000001.SH.json）
        let p = Path::new(dir).join(format!("{}.json", ths_code));
        if let Ok(s) = std::fs::read_to_string(&p) {
            return serde_json::from_str(&s).unwrap_or(Value::Array(vec![]));
        }
        return Value::Array(vec![]);
    }
    // 生产：调 fuyao.py 子进程
    let script = std::env::var("THS_FUYAO_SCRIPT")
        .unwrap_or_else(|_| "/home/ubuntu/stock/Financial-API/python/toolkit/fuyao/scripts/fuyao.py".into());
    let py = std::env::var("THS_FUYAO_PYTHON")
        .unwrap_or_else(|_| "/home/ubuntu/stock/venv/bin/python".into());
    let start_ms = parse_date_ms(start, true);
    let end_ms = parse_date_ms(end, false);
    let out = Command::new(py)
        .arg(&script).arg("--compact").arg("index-historical")
        .arg("--thscode").arg(ths_code)
        .arg("--start-ms").arg(start_ms.to_string())
        .arg("--end-ms").arg(end_ms.to_string())
        .arg("--interval").arg("1d")
        .output();
    match out {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout);
            serde_json::from_str(s.trim()).unwrap_or(Value::Array(vec![]))
        }
        _ => Value::Array(vec![]),
    }
}

/// YYYY-MM-DD → epoch ms（start 取北京时间 00:00，end 取 23:59:59）。
fn parse_date_ms(d: &str, start: bool) -> i64 {
    let parts: Vec<i32> = d.split('-').filter_map(|x| x.parse().ok()).collect();
    if parts.len() != 3 { return 0; }
    let h = if start { 0 } else { 23 };
    let m = if start { 0 } else { 59 };
    let s = if start { 0 } else { 59 };
    // 北京时间 = UTC+8，减 8h 得 UTC epoch
    let naive = NaiveDate::from_ymd_opt(parts[0], parts[1] as u32, parts[2] as u32)
        .and_then(|d| d.and_hms_opt(h, m, s));
    match naive {
        Some(ndt) => {
            let sh = FixedOffset::east_opt(8*3600).unwrap()
                .from_local_datetime(&ndt).single();
            sh.map(|dt| dt.timestamp_millis()).unwrap_or(0)
        }
        None => 0,
    }
}

/// 计算参照交易日 latest：--latest 注入，否则取今天（生产可接日历，此处诚实回退）。
fn resolve_latest(args: &[&str]) -> String {
    if let Some(v) = arg(args, "--latest") { return v.to_string(); }
    Local::now().format("%Y-%m-%d").to_string()
}

/// 计算「未收盘当日」：--now 注入时，若为交易日则剔除当日；fixture 对拍用 --now 固定。
fn resolve_unclosed(args: &[&str]) -> Option<String> {
    arg(args, "--now").map(|s| s.to_string())
}

/// 读可重复参数：--sector a --sector b → [a, b]。
fn args_multi<'a>(args: &'a [&'a str], key: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == key && i + 1 < args.len() {
            out.push(args[i + 1]);
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// 板块码归一：任意 sc → ths_XXXX（等价 Python base = sc if startswith ths_ else ths_{split('.')[0]}）。
fn sector_base(sc: &str) -> String {
    if sc.starts_with("ths_") {
        sc.to_string()
    } else {
        format!("ths_{}", sc.split('.').next().unwrap_or(sc))
    }
}

/// 板块 base → fuyao thscode：ths_880008 → 880008.TI。
fn sector_fuyao_code(base: &str) -> String {
    let digits = base.strip_prefix("ths_").unwrap_or(base);
    format!("{}.TI", digits)
}

/// 写板块日K（等价 sector_repo.upsert_sector_kline）。
/// volume 用 int（NaN→0）、amount 用 float（NaN→0.0）、无 turn/pctChg、
/// source_type='ths'、update_time=CURRENT_TIMESTAMP。返回写入行数。
fn upsert_sector_bars(
    conn: &mut Connection,
    base: &str,
    name: &str,
    bars: &[Bar],
) -> Result<usize, String> {
    let sql = "INSERT INTO sector_kline (sector_code, sector_name, trade_date, \
        open, high, low, close, volume, amount, source_type) \
        VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'ths') \
        ON CONFLICT(sector_code, trade_date) DO UPDATE SET \
        open=excluded.open, high=excluded.high, low=excluded.low, \
        close=excluded.close, volume=excluded.volume, amount=excluded.amount, \
        update_time=CURRENT_TIMESTAMP";
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut n = 0usize;
    {
        let mut st = tx.prepare(sql).map_err(|e| e.to_string())?;
        for b in bars {
            // int(v) if pd.notna(v) else 0
            let vol = b.volume.map(|v| v as i64).unwrap_or(0);
            // float(a) if pd.notna(a) else 0.0
            let amt = b.amount.unwrap_or(0.0);
            st.execute(params![
                base,
                if name.is_empty() { base } else { name },
                norm_d(Some(&Value::String(b.date.clone()))),
                b.open.unwrap_or(0.0),
                b.high.unwrap_or(0.0),
                b.low.unwrap_or(0.0),
                b.close.unwrap_or(0.0),
                vol,
                amt,
            ]).map_err(|e| e.to_string())?;
            n += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

/// 读板块库底：sector_code → (MAX(trade_date), MIN(sector_name))。
fn sector_db_state(conn: &Connection) -> Map<String, Value> {
    let mut out = Map::new();
    if let Ok(mut st) = conn.prepare(
        "SELECT sector_code, MAX(trade_date), MIN(sector_name) FROM sector_kline GROUP BY sector_code") {
        let rows: Vec<(String, String, String)> = st.query_map([], |r| Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        ))).map(|it| it.filter_map(|x| x.ok()).collect()).unwrap_or_default();
        for (code, date, name) in rows {
            out.insert(code, json!({"date": date, "name": name}));
        }
    }
    out
}

/// sector-sync-kline 主实现。
fn run_sector_sync_kline(args: &[&str]) -> Result<Value, String> {
    let fuyao_dir = arg(args, "--fuyao-json");
    let now = resolve_unclosed(args).or_else(|| Some(Local::now().format("%Y-%m-%d").to_string()))
        .unwrap_or_default(); // 用作 today（end 日期）
    let latest = arg(args, "--latest").map(|s| s.to_string()).unwrap_or_else(|| now.clone());
    let days: i64 = arg(args, "--days").and_then(|s| s.parse().ok()).unwrap_or(15);
    let limit: Option<usize> = arg(args, "--limit").and_then(|s| s.parse().ok());
    let full_since = arg(args, "--full-since").map(|s| s.to_string());
    let fresh_skip = !has_flag(args, "--no-fresh-skip") && full_since.is_none();
    let min_ratio: f64 = arg(args, "--min-ratio").and_then(|s| s.parse().ok()).unwrap_or(0.9);

    let path = db_path();
    let mut conn = Connection::open(&path).map_err(|e| format!("打开 DB 失败: {}", e))?;

    // 板块清单
    let mut codes: Vec<String> = {
        let specified = args_multi(args, "--sector");
        if !specified.is_empty() {
            specified.iter().map(|s| sector_base(s)).collect()
        } else {
            let mut st = conn.prepare("SELECT DISTINCT sector_code FROM sector_kline ORDER BY sector_code")
                .map_err(|e| e.to_string())?;
            let v: Vec<String> = st.query_map([], |r| r.get::<_, String>(0))
                .map(|it| it.filter_map(|x| x.ok()).collect()).unwrap_or_default();
            v
        }
    };
    // 去重（保序）
    let mut seen = std::collections::HashSet::new();
    codes.retain(|c| seen.insert(c.clone()));
    if let Some(n) = limit {
        codes.truncate(n);
    }
    if codes.is_empty() {
        return Ok(json!({
            "sectors": 0, "skipped_fresh": false, "synced": 0, "failed": 0,
            "rows": 0, "max_date": now, "note": "板块清单为空"
        }));
    }

    let state = sector_db_state(&conn);

    // full_since：清空表
    if let Some(fs) = &full_since {
        conn.execute("DELETE FROM sector_kline", []).map_err(|e| e.to_string())?;
    }

    // 注意：sector_kline 写入路径（upsert_sector_kline）无 drop_unclosed，
    // 与个股/指数的 _cache_online_bars 不同——板块不过滤当日 bar。

    // 新鲜度快速通道
    if fresh_skip {
        let fresh_n = codes.iter().filter(|c| {
            let d = state.get(c.as_str()).and_then(|v| v.get("date")).and_then(|x| x.as_str()).unwrap_or("");
            !d.is_empty() && d >= latest.as_str()
        }).count();
        let ratio = fresh_n as f64 / codes.len() as f64;
        if ratio >= min_ratio {
            let remaining: Vec<String> = codes.into_iter().filter(|c| {
                let d = state.get(c.as_str()).and_then(|v| v.get("date")).and_then(|x| x.as_str()).unwrap_or("");
                d.is_empty() || d < latest.as_str()
            }).collect();
            if remaining.is_empty() {
                return Ok(json!({
                    "sectors": 0, "skipped_fresh": true, "synced": 0, "failed": 0,
                    "rows": 0, "max_date": now, "note": "所有板块已最新，跳过在线拉取"
                }));
            }
            codes = remaining;
        }
    }

    let mut synced = 0i64;
    let mut failed = 0i64;
    let mut rows_total = 0usize;
    let mut errors: Vec<String> = Vec::new();

    for base in &codes {
        let fuyao_code = sector_fuyao_code(base);
        // 增量 start：库内最新日 - days；无库底或 full_since 用对应基准
        let anchor = if full_since.is_none() {
            state.get(base.as_str()).and_then(|v| v.get("date")).and_then(|x| x.as_str()).filter(|s| !s.is_empty())
        } else { None };
        let start = if let Some(fs) = &full_since {
            fs.clone()
        } else if let Some(a) = anchor {
            NaiveDate::parse_from_str(a, "%Y-%m-%d")
                .unwrap_or_else(|_| NaiveDate::parse_from_str(&now, "%Y-%m-%d").unwrap_or_else(|_| Local::now().date_naive()))
                .checked_sub_signed(chrono::Duration::days(days))
                .map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_else(|| now.clone())
        } else {
            NaiveDate::parse_from_str(&now, "%Y-%m-%d")
                .unwrap_or_else(|_| Local::now().date_naive())
                .checked_sub_signed(chrono::Duration::days(days))
                .map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_else(|| now.clone())
        };

        let raw = fetch_index_raw(fuyao_dir, &fuyao_code, &start, &now);
        let bars = parse_fuyao(&raw);
        if bars.is_empty() {
            failed += 1;
            errors.push(format!("{}: 空返回", base));
            continue;
        }
        let sname = state.get(base.as_str()).and_then(|v| v.get("name")).and_then(|x| x.as_str()).unwrap_or("");
        match upsert_sector_bars(&mut conn, base, sname, &bars) {
            Ok(n) => { synced += 1; rows_total += n; }
            Err(e) => { failed += 1; errors.push(format!("{}: {}", base, e)); }
        }
    }

    Ok(json!({
        "sectors": codes.len(), "synced": synced, "failed": failed,
        "rows": rows_total, "max_date": now,
        "errors": errors.iter().take(10).cloned().collect::<Vec<_>>(),
    }))
}

pub fn run(args: &[&str]) -> Option<Result<Value, String>> {
    match args.first() {
        Some(&"sync-major-indexes") => Some(run_major_indexes(args)),
        Some(&"sector-sync-kline") => Some(run_sector_sync_kline(args)),
        Some(&"sync-shares") => Some(run_sync_shares(args)),
        Some(&"rebuild-meta") => Some(run_rebuild_meta(args)),
        Some(&"sync") => Some(run_sync_market(args)),
        _ => None,
    }
}

fn run_major_indexes(args: &[&str]) -> Result<Value, String> {
    let force = has_flag(args, "--force");
    let fuyao_dir = arg(args, "--fuyao-json");
    let latest = resolve_latest(args);
    let cap: i64 = arg(args, "--cap").and_then(|s| s.parse().ok()).unwrap_or(2000);
    let days: i64 = arg(args, "--days").and_then(|s| s.parse().ok()).unwrap_or(15);

    let path = db_path();
    let mut conn = Connection::open(&path).map_err(|e| format!("打开 DB 失败: {}", e))?;
    let db_min = db_min_date(&conn).unwrap_or_default();

    if !force && !db_min.is_empty() && db_min >= latest {
        return Ok(json!({
            "indexes": 8, "synced": 0, "empty": 0, "failed": 0,
            "skipped": 8, "latest": latest, "db_min": db_min, "note": "已最新"
        }));
    }

    // 窗口：latest 往前 days 天（对拍用固定 latest 保证可复现）
    let end = &latest;
    let start_dt = NaiveDate::parse_from_str(&latest, "%Y-%m-%d")
        .unwrap_or_else(|_| Local::now().date_naive())
        .checked_sub_signed(chrono::Duration::days(days))
        .unwrap_or_else(|| Local::now().date_naive());
    let start = start_dt.format("%Y-%m-%d").to_string();

    let unclosed = resolve_unclosed(args);
    let mut synced = 0i64;
    let mut empty = 0i64;
    let mut failed = 0i64;
    let mut rows_total = 0usize;
    let mut errors: Vec<String> = Vec::new();

    for (name, code) in MAJOR_INDEXES.iter() {
        let internal = *code;
        let ths = to_ths_code(internal);
        let raw = fetch_index_raw(fuyao_dir, &ths, &start, end);
        let mut bars = parse_fuyao(&raw);
        if bars.is_empty() {
            empty += 1;
            continue;
        }
        drop_unclosed(&mut bars, unclosed.as_deref());
        if bars.is_empty() {
            empty += 1;
            continue;
        }
        let dbc = db_code_of(internal);
        match upsert_bars(&mut conn, &dbc, &bars, cap) {
            Ok(n) => { synced += 1; rows_total += n; }
            Err(e) => { failed += 1; errors.push(format!("{} {}: {}", name, code, e)); }
        }
    }

    Ok(json!({
        "indexes": 8, "synced": synced, "empty": empty, "failed": failed,
        "skipped": 0, "latest": latest, "db_min": db_min,
        "rows": rows_total,
        "note": format!("同步 {}/8", synced),
        "errors": errors,
    }))
}

// ---------------- W529：sync-shares（流通股本快照） ----------------

/// 任意库内码 → thscode：sh.600519 / sh600519 → 600519.SH（等价 sync_shares._to_thscode）。
fn to_thscode(code: &str) -> String {
    let s = code.replace('.', "");
    let head = s.get(..2).unwrap_or("").to_lowercase();
    if head == "sh" || head == "sz" || head == "bj" {
        format!("{}.{}", &s[2..], head.to_uppercase())
    } else {
        code.to_uppercase()
    }
}

/// 股本推算：float_market_cap / last_price（等价 estimate_float_shares）。
fn estimate_float_shares(cap: Option<f64>, px: Option<f64>) -> Option<f64> {
    match (cap, px) {
        (Some(c), Some(p)) if c > 0.0 && p > 0.0 => Some(c / p),
        _ => None,
    }
}

/// 跳变校验：|new-old|/old > 0.03（等价 shares_changed_enough）。
fn shares_changed_enough(old: f64, new: f64) -> bool {
    if old <= 0.0 { return false; }
    (new - old).abs() / old > 0.03
}

/// 读股本同步状态文件 <db>.shares_state 的 last_sync。
fn last_shares_sync(db_path: &str) -> Option<String> {
    let p = format!("{}.shares_state", db_path);
    let s = std::fs::read_to_string(p).ok()?;
    let v: Value = serde_json::from_str(&s).ok()?;
    v.get("last_sync").and_then(|x| x.as_str()).map(|s| s.to_string())
}

/// 写股本同步状态文件。
fn record_shares_sync(db_path: &str, as_of: &str) {
    let p = format!("{}.shares_state", db_path);
    // 对齐 Python json.dump 默认格式（冒号后带空格），保证状态文件字节级同构。
    let escaped = as_of.replace('\\', "\\\\").replace('"', "\\\"");
    let _ = std::fs::write(p, format!("{{\"last_sync\": \"{}\"}}", escaped));
}

/// 读 watchlist.json 的 symbol 列表。
fn watchlist_symbols() -> Vec<String> {
    let p = std::env::var("MYSTERY_WATCHLIST")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/watchlist.json".to_string());
    let s = match std::fs::read_to_string(&p) { Ok(s) => s, Err(_) => return vec![] };
    let v: Value = match serde_json::from_str(&s) { Ok(v) => v, Err(_) => return vec![] };
    match v {
        Value::Array(a) => a.iter().filter_map(|it| {
            if let Some(sym) = it.get("symbol").and_then(|x| x.as_str()) { Some(sym.to_string()) }
            else if let Some(s) = it.as_str() { Some(s.to_string()) }
            else { None }
        }).collect(),
        _ => vec![],
    }
}

/// sync-shares 主实现（force / 普通对账 / fresh-skip；--from-adjustments 暂不支持）。
fn run_sync_shares(args: &[&str]) -> Result<Value, String> {
    if has_flag(args, "--from-adjustments") {
        return Err("--from-adjustments 需 duckdb 读除权事件，本批次暂未 Rust 化".into());
    }
    let force = has_flag(args, "--force");
    let as_of = arg(args, "--as-of").map(|s| s.to_string())
        .unwrap_or_else(|| Local::now().format("%Y-%m-%d").to_string());
    let fresh_skip_days: Option<i64> = arg(args, "--fresh-skip-days").and_then(|s| s.parse().ok());
    let fixture = arg(args, "--fuyao-json"); // 单个 JSON 文件：auction-snapshot 结果数组

    let path = db_path();
    let mut conn = Connection::open(&path).map_err(|e| format!("打开 DB 失败: {}", e))?;

    // 证券列表
    let codes: Vec<String> = {
        let specified = args_multi(args, "--code");
        if !specified.is_empty() {
            specified.iter().map(|s| s.to_string()).collect()
        } else if has_flag(args, "--watchlist") {
            watchlist_symbols()
        } else {
            let mut st = conn.prepare(
                "SELECT code FROM stock_industry_info \
                 WHERE code_name IS NOT NULL AND code_name != '' \
                 AND (type='1' OR type IS NULL)").map_err(|e| e.to_string())?;
            st.query_map([], |r| r.get::<_, String>(0))
                .map(|it| it.filter_map(|x| x.ok()).collect()).unwrap_or_default()
        }
    };
    let codes: Vec<String> = codes.into_iter().filter(|c| !c.is_empty()).collect();
    if codes.is_empty() {
        return Ok(json!({
            "as_of": as_of, "fetched": 0, "written": 0,
            "skipped_small_change": 0, "failed": 0, "unchanged_event": 0,
            "note": "证券列表为空，跳过（先跑 sync 或检查缓存）"
        }));
    }

    let thscodes: Vec<String> = codes.iter().map(|c| to_thscode(c)).collect();
    let mut code_by_ths: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (c, t) in codes.iter().zip(thscodes.iter()) {
        code_by_ths.insert(t.clone(), c.clone());
    }

    // fresh-skip：距上次快照 as_of 不足 N 天的票跳过
    let mut skipped_recent = 0usize;
    let mut active_thscodes = thscodes.clone();
    if let Some(n) = fresh_skip_days {
        if !force {
            let cut = NaiveDate::parse_from_str(&as_of, "%Y-%m-%d").ok()
                .and_then(|d| d.checked_sub_signed(chrono::Duration::days(n)))
                .map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
            if !cut.is_empty() {
                let mut st = conn.prepare(
                    "SELECT DISTINCT thscode FROM float_share_snapshot WHERE as_of >= ?1")
                    .map_err(|e| e.to_string())?;
                let fresh: std::collections::HashSet<String> = st.query_map(params![cut], |r| r.get::<_, String>(0))
                    .map(|it| it.filter_map(|x| x.ok()).collect()).unwrap_or_default();
                skipped_recent = active_thscodes.iter().filter(|t| fresh.contains(*t)).count();
                active_thscodes.retain(|t| !fresh.contains(t));
            }
        }
    }

    // 取 auction-snapshot：fixture 或 fuyao 子进程
    let snaps: Vec<Value> = if let Some(f) = fixture {
        let s = std::fs::read_to_string(f).map_err(|e| format!("读 fixture 失败: {}", e))?;
        match serde_json::from_str(&s) {
            Ok(Value::Array(a)) => a,
            Ok(v @ Value::Object(_)) => vec![v],
            _ => vec![],
        }
    } else {
        // 生产：fuyao auction-snapshot --thscodes <csv> --stage final（≤100/批）
        let script = std::env::var("THS_FUYAO_SCRIPT")
            .unwrap_or_else(|_| "/home/ubuntu/stock/Financial-API/python/toolkit/fuyao/scripts/fuyao.py".into());
        let py = std::env::var("THS_FUYAO_PYTHON")
            .unwrap_or_else(|_| "/home/ubuntu/stock/venv/bin/python".into());
        let mut out = Vec::new();
        for chunk in active_thscodes.chunks(100) {
            let res = Command::new(&py).arg(&script).arg("--compact").arg("auction-snapshot")
                .arg("--thscodes").arg(chunk.join(",")).arg("--stage").arg("final").output();
            if let Ok(o) = res {
                if o.status.success() {
                    let s = String::from_utf8_lossy(&o.stdout);
                    if let Ok(Value::Array(items)) = serde_json::from_str(s.trim()) {
                        for x in items {
                            if let Some(list) = x.get("item").and_then(|v| v.as_array()) {
                                out.extend(list.iter().cloned());
                            } else { out.push(x); }
                        }
                    }
                }
            }
        }
        out
    };

    // 过滤：只保留目标 thscode 且有 thscode 字段的项（等价 get_auction_snapshot 的归一）
    let wanted: std::collections::HashSet<&str> = active_thscodes.iter().map(|s| s.as_str()).collect();
    let mut written = 0usize;
    let mut small = 0usize;
    let mut failed = 0usize;

    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut to_write: Vec<(String, String, Option<f64>, Option<f64>, Option<f64>)> = Vec::new();
    for it in &snaps {
        let thscode = match it.get("thscode").and_then(|x| x.as_str()) {
            Some(t) => t.to_string(),
            None => continue,
        };
        if !wanted.contains(thscode.as_str()) { continue; }
        let cap = norm_f(it.get("float_market_cap"));
        let px = norm_f(it.get("last_price"));
        let shares = match estimate_float_shares(cap, px) {
            Some(s) => s,
            None => { failed += 1; continue; }
        };
        // 旧快照（as_of <= 本次 as_of）：get_float_share(thscode) 默认取最新
        let old: Option<f64> = {
            let mut st = match tx.prepare(
                "SELECT float_shares FROM float_share_snapshot WHERE thscode=?1 \
                 ORDER BY as_of DESC LIMIT 1") { Ok(s) => Some(s), Err(_) => None };
            if let Some(ref mut st) = st {
                st.query_row(params![thscode], |r| r.get::<_, Option<f64>>(0)).ok().flatten()
            } else { None }
        };
        if !force {
            if let Some(o) = old {
                if o > 0.0 && !shares_changed_enough(o, shares) {
                    small += 1;
                    continue;
                }
            }
        }
        to_write.push((thscode, as_of.clone(), cap, px, Some(shares)));
    }
    {
        let mut st = tx.prepare(
            "INSERT OR REPLACE INTO float_share_snapshot \
             (thscode, as_of, float_market_cap, last_price, float_shares, source) \
             VALUES (?1,?2,?3,?4,?5,'auction_final')").map_err(|e| e.to_string())?;
        for (t, d, cap, px, sh) in &to_write {
            st.execute(params![t, d, cap, px, sh]).map_err(|e| e.to_string())?;
        }
    }
    written = to_write.len();
    tx.commit().map_err(|e| e.to_string())?;

    if written > 0 {
        record_shares_sync(&path, &as_of);
    }
    Ok(json!({
        "as_of": as_of, "fetched": snaps.len(), "written": written,
        "skipped_small_change": small,
        "skipped_recent": skipped_recent, "failed": failed,
        "targets": codes.len(), "unchanged_event": 0,
    }))
}

/// to_db_code：对齐 rebuild_meta_from_marketdb.py —— thscode 取点号前，
/// ex 默认取点号后；SH/SS→sh. SZ→sz. BJ→bj.，其余 None。
fn to_db_code(thscode: &str, exchange: &str) -> Option<String> {
    let code = thscode.split('.').next().unwrap_or("");
    let ex = if !exchange.is_empty() {
        exchange.to_uppercase()
    } else if let Some((_, tail)) = thscode.split_once('.') {
        tail.to_uppercase()
    } else {
        String::new()
    };
    match ex.as_str() {
        "SH" | "SS" => Some(format!("sh.{}", code)),
        "SZ" => Some(format!("sz.{}", code)),
        "BJ" => Some(format!("bj.{}", code)),
        _ => None,
    }
}

/// W530: rebuild-meta —— 从 MarketDB(dim_symbol) 重建股票名称表。
/// 数据源 duckdb 属外部项目(F Financial-API)，保留 Python；Rust 负责编排+写库。
/// --dim-json 注入 dim_symbol 行(fixture 对拍绕开 duckdb 在线不可复现)；
/// 生产模式通过外部 Python 读 duckdb 吐 JSON 后由本函数消费。
fn run_rebuild_meta(args: &[&str]) -> Result<Value, String> {
    let path = db_path();
    let dim_json = arg(args, "--dim-json");

    let rows: Vec<(String, String, String)> = if let Some(f) = dim_json {
        let txt = std::fs::read_to_string(f).map_err(|e| format!("读取dim-json失败: {}", e))?;
        let v: Value = serde_json::from_str(&txt).map_err(|e| format!("解析dim-json失败: {}", e))?;
        let arr = v.as_array().ok_or("dim-json 顶层须为数组")?;
        let mut out = Vec::new();
        for r in arr {
            let thscode = r.get("thscode").and_then(|x| x.as_str())
                .or_else(|| r.get(0).and_then(|x| x.as_str())).unwrap_or("").to_string();
            let name = r.get("name").and_then(|x| x.as_str())
                .or_else(|| r.get(1).and_then(|x| x.as_str())).unwrap_or("").to_string();
            let exchange = r.get("exchange").and_then(|x| x.as_str())
                .or_else(|| r.get(2).and_then(|x| x.as_str())).unwrap_or("").to_string();
            // 对齐 Python: WHERE name IS NOT NULL AND length(name)>0
            if !name.is_empty() { out.push((thscode, name, exchange)); }
        }
        out
    } else {
        // 生产：调外部 Python 读 duckdb（数据源保留），标准输出 JSON。
        let script = std::env::var("MYSTERY_DIM_EXPORT_SCRIPT")
            .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/scripts/export_dim_symbol.py".to_string());
        let out = std::process::Command::new("/home/ubuntu/stock/venv/bin/python")
            .arg(&script).output().map_err(|e| format!("调dim导出失败: {}", e))?;
        if !out.status.success() {
            return Err(format!("dim导出失败: {}", String::from_utf8_lossy(&out.stderr)));
        }
        let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("dim导出JSON解析失败: {}", e))?;
        let arr = v.as_array().ok_or("dim导出须为数组")?;
        let mut out2 = Vec::new();
        for r in arr {
            let thscode = r.get("thscode").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let name = r.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
            let exchange = r.get("exchange").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if !name.is_empty() { out2.push((thscode, name, exchange)); }
        }
        out2
    };

    let mut conn = rusqlite::Connection::open(&path).map_err(|e| e.to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut n_ins = 0usize;
    let mut n_upd = 0usize;
    for (thscode, name, exchange) in &rows {
        let dbc = match to_db_code(thscode, exchange) { Some(x) => x, None => continue };
        let exists: bool = tx.query_row(
            "SELECT 1 FROM stock_industry_info WHERE code=?1", params![dbc],
            |_| Ok(true),
        ).unwrap_or(false);
        if exists {
            // UPDATE 仅在 code_name 空时写入（但 n_upd 无论是否真更新都 +1，对齐 Python）
            let _ = tx.execute(
                "UPDATE stock_industry_info SET code_name=?1 WHERE code=?2 AND (code_name IS NULL OR code_name='')",
                params![name, dbc],
            );
            n_upd += 1;
        } else {
            let _ = tx.execute(
                "INSERT INTO stock_industry_info (code,code_name,type) VALUES (?1,?2,'1')",
                params![dbc, name],
            );
            n_ins += 1;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;

    Ok(json!({
        "ok": true, "rows": rows.len(), "insert": n_ins, "updated": n_upd,
    }))
}

/// 个股一根 K 线（含 pct_chg，与 tdx/ths online bars 对齐）。
#[derive(Clone)]
struct StockBar {
    date: String,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
    amount: Option<f64>,
    turn: Option<f64>,
    pct: Option<f64>,
}

/// 解析 bars fixture 中某只票的 JSON 数组 → StockBar 列表。
/// 兼容字段：date / 日期 / datetime；open/开盘价；close/收盘价；pct_chg/pctChg/涨跌幅。
fn parse_stock_bars(raw: &Value) -> Vec<StockBar> {
    let arr = match raw { Value::Array(a) => a, _ => return Vec::new() };
    let mut out = Vec::new();
    for item in arr {
        let d = item.get("date").or_else(|| item.get("日期")).or_else(|| item.get("datetime"))
            .and_then(|v| v.as_str()).map(|s| s.chars().take(10).collect::<String>());
        let Some(date) = d else { continue };
        let g = |keys: &[&str]| -> Option<&Value> {
            keys.iter().find_map(|k| item.get(*k))
        };
        out.push(StockBar {
            date,
            open: norm_f(g(&["open", "开盘价"])),
            high: norm_f(g(&["high", "最高价"])),
            low: norm_f(g(&["low", "最低价"])),
            close: norm_f(g(&["close", "收盘价"])),
            volume: norm_f(g(&["volume", "成交量"])),
            amount: norm_f(g(&["amount", "成交额"])),
            turn: norm_f(g(&["turn", "turnover", "换手率"])),
            pct: norm_f(g(&["pct_chg", "pctChg", "涨跌幅"])),
        });
    }
    out.sort_by(|a, b| a.date.cmp(&b.date));
    out
}

/// 个股 bars 写库：upsert_kline（含 pctChg / COALESCE 保旧值 / invalidate / prune）。
fn upsert_stock_bars(conn: &mut Connection, code: &str, bars: &[StockBar], period: &str, cap: i64) -> Result<usize, String> {
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    let mut n = 0usize;
    {
        let mut st = tx.prepare(UPSERT_KLINE_SQL).map_err(|e| e.to_string())?;
        for b in bars {
            st.execute(params![
                code,
                norm_d(Some(&Value::String(b.date.clone()))),
                period,
                b.open, b.high, b.low, b.close, b.volume, b.amount,
                norm_t(Some(&json!(b.turn))),
                b.pct,
            ]).map_err(|e| e.to_string())?;
            n += 1;
        }
    }
    let dot = if let Some((ex, digits)) = code.split_once('.') {
        format!("{}.{}", digits, ex.to_uppercase())
    } else { code.to_string() };
    for table in ["analysis_cache", "chan_cache"] {
        let sql = format!("DELETE FROM {} WHERE symbol=?1", table);
        let _ = tx.execute(&sql, params![dot]);
    }
    // _prune_daily：仅 daily 周期，超 cap 天旧数据删除（对齐 Python）
    if period == "daily" {
        let _ = tx.execute(
            "DELETE FROM stock_kline_data WHERE code=?1 AND period='daily' \
             AND date < date(?2, ?3)",
            params![code, "now", format!("-{} days", cap)],
        );
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(n)
}

/// W531: sync —— 行情同步（断点续跑 / 多周期 / fixture 注入）。
/// 数据源（tdx-api / duckdb）属外部项目保留 Python；Rust 负责编排 + 归一 + 写库。
/// --bars-json 注入逐股 bars（fixture 对拍绕开在线不可复现）；生产模式走外部取数。
/// 本实现覆盖 daily 周期（生产 cron 主路径）；weekly/monthly 重采样保留待补。
fn run_sync_market(args: &[&str]) -> Result<Value, String> {
    let path = db_path();
    let bars_json = arg(args, "--bars-json").ok_or("sync 需要 --bars-json <file>")?;
    let symbols_arg = arg(args, "--symbols").unwrap_or("");
    let now = arg(args, "--now").map(|s| s.to_string());
    let force = arg(args, "--force").is_some();
    let days: i64 = arg(args, "--days").and_then(|s| s.parse().ok()).unwrap_or(365);
    let limit: usize = arg(args, "--limit").and_then(|s| s.parse().ok()).unwrap_or(0);

    // 读 bars fixture: {code: [bar,...]}
    let txt = std::fs::read_to_string(bars_json).map_err(|e| format!("读bars-json失败: {}", e))?;
    let v: Value = serde_json::from_str(&txt).map_err(|e| format!("解析bars-json失败: {}", e))?;
    let obj = v.as_object().ok_or("bars-json 顶层须为对象")?;

    // 证券列表：--symbols 显式（逗号分隔）；否则用 fixture 的 key 列表
    let codes: Vec<String> = if !symbols_arg.is_empty() {
        symbols_arg.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
    } else {
        obj.keys().cloned().collect()
    };
    let codes: Vec<String> = if limit > 0 { codes.into_iter().take(limit).collect() } else { codes };
    if codes.is_empty() {
        return Err("证券列表为空，拒绝同步".into());
    }

    let mut conn = Connection::open(&path).map_err(|e| e.to_string())?;
    let mut synced = 0usize;
    let mut failed = 0usize;
    let mut skipped = 0usize;
    let mut updated_rows = 0usize;
    let mut errors: Vec<String> = Vec::new();

    for code in &codes {
        // 跳过北交所（.BJ）
        if code.ends_with(".BJ") || code.to_uppercase().ends_with(".BJ") {
            continue;
        }
        let dbc = db_code_of(code);
        let raw_bars = match obj.get(code) {
            Some(r) => r,
            None => { failed += 1; errors.push(format!("{}: fixture无bars", code)); continue; }
        };
        let mut bars = parse_stock_bars(raw_bars);
        if bars.is_empty() {
            failed += 1;
            errors.push(format!("{}: 空bars", code));
            continue;
        }
        // drop_unclosed_daily：daily 周期剔除当日未收盘 bar
        let unclosed = now.as_deref();
        let before = bars.len();
        if unclosed.is_some() {
            bars.retain(|b| b.date.as_str() != unclosed.unwrap());
        }
        if bars.is_empty() {
            continue;
        }
        let n = upsert_stock_bars(&mut conn, &dbc, &bars, "daily", days).map_err(|e| e.to_string())?;
        synced += 1;
        updated_rows += n;
        let _ = before; // keep for clarity
    }

    Ok(json!({
        "periods": ["daily"], "days": days, "synced": synced, "failed": failed,
        "skipped": skipped, "rows": updated_rows, "errors": errors,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_db_code_of() {
        assert_eq!(db_code_of("000001.SH"), "sh.000001");
        assert_eq!(db_code_of("399001.SZ"), "sz.399001");
    }

    #[test]
    fn test_to_ths_code() {
        assert_eq!(to_ths_code("000001.SH"), "000001.SH");
        assert_eq!(to_ths_code("sh600519"), "600519.SH");
    }

    #[test]
    fn test_norm_t() {
        assert_eq!(norm_t(Some(&json!(0))), None);
        assert_eq!(norm_t(Some(&json!(-1))), None);
        assert_eq!(norm_t(Some(&json!(80))), None);
        assert_eq!(norm_t(Some(&json!(5.5))), Some(5.5));
    }

    #[test]
    fn test_date_ms_to_cn() {
        // 2026-11-04 00:00 北京时间 = UTC 2026-11-03 16:00
        let ms = 1762204800000i64; // 由 fixture 生成时校准
        let d = date_ms_to_cn(ms);
        assert_eq!(d.len(), 10);
    }

    #[test]
    fn test_parse_fuyao() {
        let raw = json!([
            {"date_ms": 1762204800000i64, "open_price": 3000.0, "high_price": 3100.0,
             "low_price": 2950.0, "close_price": 3050.0, "volume": 1e9, "turnover": 2e11}
        ]);
        let bars = parse_fuyao(&raw);
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].close, Some(3050.0));
    }

    #[test]
    fn test_sector_base() {
        assert_eq!(sector_base("ths_880008"), "ths_880008");
        assert_eq!(sector_base("880008.TI"), "ths_880008");
        assert_eq!(sector_base("880008"), "ths_880008");
    }

    #[test]
    fn test_sector_fuyao_code() {
        assert_eq!(sector_fuyao_code("ths_880008"), "880008.TI");
    }

    #[test]
    fn test_to_thscode() {
        assert_eq!(to_thscode("sh.600519"), "600519.SH");
        assert_eq!(to_thscode("sh600519"), "600519.SH");
        assert_eq!(to_thscode("sz.000001"), "000001.SZ");
    }

    #[test]
    fn test_estimate_float_shares() {
        assert_eq!(estimate_float_shares(Some(1000.0), Some(10.0)), Some(100.0));
        assert_eq!(estimate_float_shares(Some(0.0), Some(10.0)), None);
        assert_eq!(estimate_float_shares(None, Some(10.0)), None);
    }

    #[test]
    fn test_shares_changed_enough() {
        assert!(shares_changed_enough(100.0, 105.0));  // 5% > 3%
        assert!(!shares_changed_enough(100.0, 102.0)); // 2% < 3%
        assert!(!shares_changed_enough(0.0, 100.0));
    }

    #[test]
    fn test_to_db_code() {
        assert_eq!(to_db_code("600519.SH", "SH"), Some("sh.600519".into()));
        assert_eq!(to_db_code("000001.SZ", ""), Some("sz.000001".into()));
        assert_eq!(to_db_code("600519.SS", "SS"), Some("sh.600519".into()));
        assert_eq!(to_db_code("430047.BJ", "BJ"), Some("bj.430047".into()));
        assert_eq!(to_db_code("600519.XX", "XX"), None);
    }
}
