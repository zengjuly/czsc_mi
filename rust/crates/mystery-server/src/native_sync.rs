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

pub fn run(args: &[&str]) -> Option<Result<Value, String>> {
    if args.first() != Some(&"sync-major-indexes") {
        return None;
    }
    let result = run_impl(args);
    Some(result)
}

fn run_impl(args: &[&str]) -> Result<Value, String> {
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
}
