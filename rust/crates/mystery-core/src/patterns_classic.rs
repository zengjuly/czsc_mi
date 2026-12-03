//! mystery-core::patterns_classic —— 头肩 / 双重 / 三角 / 楔形四大经典形态（W491）。
//!
//! 与 Python `mystery/core/patterns.py::PatternRecognition` 逐字对齐：纯函数、零 IO，
//! 只吃日 K 的 high/low/close 升序序列，输出可直接挂入 `payload.mystery.patterns`。
//! 高信噪比三形态（强势反包阳/缺口/低位地量）仍在 `patterns_adv`，两者按 Python
//! pipeline 顺序合并：先经典四形态 7 字段，再 adv 三字段。

use serde_json::{json, Map, Value};

/// 整数值输出整数字面量、浮点保留最短往返，对齐 Python json.dumps 的 75 / 7.03 混用形态。
fn num(v: f64) -> Value {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9_007_199_254_740_992.0 {
        json!(v as i64)
    } else {
        json!(v)
    }
}

fn tail_slice<'a, T>(v: &'a [T], n: usize) -> &'a [T] {
    if v.len() > n { &v[v.len() - n..] } else { v }
}

fn max_of(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

fn min_of(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::INFINITY, f64::min)
}

/// 最小二乘一次项斜率，对齐 `numpy.polyfit(np.arange(n), y, 1)[0]`。
fn slope(y: &[f64]) -> f64 {
    let n = y.len() as f64;
    let x_mean = (n - 1.0) / 2.0;
    let y_mean = y.iter().sum::<f64>() / n;
    let (mut numerator, mut denominator) = (0.0f64, 0.0f64);
    for (i, &value) in y.iter().enumerate() {
        let dx = i as f64 - x_mean;
        numerator += dx * (value - y_mean);
        denominator += dx * dx;
    }
    numerator / denominator
}

/// 头肩顶 / 头肩底（Python `recognize_head_and_shoulders`）。
pub fn recognize_head_and_shoulders(highs: &[f64], lows: &[f64]) -> Value {
    let mut r = json!({
        "形态类型": "无", "形态状态": "未知",
        "左肩位置": null, "头部位置": null, "右肩位置": null,
        "颈线位置": null, "可靠性": 0, "目标价位": null, "详情": []
    });
    if highs.len() < 60 || lows.len() < 60 {
        r["详情"] = json!(["数据不足，无法识别头肩形态"]);
        return r;
    }
    let h = tail_slice(highs, 60);
    let l = tail_slice(lows, 60);
    let mut high_idxs = Vec::new();
    let mut low_idxs = Vec::new();
    for i in 2..h.len() - 2 {
        if h[i] > h[i - 1] && h[i] > h[i + 1]
            && h[i] > h[i - 2] && h[i] > h[i + 2]
        {
            high_idxs.push(i);
        }
        if l[i] < l[i - 1] && l[i] < l[i + 1]
            && l[i] < l[i - 2] && l[i] < l[i + 2]
        {
            low_idxs.push(i);
        }
    }
    if high_idxs.len() >= 3 {
        for i in 0..high_idxs.len() - 2 {
            let (left, head, right) = (high_idxs[i], high_idxs[i + 1], high_idxs[i + 2]);
            if head - left > 5 && right - head > 5 {
                let (lsh, hh, rsh) = (h[left], h[head], h[right]);
                if hh > lsh && hh > rsh && i + 1 < low_idxs.len() {
                    let neck = l[low_idxs[i + 1]];
                    let target = neck - (hh - neck);
                    r["形态类型"] = json!("头肩顶");
                    r["形态状态"] = json!("形成中");
                    r["左肩位置"] = json!(left);
                    r["头部位置"] = json!(head);
                    r["右肩位置"] = json!(right);
                    r["颈线位置"] = num(neck);
                    r["可靠性"] = json!(70);
                    r["目标价位"] = num(target);
                    r["详情"] = json!([
                        format!("头肩顶形态形成: 左肩={}, 头部={}, 右肩={}", left, head, right),
                        format!("颈线位置: {:.2}, 目标价位: {:.2}", neck, target)
                    ]);
                    break;
                }
            }
        }
    }
    if low_idxs.len() >= 3 && r["形态类型"].as_str() == Some("无") {
        for i in 0..low_idxs.len() - 2 {
            let (left, head, right) = (low_idxs[i], low_idxs[i + 1], low_idxs[i + 2]);
            if head - left > 5 && right - head > 5 {
                let (lsl, hl, rsl) = (l[left], l[head], l[right]);
                if hl < lsl && hl < rsl && i + 1 < high_idxs.len() {
                    let neck = h[high_idxs[i + 1]];
                    let target = neck + (neck - hl);
                    r["形态类型"] = json!("头肩底");
                    r["形态状态"] = json!("形成中");
                    r["左肩位置"] = json!(left);
                    r["头部位置"] = json!(head);
                    r["右肩位置"] = json!(right);
                    r["颈线位置"] = num(neck);
                    r["可靠性"] = json!(70);
                    r["目标价位"] = num(target);
                    r["详情"] = json!([
                        format!("头肩底形态形成: 左肩={}, 头部={}, 右肩={}", left, head, right),
                        format!("颈线位置: {:.2}, 目标价位: {:.2}", neck, target)
                    ]);
                    break;
                }
            }
        }
    }
    r
}

