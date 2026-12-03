//! mystery-core::wave3 —— 三浪主升策略（W245，阶段3展示规则原生化）。
//!
//! 与 `mystery/core/wave3.py`（886 行）逐字对齐：纯规则、零 IO，不产出/修改综合评分。
//! 输入归一 K 线（dt/open/high/low/close/volume），输出 JSON 可序列化 dict。
//! 10 个函数：assess_positions / detect_wave_structure / iron_rules / workflow /
//! position_size / pearson / correlation_matrix / portfolio_risk / evaluate /
//! evaluate_portfolio。
//!
//! 对齐要点：
//!   - Python `round()` correctly-rounded half-even → `format!("{:.*}").parse()`；
//!   - `min(range,key)` / `max(range,key)` 取首次出现 → Rust 折叠时严格 `>` / `<`；
//!   - 三态 verdict / 九铁律 / 十步流程 / 仓位整手 / 组合相关风险逐字复刻。

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

const DISCLAIMER: &str = "注意：艾略特波浪划分具有主观性，以上条件是交易过滤规则，不代表第三浪必然出现。实际应用必须经过历史回测和模拟交易验证。";
const MOTTO: &str = "第一浪看趋势，第二浪等机会，第三浪赚利润。不需要每天交易，也不需要抓住所有行情。";

const IRON_RULES: &[(&str, &str)] = &[
    ("只做上升趋势，不做下降趋势。", "hard"),
    ("只做有明确第一浪结构的标的。", "hard"),
    ("第二浪必须出现合理的调整结构。", "hard"),
    ("第二浪调整过程中最好缩量。", "soft"),
    ("第三浪必须有明确的向上突破信号。", "hard"),
    ("突破最好伴随成交量放大。", "soft"),
    ("没有明确止损位置，坚决不买。", "hard"),
    ("错过最佳买点，不盲目追高。", "hard"),
    ("只做符合交易系统的机会，不为了交易而交易。", "hard"),
];

const WORKFLOW_STEPS: &[&str] = &[
    "市场环境筛选", "寻找底部反转标的", "确认第一浪上涨", "等待第二浪回调",
    "观察缩量企稳", "等待突破确认", "分批买入第三浪", "设置保护性止损",
    "跟随趋势持有", "根据趋势衰竭信号分批止盈",
];

const HIGH_CORR: f64 = 0.70;
const MAX_PORTFOLIO_RISK_PCT: f64 = 0.06;
const MIN_CORR_OVERLAP: usize = 20;

// ---------------- 基础工具 ----------------

/// 归一 K 线（wave3 只吃这些字段）。
#[derive(Debug, Clone, Default)]
pub struct Bar {
    pub dt: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

fn py_round(x: f64, n: usize) -> f64 {
    if !x.is_finite() { return x; }
    format!("{:.*}", n, x).parse::<f64>().unwrap_or(x)
}

fn r4(x: f64) -> f64 { py_round(x, 4) }
fn r2(x: f64) -> f64 { py_round(x, 2) }

fn jnum(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

fn jbool(v: &Value) -> bool {
    matches!(v, Value::Bool(true))
}

fn jstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

fn obj(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or_else(|| json!({}))
}

/// 安全转 f64：null/bool/NaN/Inf → None。
fn safe_f(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => {
            let f = n.as_f64()?;
            if f.is_nan() || f.is_infinite() { None } else { Some(f) }
        }
        _ => None,
    }
}

fn ma(closes: &[f64], n: usize, idx: usize) -> Option<f64> {
    if idx + 1 < n || n == 0 { return None; }
    Some(closes[idx + 1 - n..=idx].iter().sum::<f64>() / n as f64)
}

fn pct(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) if b != 0.0 => Some((a - b) / b.abs() * 100.0),
        _ => None,
    }
}

fn slope_win(freq: &str) -> usize {
    match freq { "1M" => 6, "1w" => 8, _ => 20 }
}

// ---------------- 1. 位置评估 ----------------

fn period_position(bars: &[Bar], name: &str, freq: &str) -> Value {
    let rows = bars;
    let mut base = json!({
        "周期": name, "freq": freq, "根数": rows.len(), "数据不足": true,
        "趋势": "数据不足", "方向": 0, "斜率%": null,
        "收盘价": null, "MA5": null, "MA10": null, "MA20": null, "MA60": null,
        "站上MA20": null, "站上MA60": null,
        "区间最高": null, "区间最低": null, "位置分位": null, "位置": "数据不足",
    });
    if rows.len() < 20 { return base; }
    let closes: Vec<f64> = rows.iter().map(|b| b.close).collect();
    let c = *closes.last().unwrap();
    let last = closes.len() - 1;
    let m5 = ma(&closes, 5, last);
    let m10 = ma(&closes, 10, last);
    let m20 = ma(&closes, 20, last);
    let m60 = ma(&closes, 60, last);
    let m20 = match m20 { Some(v) => v, None => return base };

    let bull = m5.is_some() && m10.is_some() && m5.unwrap() > m10.unwrap() && m10.unwrap() > m20 && c > m20;
    let bear = m5.is_some() && m10.is_some() && m5.unwrap() < m10.unwrap() && m10.unwrap() < m20;
    let trend = if bull { "多头" } else if bear { "空头" } else { "震荡" };
    let direction = if bull { 1 } else if bear { -1 } else { 0 };

    let win = slope_win(freq);
    // Python: _ma(closes, 20, len-1-win)；索引为负时 idx+1<20 → None
    let prev_idx_signed = last as i64 - win as i64;
    let prev = if prev_idx_signed < 0 { None } else { ma(&closes, 20, prev_idx_signed as usize) };
    let slope = pct(Some(m20), prev);

    let lookback = 60usize;
    let seg = &rows[rows.len().saturating_sub(lookback)..];
    let hi = seg.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
    let lo = seg.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let pos = if hi > lo { Some((c - lo) / (hi - lo)) } else { None };
    let zone = match pos {
        None => "数据不足",
        Some(p) if p >= 0.80 => "高位",
        Some(p) if p >= 0.30 => "中位",
        Some(_) => "低位",
    };

    base.as_object_mut().unwrap().extend([
        ("数据不足".to_string(), json!(false)),
        ("趋势".to_string(), json!(trend)),
        ("方向".to_string(), json!(direction)),
        ("斜率%".to_string(), match slope { Some(v) => json!(r2(v)), None => Value::Null }),
        ("收盘价".to_string(), json!(r4(c))),
        ("MA5".to_string(), match m5 { Some(v) if v != 0.0 => json!(r4(v)), _ => Value::Null }),
        ("MA10".to_string(), match m10 { Some(v) if v != 0.0 => json!(r4(v)), _ => Value::Null }),
        ("MA20".to_string(), json!(r4(m20))),
        ("MA60".to_string(), match m60 { Some(v) if v != 0.0 => json!(r4(v)), _ => Value::Null }),
        ("站上MA20".to_string(), json!(c > m20)),
        ("站上MA60".to_string(), match m60 { Some(v) => json!(c > v), None => Value::Null }),
        ("区间最高".to_string(), json!(r4(hi))),
        ("区间最低".to_string(), json!(r4(lo))),
        ("位置分位".to_string(), match pos { Some(v) => json!(r4(v)), None => Value::Null }),
        ("位置".to_string(), json!(zone)),
    ]);
    base
}

