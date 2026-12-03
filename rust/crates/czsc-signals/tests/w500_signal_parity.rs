//! W500：vendor 的 czsc-signals 与生产 czsc 1.0.2 `_native.abi3.so` 信号对拍。
//!
//! 用金标 600312.SH 250 根日 K 构造 CZSC，调用 4 个信号函数，验证输出 value
//! 与生产 Python czsc_adapter.signal_flags 调用结果一致。
//! 生产真值（2026-12-03 实测）：
//!   cxt_first_buy_V221126  -> 其他
//!   cxt_second_bs_V240524  -> 其他
//!   cxt_third_bs_V230319   -> 其他
//!   tas_macd_bc_V240307    -> 顶背驰_第2次_任意_0

use chrono::{NaiveDate, TimeZone, Utc};
use czsc_core::analyze::CZSC;
use czsc_core::objects::bar::RawBar;
use czsc_core::objects::freq::Freq;
use czsc_signals::params::ParamView;
use czsc_signals::types::TaCache;
use serde_json::{Value, json};
use std::collections::HashMap;

fn load_bars() -> Vec<RawBar> {
    let json: Vec<Value> =
        serde_json::from_str(include_str!("w500_bars_600312.json")).unwrap();
    json.iter()
        .enumerate()
        .map(|(i, b)| {
            let d = NaiveDate::parse_from_str(b["dt"].as_str().unwrap(), "%Y-%m-%d").unwrap();
            RawBar {
                symbol: "600312.SH".into(),
                dt: Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap()),
                freq: Freq::D,
                id: i as i32,
                open: b["open"].as_f64().unwrap(),
                close: b["close"].as_f64().unwrap(),
                high: b["high"].as_f64().unwrap(),
                low: b["low"].as_f64().unwrap(),
                vol: b["volume"].as_f64().unwrap(),
                amount: b["amount"].as_f64().unwrap(),
            }
        })
        .collect()
}

fn first_value(sigs: &[czsc_core::objects::signal::Signal]) -> String {
    sigs.first()
        .map(|s| s.value())
        .unwrap_or_default()
        .split('_')
        .next()
        .unwrap_or("")
        .to_string()
}

#[test]
fn w500_signals_match_production_python() {
    let raw = load_bars();
    let c = CZSC::new(raw, 50, 7);
    assert_eq!(c.bi_list.len(), 12, "笔数应与生产 Python 一致");
    assert_eq!(c.bars_raw.len(), 235, "CZSC 内部去重后与生产 Python 一致");

    let mut cache = TaCache::new();

    let p1: HashMap<String, Value> = [("di".into(), json_num(1))].into_iter().collect();
    let v1 = czsc_signals::cxt::cxt_first_buy_v221126(
        &c,
        &ParamView::new(&p1),
        &mut cache,
    );
    assert_eq!(first_value(&v1), "其他", "一买应与生产一致");

    let p2: HashMap<String, Value> = [
        ("di".into(), json_num(1)),
        ("big_gap_factor".into(), json!(0.95)),
        ("window".into(), json_num(8)),
    ]
    .into_iter()
    .collect();
    let v2 = czsc_signals::cxt::cxt_second_bs_v240524(
        &c,
        &ParamView::new(&p2),
        &mut cache,
    );
    assert_eq!(first_value(&v2), "其他", "二买应与生产一致");

    let p3: HashMap<String, Value> = [
        ("di".into(), json_num(1)),
        ("window".into(), json_num(8)),
        ("bm".into(), json_num(20)),
        ("fast".into(), json_num(5)),
        ("slow".into(), json_num(20)),
        ("vols_ma".into(), json_num(5)),
    ]
    .into_iter()
    .collect();
    let v3 = czsc_signals::cxt::cxt_third_bs_v230319(
        &c,
        &ParamView::new(&p3),
        &mut cache,
    );
    assert_eq!(first_value(&v3), "其他", "三买应与生产一致");

    let p4: HashMap<String, Value> = HashMap::new();
    let v4 = czsc_signals::tas::tas_macd_bc_v240307(
        &c,
        &ParamView::new(&p4),
        &mut cache,
    );
    let full = v4.first().map(|s| s.value()).unwrap_or_default();
    assert_eq!(first_value(&v4), "顶背驰", "背驰应与生产一致");
    assert_eq!(full, "顶背驰_第2次_任意_0", "背驰完整 value 应与生产一致");
}

fn json_num(n: u64) -> Value {
    Value::Number(n.into())
}