/// 双重顶 / 双重底（Python `recognize_double_top_bottom`）。
pub fn recognize_double_top_bottom(highs: &[f64], lows: &[f64]) -> Value {
    let mut r = json!({
        "形态类型": "无", "形态状态": "未知",
        "第一个顶/底位置": null, "第二个顶/底位置": null,
        "颈线位置": null, "可靠性": 0, "目标价位": null, "详情": []
    });
    if highs.len() < 40 || lows.len() < 40 {
        r["详情"] = json!(["数据不足，无法识别双重形态"]);
        return r;
    }
    let h = tail_slice(highs, 40);
    let l = tail_slice(lows, 40);
    let mut high_idxs = Vec::new();
    let mut low_idxs = Vec::new();
    for i in 2..h.len() - 2 {
        if h[i] > h[i - 1] && h[i] > h[i + 1] { high_idxs.push(i); }
        if l[i] < l[i - 1] && l[i] < l[i + 1] { low_idxs.push(i); }
    }
    if high_idxs.len() >= 2 {
        for i in 0..high_idxs.len() - 1 {
            let (first, second) = (high_idxs[i], high_idxs[i + 1]);
            let gap = second - first;
            if gap >= 5 && gap <= 15 {
                let (first_price, second_price) = (h[first], h[second]);
                if (first_price - second_price).abs() / first_price * 100.0 < 5.0 {
                    let low_idx = (first + second) / 2;
                    if low_idx < l.len() {
                        let neck = l[low_idx];
                        let target = neck - (first_price - neck);
                        r["形态类型"] = json!("双重顶");
                        r["形态状态"] = json!("形成中");
                        r["第一个顶/底位置"] = json!(first);
                        r["第二个顶/底位置"] = json!(second);
                        r["颈线位置"] = num(neck);
                        r["可靠性"] = json!(75);
                        r["目标价位"] = num(target);
                        r["详情"] = json!([
                            format!("双重顶形态形成: 第一个顶={}, 第二个顶={}", first, second),
                            format!("颈线位置: {:.2}, 目标价位: {:.2}", neck, target)
                        ]);
                        break;
                    }
                }
            }
        }
    }
    if low_idxs.len() >= 2 && r["形态类型"].as_str() == Some("无") {
        for i in 0..low_idxs.len() - 1 {
            let (first, second) = (low_idxs[i], low_idxs[i + 1]);
            let gap = second - first;
            if gap >= 5 && gap <= 15 {
                let (first_price, second_price) = (l[first], l[second]);
                if (first_price - second_price).abs() / first_price * 100.0 < 5.0 {
                    let high_idx = (first + second) / 2;
                    if high_idx < h.len() {
                        let neck = h[high_idx];
                        let target = neck + (neck - first_price);
                        r["形态类型"] = json!("双重底");
                        r["形态状态"] = json!("形成中");
                        r["第一个顶/底位置"] = json!(first);
                        r["第二个顶/底位置"] = json!(second);
                        r["颈线位置"] = num(neck);
                        r["可靠性"] = json!(75);
                        r["目标价位"] = num(target);
                        r["详情"] = json!([
                            format!("双重底形态形成: 第一个底={}, 第二个底={}", first, second),
                            format!("颈线位置: {:.2}, 目标价位: {:.2}", neck, target)
                        ]);
                        break;
                    }
                }
            }
        }
    }
    r
}

