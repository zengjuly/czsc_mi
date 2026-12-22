//! mystery-core::watch_eval —— W237 观测条件求值引擎原生化（去 Python fork）。
//!
//! 移植自 `mystery/services/watch_engine.py`（179 行纯函数）：ma/macd/bias 三种
//! 指标 + AND/OR 组合。口径逐字段对齐原版：
//! - MA 站上/跌破：close vs MA(n)；金叉/死叉：短均 n 上/下穿长均 n2（缺省 233）。
//! - MACD：首值种子 EMA + 柱×2（复用 mystery_core::macd，与 Python mystery.core.macd 同源）；
//!   golden/death 取最新一根交叉；above_zero/below_zero 判 DIF。
//! - BIAS：(close/MA(n)-1)*100 vs threshold。
//!
//! 输入为纯收盘价序列 + 条件 JSON，输出与原版 `_eval_one`/`evaluate_rule` 同名字段。

use crate::{macd as macd_calc, sma};
use serde_json::{json, Value};

/// MA 序列（与原版 _ma_series 一致：从 n-1 起，长度 len-n+1）。
fn ma_series(closes: &[f64], n: usize) -> Option<Vec<f64>> {
    if n == 0 || closes.len() < n { return None; }
    Some(sma(closes, n).into_iter().skip(n - 1).flatten().collect())
}

fn gnum(c: &Value, k: &str, default: i64) -> i64 {
    c.get(k).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|x| x as i64))).unwrap_or(default)
}

