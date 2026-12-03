//! mystery-server::native_watch_check —— W237 观测条件手动检测原生化（去 Python fork）。
//!
//! 移植自 `mystery/services/watch_service.py::evaluate_all`（285 行）：
//! 读启用规则 → 逐标的取各周期收盘序列 → mystery_core::watch_eval 求值 →
//! 命中写库（mark_rule_hit）→ 飞书 watch 渠道通知（curl 子进程，零依赖）。
//! 口径逐字段对齐原版：status/条件/观测理由/最近命中 + 摘要 rows 字段。

use crate::data::SqlClient;
use crate::native_data::{sql_now, watch_rule_list};
use mystery_core::watch_eval;
use serde_json::{json, Value};
use std::process::Command;

fn sql(c: &SqlClient, s: &str, p: Vec<Value>) -> Result<crate::data::RowSet, String> {
    c.exec_blocking(s, p)
}

fn today() -> String {
    sql_now()[..10].to_string()
}

fn db_code(symbol: &str) -> String {
    // 原版 db_code_of：600150.SH → sh.600150；000001.SZ → sz.000001
    // W267：指数 sh.000001 / sz.399006 已是库内格式，原样返回（否则会被误转成 sh.sh）。
    let s = symbol.trim();
    if s.contains('.') {
        let (a, b) = s.split_once('.').unwrap();
        let a_low = a.to_ascii_lowercase();
        let b_low = b.to_ascii_lowercase();
        // 前缀在左：sh.000001 → sh.000001（库内格式，原样）
        if matches!(a_low.as_str(), "sh" | "sz" | "bj") && b.chars().all(|c| c.is_ascii_digit()) {
            return format!("{}.{}", a_low, b);
        }
        // 前缀在右：600150.SH → sh.600150
        let p = match b_low.as_str() {
            "sh" => "sh", "sz" => "sz", "bj" => "bj", _ => "sh",
        };
        format!("{}.{}", p, a)
    } else {
        s.to_string()
    }
}

fn minute_code(symbol: &str) -> String {
    // min30 表内部 code 用纯 6 位数字（Min30Repo 口径）
    let s = symbol.trim();
    if let Some((a, b)) = s.split_once('.') {
        // sh.000001 → 000001（前缀在左）；600150.SH → 600150（前缀在右）
        if a.len() == 6 && a.chars().all(|c| c.is_ascii_digit()) { return a.to_string(); }
        if b.len() == 6 && b.chars().all(|c| c.is_ascii_digit()) { return b.to_string(); }
        a.to_string()
    }
    else if s.starts_with("sh") || s.starts_with("sz") || s.starts_with("bj") {
        s[2..].to_string()
    } else { s.to_string() }
}

/// 取某标的某周期的收盘序列（对齐 watch_service._bars）。
/// W267：板块（tdx_880xxx）走 sector_kline 表；指数（sh.000001）与个股共用 stock_kline_data。
fn closes_for(c: &SqlClient, symbol: &str, period: &str) -> Vec<f64> {
    // W267：板块 K 线在 sector_kline（sector_code=tdx_880xxx，trade_date 列），
    // 只有日线；weekly 由日线按周重采样，30m/60m 板块无数据返回空。
    if symbol.trim().to_ascii_lowercase().starts_with("tdx_") {
        if matches!(period, "30m" | "60m") { return Vec::new(); }
        let daily = match sql(c,
            "SELECT close FROM sector_kline WHERE sector_code=? ORDER BY trade_date ASC LIMIT 400",
            vec![json!(symbol.trim())]) {
            Ok(rs) => rs.rows.iter().filter_map(|r| r.first().and_then(|v| v.as_f64())
                .or_else(|| r.first().and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()))).collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        };
        if period == "weekly" {
            // sector_kline 无独立周线：按自然周取每周最后交易日收盘（对齐原版 _weekly_from_daily 的 W-FRI 重采样）。
            let rs = match sql(c,
                "SELECT close FROM (SELECT close, trade_date, \
                 ROW_NUMBER() OVER (PARTITION BY strftime('%Y-%W', trade_date) ORDER BY trade_date DESC) rn \
                 FROM sector_kline WHERE sector_code=?) WHERE rn=1 ORDER BY trade_date ASC",
                vec![json!(symbol.trim())]) {
                Ok(v) => v,
                Err(_) => return Vec::new(),
            };
            return rs.rows.iter().filter_map(|r| r.first().and_then(|v| v.as_f64())
                .or_else(|| r.first().and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()))).collect();
        }
        return daily;
    }
    let sqlstr = match period {
        "30m" | "60m" => {
            // min30 表按 period 聚合出 30m/60m；原版 _minute_df 读 stock_kline_min30
            "SELECT close FROM stock_kline_min30 WHERE code=? AND period=? ORDER BY dt ASC LIMIT 320".to_string()
        }
        "weekly" => {
            "SELECT close FROM stock_kline_data WHERE code=? AND period='weekly' ORDER BY date ASC LIMIT 400".to_string()
        }
        _ => {
            "SELECT close FROM stock_kline_data WHERE code=? AND period='daily' ORDER BY date ASC LIMIT 400".to_string()
        }
    };
    let params: Vec<Value> = match period {
        "30m" | "60m" => vec![json!(minute_code(symbol)), json!(period)],
        _ => vec![json!(db_code(symbol))],
    };
    match sql(c, &sqlstr, params) {
        Ok(rs) => rs.rows.iter().filter_map(|r| r.first().and_then(|v| v.as_f64())
            .or_else(|| r.first().and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()))).collect(),
        Err(_) => Vec::new(),
    }
}