pub fn assess_positions(daily: &[Bar], weekly: &[Bar], monthly: &[Bar]) -> Value {
    let m = period_position(monthly, "月线", "1M");
    let w = period_position(weekly, "周线", "1w");
    let d = period_position(daily, "日线", "1d");
    let known: Vec<&Value> = [&m, &w, &d].into_iter().filter(|x| !jbool(&obj(x, "数据不足"))).collect();
    let no_bear = known.iter().all(|x| jnum(&obj(x, "方向")).unwrap_or(0.0) >= 0.0);
    let up_ok = jnum(&obj(&d, "方向")).unwrap_or(0.0) == 1.0 || jnum(&obj(&w, "方向")).unwrap_or(0.0) == 1.0;
    let trend_ok = known.len() >= 2 && no_bear && up_ok;
    let same_up = [&m, &w, &d].iter().filter(|x| jnum(&obj(x, "方向")).unwrap_or(0.0) == 1.0).count();
    let same_down = [&m, &w, &d].iter().filter(|x| jnum(&obj(x, "方向")).unwrap_or(0.0) == -1.0).count();
    let resonance = if same_up == 3 {
        "三周期同向向上"
    } else if same_up >= 2 && same_down == 0 {
        "部分同向向上"
    } else if same_down >= 1 {
        "存在逆势周期"
    } else {
        "方向不一致"
    };
    let m_pos = obj(&m, "位置").as_str().unwrap_or("数据不足").to_string();
    let w_pos = obj(&w, "位置").as_str().unwrap_or("数据不足").to_string();
    let d_pos = obj(&d, "位置").as_str().unwrap_or("数据不足").to_string();
    json!({
        "月线": m, "周线": w, "日线": d,
        "数据完整": known.len() == 3,
        "有效周期数": known.len(),
        "向上周期数": same_up,
        "共振": resonance,
        "趋势允许": trend_ok,
        "位置摘要": format!("月线{}/周线{}/日线{}", m_pos, w_pos, d_pos),
        "说明": if trend_ok { "已判定周期无空头且日线或周线多头" } else { "存在空头周期、有效周期不足或缺少多头确认" },
    })
}

// ---------------- 2. 波浪结构 ----------------

fn empty_wave(phase: &str, reason: &str, n: usize) -> Value {
    json!({
        "phase": phase, "reason": reason, "根数": n,
        "wave1": {"ok": false, "start_idx": null, "end_idx": null, "low": null,
                  "high": null, "gain_pct": null, "bars": 0, "up_ratio": null},
        "wave2": {"exists": false, "end_idx": null, "low": null, "retrace": null,
                  "bars": 0, "structure_ok": false, "volume_shrink": false,
                  "vol_ratio": null, "stabilized": false},
        "wave3": {"breakout": false, "break_idx": null, "volume_expand": false,
                  "vol_ratio": null, "bars_since_break": null},
        "entry_price": null, "stop_price": null, "stop_valid": false,
        "chase_risk": false, "chase_pct": null, "exhausted": false, "ma20": null,
    })
}

fn find_min(bs: &[f64], range: std::ops::Range<usize>) -> Option<usize> {
    // Python min(range, key) 取首次出现的最小值
    let mut best: Option<usize> = None;
    for i in range {
        if best.map_or(true, |b| bs[i] < bs[b]) { best = Some(i); }
    }
    best
}

fn find_max(bs: &[f64], range: std::ops::Range<usize>) -> Option<usize> {
    // Python max(range, key) 取首次出现的最大值
    let mut best: Option<usize> = None;
    for i in range {
        if best.map_or(true, |b| bs[i] > bs[b]) { best = Some(i); }
    }
    best
}

fn meanf(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() { None } else { Some(xs.iter().sum::<f64>() / xs.len() as f64) }
}

