//! W489 全 payload 编排器对拍：analyze_payload vs Python analyze_one_stock 金标。
use mystery_core::analyze_payload::{assemble_payload, Bar, PayloadInput};
use serde_json::Value;

const GOLD: &str = include_str!("fixtures/w489_full_payload_gold.json");

fn bars_from(v: &Value) -> Vec<Bar> {
    v.as_array().unwrap().iter().map(|r| Bar {
        date: r["date"].as_str().unwrap_or("").to_string(),
        open: r["open"].as_f64().unwrap_or(0.0),
        high: r["high"].as_f64().unwrap_or(0.0),
        low: r["low"].as_f64().unwrap_or(0.0),
        close: r["close"].as_f64().unwrap_or(0.0),
        volume: r["volume"].as_f64().unwrap_or(0.0),
        amount: r["amount"].as_f64().unwrap_or(0.0),
        turn: r["turn"].as_f64().unwrap_or(0.0),
        pct_chg: r["pct_chg"].as_f64().unwrap_or(0.0),
    }).collect()
}

/// 递归逐字段对比，浮点 1e-6 容差。返回差异路径列表。
fn diff(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0));
            if (x - y).abs() > 1e-6 {
                out.push(format!("{}: {} != {}", path, x, y));
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            let mut keys: Vec<_> = x.keys().chain(y.keys()).collect();
            keys.sort(); keys.dedup();
            for k in keys {
                match (x.get(k), y.get(k)) {
                    (Some(xv), Some(yv)) => diff(xv, yv, &format!("{}.{}", path, k), out),
                    (Some(_), None) => out.push(format!("{}.{} extra in actual", path, k)),
                    (None, Some(_)) => out.push(format!("{}.{} missing in actual", path, k)),
                    _ => {}
                }
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                out.push(format!("{}: len {} != {}", path, x.len(), y.len()));
                return;
            }
            for (i, (xv, yv)) in x.iter().zip(y.iter()).enumerate() {
                diff(xv, yv, &format!("{}[{}]", path, i), out);
            }
        }
        _ => {
            if a != b {
                out.push(format!("{}: {} != {}", path, a, b));
            }
        }
    }
}

#[test]
fn w489_mystery_sections_match_gold() {
    let fx: Value = serde_json::from_str(GOLD).unwrap();
    let mut all_diffs = Vec::new();
    for sym in ["600312.SH", "300436.SZ", "600519.SH", "000690.SZ", "920839.BJ"] {
        let item = &fx["symbols"][sym];
        let bars = bars_from(&item["bars"]);
        let idx = bars_from(&fx["index"]);
        let payload_gold = &item["payload"];

        let input = PayloadInput {
            symbol: sym.to_string(),
            name: payload_gold["name"].as_str().unwrap_or("").to_string(),
            bars,
            index: idx,
            industry_name: payload_gold["sector"]["行业名称"].as_str().unwrap_or("").to_string(),
            industry_score: payload_gold["sector"]["行业趋势分"].as_f64(),
            industry_up: payload_gold["sector"]["行业趋势"].as_bool(),
            financial: payload_gold["financial"].clone(),
            macd: payload_gold["macd"].clone(),
            chan_signals: Some(payload_gold["chan"].clone()),
            yl_filter: None,
            include_detail: true,
        };
        let actual = assemble_payload(&input);

        // 逐区对比已实现的区
        for sec in ["signal", "resonance", "main_wave", "checklist8", "platform", "vap_atr", "patterns", "technical", "stage"] {
            let mut d = Vec::new();
            diff(&actual["mystery"][sec], &payload_gold["mystery"][sec],
                 &format!("{}.mystery.{}", sym, sec), &mut d);
            println!("[{}] {} diffs: {}", sym, sec, d.len());
            for x in d.iter().take(12) { println!("    {}", x); }
            all_diffs.extend(d);
        }
        // candlestick 区
        let mut dc = Vec::new();
        diff(&actual["candlestick"], &payload_gold["candlestick"],
             &format!("{}.candlestick", sym), &mut dc);
        println!("[{}] candlestick diffs: {}", sym, dc.len());
        for x in dc.iter().take(12) { println!("    {}", x); }
        all_diffs.extend(dc);
        // chan 区（1d/1w 各 16 字段）
        let mut dch = Vec::new();
        diff(&actual["chan"], &payload_gold["chan"],
             &format!("{}.chan", sym), &mut dch);
        println!("[{}] chan diffs: {}", sym, dch.len());
        for x in dch.iter().take(20) { println!("    {}", x); }
        all_diffs.extend(dch);
        // 顶层标量字段
        for k in ["score","advice","true_resonance","turnover_20","high_120",
                  "rule_ver","czsc_ver","bars_fingerprint","above_5w","price"] {
            let mut dk = Vec::new();
            diff(&actual[k], &payload_gold[k], &format!("{}.{}", sym, k), &mut dk);
            if !dk.is_empty() {
                println!("[{}] {} diffs: {}", sym, k, dk.len());
                for x in dk.iter().take(6) { println!("    {}", x); }
                all_diffs.extend(dk);
            }
        }
    }
    assert!(all_diffs.is_empty(), "total diffs: {}", all_diffs.len());
}

