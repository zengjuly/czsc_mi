//! mystery-server::native_accum —— W233 个股详情吸筹研判原生实现。
//! 移植原版 mystery.core.accumulation.accumulation_from_result（纯函数，只读推导），
//! 口径逐字对齐：LOW_RETRACE=0.15、_grade 四层打分、_LEVEL_CN、证据链、结论。

use serde_json::{json, Value};

const LOW_RETRACE: f64 = 0.15;

fn level_cn(level: &str) -> &'static str {
    match level {
        "strong" => "强吸筹", "medium" => "疑似吸筹", "weak" => "观察",
        "none" => "非吸筹", "unknown" => "数据不足", _ => "非吸筹",
    }
}

fn grade(low: bool, flat: bool, vol_state: &str, amp_low: bool, stage: &str,
         chip_low: bool, turnover: Option<f64>, distrib: bool, rally: bool,
         above_year: Option<bool>) -> &'static str {
    if distrib || rally { return "none"; }
    let mut score = 0;
    if low { score += 30; }
    if flat { score += 15; }
    if vol_state == "缩量沉淀" || vol_state == "温和放量" { score += 25; }
    else if vol_state == "极度缩量" { score += 12; }
    if amp_low { score += 8; }
    match stage { "吸筹" => score += 20, "打压吸筹" => score += 12, "洗盘" => score += 8, _ => {} }
    if chip_low { score += 20; }
    if let Some(t) = turnover { if t < 2.0 { score += 8; } else if (3.0..=5.0).contains(&t) { score += 8; } }
    let strong_ok = low && flat && (vol_state == "缩量沉淀" || vol_state == "温和放量") && above_year != Some(false);
    if score >= 75 && strong_ok { return "strong"; }
    if score >= 75 && low && flat && above_year == Some(false) { return "medium"; }
    if score >= 45 { return "medium"; }
    if score >= 20 { return "weak"; }
    "none"
}

fn as_f64(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// 对齐 accumulation_from_result(d, name=...)。
pub fn accumulation_from_result(d: &Value, name: &str) -> Value {
    let m = d.get("mystery").cloned().unwrap_or(json!({}));
    let stg = m.get("stage").and_then(|x| x.get("stage")).and_then(|x| x.as_str())
        .filter(|s| !s.is_empty()).unwrap_or("未知").to_string();
    let chip_low = d.get("chip_low").and_then(|x| x.as_bool()).unwrap_or(false)
        && !d.get("chip_low_unknown").and_then(|x| x.as_bool()).unwrap_or(false);
    let turn_f = as_f64(d.get("turnover_20"));
    let price = as_f64(d.get("price"));
    let hi120 = as_f64(d.get("high_120"));
    let retrace = match (price, hi120) {
        (Some(p), Some(h)) if h != 0.0 => Some(((1.0 - p / h) * 10000.0).round() / 10000.0),
        _ => None,
    };
    let low = retrace.map(|r| r >= LOW_RETRACE).unwrap_or(false) || chip_low;
    let from_none = m.get("signal").cloned().unwrap_or(json!({}));
    let above_year = match from_none.get("年线滤网") {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    };
    let flat = stg == "吸筹" || stg == "震荡";
    let amp_low = stg == "吸筹";
    let distrib = stg == "派发";
    let rally = stg == "拉升" || stg == "派发";
    let level = grade(low, flat, "常量", amp_low, &stg, chip_low, turn_f, distrib, rally, above_year);

    let mut ev: Vec<String> = Vec::new();
    if low {
        if let Some(r) = retrace {
            ev.push(format!("低位：回撤{:.1}%", r * 100.0));
        } else {
            ev.push("低位：筹码低位共振".into());
        }
    }
    if chip_low { ev.push("筹码低位（缩量+低位双门闩成立）".into()); }
    if d.get("chip_quiet").and_then(|x| x.as_bool()).unwrap_or(false) { ev.push("⚠ 高位缩量（chip_quiet），不计吸筹".into()); }
    if d.get("chip_low_unknown").and_then(|x| x.as_bool()).unwrap_or(false) { ev.push("⚠ 换手数据缺失，禁止判定低换手".into()); }
    if let Some(t) = turn_f { ev.push(format!("近20日均换手{:.2}%", t)); }
    if stg != "未知" { ev.push(format!("阶段：{}", stg)); }
    match above_year {
        Some(false) => ev.push("⚠ 跌破年线：按严格大盘腿降级，仅作观察".into()),
        Some(true) => ev.push("站上年线".into()),
        None => {}
    }
    if from_none.get("低位地量").and_then(|x| x.as_bool()).unwrap_or(false) { ev.push("低位地量（量能压缩）".into()); }
    if from_none.get("强势反包阳").and_then(|x| x.as_bool()).unwrap_or(false) { ev.push("强势反包阳（打压吸筹后收复）".into()); }
    if distrib { ev.push("⚠ 派发特征，排除吸筹".into()); }

    let mut concl = if distrib {
        "非吸筹（疑似派发，注意回避）".to_string()
    } else if level != "none" {
        format!("{}：按原论属观察区间，非买点，需等放量突破确认", level_cn(level))
    } else {
        "非吸筹（已启动或证据不足）".to_string()
    };
    if above_year == Some(false) && level != "none" { concl.push_str("（当前跌破年线，已降级）"); }

    let nm = if !name.is_empty() { name.to_string() }
        else { d.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string() };
    json!({
        "name": nm,
        "period": "result",
        "level": level,
        "level_cn": level_cn(level),
        "score": 0,
        "stage": stg,
        "chip_low": chip_low,
        "date": d.get("trade_date").and_then(|x| x.as_str()).unwrap_or(""),
        "close": price,
        "retrace_pct": retrace.map(|r| ((r * 100.0) * 100.0).round() / 100.0),
        "near_low": low,
        "above_year": above_year,
        "vol_trend": Value::Null,
        "vol_state": "未知",
        "chg_20d": Value::Null,
        "amp20": Value::Null,
        "turnover_20": turn_f,
        "evidence": ev,
        "conclusion": concl,
        "has_data": stg != "未知" || chip_low || turn_f.is_some() || retrace.is_some(),
    })
}

/// 把 accumulation 挂到 payload（对齐 stock_detail_panel.py cmd_enrich）。
pub fn enrich(payload: &Value) -> Value {
    let mut p = payload.clone();
    let name = p.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string();
    let acc = accumulation_from_result(&p, &name);
    p["accumulation"] = acc;
    p
}