pub fn detect_wave_structure(bars: &[Bar], params: &Value) -> Value {
    // 参数默认（DEFAULTS）
    let getp = |k: &str, d: f64| -> f64 {
        params.get(k).and_then(|v| v.as_f64()).unwrap_or(d)
    };
    let lookback = getp("LOOKBACK", 120.0) as usize;
    let min_bars = getp("MIN_BARS", 60.0) as usize;
    let w1_min_gain = getp("W1_MIN_GAIN", 0.15);
    let w1_min_bars = getp("W1_MIN_BARS", 5.0) as usize;
    let w1_up_ratio = getp("W1_UP_RATIO", 0.50);
    let w2_retrace_min = getp("W2_RETRACE_MIN", 0.30);
    let w2_retrace_max = getp("W2_RETRACE_MAX", 0.80);
    let w2_min_bars = getp("W2_MIN_BARS", 5.0) as usize;
    let w2_vol_shrink = getp("W2_VOL_SHRINK", 0.85);
    let w3_vol_expand = getp("W3_VOL_EXPAND", 1.50);
    let break_tol = getp("BREAK_TOL", 0.0);
    let chase_max = getp("CHASE_MAX", 0.05);
    let chase_max_bars = getp("CHASE_MAX_BARS", 5.0) as usize;
    let stop_buffer = getp("STOP_BUFFER", 0.02);

    if bars.len() < min_bars {
        return empty_wave("数据不足", &format!("有效日K仅{}根，不足{}根", bars.len(), min_bars), bars.len());
    }
    let w = &bars[bars.len().saturating_sub(lookback)..];
    let n = w.len();
    let mut out = empty_wave("无第一浪结构", "窗口内未找到满足涨幅与结构要求的第一浪", n);
    let closes: Vec<f64> = w.iter().map(|b| b.close).collect();
    let lows: Vec<f64> = w.iter().map(|b| b.low).collect();
    let highs: Vec<f64> = w.iter().map(|b| b.high).collect();
    let vols: Vec<f64> = w.iter().map(|b| b.volume).collect();

    let ma20_last = ma(&closes, 20, n - 1);
    out["ma20"] = json!(r4(ma20_last.unwrap_or(0.0)));
    out["exhausted"] = json!(ma20_last.is_some() && closes[n - 1] < ma20_last.unwrap());

    // i0：前半段最低
    let i0_end = std::cmp::max(1, (n as f64 * 0.50) as usize);
    let Some(i0) = find_min(&lows, 0..i0_end) else { return out; };
    let l0 = lows[i0];

    // i1：区间内最高
    let i1_start = i0 + w1_min_bars;
    let i1_end = n.saturating_sub(w2_min_bars + 1);
    if i1_end <= i1_start {
        out["reason"] = json!("窗口尾部过短，无法容纳完整的浪2/浪3结构");
        return out;
    }
    let Some(i1) = find_max(&highs, i1_start..i1_end + 1) else { return out; };
    let h1 = highs[i1];
    let gain = if l0 > 0.0 { h1 / l0 - 1.0 } else { 0.0 };
    let seg1 = &closes[i0 + 1..i1 + 1];
    let up_ratio = if seg1.len() > 1 {
        (1..seg1.len()).filter(|&k| seg1[k] > seg1[k - 1]).count() as f64 / (seg1.len() - 1).max(1) as f64
    } else { 0.0 };
    out["wave1"] = json!({
        "ok": false, "start_idx": i0, "end_idx": i1, "low": r4(l0), "high": r4(h1),
        "gain_pct": r2(gain * 100.0), "bars": i1 - i0, "up_ratio": py_round(up_ratio, 3),
    });
    let w1_ok = gain >= w1_min_gain && (i1 - i0) >= w1_min_bars && up_ratio >= w1_up_ratio;
    out["wave1"]["ok"] = json!(w1_ok);
    if !w1_ok {
        out["reason"] = json!(format!("第一浪涨幅{:.1}%/段长{}根/收阳占比{:.2} 未达标",
            gain * 100.0, i1 - i0, up_ratio));
        return out;
    }
    out["phase"] = json!("第一浪确认");
    let vol1 = meanf(&vols[i0 + 1..i1 + 1]).unwrap_or(0.0);

    // i2：i1 之后最低
    let i2_start = i1 + w2_min_bars;
    if i2_start >= n {
        out["phase"] = json!("第二浪调整中");
        out["reason"] = json!("第一浪后K线不足，第二浪尚未展开");
        out["wave2"]["exists"] = json!(false);
        return out;
    }
    let Some(i2) = find_min(&lows, i2_start..n) else { return out; };
    let l2 = lows[i2];
    let retr = if h1 > l0 { Some((h1 - l2) / (h1 - l0)) } else { None };
    out["wave2"] = json!({
        "exists": true, "end_idx": i2, "low": r4(l2),
        "retrace": match retr { Some(v) => json!(r4(v)), None => Value::Null },
        "bars": i2 - i1, "structure_ok": false, "volume_shrink": false,
        "vol_ratio": null, "stabilized": false,
    });
    let structure_ok = match retr {
        Some(r) => r >= w2_retrace_min && r <= w2_retrace_max && l2 > l0 && (i2 - i1) >= w2_min_bars,
        None => false,
    };
    out["wave2"]["structure_ok"] = json!(structure_ok);
    let vol2 = meanf(&vols[i1 + 1..i2 + 1]).unwrap_or(0.0);
    let vol_ratio2 = if vol1 > 0.0 { Some(vol2 / vol1) } else { None };
    let shrink_ok = vol_ratio2.map_or(false, |v| v <= w2_vol_shrink);
    out["wave2"]["vol_ratio"] = match vol_ratio2 { Some(v) => json!(py_round(v, 3)), None => Value::Null };
    out["wave2"]["volume_shrink"] = json!(shrink_ok);
    if !structure_ok {
        out["phase"] = json!("第二浪调整不合格");
        out["reason"] = json!(match retr {
            Some(r) => format!("第二浪回撤{:.2}（要求{}~{}）或跌破一浪起点", r, w2_retrace_min, w2_retrace_max),
            None => "回撤不可算".to_string(),
        });
        return out;
    }
    let tail_lows = &lows[i2 + 1..];
    let tail_min = tail_lows.iter().fold(f64::INFINITY, |a, &b| a.min(b));
    let stabilized = tail_lows.is_empty() || tail_min >= l2 * 0.99;
    out["wave2"]["stabilized"] = json!(stabilized);
    out["phase"] = json!("等待突破确认");

    // i3：突破 H1
    let break_level = h1 * (1.0 - break_tol);
    let i3 = (i2 + 1..n).find(|&j| closes[j] >= break_level);
    let entry = i3.map(|j| closes[j]).unwrap_or(closes[n - 1]);
    out["entry_price"] = json!(r4(entry));
    let stop = l2 * (1.0 - stop_buffer);
    out["stop_price"] = json!(r4(stop));
    out["stop_valid"] = json!(stop > 0.0 && entry > stop);
    let exhausted = jbool(&out["exhausted"]) || closes[n - 1] < stop;
    out["exhausted"] = json!(exhausted);
    let Some(i3) = i3 else {
        out["reason"] = json!("第二浪缩量企稳，尚未出现收盘站上第一浪高点的突破");
        return out;
    };
    let vol_break = vols[i2 + 1..=i3].iter().fold(f64::NEG_INFINITY, |a, &b| a.max(b));
    let vol_ratio3 = if vol2 > 0.0 { Some(vol_break / vol2) } else { None };
    let expand_ok = vol_ratio3.map_or(false, |v| v >= w3_vol_expand);
    let bars_since = (n - 1) - i3;
    let chase_pct = if h1 > 0.0 { (entry - h1) / h1 } else { 0.0 };
    let chase_risk = chase_pct > chase_max || bars_since > chase_max_bars;
    out["wave3"] = json!({
        "breakout": true, "break_idx": i3, "volume_expand": expand_ok,
        "vol_ratio": match vol_ratio3 { Some(v) => json!(py_round(v, 3)), None => Value::Null },
        "bars_since_break": bars_since,
    });
    out["chase_pct"] = json!(r2(chase_pct * 100.0));
    out["chase_risk"] = json!(chase_risk);
    out["phase"] = json!("第三浪启动");
    out["reason"] = json!(format!("收盘突破第一浪高点{}", if expand_ok { "且放量" } else { "但未放量" }));
    out
}

// ---------------- 3. 九铁律 ----------------

