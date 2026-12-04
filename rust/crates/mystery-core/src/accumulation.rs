//! mystery-core::accumulation —— 裸 K 线吸筹研判（W506，指数/板块通用）。
//!
//! 逐字复刻原版 `mystery/core/accumulation.py::analyze_accumulation`（W86）
//! 的纯价格+量能口径（零 IO）。原 `mystery-server::native_accum` 是「基于个股
//! payload 的 result 推导」，与本模块「基于裸 K 线」是两套不同入口；指数/板块
//! 研判走本模块（对齐 `analyze_index` / `analyze_sector` 的 acc 字段）。
//!
//! 关键口径（与 Python 严格一致）：
//! - `_series` 对 close/volume/high/low 各自独立过滤 `f==f && f>0`（NaN/非正跳过），
//!   故四条序列长度可不同、位置错开；dates 取全部原始行，不过滤。
//! - 位置判据用「区间相对位置」：retrace=round(1-price/hi,4)；pos=(price-lo)/span；
//!   near_top=pos>=0.85 / near_low=pos<=0.20；low=(retrace>=0.15)||near_low。
//! - 量能：近5均量 / 前20均量（vols[-25:-5]），<0.5 极度缩量 / <0.9 缩量沉淀 /
//!   <=1.1 常量 / <=1.5 温和放量 / >1.5 明显放量；vol_up = vol_trend>1.1。
//! - 年线：len(closes)>=250 时 ma250=sum(closes[-250:])/250，above_year=price>ma250。
//! - amp20：近20 (max high - min low)/近20均close，round 4；amp_low = amp20<0.20。
//! - 阶段纯价格推断（仅在 stage 未注入时）；_grade 四层打分 + 年线降级护栏。
//! - 舍入统一 py_round（format! 半进位偶，与 Python round 一致）。

use serde_json::{json, Value};

const LOW_RETRACE: f64 = 0.15;
const VOL_SHRINK: f64 = 0.90;
const VOL_MILD_EXPAND: f64 = 1.10;
const VOL_HEAVY: f64 = 1.50;
const FLAT_BAND: f64 = 0.05;
const AMP_LOW: f64 = 0.20;

/// 裸 K 线最小字段（对齐 analyze_payload::Bar 的 OHLCV + date）。
#[derive(Debug, Clone, Default)]
pub struct AccumBar {
    pub date: String,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

fn py_round(x: f64, n: usize) -> f64 {
    if !x.is_finite() { return x; }
    format!("{:.*}", n, x).parse::<f64>().unwrap_or(x)
}

fn level_cn(level: &str) -> &'static str {
    match level {
        "strong" => "强吸筹", "medium" => "疑似吸筹", "weak" => "观察",
        "none" => "非吸筹", _ => "数据不足",
    }
}

/// 独立正有限过滤（对齐 Python `_series`：`f==f and f>0`）。
fn pos_series(bars: &[AccumBar], key: fn(&AccumBar) -> f64) -> Vec<f64> {
    bars.iter().map(key).filter(|v| v.is_finite() && *v > 0.0).collect()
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
    if let Some(t) = turnover {
        if t < 2.0 { score += 8; } else if (3.0..=5.0).contains(&t) { score += 8; }
    }
    let strong_ok = low && flat
        && (vol_state == "缩量沉淀" || vol_state == "温和放量")
        && above_year != Some(false);
    if score >= 75 && strong_ok { return "strong"; }
    if score >= 75 && low && flat && above_year == Some(false) { return "medium"; }
    if score >= 45 { return "medium"; }
    if score >= 20 { return "weak"; }
    "none"
}

/// Python float 的展示串（整数补 `.0`，对齐 f-string `{x}`）。
fn py_float_str(v: f64) -> String {
    if v.fract() == 0.0 { format!("{:.1}", v) } else { format!("{}", v) }
}

