//! mystery-core::platform_breakthrough —— 平台突破 + 多周期箱体原生化（W250 / scan_market 阶段3收尾）。
//!
//! 对齐原版 `mystery/core/mystery_rules.py`：
//!   - `MysteryLogic._analyze_cycle_box`       周/月箱体（位置/状态/距上下沿/自适应周期）
//!   - `MysteryLogic.platform_breakthrough_analysis` 平台突破主入口
//!     （自适应 VAP-ATR 平台 + 周/月箱体 + 固定 20 日箱体 + 突破/买横信号）
//! 两个函数均为纯计算、零 IO；自适应平台复用 `display::analyze_platform`
//! （其 POC/上下轨/ATR/突破与 Python `analyze_adaptive_platform` 已逐字段对拍）。
//!
//! 口径要点：
//!   - Python `round()` correctly-rounded half-even → format!("{:.*}").parse()
//!   - pandas `max/min/mean` 默认 skipna；`tail(n)` 取末尾 n 项；`iloc[-1]` 取最后一根
//!   - f-string `{:.2f}`/`{:.1f}` → Rust format!("{:.2}")/`{:.1}`
//!   - f-string `{x}`（float 默认 str）→ py_float_str（整数补 .0，对齐 Python str(3.0)="3.0"）

use serde_json::{json, Value};

use crate::display::{analyze_platform, DailyBars};

/// Python round(x, ndigits) half-even → f64。
fn py_round(x: f64, ndigits: usize) -> f64 {
    format!("{:.*}", ndigits, x).parse::<f64>().unwrap_or(x)
}

/// Python str(float)：整数值补 ".0"（3.0→"3.0"），否则用最短表示（对齐 Python repr）。
fn py_float_str(x: f64) -> String {
    if x.fract() == 0.0 { format!("{:.1}", x) } else { format!("{}", x) }
}

/// pandas notna：Some 且有限。
fn notna(v: Option<f64>) -> bool {
    v.map(|x| x.is_finite()).unwrap_or(false)
}

/// 安全取数（None/NaN → 0.0），仅在已知 notna 后调用。
fn fv(v: Option<f64>) -> f64 {
    v.filter(|x| x.is_finite()).unwrap_or(0.0)
}

/// skipna 的 max/min/mean（全 NaN → None）。
fn smax(v: &[Option<f64>]) -> Option<f64> {
    let vals: Vec<f64> = v.iter().copied().filter(|x| notna(*x)).map(fv).collect();
    vals.into_iter().fold(None, |a, x| Some(a.map_or(x, |y: f64| y.max(x))))
}
fn smin(v: &[Option<f64>]) -> Option<f64> {
    let vals: Vec<f64> = v.iter().copied().filter(|x| notna(*x)).map(fv).collect();
    vals.into_iter().fold(None, |a, x| Some(a.map_or(x, |y: f64| y.min(x))))
}
fn smean(v: &[Option<f64>]) -> Option<f64> {
    let vals: Vec<f64> = v.iter().copied().filter(|x| notna(*x)).map(fv).collect();
    if vals.is_empty() { None } else { Some(vals.iter().sum::<f64>() / vals.len() as f64) }
}

/// 末尾 n 项原始 Option（对齐 df[col].tail(n)）。
fn tail(v: &[Option<f64>], n: usize) -> Vec<Option<f64>> {
    let start = v.len().saturating_sub(n);
    v[start..].to_vec()
}

