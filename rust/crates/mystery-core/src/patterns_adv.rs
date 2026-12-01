//! mystery-core::patterns_adv —— 高信噪比形态检测原生化（W251 / scan_market 阶段4第1批）。
//!
//! 对齐原版 `mystery/core/patterns_adv.py`（纯函数、零 IO、直接吃 K 线）：
//!   - `detect_bullish_engulfing`  强势反包阳（昨阴今阳 + 吞没 + 放量 + 强势位置）
//!   - `detect_gap`                向上跳空缺口三类（突破/持续/衰竭 + 三日不补）
//!   - `detect_low_ground_volume`  低位地量（回撤≥门闩 + 量能压缩）
//! 供 `run_mystery` 挂入 bd.signal（强势反包阳/向上跳空/缺口类型/低位地量）
//! 与 bd.patterns（明细），是 payload 全字段编排器所需的最底层形态函数。
//!
//! 口径要点：
//!   - Python round() half-even → format!("{:.*}").parse()
//!   - f-string `{:.2f}`/`{:.1f}` → format!("{:.2}")/"{:.1}"
//!   - 常量：VOL_RATIO=1.5 / LOW_RETRACE=0.15 / CONSOLIDATION_RANGE=0.12 /
//!     RALLY_PCT=0.35 / EXHAUST_GAP_PCT=3.0 / GAP_MIN_PCT=1.0 / FILL_CONFIRM_DAYS=3
//!   - _GAP_EPS=1e-6；max/min/mean 直接对浮点序列（输入已去除 NaN）

use serde_json::{json, Value};

const VOL_RATIO: f64 = 1.5;
const LOW_RETRACE: f64 = 0.15;
const CONSOLIDATION_RANGE: f64 = 0.12;
const RALLY_PCT: f64 = 0.35;
const EXHAUST_GAP_PCT: f64 = 3.0;
const GAP_MIN_PCT: f64 = 1.0;
const FILL_CONFIRM_DAYS: usize = 3;
const GAP_EPS: f64 = 1e-6;

/// 一根 K 线（形态检测所需字段）。
#[derive(Debug, Clone, Default)]
pub struct Bar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

impl Bar {
    /// 从 JSON 对象构造（金标 series 元素）。
    pub fn from_json(v: &Value) -> Self {
        Bar {
            open: v.get("open").and_then(|x| x.as_f64()).unwrap_or(0.0),
            high: v.get("high").and_then(|x| x.as_f64()).unwrap_or(0.0),
            low: v.get("low").and_then(|x| x.as_f64()).unwrap_or(0.0),
            close: v.get("close").and_then(|x| x.as_f64()).unwrap_or(0.0),
            volume: v.get("volume").and_then(|x| x.as_f64()).unwrap_or(0.0),
        }
    }
}

/// 从 JSON 数组构造 K 线列表。
pub fn bars_from_json(v: &Value) -> Vec<Bar> {
    v.as_array().map(|a| a.iter().map(Bar::from_json).collect()).unwrap_or_default()
}

/// Python round(x, ndigits) half-even → f64。
fn py_round(x: f64, ndigits: usize) -> f64 {
    format!("{:.*}", ndigits, x).parse::<f64>().unwrap_or(x)
}

/// Python str(float)：整数值补 ".0"（对齐 Python str(1.0)="1.0"）。
fn py_float_str(x: f64) -> String {
    if x.fract() == 0.0 { format!("{:.1}", x) } else { format!("{}", x) }
}

/// `_ma_n(closes, n, idx)`：索引 idx（含）往前 n 根的均值；不足返回 None。
fn ma_n(closes: &[f64], n: usize, idx: usize) -> Option<f64> {
    if idx < n - 1 || closes.len() < n {
        return None;
    }
    let s: f64 = closes[idx - n + 1..=idx].iter().sum();
    Some(s / n as f64)
}

// ---------------------------------------------------------------------------
// detect_bullish_engulfing：强势反包阳
// ---------------------------------------------------------------------------