/// 展开规则的目标标的（对齐 _target_symbols + 动态作用域）。
fn target_symbols(c: &SqlClient, rule: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(tgts) = rule.get("targets").and_then(|v| v.as_array()) {
        for t in tgts {
            let sym = t.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            let sec = t.get("sec_type").and_then(|v| v.as_str()).unwrap_or("stock");
            if sym == "ALL_WATCHLIST" || sec == "all" {
                // 全部自选股（动态）：从 watchlist 表读
                if let Ok(rs) = sql(c, "SELECT symbol FROM watchlist WHERE symbol<>''", vec![]) {
                    for r in rs.rows {
                        if let Some(s) = r.first().and_then(|v| v.as_str()) { out.push(s.to_string()); }
                    }
                }
            } else if sym.starts_with("BOARD_DIR") || sec == "board" {
                // 子目录（动态）：从 watchlist 的 board 字段 LIKE 匹配
                let name = t.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if !name.is_empty() {
                    if let Ok(rs) = sql(c,
                        "SELECT symbol FROM watchlist WHERE board LIKE ? AND symbol<>''",
                        vec![json!(format!("%{}%", name))]) {
                        for r in rs.rows {
                            if let Some(s) = r.first().and_then(|v| v.as_str()) { out.push(s.to_string()); }
                        }
                    }
                }
            } else if !sym.is_empty() {
                out.push(sym.to_string());
            }
        }
    }
    out.sort(); out.dedup();
    out
}

fn feishu_watch_url() -> String {
    if let Ok(v) = std::env::var("FEISHU_WEBHOOK_WATCH") { if !v.trim().is_empty() { return v.trim().to_string(); } }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/ubuntu".into());
    let p = format!("{}/.config/czsc_mi/feishu_webhook_watch", home);
    if let Ok(s) = std::fs::read_to_string(&p) { if !s.trim().is_empty() { return s.trim().to_string(); } }
    "https://open.feishu.cn/open-apis/bot/v2/hook/1a921454-1b90-477b-974e-77db484cea0e".to_string()
}

fn send_watch(text: &str, prefix: &str) -> bool {
    let payload = json!({"msg_type":"text","content":{"text":format!("{}{}", prefix, text)}}).to_string();
    let out = Command::new("curl")
        .arg("-s").arg("-m").arg("8")
        .arg("-H").arg("Content-Type: application/json")
        .arg("-X").arg("POST").arg("-d").arg(&payload)
        .arg(feishu_watch_url()).output();
    match out {
        Ok(o) => {
            let body = String::from_utf8_lossy(&o.stdout);
            body.contains("Success") || body.contains("\"code\":0") || body.contains("\"code\": 0")
        }
        Err(_) => false,
    }
}