pub fn iron_rules(a: &Value, strict: bool) -> Value {
    let pos = obj(a, "positions");
    let wave = obj(a, "wave");
    let w1 = obj(&wave, "wave1");
    let w2 = obj(&wave, "wave2");
    let w3 = obj(&wave, "wave3");
    let sizing = obj(a, "sizing");
    let e = jnum(&wave["entry_price"]);
    let s = jnum(&wave["stop_price"]);
    let per_share = match (e, s) { (Some(e), Some(s)) => Some(r4(e - s)), _ => None };

    let mut checks: Vec<(&str, &str, bool, String)> = vec![
        (IRON_RULES[0].0, "hard", jbool(&obj(&pos, "趋势允许")),
         "已判定周期无空头且日线/周线至少其一多头".into()),
        (IRON_RULES[1].0, "hard", jbool(&obj(&w1, "ok")),
         format!("第一浪涨幅{}%/段长{}根", jnum(&obj(&w1, "gain_pct")).map(|x| x.to_string()).unwrap_or_else(|| "None".into()), jnum(&obj(&w1, "bars")).map(|x| x.to_string()).unwrap_or_else(|| "0".into()))),
        (IRON_RULES[2].0, "hard", jbool(&obj(&w2, "structure_ok")),
         format!("第二浪回撤{}，不破一浪起点", jnum(&obj(&w2, "retrace")).map(|x| x.to_string()).unwrap_or_else(|| "None".into()))),
        (IRON_RULES[3].0, if strict { "hard" } else { "soft" }, jbool(&obj(&w2, "volume_shrink")),
         format!("二浪/一浪均量比{}", jnum(&obj(&w2, "vol_ratio")).map(|x| x.to_string()).unwrap_or_else(|| "None".into()))),
        (IRON_RULES[4].0, "hard", jbool(&obj(&w3, "breakout")), "收盘站上第一浪高点".into()),
        (IRON_RULES[5].0, if strict { "hard" } else { "soft" }, jbool(&obj(&w3, "volume_expand")),
         format!("突破/二浪量比{}", jnum(&obj(&w3, "vol_ratio")).map(|x| x.to_string()).unwrap_or_else(|| "None".into()))),
        (IRON_RULES[6].0, "hard", jbool(&obj(&wave, "stop_valid")) && jbool(&obj(&sizing, "valid")),
         format!("止损{}，单股风险{}", jnum(&wave["stop_price"]).map(|x| x.to_string()).unwrap_or_else(|| "None".into()),
                 per_share.map(|x| x.to_string()).unwrap_or_else(|| "None".into()))),
        (IRON_RULES[7].0, "hard", !jbool(&obj(&wave, "chase_risk")),
         format!("相对一浪高点{}%", jnum(&wave["chase_pct"]).map(|x| x.to_string()).unwrap_or_else(|| "None".into()))),
    ];
    let hard_ok = checks.iter().filter(|(_, sev, _, _)| *sev == "hard").all(|(_, _, p, _)| *p);
    checks.push((IRON_RULES[8].0, "hard", hard_ok && jbool(&obj(&w3, "breakout")),
                 "前八条硬项全过且确有突破信号".into()));

    let rules: Vec<Value> = checks.iter().enumerate().map(|(i, (text, sev, passed, reason))| {
        json!({"no": i + 1, "text": text, "severity": sev, "passed": *passed, "reason": reason})
    }).collect();
    let failed_hard: Vec<usize> = rules.iter().filter(|r| r["severity"] == "hard" && !jbool(&r["passed"]))
        .map(|r| r["no"].as_u64().unwrap_or(0) as usize).collect();
    let soft_total = rules.iter().filter(|r| r["severity"] == "soft").count();
    let soft_pass = rules.iter().filter(|r| r["severity"] == "soft" && jbool(&r["passed"])).count();
    let hard_total = rules.iter().filter(|r| r["severity"] == "hard").count();
    let hard_pass = hard_total - failed_hard.len();
    let quality = py_round((hard_pass + soft_pass) as f64 / (hard_total + soft_total).max(1) as f64 * 100.0, 1);
    let vetoes: Vec<&str> = rules.iter().filter(|r| r["severity"] == "hard" && !jbool(&r["passed"]))
        .map(|r| jstr(r, "text")).collect();
    json!({
        "rules": rules, "hard_pass": hard_pass, "hard_total": hard_total,
        "soft_pass": soft_pass, "soft_total": soft_total,
        "failed_hard": failed_hard, "all_pass": failed_hard.is_empty(),
        "rule_quality": quality, "strict": strict, "vetoes": vetoes,
    })
}

// ---------------- 4. 十步流程 ----------------

pub fn workflow(a: &Value) -> Value {
    let pos = obj(a, "positions");
    let wave = obj(a, "wave");
    let rules = obj(a, "rules");
    let w1 = obj(&wave, "wave1");
    let w2 = obj(&wave, "wave2");
    let w3 = obj(&wave, "wave3");
    let monthly_dir = jnum(&obj(&pos, "月线")["方向"]).unwrap_or(-1.0);
    let exhausted = jbool(&obj(&w3, "breakout")) && jbool(&obj(&wave, "exhausted"));
    let flags = [
        jbool(&obj(&pos, "趋势允许")),
        jbool(&obj(&w1, "ok")) && monthly_dir != -1.0,
        jbool(&obj(&w1, "ok")),
        jbool(&obj(&w2, "exists")),
        jbool(&obj(&w2, "volume_shrink")) && jbool(&obj(&w2, "stabilized")),
        jbool(&obj(&w3, "breakout")),
        jbool(&obj(&w3, "breakout")) && jbool(&obj(&rules, "all_pass")),
        jbool(&obj(&wave, "stop_valid")),
        jbool(&obj(&w3, "breakout")) && !exhausted,
        exhausted,
    ];
    let stage = if exhausted {
        10
    } else if flags[5] && flags[6] {
        9
    } else {
        flags[..8].iter().position(|&ok| !ok).map(|i| i + 1).unwrap_or(1)
    };
    let steps: Vec<Value> = WORKFLOW_STEPS.iter().enumerate().map(|(i, name)| {
        let no = i + 1;
        let status = if no < stage { "已过" } else if no == stage { "当前" } else { "未到" };
        json!({"no": no, "name": name, "status": status, "passed": flags[i]})
    }).collect();
    let next_action = [
        "先做市场环境筛选：月线/周线转多后再看个股",
        "在底部反转候选中寻找有明确第一浪结构的标的",
        "确认第一浪涨幅、段长与收阳占比达标",
        "等待第二浪回调，不追第一浪高点",
        "观察回调缩量与企稳（不创新低）",
        "等待收盘突破第一浪高点且放量确认",
        "按仓位公式分批买入第三浪",
        "以第二浪低点下方设保护性止损",
        "趋势未衰竭则跟随持有，不频繁进出",
        "出现趋势衰竭信号后分批止盈",
    ][stage - 1];
    json!({
        "stage": stage, "stage_name": WORKFLOW_STEPS[stage - 1],
        "steps": steps, "next_action": next_action, "note": MOTTO,
    })
}

// ---------------- 5. 仓位 ----------------