/// 从 JSON series 对象取一列为 Option<f64> 序列（null/缺失 → None）。
fn col(v: &Value, key: &str) -> Vec<Option<f64>> {
    v.get(key).and_then(|x| x.as_array())
        .map(|a| a.iter().map(|e| e.as_f64()).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// _analyze_cycle_box：周/月箱体
// ---------------------------------------------------------------------------

/// 对齐 `MysteryLogic._analyze_cycle_box`。
///
/// high/low/close 为已重采样的周线或月线序列；lookback 默认 20；
/// adaptive_n/avg_turnover 来自自适应平台（用于详情文本，None 则不带出）。
pub fn analyze_cycle_box(
    high: &[Option<f64>],
    low: &[Option<f64>],
    close: &[Option<f64>],
    cycle_name: &str,
    lookback: usize,
    adaptive_n: Option<i64>,
    avg_turnover: Option<f64>,
) -> Value {
    let mut details: Vec<String> = Vec::new();
    let mut out = json!({
        "周期": cycle_name,
        "上沿": Value::Null,
        "下沿": Value::Null,
        "当前价": Value::Null,
        "位置": "未知",
        "状态": "未知",
        "距上沿": Value::Null,
        "距下沿": Value::Null,
        "自适应周期": Value::Null,
        "详情": [],
    });

    if high.len() < 5 || low.is_empty() || close.is_empty() {
        details.push(format!("{}数据不足，无法分析箱体", cycle_name));
        out["详情"] = json!(details);
        return out;
    }

    let box_high_opt = smax(&tail(high, lookback));
    let box_low_opt = smin(&tail(low, lookback));
    let current_opt = close.last().copied().flatten();
    if !notna(box_high_opt) || !notna(box_low_opt) || !notna(current_opt) {
        details.push(format!("{}箱体数据缺失", cycle_name));
        out["详情"] = json!(details);
        return out;
    }
    let box_high = fv(box_high_opt);
    let box_low = fv(box_low_opt);
    let current = fv(current_opt);

    out["上沿"] = json!(py_round(box_high, 2));
    out["下沿"] = json!(py_round(box_low, 2));
    out["当前价"] = json!(py_round(current, 2));
    out["距上沿"] = if box_high > 0.0 {
        json!(py_round((current - box_high) / box_high * 100.0, 2))
    } else { Value::Null };
    out["距下沿"] = if box_low > 0.0 {
        json!(py_round((current - box_low) / box_low * 100.0, 2))
    } else { Value::Null };

    let tolerance = 0.02_f64;
    let position = if current > box_high * (1.0 + tolerance) {
        "上沿上方"
    } else if current >= box_high * (1.0 - tolerance) {
        "上沿附近"
    } else if current < box_low * (1.0 - tolerance) {
        "下沿下方"
    } else if current <= box_low * (1.0 + tolerance) {
        "下沿附近"
    } else {
        "箱体内"
    };
    out["位置"] = json!(position);

    match position {
        "上沿上方" => {
            let prev = close.get(close.len() - 2).copied().flatten();
            if notna(prev) && fv(prev) <= box_high {
                out["状态"] = json!("突破上沿");
                details.push(format!(
                    "{}突破上沿: 收盘{:.2} > 箱体上沿{:.2}（前值{:.2} ≤ 上沿）",
                    cycle_name, current, box_high, fv(prev)
                ));
            } else {
                out["状态"] = json!("上沿上方");
                details.push(format!(
                    "{}运行于上沿上方: 收盘{:.2} > 上沿{:.2}",
                    cycle_name, current, box_high
                ));
            }
        }
        "上沿附近" => {
            out["状态"] = json!("回踩上沿");
            let d = out["距上沿"].as_f64().unwrap_or(0.0);
            details.push(format!(
                "{}回踩上沿: 收盘{:.2} 贴近箱体上沿{:.2}（回踩不破，距上沿{:.1}%）",
                cycle_name, current, box_high, d
            ));
        }
        "下沿附近" => {
            out["状态"] = json!("跌到下沿");
            let d = out["距下沿"].as_f64().unwrap_or(0.0);
            details.push(format!(
                "{}跌到下沿: 收盘{:.2} 贴近箱体下沿{:.2}（距下沿{:.1}%）",
                cycle_name, current, box_low, d
            ));
        }
        "下沿下方" => {
            out["状态"] = json!("跌破下沿");
            details.push(format!(
                "{}跌破下沿: 收盘{:.2} < 箱体下沿{:.2}",
                cycle_name, current, box_low
            ));
        }
        _ => {
            out["状态"] = json!("箱体内震荡");
            details.push(format!(
                "{}箱体内震荡: 收盘{:.2} 处于箱体[{:.2}, {:.2}]内",
                cycle_name, current, box_low, box_high
            ));
        }
    }

    details.push(format!(
        "{}箱体(近{}期): 下沿{:.2} ~ 上沿{:.2}",
        cycle_name, lookback, box_low, box_high
    ));

    if let Some(n) = adaptive_n {
        out["自适应周期"] = json!({
            "adaptive_n": n,
            "avg_turnover": avg_turnover,
        });
        if let Some(avg) = avg_turnover {
            details.push(format!(
                "{}自适应周期: N={}日（近20日均换手{}%）",
                cycle_name, n, py_float_str(avg)
            ));
        } else {
            details.push(format!("{}自适应周期: N={}日", cycle_name, n));
        }
    }

    out["详情"] = json!(details);
    out
}

// ---------------------------------------------------------------------------
// 自适应平台 → Python dict（复用 display::analyze_platform）
// ---------------------------------------------------------------------------

/// 把 Rust `analyze_platform` 结果组装成 Python `analyze_adaptive_platform` 的 dict 结构。
/// 输入 series 为对齐 DataFrame 的列（中文列名）。
fn adaptive_platform_json(bars: &DailyBars, code: &str) -> Value {
    let len = bars.close.len();
    let mut out = json!({
        "平台方式": "自适应VAP-ATR",
        "POC": Value::Null,
        "自适应上轨": Value::Null,
        "自适应下轨": Value::Null,
        "ATR": Value::Null,
        "突破信号": false,
        "平台范围": Value::Null,
        "自适应周期": Value::Null,
        "详情": [],
    });
    let mut details: Vec<String> = Vec::new();

    if len < 30 {
        details.push("数据不足30日，无法计算自适应平台".to_string());
        out["详情"] = json!(details);
        return out;
    }

    let pr = analyze_platform(bars, code);

    // 自适应周期（Python 在 pd.notna(poc) 判断之前即写入）
    let avg_json = pr.avg_turnover.map(|x| json!(x)).unwrap_or(Value::Null);
    let theo_json = pr.theoretical_n.map(|x| json!(x)).unwrap_or(Value::Null);
    out["自适应周期"] = json!({
        "adaptive_n": pr.adaptive_n,
        "atr_m": pr.atr_m,
        "k": pr.k,
        "avg_turnover": avg_json,
        "theoretical_n": theo_json,
    });

    // detail：calculate_adaptive_lookback 的 detail 文本
    if let Some(avg) = pr.avg_turnover {
        details.push(format!(
            "换手率自适应周期: 近20日日均换手{:.2}%, 理论N={:.1}日, 自适应N={}日",
            avg, fv(pr.theoretical_n), pr.adaptive_n
        ));
    } else {
        details.push("换手率数据异常，使用默认周期30".to_string());
    }

    let poc = pr.poc.filter(|x| x.is_finite());
    let upper = pr.upper.filter(|x| x.is_finite());
    let lower = pr.lower.filter(|x| x.is_finite());
    if poc.is_some() && upper.is_some() && lower.is_some() {
        let p = fv(poc);
        let u = fv(upper);
        let l = fv(lower);
        out["POC"] = json!(p);
        out["自适应上轨"] = json!(u);
        out["自适应下轨"] = json!(l);
        out["ATR"] = pr.atr.filter(|x| x.is_finite()).map(|x| json!(x)).unwrap_or(Value::Null);
        out["突破信号"] = json!(pr.breakout);
        out["平台范围"] = json!({
            "上沿": u,
            "下沿": l,
            "POC": p,
            "周期": pr.adaptive_n,
            "方式": "自适应VAP-ATR",
        });
        details.push(format!(
            "自适应平台: POC={:.2}, 上轨={:.2}, 下轨={:.2} (慢窗口{}日, 快ATR{}日, k={})",
            p, u, l, pr.adaptive_n, pr.atr_m, py_float_str(pr.k)
        ));
        if pr.breakout {
            details.push("✅ 实体突破上轨: 收盘价>上轨 且 阳线 且 重心>0.5".to_string());
        } else {
            details.push("未突破自适应上轨（需收盘价>上轨且阳线且重心>0.5）".to_string());
        }
    } else {
        details.push(format!("POC数据不足（需{}日以上数据）", pr.adaptive_n));
    }

    out["详情"] = json!(details);
    out
}

// ---------------------------------------------------------------------------
// platform_breakthrough_analysis：平台突破主入口
// ---------------------------------------------------------------------------

/// 对齐 `MysteryLogic.platform_breakthrough_analysis`。
///
/// 输入 `series` 为对齐 DataFrame 的列（中文列名，含收盘价/最高价/最低价/开盘价/
/// 成交量/换手率/MA20/量比/MACD/MACD_Signal/MACD_信号），`stock_code` 用于涨跌停幅度判定，
/// `weekly`/`monthly` 为已重采样的周/月线（high/low/close，可为 None）。
pub fn platform_breakthrough_analysis(
    series: &Value,
    stock_code: &str,
    weekly: Option<&Value>,
    monthly: Option<&Value>,
) -> Value {
    let mut details: Vec<String> = Vec::new();
    let mut out = json!({
        "平台状态": "未知",
        "突破信号": false,
        "买横信号": false,
        "平台范围": Value::Null,
        "固定箱体": Value::Null,
        "自适应平台": Value::Null,
        "周线箱体": Value::Null,
        "月线箱体": Value::Null,
        "详情": [],
    });

    // required_cols 检查
    let required = ["收盘价", "MA20", "成交量", "量比", "MACD", "MACD_Signal"];
    let missing: Vec<&str> = required.iter().copied()
        .filter(|k| series.get(k).map(|v| v.is_array() && !v.as_array().unwrap().is_empty()).unwrap_or(false) == false)
        .collect();
    if !missing.is_empty() {
        details.push(format!("缺少必要列: {:?}", missing));
        out["详情"] = json!(details);
        return out;
    }

    let close = col(series, "收盘价");
    let high = col(series, "最高价");
    let low = col(series, "最低价");
    let open = col(series, "开盘价");
    let volume = col(series, "成交量");
    let turnover = col(series, "换手率");
    let ma20 = col(series, "MA20");
    let vol_ratio = col(series, "量比");
    let macd_sig = col(series, "MACD_信号");
    let n = close.len();

    let bars = DailyBars {
        close: (0..n).map(|i| fv(close.get(i).copied().flatten())).collect(),
        open: (0..n).map(|i| fv(open.get(i).copied().flatten())).collect(),
        high: (0..n).map(|i| fv(high.get(i).copied().flatten())).collect(),
        low: (0..n).map(|i| fv(low.get(i).copied().flatten())).collect(),
        volume: (0..n).map(|i| fv(volume.get(i).copied().flatten())).collect(),
        turnover: (0..n).map(|i| fv(turnover.get(i).copied().flatten())).collect(),
    };

    // 1) 自适应平台
    let adaptive = adaptive_platform_json(&bars, stock_code);
    let mut adaptive_n: Option<i64> = None;
    let mut avg_turnover: Option<f64> = None;
    if !adaptive["平台范围"].is_null() {
        out["自适应平台"] = adaptive.clone();
        out["平台范围"] = adaptive["平台范围"].clone();
        if adaptive["突破信号"].as_bool().unwrap_or(false) {
            out["突破信号"] = json!(true);
            out["平台状态"] = json!("突破确认");
            details.push("✅ 自适应突破：收盘价>ATR上轨且阳线且重心>0.5".to_string());
        } else if !adaptive["POC"].is_null() {
            out["平台状态"] = json!("横盘整理");
            details.push(format!(
                "自适应平台: POC={}, 上轨={}, 下轨={}",
                py_float_str(fv(adaptive["POC"].as_f64())),
                py_float_str(fv(adaptive["自适应上轨"].as_f64())),
                py_float_str(fv(adaptive["自适应下轨"].as_f64())),
            ));
        }
        if let Some(cyc) = adaptive["自适应周期"].as_object() {
            adaptive_n = cyc.get("adaptive_n").and_then(|x| x.as_i64());
            avg_turnover = cyc.get("avg_turnover").and_then(|x| x.as_f64());
        }
    }

    // 2) 周/月箱体（adaptive_n/avg_turnover 透传给详情）
    if let Some(w) = weekly {
        let wh = col(w, "high");
        let wl = col(w, "low");
        let wc = col(w, "close");
        out["周线箱体"] = analyze_cycle_box(&wh, &wl, &wc, "周线", 20, adaptive_n, avg_turnover);
    }
    if let Some(m) = monthly {
        let mh = col(m, "high");
        let ml = col(m, "low");
        let mc = col(m, "close");
        out["月线箱体"] = analyze_cycle_box(&mh, &ml, &mc, "月线", 20, adaptive_n, avg_turnover);
    }

    let mut cycle_states: Vec<String> = Vec::new();
    for (key, name) in [("周线箱体", "周线"), ("月线箱体", "月线")] {
        let boxv = &out[key];
        let state = boxv["状态"].as_str().unwrap_or("未知");
        if state != "未知" {
            cycle_states.push(format!("{}:{}({})", name, state, py_json_num(&boxv["上沿"])));
        }
    }
    if !cycle_states.is_empty() {
        let joined = cycle_states.join(" | ");
        out["多周期箱体状态"] = json!(joined);
        details.push(format!("📊 多周期箱体: {}", joined));
    }

    // 3) 固定 20 日箱体
    let recent_close = tail(&close, 20);
    let recent_high = tail(&high, 20);
    let recent_low = tail(&low, 20);
    let platform_high = smax(&recent_high);
    let platform_low = smin(&recent_low);
    if notna(platform_high) && notna(platform_low) {
        let ph = fv(platform_high);
        let pl = fv(platform_low);
        let fixed_box = json!({
            "上沿": py_round(ph, 2),
            "下沿": py_round(pl, 2),
            "周期": 20,
            "方式": "固定箱体",
        });
        out["固定箱体"] = fixed_box.clone();
        if out["平台范围"].is_null() {
            out["平台范围"] = fixed_box;
        }
        details.push(format!("平台箱体(近20日): {:.2} ~ {:.2}", pl, ph));
    }

    // 4) 横盘整理 / 放量突破 / 买横信号
    if recent_close.len() >= 10 {
        let hp = platform_high;
        let lp = platform_low;
        let avg_price = smean(&recent_close);
        if notna(hp) && notna(lp) && notna(avg_price) && fv(avg_price) > 0.0 {
            let amplitude = (fv(hp) - fv(lp)) / fv(avg_price) * 100.0;
            if amplitude < 15.0 {
                out["平台状态"] = json!("横盘整理");
                details.push(format!("横盘整理：振幅{:.1}%", amplitude));

                let last_close = close.last().copied().flatten();
                let last_ma20 = ma20.last().copied().flatten();
                if notna(last_close) && notna(last_ma20) && fv(last_close) > fv(last_ma20) {
                    let last_vr = vol_ratio.last().copied().flatten();
                    if notna(last_vr) && fv(last_vr) > 1.5 {
                        details.push(format!(
                            "放量突破：量比{:.2}>1.5, 突破箱体上沿{:.2}",
                            fv(last_vr), fv(hp)
                        ));
                        let last_macd_sig = macd_sig.last().copied().flatten();
                        if notna(last_macd_sig) && fv(last_macd_sig) == 1.0 {
                            out["突破信号"] = json!(true);
                            out["平台状态"] = json!("突破确认");
                            details.push("✅ MACD零轴上金叉，突破确认".to_string());
                        }
                    }
                    if !out["突破信号"].as_bool().unwrap_or(false) {
                        let cur = fv(last_close);
                        if notna(lp) && notna(last_close) {
                            let distance = (cur - fv(lp)) / fv(lp) * 100.0;
                            if distance < 5.0 {
                                out["买横信号"] = json!(true);
                                out["平台状态"] = json!("买横机会");
                                details.push(format!(
                                    "✅ 买横信号：距平台下沿{:.2}仅{:.1}%",
                                    fv(lp), distance
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    out["详情"] = json!(details);
    out
}

/// JSON 数值 → Python str 风格文本（用于 f"{上沿}" 等默认 str 拼接）。
fn py_json_num(v: &Value) -> String {
    match v {
        Value::Number(n) => py_float_str(n.as_f64().unwrap_or(0.0)),
        Value::Null => "None".to_string(),
        _ => v.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_box_basic() {
        // 20 根箱体：下沿 9、上沿 11，当前 12 → 上沿上方
        let high: Vec<Option<f64>> = (0..20).map(|_| Some(11.0)).collect();
        let low: Vec<Option<f64>> = (0..20).map(|_| Some(9.0)).collect();
        let mut close: Vec<Option<f64>> = (0..20).map(|_| Some(10.0)).collect();
        close[19] = Some(12.0);
        let r = analyze_cycle_box(&high, &low, &close, "周线", 20, None, None);
        assert_eq!(r["位置"], json!("上沿上方"));
        assert_eq!(r["上沿"], json!(11.0));
        assert_eq!(r["下沿"], json!(9.0));
    }

    #[test]
    fn insufficient_safe() {
        let high: Vec<Option<f64>> = vec![Some(1.0); 3];
        let r = analyze_cycle_box(&high, &high, &high, "月线", 20, None, None);
        assert_eq!(r["状态"], json!("未知"));
    }
}
