//! P2-b：自选股分级（W192）——只读列表 + 写复用原版 CLI `czsc-mi watchlist priority`。
//! 读 watchlist.json（对齐 _norm_priority / tier_of），写不直接改 json（避免双写破坏原版格式），
//! 统一交给 CLI，保证 normalize_symbol / 持仓逻辑 / mifav 同步与原版一致。
use serde_json::{json, Value};
use std::process::Command;

/// 默认 watchlist 路径（O3 server 重启时以 MYSTERY_WATCHLIST env 覆盖为绝对路径）。
pub fn watchlist_path() -> String {
    std::env::var("MYSTERY_WATCHLIST")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/watchlist.json".to_string())
}

fn norm_priority(v: &Value) -> i64 {
    let n = match v {
        Value::Number(x) => x.as_i64().unwrap_or(9),
        Value::String(s) => s.parse().unwrap_or(9),
        _ => 9,
    };
    if matches!(n, 1 | 2 | 3 | 9) { n } else { 9 }
}

/// held + priority → 通知分档 key（对齐 tier_of）：held 恒最高挡。
pub fn tier_of(held: bool, priority: i64) -> &'static str {
    if held { return "held"; }
    match priority { 1 => "P1", 2 => "P2", 3 => "P3", _ => "P9" }
}

/// 只读：加载自选股条目，返回 {symbol,name,source,board,held,priority,tier}。
pub fn list_items() -> Result<Vec<Value>, String> {
    let p = watchlist_path();
    let text = std::fs::read_to_string(&p)
        .map_err(|e| format!("读取 watchlist 失败 {}: {}", p, e))?;
    let data: Value = serde_json::from_str(&text)
        .map_err(|e| format!("解析 watchlist 失败: {}", e))?;
    let empty: Vec<Value> = Vec::new();
    let arr: &Vec<Value> = if let Some(a) = data.as_array() {
        a
    } else {
        data.get("items").and_then(|x| x.as_array()).unwrap_or(&empty)
    };
    let mut out = Vec::new();
    for it in arr {
        let symbol = it.get("symbol").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if symbol.is_empty() { continue; }
        let held = it.get("held").and_then(|x| x.as_bool()).unwrap_or(false);
        let priority = norm_priority(it.get("priority").unwrap_or(&json!(9)));
        let tier = tier_of(held, priority);
        out.push(json!({
            "symbol": symbol,
            "name": it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            "source": it.get("source").and_then(|x| x.as_str()).unwrap_or("manual"),
            "board": it.get("board").cloned().unwrap_or(json!([])),
            "held": held,
            "priority": priority,
            "tier": tier,
        }));
    }
    Ok(out)
}

/// 写：复用原版 CLI 设置优先级（1/2/3/9），避免 Rust 直接改 json。
pub fn set_priority(cli: &str, priority: i64, codes: &[String]) -> Result<Value, String> {
    if !matches!(priority, 1 | 2 | 3 | 9) {
        return Err("级别仅接受 1/2/3/9".into());
    }
    if codes.is_empty() { return Err("代码列表不能为空".into()); }
    // codes 来自 JSON body，逐项校验为简单代码格式（防注入）：字母数字.-
    for c in codes {
        if c.is_empty() || c.len() > 20 || !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ".-".contains(ch)) {
            return Err(format!("非法代码: {}", c));
        }
    }
    let mut cmd = Command::new(cli);
    cmd.arg("watchlist").arg("priority").arg(priority.to_string()).args(codes);
    let out = cmd.output().map_err(|e| format!("调用 CLI 失败: {}", e))?;
    if !out.status.success() {
        return Err(format!("CLI 设置失败: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(json!({
        "ok": true, "priority": priority, "codes": codes,
        "stdout": String::from_utf8_lossy(&out.stdout).trim().to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_matches_python() {
        assert_eq!(tier_of(true, 9), "held");      // 持仓恒最高挡
        assert_eq!(tier_of(false, 1), "P1");
        assert_eq!(tier_of(false, 2), "P2");
        assert_eq!(tier_of(false, 3), "P3");
        assert_eq!(tier_of(false, 9), "P9");
        assert_eq!(tier_of(false, 5), "P9");       // 非法回退
    }

    #[test]
    fn norm_priority_matches_python() {
        assert_eq!(norm_priority(&json!(1)), 1);
        assert_eq!(norm_priority(&json!("3")), 3);
        assert_eq!(norm_priority(&json!(9)), 9);
        assert_eq!(norm_priority(&json!(5)), 9);
        assert_eq!(norm_priority(&Value::Null), 9);
    }
}