/// 对称 / 上升 / 下降三角形（Python `recognize_triangle_pattern`）。
pub fn recognize_triangle_pattern(highs: &[f64], lows: &[f64], closes: &[f64]) -> Value {
    let mut r = json!({
        "形态类型": "无", "形态状态": "未知", "收敛程度": 0,
        "突破方向": "未知", "可靠性": 0, "目标价位": null, "详情": []
    });
    if closes.len() < 30 || highs.len() < 30 || lows.len() < 30 {
        r["详情"] = json!(["数据不足，无法识别三角形形态"]);
        return r;
    }
    let h = tail_slice(highs, 30);
    let l = tail_slice(lows, 30);
    let c = tail_slice(closes, 30);
    let price_range = max_of(h) - min_of(l);
    let avg_price = c.iter().sum::<f64>() / c.len() as f64;
    let volatility = price_range / avg_price * 100.0;
    if volatility < 15.0 {
        let first_half = max_of(&h[..15]) - min_of(&l[..15]);
        let second_half = max_of(&h[15..]) - min_of(&l[15..]);
        if second_half < first_half {
            let (first_high, last_high) = (h[0], h[h.len() - 1]);
            let (first_low, last_low) = (l[0], l[l.len() - 1]);
            let kind = if last_high < first_high && last_low > first_low {
                "对称三角形"
            } else if last_high < first_high && last_low < first_low {
                "下降三角形"
            } else if last_high > first_high && last_low > first_low {
                "上升三角形"
            } else {
                "三角形整理"
            };
            let convergence = (first_half - second_half) / first_half * 100.0;
            let direction = if kind == "上升三角形" {
                "向上"
            } else if kind == "下降三角形" {
                "向下"
            } else if c[c.len() - 1] > c[c.len() - 5] {
                "向上"
            } else {
                "向下"
            };
            r["形态类型"] = json!(kind);
            r["形态状态"] = json!("整理中");
            r["收敛程度"] = num(convergence);
            r["可靠性"] = json!(60);
            r["突破方向"] = json!(direction);
            r["详情"] = json!([
                format!("三角形整理形态: {}", kind),
                format!("收敛程度: {:.1}%", convergence),
                format!("预期突破方向: {}", direction)
            ]);
        }
    }
    r
}

/// 上升 / 下降 / 混合楔形（Python `recognize_wedge_pattern`）。
pub fn recognize_wedge_pattern(highs: &[f64], lows: &[f64]) -> Value {
    let mut r = json!({
        "形态类型": "无", "形态状态": "未知", "倾斜方向": "未知",
        "可靠性": 0, "目标价位": null, "详情": []
    });
    if highs.len() < 25 || lows.len() < 25 {
        r["详情"] = json!(["数据不足，无法识别楔形形态"]);
        return r;
    }
    let h = tail_slice(highs, 25);
    let l = tail_slice(lows, 25);
    let high_slope = slope(h);
    let low_slope = slope(l);
    if high_slope.abs() > 0.01 || low_slope.abs() > 0.01 {
        let (kind, tilt, state) = if high_slope > 0.0 && low_slope > 0.0 {
            ("上升楔形", "向上", "看跌")
        } else if high_slope < 0.0 && low_slope < 0.0 {
            ("下降楔形", "向下", "看涨")
        } else {
            ("混合楔形", "混合", "观望")
        };
        let convergence = (high_slope - low_slope).abs();
        let reliability = (convergence * 1000.0).min(80.0);
        r["形态类型"] = json!(kind);
        r["形态状态"] = json!(state);
        r["倾斜方向"] = json!(tilt);
        r["可靠性"] = num(reliability);
        r["详情"] = json!([
            format!("楔形形态识别: {}", kind),
            format!("高点斜率: {:.4}, 低点斜率: {:.4}", high_slope, low_slope),
            format!("可靠性: {:.1}%", reliability)
        ]);
    }
    r
}

/// 汇总四形态 + 主要形态 / 置信度 / 详情（Python `recognize_all_patterns`）。
pub fn recognize_all(highs: &[f64], lows: &[f64], closes: &[f64]) -> Value {
    let hs = recognize_head_and_shoulders(highs, lows);
    let db = recognize_double_top_bottom(highs, lows);
    let tr = recognize_triangle_pattern(highs, lows, closes);
    let wd = recognize_wedge_pattern(highs, lows);
    let mut max_confidence = 0.0f64;
    let mut main_pattern = "无".to_string();
    for (_key, value) in [
        ("头肩形态", &hs),
        ("双重形态", &db),
        ("三角形形态", &tr),
        ("楔形形态", &wd),
    ] {
        let reliability = value["可靠性"].as_f64().unwrap_or(0.0);
        if reliability > max_confidence {
            max_confidence = reliability;
            main_pattern = value["形态类型"].as_str().unwrap_or("无").to_string();
        }
    }
    let detail = if max_confidence > 50.0 {
        vec![format!("主要形态: {} (置信度: {:.1}%)", main_pattern, max_confidence)]
    } else {
        vec!["未发现明确的形态".to_string()]
    };
    let mut out = Map::new();
    out.insert("头肩形态".into(), hs);
    out.insert("双重形态".into(), db);
    out.insert("三角形形态".into(), tr);
    out.insert("楔形形态".into(), wd);
    out.insert("主要形态".into(), json!(main_pattern));
    out.insert("形态置信度".into(), num(max_confidence));
    out.insert("详情".into(), json!(detail));
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slope_matches_numpy_polyfit() {
        // numpy.polyfit(np.arange(5), [1,3,2,5,4], 1)[0] == 0.8
        let got = slope(&[1.0, 3.0, 2.0, 5.0, 4.0]);
        assert!((got - 0.8).abs() < 1e-12, "{}", got);
    }

    #[test]
    fn insufficient_data_returns_default() {
        let v = recognize_all(&[1.0; 10], &[0.0; 10], &[0.5; 10]);
        assert_eq!(v["主要形态"], "无");
        assert_eq!(v["形态置信度"], 0);
    }
}