/// 执行全部启用规则的检测。notify=true 时发飞书。返回与原版 evaluate_all 一致的摘要。
pub fn evaluate_all(c: &SqlClient, notify: bool) -> Result<Value, String> {
    let tdy = today();
    let all = watch_rule_list(c)?;
    let rules: Vec<Value> = all.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut rows: Vec<Value> = Vec::new();
    let mut notified = 0i64;

    for rule in rules.into_iter().filter(|r| r.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false)
        || r.get("enabled").and_then(|v| v.as_i64()).unwrap_or(0) == 1) {
        let conds = rule.get("conditions").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if conds.is_empty() { continue; }
        let targets = target_symbols(c, &rule);
        let mut name_map = std::collections::HashMap::new();
        if let Some(tgts) = rule.get("targets").and_then(|v| v.as_array()) {
            for t in tgts {
                if let (Some(s), Some(n)) = (t.get("symbol").and_then(|v| v.as_str()), t.get("name").and_then(|v| v.as_str())) {
                    name_map.insert(s.to_string(), n.to_string());
                }
            }
        }
        let mut hit_symbols: Vec<String> = Vec::new();
        let mut last_summary = String::new();
        for sym in &targets {
            let mut bp = std::collections::BTreeMap::new();
            let mut periods: Vec<String> = Vec::new();
            for cd in &conds {
                let p = cd.get("period").and_then(|v| v.as_str()).unwrap_or("daily").to_string();
                if !periods.contains(&p) { periods.push(p.clone()); }
            }
            for p in periods {
                let cl = closes_for(c, sym, &p);
                bp.insert(p, cl);
            }
            let mut one = rule.clone();
            one["symbol"] = json!(sym);
            let res = watch_eval::evaluate_rule(&one, &bp);
            let hit = res.get("hit").and_then(|v| v.as_bool()).unwrap_or(false);
            let nm = name_map.get(sym).cloned().unwrap_or_else(||
                rule.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string());
            let last_hit = rule.get("last_hit_date").and_then(|x| x.as_str()).unwrap_or("");
            let last_hit_v = if last_hit.is_empty() { json!("—") } else { json!(last_hit) };
            rows.push(json!({
                "id": rule.get("id").cloned().unwrap_or(Value::Null),
                "symbol": sym, "name": nm, "logic": rule.get("logic").cloned().unwrap_or(json!("AND")),
                "hit": hit,
                "status": if hit { "✅ 成立" } else { "— 未成立" },
                "条件": res.get("summary").cloned().unwrap_or(json!("")),
                "观测理由": rule.get("reason").cloned().unwrap_or(json!("")),
                "最近命中": last_hit_v,
            }));
            last_summary = res.get("summary").and_then(|v| v.as_str()).unwrap_or("").to_string();
            if hit { hit_symbols.push(format!("{} {}", sym, nm).trim().to_string()); }
        }
        if !hit_symbols.is_empty() {
            let rid = rule.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            let first_of_day = rule.get("last_hit_date").and_then(|v| v.as_str()).unwrap_or("") != tdy;
            let _ = sql(c,
                "UPDATE watch_rule SET last_hit_date=?,hit_count=hit_count+1,updated_at=? WHERE id=?",
                vec![json!(tdy), json!(sql_now()), json!(rid)]);
            if notify && rule.get("notify").and_then(|v| v.as_bool()).unwrap_or(false) && first_of_day {
                let text = format!("📌 观测条件成立｜{}\n命中标的（{}）：{}\n条件（{}）：{}\n观测理由：{}",
                    rule.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| rid.to_string()),
                    hit_symbols.len(), hit_symbols.join("；"),
                    rule.get("logic").and_then(|v| v.as_str()).unwrap_or("AND"), last_summary,
                    rule.get("reason").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("（未填写）"));
                if send_watch(&text, "观测提醒 ") { notified += 1; }
            }
        }
    }
    Ok(json!({"ok": true, "data": {"n_rules": rows.len(), "notified": notified, "rows": rows}}))
}

#[cfg(test)]
mod w267_tests {
    use super::*;

    #[test]
    fn w267_db_code_both_prefix_positions() {
        // 前缀在右（A 股内部格式）
        assert_eq!(db_code("600150.SH"), "sh.600150");
        assert_eq!(db_code("000001.SZ"), "sz.000001");
        assert_eq!(db_code("430047.BJ"), "bj.430047");
        // 前缀在左（指数库内格式）：W267 修复点
        assert_eq!(db_code("sh.000001"), "sh.000001");
        assert_eq!(db_code("sz.399006"), "sz.399006");
        assert_eq!(db_code("sh.000300"), "sh.000300");
    }

    #[test]
    fn w267_minute_code_both_prefix_positions() {
        assert_eq!(minute_code("600150.SH"), "600150");
        assert_eq!(minute_code("sh.000001"), "000001");
        assert_eq!(minute_code("000001.SZ"), "000001");
        assert_eq!(minute_code("sh600519"), "600519");
    }
}