/// 单条件求值。返回 {metric, op, note, ok, reason, detail}（对齐原版 _eval_one）。
pub fn eval_one(cond: &Value, closes: &[f64]) -> Value {
    let metric = cond.get("metric").and_then(|v| v.as_str()).unwrap_or("ma").to_lowercase();
    let op = cond.get("op").and_then(|v| v.as_str()).unwrap_or("above").to_lowercase();
    let n = gnum(cond, "n", 0) as usize;
    let note = cond.get("note").and_then(|v| v.as_str()).unwrap_or("");
    let mut base = json!({"metric": metric, "op": op, "note": note, "ok": false, "reason": "", "detail": ""});

    if closes.is_empty() {
        base["reason"] = json!("无K线数据");
        return base;
    }

    let reason_with_note = |detail: String| -> String {
        if note.is_empty() { detail } else { format!("{}。{}", note, detail) }
    };

    if metric == "ma" {
        if op == "above" || op == "below" {
            match ma_series(closes, n) {
                None => {
                    base["reason"] = json!(format!("样本不足（需{}根，实际{}根）", n, closes.len()));
                }
                Some(ma) => {
                    let cur = closes[closes.len() - 1];
                    let m = ma[ma.len() - 1];
                    let ok = if op == "above" { cur > m } else { cur < m };
                    let word = if op == "above" { "站上" } else { "跌破" };
                    let detail = format!("收盘{:.2} {} MA{}={:.2}", cur, word, n, m);
                    base["ok"] = json!(ok);
                    base["detail"] = json!(detail);
                    base["reason"] = json!(reason_with_note(base["detail"].as_str().unwrap_or("").to_string()));
                }
            }
            return base;
        }
        if op == "golden" || op == "death" {
            let n2raw = gnum(cond, "n2", 0);
            let n2 = if n2raw != 0 { n2raw as usize }
                     else { gnum(cond, "threshold", 0) as usize };
            let n2 = if n2 == 0 { 233 } else { n2 };
            match (ma_series(closes, n), ma_series(closes, n2)) {
                (Some(short), Some(long)) => {
                    let k = short.len().min(long.len());
                    if k < 2 {
                        base["reason"] = json!("交叉判定需至少2根对齐样本");
                    } else {
                        let s = &short[short.len() - k..];
                        let l = &long[long.len() - k..];
                        let cross_up = s[k - 2] <= l[k - 2] && s[k - 1] > l[k - 1];
                        let cross_dn = s[k - 2] >= l[k - 2] && s[k - 1] < l[k - 1];
                        let ok = if op == "golden" { cross_up } else { cross_dn };
                        let word = if op == "golden" { "金叉" } else { "死叉" };
                        let tail = if ok { word.to_string() } else { format!("未{}", word) };
                        let detail = format!("MA{}/MA{} 最新{}（{:.2}/{:.2}）", n, n2, tail, s[k - 1], l[k - 1]);
                        base["ok"] = json!(ok);
                        base["detail"] = json!(detail);
                        base["reason"] = json!(reason_with_note(base["detail"].as_str().unwrap_or("").to_string()));
                    }
                }
                _ => {
                    base["reason"] = json!(format!("样本不足（需{}根，实际{}根）", n.max(n2), closes.len()));
                }
            }
            return base;
        }
    }

    if metric == "macd" {
        let fast = if gnum(cond, "n", 0) != 0 { gnum(cond, "n", 0) as usize } else { 12 };
        let slow = if gnum(cond, "n2", 0) != 0 { gnum(cond, "n2", 0) as usize } else { 26 };
        let signal = if gnum(cond, "signal", 0) != 0 { gnum(cond, "signal", 0) as usize } else { 9 };
        let (dif_v, dea_v, _) = macd_calc(closes, fast, slow, signal);
        if dif_v.is_empty() {
            base["reason"] = json!(format!("样本不足（实际{}根）", closes.len()));
            return base;
        }
        let dif = dif_v[dif_v.len() - 1];
        let dea = dea_v[dea_v.len() - 1];
        let m = dif_v.len();
        let cross_golden = m >= 2 && dif_v[m - 2] <= dea_v[m - 2] && dif > dea;
        let cross_death = m >= 2 && dif_v[m - 2] >= dea_v[m - 2] && dif < dea;
        if op == "golden" || op == "death" {
            let ok = if op == "golden" { cross_golden } else { cross_death };
            let word = if op == "golden" { "金叉" } else { "死叉" };
            let tail = if ok { word.to_string() } else { format!("未{}", word) };
            let detail = format!("MACD({},{},{}) 最新{}（DIF={} DEA={}）", fast, slow, signal, tail, fmt(dif), fmt(dea));
            base["ok"] = json!(ok);
            base["detail"] = json!(detail);
            base["reason"] = json!(reason_with_note(detail));
        } else if op == "above_zero" || op == "below_zero" {
            let ok = if op == "above_zero" { dif > 0.0 } else { dif < 0.0 };
            let word = if op == "above_zero" { "零轴上" } else { "零轴下" };
            let detail = format!("DIF={} {}（DEA={}）", fmt(dif), word, fmt(dea));
            base["ok"] = json!(ok);
            base["detail"] = json!(detail);
            base["reason"] = json!(reason_with_note(detail));
        } else {
            base["reason"] = json!(format!("未知MACD操作 {}", op));
        }
        return base;
    }

    if metric == "bias" {
        let nn = if n == 0 { 20 } else { n };
        match ma_series(closes, nn) {
            Some(ma) if ma[ma.len() - 1] > 0.0 => {
                let bias = (closes[closes.len() - 1] / ma[ma.len() - 1] - 1.0) * 100.0;
                let thr = cond.get("threshold").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let ok = if op == "gt" { bias > thr } else { bias < thr };
                let word = if op == "gt" { ">" } else { "<" };
                let detail = format!("BIAS{}={:.2}% {} 阈值{}%", nn, bias, word, thr);
                base["ok"] = json!(ok);
                base["detail"] = json!(detail);
                base["reason"] = json!(reason_with_note(detail));
            }
            _ => {
                base["reason"] = json!(format!("样本不足或均线为0（需{}根）", nn));
            }
        }
        return base;
    }

    base["reason"] = json!(format!("未知指标 {}", metric));
    base
}