/// 基于裸 K 线的吸筹研判（指数/板块/个股通用；本工作包仅指数/板块调用，
/// stage/chip_low/turnover_20 均传 None）。输出字段与 Python dict 严格对齐。
pub fn analyze_accumulation(bars: &[AccumBar], period: &str, lookback: usize,
                            stage: Option<&str>, chip_low: Option<bool>,
                            turnover_20: Option<f64>, name: &str) -> Value {
    let mut base = json!({
        "name": name, "period": period, "level": "unknown",
        "level_cn": "数据不足", "score": 0,
        "stage": stage.unwrap_or("未知"), "chip_low": chip_low.unwrap_or(false),
        "date": "", "close": null, "retrace_pct": null,
        "near_low": false, "above_year": null, "vol_trend": null,
        "vol_state": "未知", "chg_20d": null, "amp20": null,
        "turnover_20": turnover_20,
        "evidence": [], "conclusion": "数据不足，无法研判", "has_data": false,
    });
    if bars.len() < 30 { return base; }
    let closes = pos_series(bars, |b| b.close);
    let vols = pos_series(bars, |b| b.volume);
    let highs = pos_series(bars, |b| b.high);
    let lows = pos_series(bars, |b| b.low);
    if closes.len() < 30 { return base; }

    let win = closes.len().min(120.max(lookback));
    let c = &closes[closes.len() - win..];
    let price = closes[closes.len() - 1];
    let hi = c.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let lo = c.iter().copied().fold(f64::INFINITY, f64::min);
    let retrace = if hi > 0.0 { Some(py_round(1.0 - price / hi, 4)) } else { None };
    let span = hi - lo;
    let pos = if span > 1e-9 { Some((price - lo) / span) } else { None };
    let near_top = pos.map(|p| p >= 0.85).unwrap_or(false);
    let near_low = pos.map(|p| p <= 0.20).unwrap_or(false);
    let low = retrace.map(|r| r >= LOW_RETRACE).unwrap_or(false) || near_low;

    let mut above_year: Option<bool> = None;
    if closes.len() >= 250 {
        let ma250: f64 = closes[closes.len() - 250..].iter().sum::<f64>() / 250.0;
        if ma250 > 0.0 { above_year = Some(price > ma250); }
    }

    let t20 = if closes.len() >= 21 {
        let base_v = closes[closes.len() - 21];
        if base_v != 0.0 { Some((price - base_v) / base_v) } else { None }
    } else { None };
    let flat = t20.map(|t| t.abs() <= FLAT_BAND).unwrap_or(false);
    let chg20 = t20.map(|t| py_round(t * 100.0, 2));

    let mut vol_trend: Option<f64> = None;
    let mut vol_state = "未知";
    if vols.len() >= 25 {
        let v_recent: f64 = vols[vols.len() - 5..].iter().sum::<f64>() / 5.0;
        let v_prev: f64 = vols[vols.len() - 25..vols.len() - 5].iter().sum::<f64>() / 20.0;
        if v_prev > 0.0 {
            let vt = py_round(v_recent / v_prev, 3);
            vol_trend = Some(vt);
            vol_state = if vt < 0.5 { "极度缩量" }
                else if vt < VOL_SHRINK { "缩量沉淀" }
                else if vt <= VOL_MILD_EXPAND { "常量" }
                else if vt <= VOL_HEAVY { "温和放量" }
                else { "明显放量" };
        }
    }
    let vol_up = vol_trend.map(|v| v > VOL_MILD_EXPAND).unwrap_or(false);

    let mut amp20: Option<f64> = None;
    if closes.len() >= 20 && highs.len() >= 20 && lows.len() >= 20 {
        let hh = highs[highs.len() - 20..].iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let ll = lows[lows.len() - 20..].iter().copied().fold(f64::INFINITY, f64::min);
        let avg: f64 = closes[closes.len() - 20..].iter().sum::<f64>() / 20.0;
        if avg > 0.0 { amp20 = Some(py_round((hh - ll) / avg, 4)); }
    }
    let amp_low = amp20.map(|a| a < AMP_LOW).unwrap_or(false);

    let mut stg = stage.unwrap_or("未知").to_string();
    if stg == "未知" {
        if near_top && vol_up && t20.map(|t| t < 0.05).unwrap_or(false) {
            stg = "派发".into();
        } else if near_top && t20.map(|t| t < -0.03).unwrap_or(false) && vol_up {
            stg = "派发".into();
        } else if t20.map(|t| t > 0.08).unwrap_or(false) {
            stg = "拉升".into();
        } else if flat && vol_up && low {
            stg = "吸筹".into();
        } else if low && t20.map(|t| t < -0.03).unwrap_or(false) && vol_up {
            stg = "打压吸筹".into();
        } else if flat && amp_low {
            stg = "震荡".into();
        }
    }
    let distrib = stg == "派发";
    let rally = stg == "拉升" || stg == "派发";
    let level = grade(low, flat, vol_state, amp_low, &stg,
                      chip_low.unwrap_or(false), turnover_20, distrib, rally, above_year);

    let mut ev: Vec<String> = Vec::new();
    if low {
        let r = retrace.unwrap_or(0.0);
        ev.push(format!("低位：较近{}根高点回撤{:.1}%", win, r * 100.0));
    } else if near_top {
        ev.push("高位：贴近区间上沿".into());
    }
    if flat {
        ev.push(format!("横盘：20日涨跌{:+.1}%", chg20.unwrap_or(0.0)));
    }
    if matches!(vol_state, "缩量沉淀" | "极度缩量" | "温和放量" | "明显放量" | "常量") {
        ev.push(format!("{}：量比{}", vol_state,
                        vol_trend.map(py_float_str).unwrap_or_else(|| "None".into())));
    }
    if amp_low {
        ev.push(format!("低波动：20日振幅{:.1}%", amp20.unwrap_or(0.0) * 100.0));
    }
    if stg != "未知" { ev.push(format!("阶段：{}", stg)); }
    if chip_low.unwrap_or(false) { ev.push("筹码低位共振（缩量+低位）".into()); }
    if let Some(t) = turnover_20 {
        if t < 2.0 { ev.push(format!("换手{:.2}%：缩量沉淀", t)); }
        else if (3.0..=5.0).contains(&t) { ev.push(format!("换手{:.2}%：吸筹区", t)); }
    }
    if above_year == Some(false) {
        ev.push("⚠ 跌破年线：按严格大盘腿降级，仅作观察".into());
    } else if above_year == Some(true) {
        ev.push("站上年线".into());
    }
    if distrib { ev.push("⚠ 派发特征：高位放量滞涨 / 价跌量增，排除吸筹".into()); }
    if stg == "打压吸筹" {
        ev.push("低位放量下跌：疑似打压吸筹/低位诱空，需看后续缩量企稳".into());
    }

    let concl = if level == "none" {
        format!("非吸筹{}", if distrib { "（疑似派发，注意回避）" } else { "（已启动或证据不足）" })
    } else {
        let mut s = format!("{}：低位+量能+阶段证据成立；按原论属观察区间，非买点，需等放量突破与回踩确认", level_cn(level));
        if above_year == Some(false) { s.push_str("（当前跌破年线，已降级）"); }
        s
    };

    let last_date = bars.last().map(|b| b.date.chars().take(10).collect::<String>()).unwrap_or_default();
    base["level"] = json!(level);
    base["level_cn"] = json!(level_cn(level));
    base["stage"] = json!(stg);
    base["date"] = json!(last_date);
    base["close"] = json!(py_round(price, 2));
    base["retrace_pct"] = json!(retrace.map(|r| py_round(r * 100.0, 2)));
    base["near_low"] = json!(near_low);
    base["above_year"] = json!(above_year);
    base["vol_trend"] = json!(vol_trend);
    base["vol_state"] = json!(vol_state);
    base["chg_20d"] = json!(chg20);
    base["amp20"] = json!(amp20);
    base["evidence"] = json!(ev);
    base["conclusion"] = json!(concl);
    base["has_data"] = json!(true);
    base
}

