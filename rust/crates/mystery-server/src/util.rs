// W598 第4步：跨模块重复小工具函数的唯一实现。
// 仅收敛语义完全等价的 helper；语义不同的同名函数（如 db_code_of 两个方向、
// web_base_url 不同 fallback、repo_root 不同环境变量）保持各自实现。
use crate::data::{local_iso_now, SqlClient};
use serde_json::{json, Value};

pub fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c)) {
        s.to_string()
    } else if !s.contains('\'') {
        format!("'{}'", s)
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

pub fn db_path() -> String {
    let p = env_trim("MYSTERY_DB_PATH");
    if !p.is_empty() { p } else { "/home/ubuntu/stock/data/db/mystery_cache.db".to_string() }
}

pub fn env_trim(key: &str) -> String {
    std::env::var(key).unwrap_or_default().trim().to_string()
}

pub fn env_i64(key: &str, default: i64) -> i64 {
    std::env::var(key).ok().and_then(|s| s.parse().ok()).unwrap_or(default)
}

pub fn env_f64(key: &str, default: f64) -> f64 {
    std::env::var(key).ok().and_then(|s| s.parse().ok()).unwrap_or(default)
}

pub fn watchlist_path() -> String {
    std::env::var("MYSTERY_WATCHLIST")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/watchlist.json".to_string())
}

pub fn boards_path() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var("MYSTERY_TDX_BOARDS")
            .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/tdx_boards.json".into()),
    )
}

pub fn norm_priority(v: &Value) -> i64 {
    let n = match v {
        Value::Number(x) => x.as_i64().unwrap_or(9),
        Value::String(s) => s.parse().unwrap_or(9),
        _ => 9,
    };
    if matches!(n, 1 | 2 | 3 | 9) { n } else { 9 }
}

pub fn tier_of(held: bool, priority: i64) -> &'static str {
    if held { return "held"; }
    match priority { 1 => "P1", 2 => "P2", 3 => "P3", _ => "P9" }
}

pub fn to_thscode(code: &str) -> String {
    let s = code.replace('.', "");
    let p = s.get(0..2).unwrap_or("").to_ascii_lowercase();
    if matches!(p.as_str(), "sh" | "sz" | "bj") {
        format!("{}.{}", &s[2..], p.to_ascii_uppercase())
    } else {
        code.to_ascii_uppercase()
    }
}

pub fn py_round(x: f64, digits: usize) -> f64 {
    if !x.is_finite() { return x; }
    format!("{:.*}", digits, x).parse::<f64>().unwrap_or(x)
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn bg_log_progress(sql: &SqlClient, task_id: &str, done: usize, total: usize, stage: &str) {
    let ts = local_iso_now();
    let _ = sql.exec_blocking(
        "UPDATE bg_task_log SET done=?, total=?, stage=?, updated_at=? \
         WHERE id=? AND status='running'",
        vec![json!(done), json!(total), json!(stage), json!(ts), json!(task_id)],
    );
}

pub fn bg_log_finish(sql: &SqlClient, task_id: &str, status: &str,
                     job_id: Option<i64>, n_results: usize, error: &str) {
    let ts = local_iso_now();
    let _ = sql.exec_blocking(
        "UPDATE bg_task_log SET status=?, job_id=?, n_results=?, error=?, \
         updated_at=? WHERE id=?",
        vec![
            json!(status),
            job_id.map(|v| json!(v)).unwrap_or(Value::Null),
            json!(n_results),
            json!(error.chars().take(300).collect::<String>()),
            json!(ts),
            json!(task_id),
        ],
    );
}

// W598C: 其余跨模块重复小工具唯一实现
pub fn has_flag(args: &[&str], flag: &str) -> bool {
    args.iter().any(|s| *s == flag)
}

pub fn output_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var("MYSTERY_OUTPUT_DIR")
            .unwrap_or_else(|_| "/home/ubuntu/stock/output".into()),
    )
}

pub fn sql_value_to_json(v: &rusqlite::types::Value) -> Value {
    match v {
        rusqlite::types::Value::Null => Value::Null,
        rusqlite::types::Value::Integer(i) => json!(i),
        rusqlite::types::Value::Real(f) => json!(f),
        rusqlite::types::Value::Text(s) => json!(s),
        rusqlite::types::Value::Blob(b) => json!(String::from_utf8_lossy(b).into_owned()),
    }
}

pub fn as_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

pub fn round4(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}