fn fmt(x: f64) -> String {
    // Python f-string 默认 str(float)，Rust 需去掉多余精度差异；统一 6 位有效近似。
    let s = format!("{:.6}", x);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// W592：妖股/首板观测条件求值的完整上下文（日线全字段 + 流通股本）。
pub struct WatchCtx<'a> {
    pub daily: &'a [crate::yaogu::DailyBar],
    pub float_shares: Option<f64>,
    pub symbol: &'a str,
}

/// 评估一条规则（组）：逐条件 + AND/OR 组合（对齐原版 evaluate_rule）。
/// `bars_by_period`: {period: [close,...]}。
pub fn evaluate_rule(rule: &Value, bars_by_period: &std::collections::BTreeMap<String, Vec<f64>>) -> Value {
    evaluate_rule_full(rule, bars_by_period, None)
}

/// W592：支持妖股观测指标的完整求值。ctx=None 时与原版完全等价（零回归）。
pub fn evaluate_rule_full(rule: &Value, bars_by_period: &std::collections::BTreeMap<String, Vec<f64>>,
                          ctx: Option<&WatchCtx<'_>>) -> Value {
    let logic = rule.get("logic").and_then(|v| v.as_str()).unwrap_or("AND").to_uppercase();
    let conds = rule.get("conditions").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let empty: Vec<f64> = Vec::new();
    let mut results: Vec<Value> = Vec::new();
    for c in &conds {
        let period = c.get("period").and_then(|v| v.as_str()).unwrap_or("daily");
        let metric = c.get("metric").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
        let mut r = if crate::yaogu::is_yaogu_metric(&metric) {
            match ctx {
                Some(cx) => crate::yaogu::eval_condition(c, cx.daily, cx.float_shares, cx.symbol),
                None => json!({"metric": metric, "op": "", "note": "", "ok": false,
                               "reason": "缺少完整日K上下文", "detail": ""}),
            }
        } else {
            let closes = bars_by_period.get(period).unwrap_or(&empty);
            eval_one(c, closes)
        };
        r["cond"] = c.clone();
        results.push(r);
    }
    let hit = if results.is_empty() { false }
        else if logic == "OR" { results.iter().any(|r| r["ok"].as_bool().unwrap_or(false)) }
        else { results.iter().all(|r| r["ok"].as_bool().unwrap_or(false)) };
    let joiner = if logic == "AND" { " 且 " } else { " 或 " };
    let parts: Vec<String> = results.iter().map(|r| {
        let ok = r["ok"].as_bool().unwrap_or(false);
        let detail = r["detail"].as_str().filter(|s| !s.is_empty())
            .unwrap_or_else(|| r["reason"].as_str().unwrap_or(""));
        let mut part = format!("{} {}", if ok { "✓" } else { "✗" }, detail);
        let note = r["cond"]["note"].as_str().unwrap_or("");
        if !note.is_empty() { part = format!("{}（{}）", part, note); }
        part
    }).collect();
    json!({
        "rule_id": rule.get("id").cloned().unwrap_or(Value::Null),
        "symbol": rule.get("symbol").and_then(|v| v.as_str()).unwrap_or(""),
        "name": rule.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        "logic": logic,
        "hit": hit,
        "details": results,
        "summary": format!("[{}] {}", logic, parts.join(joiner)),
        "reason": rule.get("reason").and_then(|v| v.as_str()).unwrap_or(""),
    })
}

/// W512：把单条件求值结果映射为状态图标。
/// - 成立 + 站上/金叉/GT（看多方向） → ✅ 绿色对号
/// - 成立 + 跌破/死叉/LT（看空方向） → ❌ 红色差号
/// - 条件不成立（ok=false 或样本不足/无K线） → ⚪ 灰色圆圈
/// 方向由 op 决定：above/golden/above_zero/gt 为多；below/death/below_zero/lt 为空。
pub fn condition_icon(r: &Value) -> &'static str {
    let ok = r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    if !ok { return "⚪"; }
    let op = r.get("op").and_then(|v| v.as_str()).unwrap_or("");
    match op {
        "below" | "death" | "below_zero" | "lt" => "❌",
        _ => "✅",
    }
}