pub fn position_size(equity: f64, risk_pct: f64, entry_price: Option<f64>,
                     stop_price: Option<f64>, lot_size: i64,
                     max_position_pct: Option<f64>) -> Value {
    let lot = if lot_size > 0 { lot_size } else { 1 };
    let mut out = json!({
        "equity": if equity.is_finite() { json!(equity) } else { Value::Null },
        "risk_pct": if risk_pct.is_finite() { json!(risk_pct) } else { Value::Null },
        "entry_price": match entry_price { Some(v) if v.is_finite() => json!(v), _ => Value::Null },
        "stop_price": match stop_price { Some(v) if v.is_finite() => json!(v), _ => Value::Null },
        "risk_budget": null, "per_share_risk": null,
        "shares": 0, "lots": 0, "risk_amount": 0.0,
        "position_value": 0.0, "position_pct": 0.0,
        "stop_pct": null, "lot_size": lot, "capped": false,
        "valid": false, "reason": "",
    });
    if !equity.is_finite() || equity <= 0.0 {
        out["reason"] = json!("账户总资金必须为正");
        return out;
    }
    if !risk_pct.is_finite() || risk_pct <= 0.0 || risk_pct > 1.0 {
        out["reason"] = json!("单笔风险比例须落在 (0, 1]");
        return out;
    }
    let (entry, stop) = match (entry_price, stop_price) {
        (Some(e), Some(s)) if e.is_finite() && s.is_finite() && e > 0.0 && s > 0.0 => (e, s),
        _ => { out["reason"] = json!("买入价/止损价缺失或非正"); return out; }
    };
    let per = entry - stop;
    out["per_share_risk"] = json!(py_round(per, 6));
    out["stop_pct"] = json!(py_round(per / entry * 100.0, 3));
    if per <= 0.0 {
        out["reason"] = json!("无明确止损位置（买入价未高于止损价），坚决不买");
        return out;
    }
    let budget = equity * risk_pct;
    out["risk_budget"] = json!(r2(budget));
    let raw = budget / per;
    let mut shares = (raw / lot as f64) as i64 * lot;
    if let Some(cap) = max_position_pct {
        if cap.is_finite() && cap > 0.0 && cap <= 1.0 {
            let cap_shares = ((equity * cap / entry) / lot as f64) as i64 * lot;
            if cap_shares < shares {
                shares = cap_shares;
                out["capped"] = json!(true);
            }
        }
    }
    if shares <= 0 {
        out["reason"] = json!("风险预算不足一手，不建仓");
        return out;
    }
    let value = shares as f64 * entry;
    out["shares"] = json!(shares);
    out["lots"] = json!(shares / lot);
    out["risk_amount"] = json!(r2(shares as f64 * per));
    out["position_value"] = json!(r2(value));
    out["position_pct"] = json!(r2(value / equity * 100.0));
    out["valid"] = json!(true);
    out["reason"] = json!(format!("仓位公式成立，已按整手取整{}",
        if jbool(&out["capped"]) { "并按单票上限截断" } else { "" }));
    out
}

// ---------------- 6. 组合相关风险 ----------------

