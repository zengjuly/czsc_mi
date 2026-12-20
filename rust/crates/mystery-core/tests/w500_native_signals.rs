//! W500：bs_flag/divergence 原生化对拍。
//!
//! 用金标 5 股完整历史 K 线，chan_signals=None 触发 Rust 原生信号计算
//! （vendor czsc-signals 1.0.2），断言 chan 区 bs_flag/divergence 与
//! Python 生产快照（金标）逐字段一致。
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

#[test]
fn w500_native_signals_match_gold() {
    let fx: Value = serde_json::from_str(GOLD).unwrap();
    let mut checked = 0;
    for sym in ["600312.SH", "300436.SZ", "600519.SH", "000690.SZ", "920839.BJ"] {
        let item = &fx["symbols"][sym];
        let input = PayloadInput {
            symbol: sym.to_string(),
            name: item["payload"]["name"].as_str().unwrap_or("").to_string(),
            bars: bars_from(&item["bars"]),
            index: bars_from(&fx["index"]),
            industry_name: item["payload"]["sector"]["行业名称"].as_str().unwrap_or("").to_string(),
            industry_score: item["payload"]["sector"]["行业趋势分"].as_f64(),
            industry_up: item["payload"]["sector"]["行业趋势"].as_bool(),
            financial: item["payload"]["financial"].clone(),
            macd: item["payload"]["macd"].clone(),
            chan_signals: None, // 触发原生计算
            yl_filter: None,
            include_detail: true,
        };
        let actual = assemble_payload(&input);
        let gold = &item["payload"]["chan"];
        for freq in ["1d", "1w"] {
            for key in ["bs_flag", "divergence"] {
                let a = actual["chan"][freq][key].as_str().unwrap_or("");
                let e = gold[freq][key].as_str().unwrap_or("");
                assert_eq!(a, e, "{} chan.{}.{} 原生计算与金标不一致", sym, freq, key);
                checked += 1;
            }
        }
        println!("[{}] 1d bs={} div={} | 1w bs={} div={}", sym,
            actual["chan"]["1d"]["bs_flag"].as_str().unwrap_or(""),
            actual["chan"]["1d"]["divergence"].as_str().unwrap_or(""),
            actual["chan"]["1w"]["bs_flag"].as_str().unwrap_or(""),
            actual["chan"]["1w"]["divergence"].as_str().unwrap_or(""));
    }
    assert_eq!(checked, 20, "5 股 × 2 freq × 2 字段");
}
