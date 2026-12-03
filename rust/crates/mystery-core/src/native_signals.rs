//! mystery-core::native_signals —— W500 缠论买卖点/背驰信号原生化。
//!
//! 替代 Python `czsc_adapter.signal_flags()`（6C 门控层）的 subprocess/快照透传：
//! 直接调用 vendor 的 `czsc-signals`（waditu/czsc 1.0.2，MIT，与生产
//! `_native.abi3.so` 同源）4 个信号函数，产出与生产 Python 一致的
//! `bs_flag` / `divergence` 标签。
//!
//! 口径（复刻 Python `signal_flags`）：
//! - bs_flag：依次调用 cxt_first_buy / cxt_second_bs / cxt_third_bs，
//!   收集 value 首段含「买/卖」且非「任意」的候选，按 三>二>一 取最高结构
//!   （Python `_BS_RANK`），无候选则空串。
//! - divergence：调用 tas_macd_bc_V240307，value 首段含「背驰」则为该标签，
//!   否则空串（V230803 兼容回退在本版恒不触发，see Python W50 注释）。
//!
//! 信号依赖完整历史 K 线（笔的划分依赖更早数据）——截断窗口会改变笔结构，
//! 因此必须喂入全量 bars（生产 fetch_bars 口径）。

use crate::chan::ChanBar;
use czsc_core::analyze::CZSC;
use czsc_core::objects::bar::RawBar;
use czsc_core::objects::signal::Signal;
use czsc_core::objects::freq::Freq;
use czsc_signals::params::ParamView;
use czsc_signals::types::TaCache;
use serde_json::{Value, json};
use std::collections::HashMap;

/// 将 ChanBar → RawBar，构造 CZSC（口径同 chan::build：
/// max_bi_num=50 默认、min_bi_len=7 默认、freq 映射一致）。
fn build_czsc(bars: &[ChanBar], freq: &str) -> CZSC {
    let f = match freq {
        "1w" | "周线" | "W" => Freq::W,
        "1M" | "月线" | "M" => Freq::M,
        "30m" | "F30" => Freq::F30,
        "60m" | "F60" => Freq::F60,
        "15m" | "F15" => Freq::F15,
        "5m" | "F5" => Freq::F5,
        "1m" | "F1" => Freq::F1,
        _ => Freq::D,
    };
    let raw: Vec<RawBar> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| {
            // 与 chan::parse_dt 一致：优先 rfc3339，其次纯日期，兜底 epoch。
            let dt = if let Ok(d) = chrono::DateTime::parse_from_rfc3339(&b.dt) {
                d.with_timezone(&chrono::Utc)
            } else if let Some(d) = chrono::NaiveDate::parse_from_str(
                &b.dt[..b.dt.len().min(10)], "%Y-%m-%d").ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
            {
                d.and_utc()
            } else {
                chrono::DateTime::from_timestamp(0, 0).unwrap()
            };
            RawBar {
                symbol: "SYMBOL".into(),
                dt,
                freq: f,
                id: i as i32,
                open: b.open,
                close: b.close,
                high: b.high,
                low: b.low,
                vol: b.vol,
                amount: b.amount,
            }
        })
        .collect();
    CZSC::new(raw, 50, 7)
}

/// 信号 value 首段（v1），对齐 Python `str(s.value).split("_", 1)[0]`。
fn v1(sigs: &[Signal]) -> String {
    let full = sigs.first().map(|s| s.value()).unwrap_or_default();
    full.split('_').next().unwrap_or("").to_string()
}

/// Python `_BS_RANK`：三(3) > 二(2) > 一(1)。
fn bs_rank(tok: &str) -> i32 {
    match tok.chars().next() {
        Some('三') => 3,
        Some('二') => 2,
        Some('一') => 1,
        _ => 0,
    }
}

/// 计算单个 freq 的 (bs_flag, divergence)。
///
/// 参数与生产 `czsc_adapter.signal_flags` 完全一致：
/// - first: {di:1}
/// - second: {di:1, big_gap_factor:0.95, window:8}
/// - third: {di:1, window:8, bm:20, fast:5, slow:20, vols_ma:5}
/// - div: {}
pub fn signal_flags(bars: &[ChanBar], freq: &str) -> (String, String) {
    if bars.len() < 30 {
        return (String::new(), String::new());
    }
    let c = build_czsc(bars, freq);
    let mut cache = TaCache::new();

    let p1: HashMap<String, Value> = [("di".into(), json!(1))].into_iter().collect();
    let p2: HashMap<String, Value> = [
        ("di".into(), json!(1)),
        ("big_gap_factor".into(), json!(0.95)),
        ("window".into(), json!(8)),
    ]
    .into_iter()
    .collect();
    let p3: HashMap<String, Value> = [
        ("di".into(), json!(1)),
        ("window".into(), json!(8)),
        ("bm".into(), json!(20)),
        ("fast".into(), json!(5)),
        ("slow".into(), json!(20)),
        ("vols_ma".into(), json!(5)),
    ]
    .into_iter()
    .collect();
    let p4: HashMap<String, Value> = HashMap::new();

    // bs_flag：收集候选，按 三>二>一 取最高（Python W41 #9）。
    let mut cands: Vec<String> = Vec::new();
    // 注意：4 个信号共享同一个 TaCache（对齐 Python 每次 call_signal 独立构造，
    // 但缓存键互斥，共享无副作用）。
    let sigs_list = [
        czsc_signals::cxt::cxt_first_buy_v221126(&c, &ParamView::new(&p1), &mut cache),
        czsc_signals::cxt::cxt_second_bs_v240524(&c, &ParamView::new(&p2), &mut cache),
        czsc_signals::cxt::cxt_third_bs_v230319(&c, &ParamView::new(&p3), &mut cache),
    ];
    for sigs in &sigs_list {
        let tok = v1(sigs);
        if (tok.contains('买') || tok.contains('卖'))
            && tok != "任意"
            && !cands.iter().any(|x| x == &tok)
        {
            cands.push(tok);
        }
    }
    let bs = cands
        .into_iter()
        .max_by_key(|t| bs_rank(t))
        .unwrap_or_default();

    // divergence：tas_macd_bc 首段含「背驰」。
    let div_sigs = czsc_signals::tas::tas_macd_bc_v240307(&c, &ParamView::new(&p4), &mut cache);
    let dt = v1(&div_sigs);
    let div = if dt.contains("背驰") { dt } else { String::new() };

    (bs, div)
}

/// 便捷：产出 Python `chan_signals` 契约的 JSON：
/// `{"1d":{"bs_flag":...,"divergence":...},"1w":{...}}`。
pub fn chan_signals_json(daily: &[ChanBar], weekly: &[ChanBar]) -> Value {
    let (dbs, ddiv) = signal_flags(daily, "1d");
    let (wbs, wdiv) = signal_flags(weekly, "1w");
    json!({
        "1d": {"bs_flag": dbs, "divergence": ddiv},
        "1w": {"bs_flag": wbs, "divergence": wdiv},
    })
}