pub fn pearson(xs: &[Option<f64>], ys: &[Option<f64>], min_overlap: usize) -> Option<f64> {
    let pairs: Vec<(f64, f64)> = xs.iter().zip(ys.iter())
        .filter_map(|(x, y)| match (x, y) {
            (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Some((*x, *y)),
            _ => None,
        }).collect();
    if pairs.len() < min_overlap { return None; }
    let n = pairs.len() as f64;
    let mx = pairs.iter().map(|(a, _)| a).sum::<f64>() / n;
    let my = pairs.iter().map(|(_, b)| b).sum::<f64>() / n;
    let sxx = pairs.iter().map(|(a, _)| (a - mx).powi(2)).sum::<f64>();
    let syy = pairs.iter().map(|(_, b)| (b - my).powi(2)).sum::<f64>();
    if sxx <= 0.0 || syy <= 0.0 { return None; }
    let sxy = pairs.iter().map(|(a, b)| (a - mx) * (b - my)).sum::<f64>();
    Some((sxy / (sxx * syy).sqrt()).max(-1.0).min(1.0))
}

pub fn correlation_matrix(returns_by_symbol: &Map<String, Value>, min_overlap: usize) -> Value {
    // series: sym -> {date: ret}（BTreeMap 便于排序 + 索引）
    let mut series: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
    for (sym, raw) in returns_by_symbol {
        let mut m: BTreeMap<String, f64> = BTreeMap::new();
        match raw {
            Value::Object(o) => {
                for (k, v) in o {
                    if let Some(f) = safe_f(v) { m.insert(k.clone(), f); }
                }
            }
            Value::Array(arr) => {
                for pair in arr {
                    if let Value::Array(kv) = pair {
                        if kv.len() >= 2 {
                            let k = kv[0].as_str().unwrap_or("").to_string();
                            if let Some(f) = safe_f(&kv[1]) { m.insert(k, f); }
                        }
                    }
                }
            }
            _ => {}
        }
        series.insert(sym.clone(), m);
    }
    let mut syms: Vec<String> = series.keys().cloned().collect();
    syms.sort();
    let mut matrix: Map<String, Value> = Map::new();
    for a in &syms { matrix.insert(a.clone(), json!({})); }
    let mut assumed: Vec<Value> = Vec::new();
    for i in 0..syms.len() {
        let a = &syms[i];
        matrix.get_mut(a).unwrap().as_object_mut().unwrap().insert(a.clone(), json!(1.0));
        for b in &syms[i + 1..] {
            let ma_map = &series[a];
            let mb_map = &series[b];
            let mut keys: Vec<String> = ma_map.keys().filter(|k| mb_map.contains_key(*k)).cloned().collect();
            keys.sort();
            let xa: Vec<Option<f64>> = keys.iter().map(|k| Some(ma_map[k])).collect();
            let ya: Vec<Option<f64>> = keys.iter().map(|k| Some(mb_map[k])).collect();
            let rho = pearson(&xa, &ya, min_overlap).unwrap_or_else(|| {
                assumed.push(json!([a, b]));
                0.0
            });
            let rr = py_round(rho, 4);
            matrix.get_mut(a).unwrap().as_object_mut().unwrap().insert(b.clone(), json!(rr));
            matrix.get_mut(b).unwrap().as_object_mut().unwrap().insert(a.clone(), json!(rr));
        }
    }
    json!({"symbols": syms, "matrix": matrix, "assumed_pairs": assumed, "min_overlap": min_overlap})
}

fn rho_of(corr: &Value, a: &str, b: &str) -> (f64, bool) {
    if a == b { return (1.0, false); }
    let matrix = if corr.is_object() {
        if corr.get("matrix").is_some() { obj(corr, "matrix") } else { corr.clone() }
    } else { json!({}) };
    if let Some(v) = matrix.get(a).and_then(|row| row.get(b)).and_then(safe_f) {
        (v.max(-1.0).min(1.0), false)
    } else {
        (0.0, true)
    }
}

pub fn portfolio_risk(risks: &Map<String, Value>, corr: &Value, equity: Option<f64>,
                      max_total_risk_pct: f64, high_corr: f64) -> Value {
    // 保持调用方插入顺序（Python dict 保序）；risk_by_symbol / high_corr_pairs 依赖此顺序。
    let items: Vec<(String, f64)> = risks.iter()
        .map(|(k, v)| (k.clone(), safe_f(v).unwrap_or(0.0).max(0.0)))
        .filter(|(_, v)| *v > 0.0).collect();
    let mut out = json!({
        "count": items.len(), "sum_risk": r2(items.iter().map(|(_, v)| v).sum()),
        "portfolio_risk": 0.0, "diversification_ratio": null,
        "total_risk_pct": null, "scale_down": 1.0,
        "high_corr_pairs": [], "assumed_pairs": [],
        "matrix_psd": true, "risk_by_symbol": {},
        "max_total_risk_pct": max_total_risk_pct, "high_corr": high_corr, "note": "",
    });
    let mut rbs = Map::new();
    for (k, v) in &items { rbs.insert(k.clone(), json!(v)); }
    out["risk_by_symbol"] = json!(rbs);
    if items.is_empty() {
        out["note"] = json!("无有效持仓风险敞口");
        return out;
    }
    let mut total = 0.0;
    let mut high_pairs: Vec<Value> = Vec::new();
    let mut assumed_pairs: Vec<Value> = Vec::new();
    for i in 0..items.len() {
        for j in 0..items.len() {
            let (a, ra) = &items[i];
            let (b, rb) = &items[j];
            let (rho, assumed) = rho_of(corr, a, b);
            if assumed && i < j { assumed_pairs.push(json!([a, b])); }
            total += ra * rb * rho;
            if i < j && rho.abs() >= high_corr {
                high_pairs.push(json!({"a": a, "b": b, "rho": py_round(rho, 4)}));
            }
        }
    }
    if total < 0.0 { out["matrix_psd"] = json!(false); total = 0.0; }
    let rr = total.sqrt();
    let s: f64 = items.iter().map(|(_, v)| v).sum();
    out["portfolio_risk"] = json!(r2(rr));
    out["diversification_ratio"] = if s > 0.0 { json!(py_round(rr / s, 4)) } else { Value::Null };
    out["high_corr_pairs"] = json!(high_pairs);
    out["assumed_pairs"] = json!(assumed_pairs);
    if let Some(eq) = equity {
        if eq > 0.0 {
            let total_risk_pct = py_round(rr / eq * 100.0, 3);
            out["total_risk_pct"] = json!(total_risk_pct);
            let cap = max_total_risk_pct * eq;
            out["scale_down"] = json!(if rr > 0.0 { py_round((cap / rr).min(1.0), 4) } else { 1.0 });
            let scale = jnum(&out["scale_down"]).unwrap_or(1.0);
            out["note"] = json!(format!("组合总风险 {:.2} 元（占权益 {}%）{}",
                rr, total_risk_pct, if rr > cap {
                    format!("，超出上限 {:.1}% → 仓位建议 ×{}", max_total_risk_pct * 100.0, scale)
                } else { "，未超风险预算".to_string() }));
        } else {
            out["note"] = json!(format!("组合总风险 {:.2} 元（未提供权益，未做风险预算校验）", rr));
        }
    } else {
        out["note"] = json!(format!("组合总风险 {:.2} 元（未提供权益，未做风险预算校验）", rr));
    }
    if !high_pairs.is_empty() {
        let note = out["note"].as_str().unwrap_or("").to_string();
        out["note"] = json!(format!("{}；存在 {} 对高度相关标的，需下调总仓位", note, high_pairs.len()));
    }
    if !jbool(&out["matrix_psd"]) {
        let note = out["note"].as_str().unwrap_or("").to_string();
        out["note"] = json!(format!("{}；相关系数矩阵非半正定，合成风险已截断为 0，请复核数据", note));
    }
    out
}

// ---------------- 7. 单票 / 组合编排 ----------------

pub fn evaluate(daily: &[Bar], weekly: &[Bar], monthly: &[Bar], equity: f64,
                risk_pct: f64, symbol: &str, name: &str, strict: bool,
                lot_size: i64, max_position_pct: Option<f64>) -> Value {
    let positions = assess_positions(daily, weekly, monthly);
    let wave = detect_wave_structure(daily, &json!({}));
    let entry = jnum(&wave["entry_price"]);
    let stop = jnum(&wave["stop_price"]);
    let sizing = position_size(equity, risk_pct, entry, stop, lot_size, max_position_pct);
    let mut a = json!({
        "symbol": symbol, "name": if name.is_empty() { "未知" } else { name },
        "positions": positions, "wave": wave, "sizing": sizing,
    });
    let rules = iron_rules(&a, strict);
    a["rules"] = rules.clone();
    let wf = workflow(&a);
    a["workflow"] = wf;

    let (verdict, reason): (&str, String) = if !jbool(&obj(&a, "positions")["数据完整"])
        && jnum(&obj(&a, "positions")["有效周期数"]).unwrap_or(0.0) < 2.0 {
        ("回避", "多周期K线不足，无法完成位置评估".to_string())
    } else if jbool(&obj(&a, "rules")["all_pass"]) && jbool(&obj(&a, "sizing")["valid"]) {
        ("候选", "九条铁律硬项全过，可按仓位公式分批建仓".to_string())
    } else {
        let wave_obj = obj(&a, "wave");
        let phase = jstr(&wave_obj, "phase").to_string();
        if phase == "第二浪调整不合格" || phase == "无第一浪结构" || phase == "数据不足" {
            let r = jstr(&wave_obj, "reason").to_string();
            ("回避", if r.is_empty() { "结构不合格".to_string() } else { r })
        } else {
            ("观察", "结构尚未走完或铁律未全过，等待高质量机会".to_string())
        }
    };
    a["verdict"] = json!(verdict);
    a["verdict_reason"] = json!(reason);
    a["disclaimer"] = json!(DISCLAIMER);
    a
}

/// 组合层编排：逐票评估 → 筛候选 → 相关性 → 组合总风险 → 等比缩放仓位。
/// items 每项含 symbol/name/daily/weekly/monthly；returns_by_symbol 为 {symbol: {date: ret}}。
pub fn evaluate_portfolio(items: &[Value], equity: f64, risk_pct: f64,
                          returns_by_symbol: &Map<String, Value>, strict: bool,
                          lot_size: i64, max_position_pct: Option<f64>) -> Value {
    // 1) 逐票 evaluate
    let mut evaluated: Vec<Value> = Vec::new();
    for it in items {
        let sym = jstr(it, "symbol");
        let name = jstr(it, "name");
        let daily = bars_from_value(&obj(it, "daily"));
        let weekly = bars_from_value(&obj(it, "weekly"));
        let monthly = bars_from_value(&obj(it, "monthly"));
        let a = evaluate(&daily, &weekly, &monthly, equity, risk_pct, sym, name,
                         strict, lot_size, max_position_pct);
        evaluated.push(a);
    }

    // 2) 筛候选（收集符号，避免与后续可变借用冲突）
    let candidate_syms: Vec<String> = evaluated.iter()
        .filter(|a| jstr(a, "verdict") == "候选")
        .map(|a| jstr(a, "symbol").to_string()).collect();

    // 3) 相关性（仅候选且有收益序列者）
    let mut filtered_returns = Map::new();
    for sym in &candidate_syms {
        if let Some(r) = returns_by_symbol.get(sym) {
            filtered_returns.insert(sym.clone(), r.clone());
        }
    }
    let corr_info = correlation_matrix(&filtered_returns, MIN_CORR_OVERLAP);

    // 4) 组合风险：风险 = 候选的 risk_amount
    let mut risks = Map::new();
    for sym in &candidate_syms {
        let a = evaluated.iter().find(|a| jstr(a, "symbol") == sym).unwrap();
        let ra = jnum(&obj(&obj(a, "sizing"), "risk_amount")).unwrap_or(0.0);
        risks.insert(sym.clone(), json!(ra));
    }
    let risk = portfolio_risk(&risks, &corr_info, Some(equity),
                              MAX_PORTFOLIO_RISK_PCT, HIGH_CORR);
    let scale = jnum(&obj(&risk, "scale_down")).unwrap_or(1.0);
    let lot = if lot_size > 0 { lot_size } else { 100 };

    // 5) 逐票缩放仓位
    for a in &mut evaluated {
        let is_cand = jstr(a, "verdict") == "候选";
        let sizing_obj = obj(a, "sizing");
        let shares = jnum(&obj(&sizing_obj, "shares")).unwrap_or(0.0) as i64;
        let per = jnum(&obj(&sizing_obj, "per_share_risk")).unwrap_or(0.0);
        let (sug_shares, sug_lots, sug_risk) = if is_cand && shares > 0 {
            let adjusted = ((shares as f64 * scale) / lot as f64) as i64 * lot;
            (adjusted, adjusted / lot, r2(adjusted as f64 * per))
        } else {
            (0, 0, 0.0)
        };
        let sizing = a["sizing"].as_object_mut().unwrap();
        sizing.insert("suggested_shares".into(), json!(sug_shares));
        sizing.insert("suggested_lots".into(), json!(sug_lots));
        sizing.insert("suggested_risk_amount".into(), json!(sug_risk));
        sizing.insert("scale_down".into(), json!(scale));
    }
    let adjusted_total: f64 = candidate_syms.iter().map(|sym| {
        let a = evaluated.iter().find(|a| jstr(a, "symbol") == sym).unwrap();
        jnum(&obj(&obj(a, "sizing"), "suggested_risk_amount")).unwrap_or(0.0)
    }).sum();

    let mut portfolio = risk.as_object().unwrap().clone();
    portfolio.insert("adjusted_sum_risk".into(), json!(r2(adjusted_total)));
    json!({
        "account": {"equity": equity, "risk_pct": risk_pct, "lot_size": lot,
                    "strict": strict, "max_position_pct": max_position_pct},
        "scanned": evaluated.len(), "candidates": candidate_syms.len(),
        "results": evaluated, "correlation": corr_info,
        "portfolio": portfolio,
        "workflow_steps": WORKFLOW_STEPS,
        "iron_rules": IRON_RULES.iter().enumerate().map(|(i, (t, s))| {
            json!({"no": i + 1, "text": t, "severity": s})
        }).collect::<Vec<_>>(),
        "motto": MOTTO, "disclaimer": DISCLAIMER,
    })
}

fn bars_from_value(v: &Value) -> Vec<Bar> {
    v.as_array().map(|arr| arr.iter().map(|r| Bar {
        dt: jstr(r, "dt").to_string(),
        open: jnum(&r["open"]).unwrap_or(0.0),
        high: jnum(&r["high"]).unwrap_or(0.0),
        low: jnum(&r["low"]).unwrap_or(0.0),
        close: jnum(&r["close"]).unwrap_or(0.0),
        volume: jnum(&r["volume"]).unwrap_or(0.0),
    }).collect()).unwrap_or_default()
}

// ---------------- 8. W501：组合引擎编排层（按扫描池重算） ----------------
//
// 对齐 Python `mystery.services.wave3_scan.attach_wave3_to_results`：
// 全量日 K → resample 周/月（W-FRI/ME）→ 逐票 evaluate → 候选收 returns →
// evaluate_portfolio → summary + compact 回填到每条扫描结果。
// 与 W245 的 `evaluate_portfolio` 纯函数同源，本层只补「从裸日 K 出发」的编排。

/// 日历日 → days since 1970-01-01（与 analyze_payload 同算法）。
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn parse_ymd(s: &str) -> Option<(i64, i64, i64)> {
    let p: Vec<&str> = s.get(..10)?.split('-').collect();
    if p.len() != 3 { return None; }
    Some((p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?))
}

/// 该日期所在周的周五 key（pandas W-FRI）。1970-01-01 周四(weekday=3, Mon=0)。
fn week_key(y: i64, m: i64, d: i64) -> i64 {
    let days = days_from_civil(y, m, d);
    let weekday = (days + 3).rem_euclid(7);
    days + (4 - weekday)
}

/// 按 pandas W-FRI / ME 口径重采样（剔除周末；high=max/low=min/open=first/
/// close=last/volume=sum；counts<min 丢弃但保留最后一组）。对齐 Python
/// `mystery.adapters.market.resample`（_RULE/_MIN_BARS/_AGG）。
pub fn resample_bars(daily: &[Bar], weekly: bool) -> Vec<Bar> {
    if daily.is_empty() { return Vec::new(); }
    let min_bars = if weekly { 3 } else { 10 };
    let mut groups: BTreeMap<i64, Vec<&Bar>> = BTreeMap::new();
    for b in daily {
        let Some((y, m, d)) = parse_ymd(&b.dt) else { continue };
        let weekday = (days_from_civil(y, m, d) + 3).rem_euclid(7);
        if weekday >= 5 { continue; } // 剔除周末
        let key = if weekly { week_key(y, m, d) } else { y * 12 + m };
        groups.entry(key).or_default().push(b);
    }
    let total = groups.len();
    let mut out = Vec::with_capacity(total);
    for (idx, (_key, g)) in groups.into_iter().enumerate() {
        if g.len() < min_bars && idx + 1 < total { continue; }
        let last = g[g.len() - 1];
        out.push(Bar {
            dt: last.dt.clone(),
            open: g[0].open,
            high: g.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max),
            low: g.iter().map(|b| b.low).fold(f64::INFINITY, f64::min),
            close: last.close,
            volume: g.iter().map(|b| b.volume).sum(),
        });
    }
    out
}

