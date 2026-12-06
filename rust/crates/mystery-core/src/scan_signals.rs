//! 扫描三类信号分类（纯函数，只吃 to_dict() 的 JSON Value）。
//! 原生移植自 mystery/core/scan_signals.py（W255 / scan_market 阶段4第2批）。
//! 口径 100% 对齐原版：
//! - vap_atr_break：读 mystery.vap_atr / platform 的「突破信号」，不重算。
//! - chip_low = 缩量(turnover_20<2) AND 低位(平台门 或 回撤门≥15%)，二者缺一不算。
//!   - 无 turnover_20 → chip_low=False + chip_low_unknown=True（禁止 unknown 当 True）。
//!   - 缩量但非低位 → chip_quiet=True（高位缩量）。
//! - 高信噪比形态读 mystery.signal 已算好的布尔/类型，不重算 K 线。
//! - 阶段识别 + 突破质量读 mystery.stage。
//! - yearline_candidate 读 yearline_wave.verdict == "候选"。

use serde_json::{json, Map, Value};

const CHIP_LOW_TURNOVER: f64 = 2.0;
const CHIP_LOW_RETRACE: f64 = 0.15;

/// Python round(x, 4) 对齐（banker's rounding / 四舍六入五成双）。
/// Rust f64::round 是 round-half-away-from-zero，与 Python 不同；
/// 这里用「乘 1e4 → 看小数部分 → 偶数舍入」实现 half-even。
fn py_round4(x: f64) -> f64 {
    let scaled = x * 10_000.0;
    let floor = scaled.floor();
    let frac = scaled - floor;
    let rounded = if (frac - 0.5).abs() < 1e-9 {
        // 恰好 .5 → 取偶数
        if (floor as i64) % 2 == 0 { floor } else { floor + 1.0 }
    } else {
        scaled.round()
    };
    rounded / 10_000.0
}

fn obj<'a>(v: &'a Value, key: &str) -> Option<&'a Map<String, Value>> {
    v.get(key).and_then(|x| x.as_object())
}

/// 从 Map 中取子对象（避免 clone Value 产生临时引用）。
fn map_obj<'a>(m: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    m.get(key).and_then(|x| x.as_object())
}

fn bool_of(v: Option<&Value>) -> bool {
    v.and_then(|x| x.as_bool()).unwrap_or(false)
}