/// 对齐 `detect_bullish_engulfing`。
pub fn detect_bullish_engulfing(bars: &[Bar]) -> Value {
    if bars.len() < 2 {
        return json!({
            "hit": false, "basic": false,
            "detail": {"原因": "数据不足（需≥2根K线）"},
        });
    }
    let y = &bars[bars.len() - 2];
    let t = &bars[bars.len() - 1];

    let bearish_y = y.close < y.open;
    let bullish_t = t.close > t.open;
    if !(bearish_y && bullish_t) {
        return json!({
            "hit": false, "basic": false,
            "detail": {"原因": "非「昨阴+今阳」组合"},
        });
    }

    let engulf = (t.open <= y.close + GAP_EPS) && (t.close > y.open);
    if !engulf {
        return json!({
            "hit": false, "basic": false,
            "detail": {"原因": "未形成吞没（今开>昨收 或 今收≤昨开）"},
        });
    }

    let cover_high = t.close > y.high + GAP_EPS;
    let vol_confirm = t.volume > y.volume * VOL_RATIO;

    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let ma5 = ma_n(&closes, 5, closes.len() - 1);
    let above_ma5 = ma5.map(|m| t.close >= m - GAP_EPS).unwrap_or(false);
    let hi120 = if closes.len() >= 2 {
        closes[closes.len().saturating_sub(120)..].iter().copied().fold(f64::NEG_INFINITY, f64::max)
    } else {
        t.close
    };
    let price_pos = if hi120 > 0.0 { 1.0 - t.close / hi120 } else { 0.0 };
    let low_pos = price_pos >= LOW_RETRACE;
    let strong_pos = low_pos || above_ma5;
    let hit = vol_confirm && strong_pos;

    json!({
        "hit": hit,
        "basic": true,
        "detail": {
            "昨阴": format!("{:.2}→{:.2}", y.open, y.close),
            "今阳": format!("{:.2}→{:.2}", t.open, t.close),
            "吞没最高价": cover_high,
            "放量确认": vol_confirm,
            "回撤%": py_round(price_pos * 100.0, 1),
            "站上MA5": above_ma5,
            "近期低位": low_pos,
            "强度": if hit { "强势" } else { "弱（缺放量或强势位置）" },
        },
    })
}

// ---------------------------------------------------------------------------
// detect_gap：向上跳空缺口三类
// ---------------------------------------------------------------------------

/// 对齐 `detect_gap`。
pub fn detect_gap(bars: &[Bar]) -> Value {
    if bars.len() < 3 {
        return json!({
            "hit": false, "gap_up": false, "gap_type": Value::Null,
            "gap_magnitude_pct": 0.0, "unfilled_days": 0,
            "detail": {"原因": "数据不足（需≥3根K线）"},
        });
    }

    // 找最近一根「今日开 > 昨高」的向上跳空
    let mut gap_idx: Option<usize> = None;
    for i in (1..bars.len()).rev() {
        if bars[i].open > bars[i - 1].high + GAP_EPS {
            gap_idx = Some(i);
            break;
        }
    }
    let gi = match gap_idx {
        Some(i) => i,
        None => {
            return json!({
                "hit": false, "gap_up": false, "gap_type": Value::Null,
                "gap_magnitude_pct": 0.0, "unfilled_days": 0,
                "detail": {"原因": "近段无向上跳空缺口"},
            });
        }
    };

    let g = &bars[gi];
    let prev = &bars[gi - 1];
    let gap_level = prev.high;
    let gap_mag = if prev.high > 0.0 {
        (g.open - prev.high) / prev.high * 100.0
    } else { 0.0 };

    if gap_mag < GAP_MIN_PCT {
        return json!({
            "hit": false, "gap_up": false, "gap_type": Value::Null,
            "gap_magnitude_pct": py_round(gap_mag, 2), "unfilled_days": 0,
            "detail": {
                "原因": format!("最近跳空幅度 {:.2}% < 闸门 {}%（视为噪声）", gap_mag, py_float_str(GAP_MIN_PCT)),
                "缺口位": py_round(gap_level, 2),
            },
        });
    }

    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();

    // 缺口前语境（取缺口前 40 根，最少 10 根）
    let pre_start = gi.saturating_sub(40);
    let pre = &bars[pre_start..gi];
    let pre_highs: Vec<f64> = pre.iter().map(|b| b.high).collect();
    let pre_lows: Vec<f64> = pre.iter().map(|b| b.low).collect();
    let pre_min_low = pre_lows.iter().copied().fold(f64::INFINITY, f64::min);
    let rng = if !pre_lows.is_empty() && pre_min_low > 0.0 {
        (pre_highs.iter().copied().fold(f64::NEG_INFINITY, f64::max) - pre_min_low) / pre_min_low
    } else { 999.0 };
    let consolidation = rng < CONSOLIDATION_RANGE;

    let mut rally = 0.0;
    if gi >= 21 {
        let base = closes[gi - 21];
        rally = if base > 0.0 { (prev.close - base) / base } else { 0.0 };
    }
    let ma20_prev = ma_n(&closes, 20, gi - 1);
    let uptrend = ma20_prev.map(|m| prev.close > m).unwrap_or(false);

    let gap_type = if consolidation {
        "突破"
    } else if rally >= RALLY_PCT && gap_mag >= EXHAUST_GAP_PCT {
        "衰竭"
    } else if uptrend {
        "持续"
    } else {
        "持续"
    };

    // 三日不补：缺口后 low 始终 > 缺口位
    let mut unfilled = 0usize;
    for b in &bars[gi..] {
        if b.low > gap_level + GAP_EPS {
            unfilled += 1;
        } else {
            break;
        }
    }
    let fill_confirm = unfilled >= FILL_CONFIRM_DAYS;

    json!({
        "hit": true,
        "gap_up": true,
        "gap_type": gap_type,
        "gap_magnitude_pct": py_round(gap_mag, 2),
        "unfilled_days": unfilled,
        "detail": {
            "缺口位": py_round(gap_level, 2),
            "类型": gap_type,
            "跳空幅度%": py_round(gap_mag, 2),
            "横盘前兆": consolidation,
            "前20日涨幅%": py_round(rally * 100.0, 1),
            "站上MA20": uptrend,
            "三日不补": fill_confirm,
            "未补天数": unfilled,
        },
    })
}

