//! mystery-server::analysis —— 用 mystery-core 对真实 K 线做实时分析（M3）。
//! 复用 M2a 指标层 / M2c 展示层，输出前端看板所需 JSON。

use mystery_core::display::{self, DailyBars};
use mystery_core::indicators::{enrich, Inputs};
use serde_json::{json, Value};

use crate::data::RowSet;

fn last_opt(v: &[Option<f64>]) -> Option<f64> {
    v.last().copied().flatten()
}

fn col_f64(rs: &RowSet, key: &str) -> Vec<f64> {
    rs.rows.iter().map(|r| rs.f64_at(r, key).unwrap_or(f64::NAN)).collect()
}

/// 从 RowSet 构造分析输入（日 K）。
/// code: "sh.000001" → 平台判定用纯数字 "000001"（主板）。
pub fn analyze_daily(rs: &RowSet, code: &str) -> Result<Value, String> {
    if rs.rows.len() < 30 {
        return Err(format!("insufficient bars: {}", rs.rows.len()));
    }
    let close = col_f64(rs, "close");
    let open = col_f64(rs, "open");
    let high = col_f64(rs, "high");
    let low = col_f64(rs, "low");
    let volume = col_f64(rs, "volume");
    let mut turnover = col_f64(rs, "turn");
    if turnover.len() != close.len() || turnover.iter().all(|x| !x.is_finite() || *x == 0.0) {
        turnover = vec![0.0; close.len()];
    }
    let n = close.len();
    // W565：板块K线(sector_bars)日期列名为 trade_date，个股/指数为 date。
    // 兼容两种列名，修复完整研判中「板块分析日期为空、与个股/指数不对齐」的问题。
    let date_last = rs.str_at(&rs.rows[n - 1], "date")
        .or_else(|| rs.str_at(&rs.rows[n - 1], "trade_date"))
        .unwrap_or_default();

    // ---- M2a 指标层 ----
    let out = enrich(&Inputs {
        close: close.clone(), high: high.clone(), low: low.clone(),
        volume: volume.clone(), turnover: turnover.clone(),
    });
    let ma = |k: &str| out.column(k).and_then(last_opt);
    let macd_info = match (ma("MACD"), ma("MACD_Signal"), ma("MACD_Histogram"), ma("MACD_信号")) {
        (Some(d), Some(s), Some(h), sig) => json!({
            "dif": r2(d), "dea": r2(s), "hist": r2(h),
            "signal": sig.map(|x| x as i64).unwrap_or(0),
        }),
        _ => json!({"dif": null, "dea": null, "hist": null, "signal": 0}),
    };
    let indicators = json!({
        "MA5": ma("MA5").map(r2), "MA10": ma("MA10").map(r2),
        "MA20": ma("MA20").map(r2), "MA60": ma("MA60").map(r2),
        "MA250": ma("MA250").map(r2),
        "均线排列": ma("均线排列").map(|x| x as i64).unwrap_or(0),
        "多头排列强度": ma("多头排列强度").map(r2),
        "均线信号": ma("均线信号").map(|x| x as i64).unwrap_or(0),
        "量比": ma("量比").map(r3),
        "RSI": ma("RSI").map(r2),
        "价格变化率5日": ma("价格变化率5日").map(r4),
        "MACD": macd_info,
    });

    // ---- M2c 展示层 ----
    let bars = DailyBars { close, open, high, low, volume, turnover };
    let plat = display::analyze_platform(&bars, code);
    let stage = display::analyze_stage(&bars, code);
    let platform = json!({
        "POC": plat.poc, "上轨": plat.upper, "下轨": plat.lower,
        "ATR": plat.atr, "突破信号": plat.breakout,
        "自适应周期": plat.adaptive_n, "atr_m": plat.atr_m, "k": plat.k,
    });
    let stage_info = json!({
        "阶段": stage.stage, "置信度": stage.confidence,
        "价趋势20": stage.price_trend_20, "价趋势5": stage.price_trend_5,
        "量趋势": stage.vol_trend, "振幅20": stage.amplitude_20,
        "筹码峰位移20": stage.poc_slope_20, "筹码峰位移60": stage.poc_slope_60,
        "近高位": stage.near_top, "近低位": stage.near_bottom,
    });

    Ok(json!({
        "code": code,
        "date": date_last,
        "n_bars": n,
        "最新价": r2(bars.close[n - 1]),
        "indicators": indicators,
        "platform": platform,
        "stage": stage_info,
    }))
}

fn r2(x: f64) -> f64 { (x * 100.0).round() / 100.0 }
fn r3(x: f64) -> f64 { (x * 1000.0).round() / 1000.0 }
fn r4(x: f64) -> f64 { (x * 10000.0).round() / 10000.0 }