/// W512：带图标的条件摘要，每个条件 = 图标 + 简述，逻辑连接词保留。
/// 用于通知表格中「每个命中标的一行」的条件列。
pub fn marked_summary(res: &Value) -> String {
    let details = res.get("details").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let parts: Vec<String> = details.iter().map(|r| {
        let icon = condition_icon(r);
        let detail = r.get("detail").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
            .unwrap_or_else(|| r.get("reason").and_then(|v| v.as_str()).unwrap_or(""));
        format!("{}{}", icon, detail)
    }).collect();
    parts.join(" ｜ ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closes() -> Vec<f64> {
        (0..80).map(|i| 100.0 + (i as f64) * 0.5 + ((i / 5) % 2) as f64 * 2.0).collect()
    }

    #[test]
    fn ma_above_below() {
        let c = closes();
        let cond = json!({"metric":"ma","op":"above","n":5});
        let r = eval_one(&cond, &c);
        assert!(r.get("ok").is_some());
        assert!(r.get("detail").unwrap().as_str().unwrap().contains("MA5"));
        let cond2 = json!({"metric":"ma","op":"below","n":5});
        assert!(eval_one(&cond2, &c).get("ok").is_some());
    }

    #[test]
    fn macd_golden_fields() {
        let c = closes();
        let cond = json!({"metric":"macd","op":"golden"});
        let r = eval_one(&cond, &c);
        assert!(r["detail"].as_str().unwrap().contains("MACD(12,26,9)"));
    }

    #[test]
    fn bias_and_rule_logic() {
        let c = closes();
        let cond = json!({"metric":"bias","op":"gt","n":20,"threshold":1.0});
        let r = eval_one(&cond, &c);
        assert!(r["detail"].as_str().unwrap().contains("BIAS20"));
        let rule = json!({"id":1,"symbol":"000001.SZ","logic":"AND",
            "conditions":[{"metric":"ma","op":"above","n":5,"period":"daily"},
                          {"metric":"bias","op":"gt","n":20,"threshold":0.0,"period":"daily"}]});
        let mut bp = std::collections::BTreeMap::new();
        bp.insert("daily".to_string(), c);
        let rr = evaluate_rule(&rule, &bp);
        assert!(rr.get("summary").unwrap().as_str().unwrap().starts_with("[AND]"));
        assert!(rr.get("hit").is_some());
    }

    // W512：图标方向契约
    #[test]
    fn w512_icon_direction_and_ok() {
        let ok = |op: &str| json!({"ok": true, "op": op});
        assert_eq!(condition_icon(&ok("above")), "✅");
        assert_eq!(condition_icon(&ok("golden")), "✅");
        assert_eq!(condition_icon(&ok("above_zero")), "✅");
        assert_eq!(condition_icon(&ok("gt")), "✅");
        assert_eq!(condition_icon(&ok("below")), "❌");
        assert_eq!(condition_icon(&ok("death")), "❌");
        assert_eq!(condition_icon(&ok("below_zero")), "❌");
        assert_eq!(condition_icon(&ok("lt")), "❌");
        // 不成立一律灰圈（即便方向为看多）
        assert_eq!(condition_icon(&json!({"ok": false, "op": "above"})), "⚪");
        assert_eq!(condition_icon(&json!({"ok": false, "op": "death"})), "⚪");
    }

    #[test]
    fn w512_marked_summary_uses_icons_and_pipe() {
        let res = json!({"logic": "OR", "details": [
            {"ok": true, "op": "above", "detail": "收盘32.10 站上 MA20=26.13", "reason": ""},
            {"ok": false, "op": "golden", "detail": "", "reason": "无K线数据"}
        ]});
        let s = marked_summary(&res);
        assert!(s.contains("✅收盘32.10 站上 MA20=26.13"));
        assert!(s.contains("⚪无K线数据"));
        assert!(s.contains("｜"));
    }
}