// ---------------------------------------------------------------------------
// detect_low_ground_volume：低位地量
// ---------------------------------------------------------------------------

/// 对齐 `detect_low_ground_volume`。
pub fn detect_low_ground_volume(bars: &[Bar]) -> Value {
    if bars.len() < 60 {
        return json!({
            "hit": false, "低位": false, "量能压缩": false,
            "detail": {"原因": "数据不足（需≥60根K线）"},
        });
    }
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let vols: Vec<f64> = bars.iter().map(|b| b.volume).collect();
    let price = closes[closes.len() - 1];
    let hi120 = closes[closes.len().saturating_sub(120)..]
        .iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let price_pos = if hi120 > 0.0 { 1.0 - price / hi120 } else { 0.0 };
    let low = price_pos >= LOW_RETRACE;

    let vol_now = vols[vols.len() - 1];
    let vol_ma20 = vols[vols.len() - 20..].iter().sum::<f64>() / 20.0;
    let vol_ma60 = vols[vols.len() - 60..].iter().sum::<f64>() / 60.0;
    let vol_min20 = vols[vols.len() - 20..].iter().copied().fold(f64::INFINITY, f64::min);
    let is_ground = vol_now <= vol_min20 + GAP_EPS;
    let below_ma = if vol_ma60 > 0.0 { vol_now < 0.5 * vol_ma60 } else { false };
    let shrinking = vol_ma20 < vol_ma60;
    let compression = is_ground && below_ma && shrinking;

    json!({
        "hit": low && compression,
        "低位": low,
        "量能压缩": compression,
        "detail": {
            "回撤%": py_round(price_pos * 100.0, 1),
            "近20日地量": is_ground,
            "量/60日均量": if vol_ma60 > 0.0 { json!(py_round(vol_now / vol_ma60, 2)) } else { Value::Null },
            "MA20<MA60(长期缩量)": shrinking,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insufficient_safe() {
        let b = vec![Bar::default()];
        assert_eq!(detect_bullish_engulfing(&b)["basic"], json!(false));
        assert_eq!(detect_gap(&b)["hit"], json!(false));
        assert_eq!(detect_low_ground_volume(&b)["hit"], json!(false));
    }

    #[test]
    fn engulfing_basic() {
        let bars = vec![
            Bar { open: 10.0, high: 10.2, low: 9.8, close: 9.9, volume: 100.0 },
            Bar { open: 9.9, high: 10.5, low: 9.8, close: 10.4, volume: 200.0 },
        ];
        let r = detect_bullish_engulfing(&bars);
        assert_eq!(r["basic"], json!(true));
    }
}