/// 由日 K 收盘价算日收益（按日期对齐，供相关性矩阵使用）。对齐 Python
/// `wave3_scan._returns`：out[dt] = c/prev_c - 1。
pub fn daily_returns(daily: &[Bar]) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    let mut prev: Option<f64> = None;
    for b in daily {
        let c = b.close;
        if c <= 0.0 || b.dt.is_empty() { continue; }
        if let Some(p) = prev {
            if p > 0.0 { out.push((b.dt.clone(), c / p - 1.0)); }
        }
        prev = Some(c);
    }
    out
}

/// assessment → 精简字段（对齐 Python `wave3_scan._wave3_compact`）。
pub fn compact(a: &Value) -> Value {
    let pos = obj(a, "positions");
    let wave = obj(a, "wave");
    let sizing = obj(a, "sizing");
    let rules = obj(a, "rules");
    let wf = obj(a, "workflow");
    let zone = json!({
        "月线": obj(&obj(&pos, "月线"), "位置"),
        "周线": obj(&obj(&pos, "周线"), "位置"),
        "日线": obj(&obj(&pos, "日线"), "位置"),
    });
    json!({
        "verdict": obj(a, "verdict"),
        "phase": obj(&wave, "phase"),
        "position": obj(&pos, "位置摘要"),
        "resonance": obj(&pos, "共振"),
        "trend_ok": jbool(&obj(&pos, "趋势允许")),
        "zone": zone,
        "stage": obj(&wf, "stage"),
        "stage_name": obj(&wf, "stage_name"),
        "hard": format!("{}/{}", jnum(&obj(&rules, "hard_pass")).unwrap_or(0.0) as i64,
                        jnum(&obj(&rules, "hard_total")).unwrap_or(0.0) as i64),
        "quality": obj(&rules, "rule_quality"),
        "failed_hard": obj(&rules, "failed_hard"),
        "entry": obj(&wave, "entry_price"),
        "stop": obj(&wave, "stop_price"),
        "lots": obj(&sizing, "suggested_lots"),
        "shares": obj(&sizing, "suggested_shares"),
        "risk_amount": obj(&sizing, "suggested_risk_amount"),
        "scale_down": obj(&sizing, "scale_down"),
        "reason": obj(a, "verdict_reason"),
    })
}