/// 展示用短标签（对齐 Python `accumulation_label`）。
pub fn accumulation_label(acc: &Value) -> String {
    if acc.is_null() || acc.as_object().map(|m| m.is_empty()).unwrap_or(true) {
        return "—".into();
    }
    acc.get("level_cn").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .unwrap_or("—").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_bars(n: usize) -> Vec<AccumBar> {
        (0..n).map(|i| AccumBar {
            date: format!("2026-01-{:02}", (i % 28) + 1),
            high: 101.0, low: 99.0, close: 100.0, volume: 1000.0,
        }).collect()
    }

    #[test]
    fn insufficient_data_unknown() {
        let acc = analyze_accumulation(&flat_bars(10), "daily", 120, None, None, None, "x");
        assert_eq!(acc["level"], "unknown");
        assert_eq!(acc["has_data"], false);
    }

    #[test]
    fn flat_series_level_and_label() {
        let acc = analyze_accumulation(&flat_bars(300), "daily", 120, None, None, None, "x");
        assert_eq!(acc["has_data"], true);
        // 全平：span=0→pos=None→low=false；flat(+15)+amp_low(+8)=23 → weak(观察)
        assert_eq!(acc["vol_state"], "常量");
        assert_eq!(acc["retrace_pct"], 0.0);
        assert_eq!(accumulation_label(&acc), "观察");
    }

    #[test]
    fn py_round_bankers() {
        assert_eq!(py_round(2.675, 2), 2.67);
        assert_eq!(py_round(0.125, 2), 0.12);
        assert_eq!(py_round(1.2345, 3), 1.234);
    }
}