fn str_of(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// 平台状态含「买横机会」（源码真实写入的低位语义句）→ 平台低位门过。
fn platform_low(plat_status: Option<&Value>) -> bool {
    let s = str_of(plat_status);
    s.contains("买横机会")
}

/// 现价相对近120日最高回撤比例 1 - price/high_120；数据缺失返回 None。
fn price_pos(d: &Value) -> Option<f64> {
    let price = d.get("price").and_then(|v| v.as_f64());
    let high = d.get("high_120").and_then(|v| v.as_f64());
    match (price, high) {
        (Some(p), Some(h)) if h != 0.0 => Some(py_round4(1.0 - p / h)),
        _ => None,
    }
}

/// 扫描信号分类：返回稳定键的 JSON 对象，逐字段对齐 Python classify()。
pub fn classify(d: &Value) -> Value {
    let mut out = Map::new();
    // 默认值（顺序对齐 Python dict 初始化，便于金标键集合比对）
    out.insert("vap_atr_break".into(), json!(false));
    out.insert("chip_low".into(), json!(false));
    out.insert("chip_low_unknown".into(), json!(false));
    out.insert("chip_quiet".into(), json!(false));
    out.insert("true_resonance".into(), json!(bool_of(d.get("true_resonance"))));
    out.insert("turnover_20".into(), Value::Null);
    out.insert("price_pos".into(), Value::Null);
    out.insert("bull_engulf".into(), json!(false));
    out.insert("gap_up".into(), json!(false));
    out.insert("gap_breakout".into(), json!(false));
    out.insert("gap_continuation".into(), json!(false));
    out.insert("gap_exhaustion".into(), json!(false));
    out.insert("low_ground_volume".into(), json!(false));
    out.insert("stage".into(), json!("未知"));
    out.insert("breakout_quality".into(), json!("无"));
    out.insert("has_breakout".into(), json!(false));
    out.insert("breakout_confirm".into(), json!(false));
    out.insert("false_breakout".into(), json!(false));
    out.insert("yearline_candidate".into(), json!(false));
    out.insert("labels".into(), json!([]));

    let mut labels: Vec<String> = Vec::new();

    // 250 日线战法
    if let Some(yl) = obj(d, "yearline_wave") {
        let verdict = str_of(yl.get("verdict"));
        if verdict == "候选" {
            out.insert("yearline_candidate".into(), json!(true));
            labels.push("250日线主升浪候选".into());
        } else if let Some(stage) = yl.get("stage") {
            if !stage.is_null() {
                let stage_name = str_of(yl.get("stage_name"));
                let stage_str = str_of(Some(stage));
                let text = if stage_name.is_empty() { stage_str.clone() } else { stage_name };
                labels.push(format!("250战法{}", text));
            }
        }
    }

    let mystery = obj(d, "mystery");
    let vap = mystery.and_then(|m| map_obj(m, "vap_atr"));
    let plat = mystery.and_then(|m| map_obj(m, "platform"));

    // VAP-ATR 突破
    let brk = vap.map(|v| bool_of(v.get("突破信号"))).unwrap_or(false)
        || plat.map(|v| bool_of(v.get("突破信号"))).unwrap_or(false);
    if brk {
        out.insert("vap_atr_break".into(), json!(true));
        labels.push("VAP-ATR突破".into());
    }

    // 均换手多路径：turnover_20 顶层 → mystery.turnover_20 → 自适应周期 → vap_atr.avg_turnover
    let mut avg_turnover: Option<f64> = d.get("turnover_20").and_then(|v| v.as_f64());
    if avg_turnover.is_none() {
        if let Some(m) = mystery {
            avg_turnover = m.get("turnover_20").and_then(|v| v.as_f64());
        }
    }
    if avg_turnover.is_none() {
        if let Some(v) = vap {
            if let Some(cyc) = map_obj(v, "自适应周期") {
                avg_turnover = cyc.get("avg_turnover").and_then(|x| x.as_f64());
            }
            if avg_turnover.is_none() {
                avg_turnover = v.get("avg_turnover").and_then(|x| x.as_f64());
            }
        }
    }
    if let Some(t) = avg_turnover {
        out.insert("turnover_20".into(), json!(t));
    }

    // 价格回撤
    let pp = price_pos(d);
    if let Some(x) = pp {
        out.insert("price_pos".into(), json!(x));
    }

    // 筹码低位 / 缩量
    match avg_turnover {
        None => { out.insert("chip_low_unknown".into(), json!(true)); }
        Some(t) => {
            if t < CHIP_LOW_TURNOVER {
                let p_low = plat
                    .map(|v| platform_low(v.get("平台状态")))
                    .unwrap_or(false);
                let low = p_low || pp.map(|x| x >= CHIP_LOW_RETRACE).unwrap_or(false);
                if low {
                    out.insert("chip_low".into(), json!(true));
                    labels.push("筹码低位共振".into());
                } else {
                    out.insert("chip_quiet".into(), json!(true));
                }
            }
        }
    }

    if bool_of(d.get("true_resonance")) {
        labels.push("真三振".into());
    }

    // 高信噪比形态（读 mystery.signal 已算好的布尔/类型）
    let sig = mystery.and_then(|m| map_obj(m, "signal"));
    let bull = sig.map(|v| bool_of(v.get("强势反包阳"))).unwrap_or(false);
    let gap_up = sig.map(|v| bool_of(v.get("向上跳空"))).unwrap_or(false);
    let gtype = sig.map(|v| str_of(v.get("缺口类型"))).unwrap_or_default();
    let gap_breakout = gtype == "突破";
    let gap_continuation = gtype == "持续";
    let gap_exhaustion = gtype == "衰竭";
    let low_vol = sig.map(|v| bool_of(v.get("低位地量"))).unwrap_or(false);
    out.insert("bull_engulf".into(), json!(bull));
    out.insert("gap_up".into(), json!(gap_up));
    out.insert("gap_breakout".into(), json!(gap_breakout));
    out.insert("gap_continuation".into(), json!(gap_continuation));
    out.insert("gap_exhaustion".into(), json!(gap_exhaustion));
    out.insert("low_ground_volume".into(), json!(low_vol));
    if bull { labels.push("强势反包阳".into()); }
    if gap_breakout { labels.push("突破缺口".into()); }
    else if gap_continuation { labels.push("持续缺口".into()); }
    else if gap_exhaustion { labels.push("衰竭缺口".into()); }
    if low_vol { labels.push("低位地量".into()); }

    // 阶段识别 + 突破质量
    let stage_info = mystery.and_then(|m| map_obj(m, "stage"));
    let stg = stage_info.map(|v| str_of(v.get("stage"))).unwrap_or_else(|| "未知".into());
    let stg = if stg.is_empty() { "未知".to_string() } else { stg };
    out.insert("stage".into(), json!(stg.clone()));
    if stg != "未知" {
        labels.push(format!("{}阶段", stg));
    }
    let breakout = stage_info.and_then(|v| map_obj(v, "breakout"));
    let bq = breakout.map(|v| str_of(v.get("quality"))).unwrap_or_else(|| "无".into());
    let bq = if bq.is_empty() { "无".to_string() } else { bq };
    let has_brk = breakout.map(|v| bool_of(v.get("has_breakout"))).unwrap_or(false);
    out.insert("breakout_quality".into(), json!(bq.clone()));
    out.insert("has_breakout".into(), json!(has_brk));
    out.insert("breakout_confirm".into(), json!(bq == "回踩确认"));
    out.insert("false_breakout".into(), json!(bq == "假突破"));
    if bq == "回踩确认" { labels.push("回踩确认突破".into()); }
    else if bq == "假突破" { labels.push("假突破回避".into()); }
    else if bq == "直接突破" { labels.push("直接突破".into()); }

    out.insert("labels".into(), json!(labels));
    Value::Object(out)
}

/// 三级共振只读暴露：兼容顶层 three_resonance 与 mystery.resonance.三级共振。
pub fn three_resonance_of(r: &Value) -> bool {
    if bool_of(r.get("three_resonance")) { return true; }
    obj(r, "mystery")
        .and_then(|m| map_obj(m, "resonance"))
        .map(|v| bool_of(v.get("三级共振")))
        .unwrap_or(false)
}

/// 按信号名过滤扫描结果（对齐 Python filter_by_signal）。
/// results 中每项需已带 classify 打平字段（真实扫描流程 d.update(classify(d))）。
pub fn filter_by_signal(results: &[Value], signal: &str) -> Vec<Value> {
    if signal == "three_resonance" {
        return results.iter().filter(|r| three_resonance_of(r)).cloned().collect();
    }
    if signal == "yearline_candidate" {
        return results.iter().filter(|r| {
            obj(r, "yearline_wave")
                .map(|v| str_of(v.get("verdict")) == "候选")
                .unwrap_or(false)
        }).cloned().collect();
    }
    let key = match signal {
        "vap_atr" => "vap_atr_break",
        "chip_low" => "chip_low",
        "true_resonance" => "true_resonance",
        "bull_engulf" => "bull_engulf",
        "gap" => "gap_up",
        "gap_breakout" => "gap_breakout",
        "gap_continuation" => "gap_continuation",
        "gap_exhaustion" => "gap_exhaustion",
        "low_ground_volume" => "low_ground_volume",
        "breakout" => "has_breakout",
        "breakout_confirm" => "breakout_confirm",
        "false_breakout" => "false_breakout",
        _ => return results.to_vec(),
    };
    results.iter().filter(|r| bool_of(r.get(key))).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn py_round4_bankers() {
        // Python round(0.00005, 4) == 0.0001? 实为 0.0001（浮点表示使 frac>0.5）；
        // 这里只验证常规 half-even 与典型值，不依赖极端二进制边界。
        assert_eq!(py_round4(0.2), 0.2);
        assert_eq!(py_round4(1.0 - 20.0 / 25.0), 0.2);
        assert_eq!(py_round4(0.12345), 0.1234); // 0.12345*1e4=1234.5 → 偶 1234
        assert_eq!(py_round4(0.12355), 0.1236); // 1235.5 → 偶 1236
    }
}

// ==================== W546：流动性清扫+结构突破+回踩确认（grok 设计） ====================
// 桥接：把 candlestick::Bar 转给 liquidity_structure 模块，供扫描器/报告系统调用。
// 核心算法在 liquidity_structure.rs，这里只做类型转换与风格路由，不重算。

/// candlestick::Bar → liquidity_structure::Bar
pub fn convert_bars(bars: &[crate::candlestick::Bar]) -> Vec<crate::liquidity_structure::Bar> {
    bars.iter()
        .map(|b| crate::liquidity_structure::Bar {
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: b.volume,
            date: b.date.clone(),
        })
        .collect()
}

/// 扫描单只股票的流动性结构信号（style: conservative/balanced/aggressive/weekly/daily）。
pub fn scan_liquidity_structure_signal(
    bars: &[crate::candlestick::Bar],
    style: &str,
) -> Option<serde_json::Value> {
    use crate::liquidity_structure::{self, StrategyParams};
    let ls_bars = convert_bars(bars);
    let params = StrategyParams::by_style(style);
    liquidity_structure::detect_with_params(&ls_bars, &params)
}

/// 批量扫描多只股票，按 min_grade 过滤并按评分降序。
pub fn batch_scan_liquidity(
    stocks: &[(String, Vec<crate::candlestick::Bar>)],
    style: &str,
    min_grade: &str,
) -> Vec<(String, serde_json::Value)> {
    let mut results = Vec::new();
    for (code, bars) in stocks {
        if let Some(sig) = scan_liquidity_structure_signal(bars, style) {
            let grade = sig
                .get("score")
                .and_then(|s| s.get("grade"))
                .and_then(|v| v.as_str())
                .unwrap_or("D");
            let pass = match min_grade {
                "A" => grade == "A",
                "B" => grade == "A" || grade == "B",
                _ => true,
            };
            if pass {
                results.push((code.clone(), sig));
            }
        }
    }
    results.sort_by(|a, b| {
        let sa = a.1.get("score").and_then(|s| s.get("total")).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let sb = b.1.get("score").and_then(|s| s.get("total")).and_then(|v| v.as_f64()).unwrap_or(0.0);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    results
}