/// evaluate_portfolio 结果 → 组合摘要（对齐 Python `_wave3_portfolio_summary`）。
/// `extra` 为编排元数据（enabled/strict/requested/loaded/failed/auto_limited/
/// cap_reason/cap/pool_size），逐键覆盖合并。
pub fn portfolio_summary(result: &Value, extra: &Value) -> Value {
    let p = obj(result, "portfolio");
    let acct = obj(result, "account");
    let hp = obj(&p, "high_corr_pairs").as_array().map(|a| a.len()).unwrap_or(0);
    let ap = obj(&p, "assumed_pairs").as_array().map(|a| a.len()).unwrap_or(0);
    let mut out = json!({
        "scanned": obj(result, "scanned"),
        "candidates": obj(result, "candidates"),
        "equity": obj(&acct, "equity"),
        "risk_pct": obj(&acct, "risk_pct"),
        "sum_risk": obj(&p, "sum_risk"),
        "portfolio_risk": obj(&p, "portfolio_risk"),
        "total_risk_pct": obj(&p, "total_risk_pct"),
        "scale_down": obj(&p, "scale_down"),
        "high_corr_pairs": hp,
        "assumed_pairs": ap,
        "matrix_psd": obj(&p, "matrix_psd"),
        "max_total_risk_pct": obj(&p, "max_total_risk_pct"),
        "note": obj(&p, "note"),
        "disclaimer": DISCLAIMER,
    });
    if let (Some(o), Some(e)) = (out.as_object_mut(), extra.as_object()) {
        for (k, v) in e { o.insert(k.clone(), v.clone()); }
    }
    out
}

/// W501 编排入口：从裸日 K 列表按扫描池重算三浪组合，输出每票 compact 与共享 summary。
///
/// `rows` 每项形如 `{symbol, name, daily:[{dt,open,high,low,close,volume}]}`。
/// 对齐 Python `attach_wave3_to_results` 的 W88 流式路径：全量日 K → resample →
/// evaluate → 候选收 returns → evaluate_portfolio → summary + compact。
/// `pool_meta` 为 summary 编排元数据（requested/loaded/failed/pool_size 等）。
pub fn evaluate_portfolio_from_rows(rows: &[Value], equity: f64, risk_pct: f64,
                                    strict: bool, pool_meta: &Value) -> Value {
    let mut items: Vec<Value> = Vec::with_capacity(rows.len());
    let returns = Map::new();
    for r in rows {
        let daily = bars_from_value(&obj(r, "daily"));
        if daily.is_empty() { continue; }
        let weekly = resample_bars(&daily, true);
        let monthly = resample_bars(&daily, false);
        items.push(json!({
            "symbol": obj(r, "symbol"),
            "name": obj(r, "name"),
            "daily": daily.iter().map(|b| json!({"dt": b.dt, "open": b.open,
                "high": b.high, "low": b.low, "close": b.close, "volume": b.volume})).collect::<Vec<_>>(),
            "weekly": weekly.iter().map(|b| json!({"dt": b.dt, "open": b.open,
                "high": b.high, "low": b.low, "close": b.close, "volume": b.volume})).collect::<Vec<_>>(),
            "monthly": monthly.iter().map(|b| json!({"dt": b.dt, "open": b.open,
                "high": b.high, "low": b.low, "close": b.close, "volume": b.volume})).collect::<Vec<_>>(),
        }));
    }
    let empty: Vec<Value> = Vec::new();
    let result = evaluate_portfolio(&items, equity, risk_pct, &returns, strict, 100, None);
    // evaluate_portfolio 内部逐票 evaluate 后才知道候选；用结果回填候选 returns。
    // 重跑一次以获得候选收益序列，对齐 Python（只对候选收 returns）。
    let mut cand_returns = Map::new();
    for a in result["results"].as_array().unwrap_or(&empty) {
        if jstr(a, "verdict") == "候选" {
            let sym = jstr(a, "symbol");
            if let Some(r) = rows.iter().find(|x| jstr(x, "symbol") == sym) {
                let b = bars_from_value(&obj(r, "daily"));
                let ret: Map<String, Value> = daily_returns(&b).into_iter()
                    .map(|(d, v)| (d, json!(v))).collect();
                cand_returns.insert(sym.to_string(), json!(ret));
            }
        }
    }
    // 用候选 returns 重算一次相关性/风险/缩放（首次 returns 为空仅用于识别候选）。
    let result = evaluate_portfolio(&items, equity, risk_pct, &cand_returns, strict, 100, None);
    let mut compacts = Map::new();
    for a in result["results"].as_array().unwrap_or(&empty) {
        compacts.insert(jstr(a, "symbol").to_string(), compact(a));
    }
    json!({
        "summary": portfolio_summary(&result, pool_meta),
        "compacts": compacts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_size_basic() {
        let r = position_size(1_000_000.0, 0.01, Some(20.0), Some(19.0), 100, None);
        // 1_000_000 × 0.01 / (20-19) = 10000 股 = 100 手
        assert_eq!(r["shares"], 10000);
        assert_eq!(r["valid"], true);
        let r2 = position_size(1_000_000.0, 0.01, Some(20.0), Some(20.0), 100, None);
        assert_eq!(r2["shares"], 0);
        assert_eq!(r2["valid"], false);
    }

    #[test]
    fn pearson_perfect() {
        let xs: Vec<Option<f64>> = vec![Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)];
        let ys: Vec<Option<f64>> = vec![Some(2.0), Some(4.0), Some(6.0), Some(8.0), Some(10.0)];
        let r = pearson(&xs, &ys, 3).unwrap();
        assert!((r - 1.0).abs() < 1e-9);
    }
}
