//! mystery-core::yearline_wave —— 250 日线（年线）主升浪策略（W246，阶段3展示规则原生化）。
//!
//! 与 `mystery/core/yearline_wave.py`（701 行）逐字对齐：纯规则、零 IO，不产出/修改综合评分。
//! 输入归一日 K（dt/open/high/low/close/volume/amount），输出 JSON 可序列化 dict。
//! 六字诀：平·粘·翘·穿·踩·涨；五阶段；三态结论；含止损/筛选。
//!
//! 对齐要点：
//!   - Python `round()` correctly-rounded half-even → `format!("{:.*}").parse()`；
//!   - `round(x, 0)` 返回浮点 → `py_round(x, 0)`；
//!   - 稀疏 params 覆盖 DEFAULTS；`_parse_mas` 排序去重；
//!   - f-string 数值文本（{:+.2f} / {:.2f} / % 格式化）逐字复刻。

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

const DISCLAIMER: &str = "注意：平·粘·翘·穿·踩·涨是定性观察口诀，以上阈值只是交易过滤规则，不代表必然出现主升浪。历史成功案例存在幸存者偏差，实际应用必须经过历史回测和模拟交易验证。";
const MOTTO: &str = "长期筑底、250走平；均线粘合、短线拐头；五线上穿、观察突破；量价配合、趋势确认；破位止损、绝不恋战。";
const PHASES: &[&str] = &[
    "①底部震荡", "②年线走平", "③均线粘合翘头", "④突破回踩确认", "⑤主升浪多头排列",
];
const IRON_RULES: &[(&str, &str)] = &[
    ("250 日均线走平或缓慢向上，长期趋势停止下行。", "hard"),
    ("股价经历较长时间底部震荡，低点逐渐抬高。", "soft"),
    ("短期均线多头粘合（MA5/10/20/25/30/60 靠拢）。", "hard"),
    ("短期均线向上拐头，形成多头排列雏形。", "hard"),
    ("MA5 上穿 MA250（均线上穿，股价上穿不算）。", "hard"),
    ("MA5 上穿 MA25（近期成本转强）。", "soft"),
    ("突破有成交量配合，收盘站在年线之上。", "soft"),
    ("股价未过度远离均线，不追高。", "hard"),
    ("过去几年没有已完成数倍涨幅。", "soft"),
    ("买入前已设定止损位与仓位，收盘有效跌破即退出。", "hard"),
];

// DEFAULTS（唯一代码默认）
const D_LOOKBACK: usize = 750;
const D_MIN_BARS: usize = 300;
const D_FLAT_WIN: usize = 60;
const D_FLAT_TOL: f64 = 0.010;
const D_FLAT_DOWN_MAX: f64 = -0.005;
const D_BASE_QTL_MAX: f64 = 0.35;
const D_BASE_QTL_WIN: usize = 500;
const D_CLUSTER_MAX: f64 = 0.050;
const D_CLUSTER_DAYS: usize = 5;
const D_CLUSTER_LOOKBACK: usize = 30;
const D_UP_WIN: usize = 5;
const D_UP_MIN_RISE: f64 = 0.0;
const D_CROSS_MA: usize = 250;
const D_CROSS_MA_AUX: usize = 25;
#[allow(dead_code)]
const D_VOL_EXPAND: f64 = 1.5;
const D_VOL_MA_N: usize = 20;
const D_PULLBACK_DAYS: usize = 10;
const D_PULLBACK_TOUCH: f64 = 1.02;
const D_PULLBACK_HOLD: f64 = 0.98;
const D_RESURGE_VOL: f64 = 1.2;
const D_CHASE_MA250_MAX: f64 = 0.15;
const D_CHASE_MA5_MAX: f64 = 0.08;
const D_MAX_GAIN_3Y: f64 = 3.0;
const D_MAX_PRICE: f64 = 10.0;
const D_MAX_CAP: f64 = 5e9;
const D_MIN_AMOUNT: f64 = 5e7;
const D_STOP_BREAK: f64 = 0.03;
const D_STOP_CONSEC_DAYS: usize = 3;
const D_STOP_BUFFER: f64 = 0.0;
#[allow(dead_code)]
const D_LOT_SIZE: usize = 100;

// ---------------- 基础工具 ----------------

fn py_round(x: f64, n: usize) -> f64 {
    if !x.is_finite() { return x; }
    format!("{:.*}", n, x).parse::<f64>().unwrap_or(x)
}
fn r4(x: f64) -> f64 { py_round(x, 4) }
fn r3(x: f64) -> f64 { py_round(x, 3) }
fn r2(x: f64) -> f64 { py_round(x, 2) }
fn r0(x: f64) -> f64 { py_round(x, 0) }

fn jnum(v: &Value) -> Option<f64> {
    if let Value::Number(n) = v { n.as_f64() } else { None }
}
fn jbool(v: &Value) -> bool {
    matches!(v, Value::Bool(true))
}
fn jstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}
fn obj(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or(Value::Null)
}
fn is_null(v: &Value) -> bool { matches!(v, Value::Null) }

/// 安全转 float：None/布尔/非数值/NaN/Inf → None。
fn safe_f(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => {
            let x = n.as_f64()?;
            if x.is_finite() { Some(x) } else { None }
        }
        _ => None,
    }
}

/// 归一 K 线（dt/open/high/low/close/volume/amount）。
#[derive(Debug, Clone)]
struct Bar {
    dt: String,
    #[allow(dead_code)]
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    amount: Option<f64>,
}

/// _normalize_bars：兼容 dict 列表（含 "bars" 包裹），过滤非法行。
fn normalize_bars(v: &Value) -> Vec<Bar> {
    let mut src = v;
    if let Some(arr) = v.get("bars") { src = arr; }
    let arr = match src { Value::Array(a) => a, _ => return vec![] };
    let mut out = Vec::new();
    for b in arr {
        let g = |keys: &[&str]| -> Option<&Value> {
            for k in keys { if let Some(x) = b.get(k) { return Some(x); } }
            None
        };
        let dt_v = g(&["dt", "date", "日期"]);
        let o = g(&["open", "开盘价"]).and_then(safe_f);
        let h = g(&["high", "最高价"]).and_then(safe_f);
        let l = g(&["low", "最低价"]).and_then(safe_f);
        let c = g(&["close", "收盘价"]).and_then(safe_f);
        let vol = g(&["volume", "成交量"]).and_then(safe_f).unwrap_or(0.0);
        let amt = g(&["amount", "成交额"]).and_then(safe_f);
        if o.is_none() || h.is_none() || l.is_none() || c.is_none() { continue; }
        let (o, h, l, c) = (o.unwrap(), h.unwrap(), l.unwrap(), c.unwrap());
        if o.min(h).min(l).min(c) <= 0.0 || h < l { continue; }
        let dt = dt_v.and_then(|x| x.as_str()).unwrap_or("");
        let dt = if dt.is_empty() { String::new() } else { dt.chars().take(10).collect() };
        out.push(Bar {
            dt, open: o, high: h, low: l, close: c,
            volume: vol.max(0.0), amount: amt,
        });
    }
    out
}

/// _ma_series：完整 n 日均线序列（前缀和 O(N)），样本不足处 None。
fn ma_series(closes: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; closes.len()];
    if n == 0 || closes.len() < n { return out; }
    let mut run = 0.0;
    for (i, &c) in closes.iter().enumerate() {
        run += c;
        if i >= n { run -= closes[i - n]; }
        if i >= n - 1 { out[i] = Some(run / n as f64); }
    }
    out
}

/// _parse_mas：排序去重的正整数均线组。
fn parse_mas(v: &Value) -> Vec<usize> {
    let mut set = std::collections::BTreeSet::new();
    match v {
        Value::Array(a) => {
            for x in a {
                if let Some(n) = jnum(x) { let n = n as i64; if n > 0 { set.insert(n as usize); } }
            }
        }
        _ => {
            let s = v.as_str().unwrap_or("");
            for tok in s.split(',') {
                let t = tok.trim();
                if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(n) = t.parse::<usize>() { if n > 0 { set.insert(n); } }
                }
            }
        }
    }
    set.into_iter().collect()
}

/// _p：从稀疏 params 取值，缺省用 DEFAULTS（返回克隆避免生命周期问题）。
fn param(params: &Value, key: &str, default: Value) -> Value {
    if let Value::Object(m) = params {
        if let Some(v) = m.get(key) { if !is_null(v) { return v.clone(); } }
    }
    default
}
fn p_num(params: &Value, key: &str, default: f64) -> f64 {
    param(params, key, json!(default)).as_f64().unwrap_or(default)
}
fn p_usize(params: &Value, key: &str, default: usize) -> usize {
    let v = param(params, key, json!(default));
    if let Some(x) = jnum(&v) { x as usize } else { v.as_u64().unwrap_or(default as u64) as usize }
}

fn qtl(lo: f64, hi: f64, c: f64) -> Option<f64> {
    if hi > lo { Some((c - lo) / (hi - lo)) } else { None }
}

// ma 容器：int 键 + 特殊字符串键 _vol5 / _vol20 / _amt20
struct MaMap {
    nums: BTreeMap<usize, Vec<Option<f64>>>,
    vol5: Vec<Option<f64>>,
    #[allow(dead_code)]
    vol20: Vec<Option<f64>>,
    amt20: Vec<Option<f64>>,
}
impl MaMap {
    fn get(&self, n: usize) -> Option<&Vec<Option<f64>>> { self.nums.get(&n) }
}
fn ma_at(m: &[Option<f64>], idx: usize) -> Option<f64> {
    if idx < m.len() { m[idx] } else { None }
}

// ---------------- 六要素判定 ----------------

fn assess_flat(rows: &[Bar], ma: &MaMap, idx: usize, p: &Value) -> Value {
    let win = p_usize(p, "FLAT_WIN", D_FLAT_WIN);
    let tol = p_num(p, "FLAT_TOL", D_FLAT_TOL);
    let down = p_num(p, "FLAT_DOWN_MAX", D_FLAT_DOWN_MAX);
    let qtl_max = p_num(p, "BASE_QTL_MAX", D_BASE_QTL_MAX);
    let qwin = p_usize(p, "BASE_QTL_WIN", D_BASE_QTL_WIN);
    let m250 = ma.get(250).cloned().unwrap_or_default();
    let cur = ma_at(&m250, idx);
    let prev = if idx >= win { ma_at(&m250, idx - win) } else { None };
    if cur.is_none() || prev.is_none() {
        return json!({"ok": false, "flat": false, "base": false, "ma250": null,
                      "chg": null, "qtl": null, "reason": "MA250 历史不足，无法判定走平"});
    }
    let (cur, prev) = (cur.unwrap(), prev.unwrap());
    let chg = if prev != 0.0 { Some(cur / prev - 1.0) } else { None };
    let flat = chg.map(|x| x.abs() <= tol && x >= down).unwrap_or(false);
    let pre = idx.saturating_sub(p_usize(p, "CLUSTER_LOOKBACK", D_CLUSTER_LOOKBACK));
    let seg_lo = pre.saturating_add(1).saturating_sub(qwin); // max(0, pre-qwin+1)
    let seg = &rows[seg_lo..=pre];
    let pre_close = rows[pre].close;
    let hi = seg.iter().map(|r| r.high).fold(f64::NEG_INFINITY, f64::max);
    let lo = seg.iter().map(|r| r.low).fold(f64::INFINITY, f64::min);
    let q = qtl(lo, hi, pre_close);
    let base_ok = q.map(|x| x <= qtl_max).unwrap_or(false);
    let ok = flat && base_ok;
    let reason = if ok {
        "年线走平且突破前处底部区".to_string()
    } else if let Some(c) = chg {
        if !flat { format!("年线{:+.2}%未走平", c * 100.0) }
        else if let Some(qq) = q { format!("突破前价格分位{:.2}偏高", qq) }
        else { "数据不足".to_string() }
    } else { "数据不足".to_string() };
    json!({
        "ok": ok, "flat": flat, "base": base_ok,
        "ma250": r4(cur),
        "chg": chg.map(|x| r3(x * 100.0)),
        "qtl": q.map(r4),
        "reason": reason,
    })
}

fn assess_cluster(rows: &[Bar], ma: &MaMap, idx: usize, p: &Value) -> Value {
    let mas = parse_mas(&param(p, "CLUSTER_MAS", json!("5,10,20,25,30,60")));
    let cmax = p_num(p, "CLUSTER_MAX", D_CLUSTER_MAX);
    let days = p_usize(p, "CLUSTER_DAYS", D_CLUSTER_DAYS);
    let lb = p_usize(p, "CLUSTER_LOOKBACK", D_CLUSTER_LOOKBACK);

    let spread_at = |j: usize| -> Option<f64> {
        let mut vals = Vec::new();
        for &n in &mas {
            if let Some(m) = ma.get(n) {
                if let Some(v) = ma_at(m, j) { vals.push(v); }
            }
        }
        // Python: if len(vals) < max(2, len(mas) - 1): return None
        if vals.len() < 2.max(mas.len().saturating_sub(1)) { return None; }
        let mn = vals.iter().cloned().fold(f64::INFINITY, f64::min);
        let mx = vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        if mn != 0.0 { Some((mx - mn) / mn.abs()) } else { None }
    };

    let (mut ok, mut hit_idx, mut hit_spread) = (false, None, None);
    let lo = days.max(1).saturating_sub(1).max(idx.saturating_sub(lb)); // max(days-1, idx-lb)
    let mut end = idx + 1;
    while end > 0 {
        end -= 1;
        if end < lo { break; }
        let mut all_ok = true;
        let start = end + 1 - days; // may underflow if end<days-1, but lo>=days-1 ensures ok
        for j in start..=end {
            match spread_at(j) { Some(x) if x <= cmax => {}, _ => { all_ok = false; break; } }
        }
        if all_ok {
            ok = true; hit_idx = Some(end); hit_spread = spread_at(end); break;
        }
    }
    let cur = spread_at(idx);
    let reason = if ok {
        format!("突破前曾粘合{:.2}%持续{}日", hit_spread.unwrap_or(0.0) * 100.0, days)
    } else {
        format!("回溯{}日内无连续{}日粘合", lb, days)
    };
    json!({
        "ok": ok, "mas": mas, "spread": cur.map(r4),
        "hit_spread": hit_spread.map(r4),
        "hit_date": hit_idx.map(|i| rows[i].dt.clone()),
        "days": days, "lookback": lb, "reason": reason,
    })
}

fn assess_turn(ma: &MaMap, idx: usize, p: &Value) -> Value {
    let win = p_usize(p, "UP_WIN", D_UP_WIN);
    let rise = p_num(p, "UP_MIN_RISE", D_UP_MIN_RISE);
    let m5 = ma.get(5).cloned().unwrap_or_default();
    let m10 = ma.get(10).cloned().unwrap_or_default();
    let cur = ma_at(&m5, idx);
    let prev = if idx >= win { ma_at(&m5, idx - win) } else { None };
    if cur.is_none() || prev.is_none() {
        return json!({"ok": false, "ma5": null, "rise": null, "reason": "MA5 历史不足"});
    }
    let (cur, prev) = (cur.unwrap(), prev.unwrap());
    let r = if prev != 0.0 { Some(cur / prev - 1.0) } else { None };
    let above10 = ma_at(&m10, idx).map(|v| cur > v).unwrap_or(false);
    let ok = r.map(|x| x > rise && above10).unwrap_or(false);
    let reason = if ok {
        "短期均线向上拐头".to_string()
    } else if let Some(rr) = r {
        format!("MA5 {}日{:+.2}%或未站上MA10", win, rr * 100.0)
    } else { "数据不足".to_string() };
    json!({
        "ok": ok, "ma5": r4(cur), "rise": r.map(|x| r3(x * 100.0)),
        "above_ma10": above10, "reason": reason,
    })
}

fn detect_cross(ma: &MaMap, idx: usize, p: &Value) -> Value {
    let cm = p_usize(p, "CROSS_MA", D_CROSS_MA);
    let aux = p_usize(p, "CROSS_MA_AUX", D_CROSS_MA_AUX);
    let m5 = ma.get(5).cloned().unwrap_or_default();
    let mlong = ma.get(cm).cloned().unwrap_or_default();
    let needed = [ma_at(&m5, idx), ma_at(&m5, idx.saturating_sub(1)),
                  ma_at(&mlong, idx), ma_at(&mlong, idx.saturating_sub(1))];
    if idx < 1 || needed.iter().any(|x| x.is_none()) {
        return json!({"ok": false, "cross": false, "cross_aux": false,
                      "reason": "均线数据不足，无法判定上穿"});
    }
    let cross = ma_at(&m5, idx - 1).unwrap() <= ma_at(&mlong, idx - 1).unwrap()
        && ma_at(&m5, idx).unwrap() > ma_at(&mlong, idx).unwrap();
    let maux = ma.get(aux).cloned().unwrap_or_default();
    let cross_aux = if let (Some(a0), Some(a1)) = (ma_at(&maux, idx), ma_at(&maux, idx.saturating_sub(1))) {
        ma_at(&m5, idx - 1).unwrap() <= a1 && ma_at(&m5, idx).unwrap() > a0
    } else { false };
    json!({
        "ok": cross, "cross": cross, "cross_aux": cross_aux, "ma": cm,
        "ma5": r4(ma_at(&m5, idx).unwrap()), "ma_long": r4(ma_at(&mlong, idx).unwrap()),
        "reason": if cross { format!("MA5 上穿 MA{}", cm) } else { "尚未发生均线级上穿".to_string() },
    })
}

fn assess_pullback(rows: &[Bar], ma: &MaMap, cross_idx: usize, end_idx: usize, p: &Value) -> Value {
    let days = p_usize(p, "PULLBACK_DAYS", D_PULLBACK_DAYS);
    let touch = p_num(p, "PULLBACK_TOUCH", D_PULLBACK_TOUCH);
    let hold = p_num(p, "PULLBACK_HOLD", D_PULLBACK_HOLD);
    let m250 = ma.get(250).cloned().unwrap_or_default();
    let mut touched = false;
    let mut held = false;
    let mut touch_idx = None;
    let hi = end_idx.min(cross_idx + days);
    for j in cross_idx + 1..=hi {
        if let Some(m) = ma_at(&m250, j) {
            if rows[j].low <= m * touch {
                touched = true;
                touch_idx = Some(j);
                if rows[j].close >= m * hold { held = true; }
            }
        }
    }
    let ok = touched && held;
    let reason = if ok {
        "回踩年线获支撑，突破确认".to_string()
    } else if touched {
        "已回踩但未收回".to_string()
    } else { "已回踩，观察中".to_string() };
    json!({"ok": ok, "touched": touched, "held": held, "touch_idx": touch_idx, "reason": reason})
}

fn assess_resurge(rows: &[Bar], ma: &MaMap, idx: usize, p: &Value) -> Value {
    let mult = p_num(p, "RESURGE_VOL", D_RESURGE_VOL);
    let vma = &ma.vol5;
    if idx < 1 || idx >= rows.len() || idx >= vma.len() || ma_at(vma, idx).is_none() {
        return json!({"ok": false, "reason": "量能数据不足"});
    }
    let vol = rows[idx].volume;
    let vbase = if idx - 1 < vma.len() { ma_at(vma, idx - 1) } else { None };
    let ratio = vbase.filter(|b| *b > 0.0).map(|b| vol / b);
    let up = rows[idx].close > rows[idx - 1].close;
    let ok = ratio.map(|x| x >= mult && up).unwrap_or(false);
    json!({
        "ok": ok, "vol_ratio": ratio.map(r3), "up": up,
        "reason": if ok { "回踩后放量上涨".to_string() } else { "尚未出现再放量上涨".to_string() },
    })
}

fn check_filters(rows: &[Bar], ma: &MaMap, idx: usize, p: &Value, context: &Value) -> Value {
    let m5 = ma.get(5).and_then(|m| ma_at(m, idx));
    let m250 = ma.get(250).and_then(|m| ma_at(m, idx));
    let c = rows[idx].close;
    let chase250 = p_num(p, "CHASE_MA250_MAX", D_CHASE_MA250_MAX);
    let chase5 = p_num(p, "CHASE_MA5_MAX", D_CHASE_MA5_MAX);
    let maxgain = p_num(p, "MAX_GAIN_3Y", D_MAX_GAIN_3Y);
    let maxprice = p_num(p, "MAX_PRICE", D_MAX_PRICE);
    let maxcap = p_num(p, "MAX_CAP", D_MAX_CAP);
    let minamt = p_num(p, "MIN_AMOUNT", D_MIN_AMOUNT);

    let d250 = m250.filter(|m| *m > 0.0).map(|m| c / m - 1.0);
    let d5 = m5.filter(|m| *m > 0.0).map(|m| c / m - 1.0);
    let chase_ok = d250.map(|x| x <= chase250).unwrap_or(true)
        && d5.map(|x| x <= chase5).unwrap_or(true);

    let gain = if idx >= 750 && rows[idx - 750].close > 0.0 {
        Some(c / rows[idx - 750].close)
    } else { None };
    let gain_ok = gain.map(|x| x <= maxgain).unwrap_or(true);

    let mut amt = ma_at(&ma.amt20, idx);
    let mut liq_ok = amt.map(|x| minamt <= 0.0 || x >= minamt).unwrap_or(true);
    if amt.is_none() {
        let lo = idx.saturating_sub(20);
        let vals: Vec<f64> = rows[lo..=idx].iter().filter_map(|r| r.amount).collect();
        if !vals.is_empty() {
            amt = Some(vals.iter().sum::<f64>() / vals.len() as f64);
            liq_ok = minamt <= 0.0 || amt.unwrap() >= minamt;
        }
    }

    let price = context.get("price").and_then(safe_f).unwrap_or(c);
    let cap = context.get("mkt_cap").and_then(safe_f);
    let price_ok = maxprice <= 0.0 || price <= maxprice;
    let cap_ok = maxcap <= 0.0 || cap.map(|x| x <= maxcap).unwrap_or(true);

    let mut hard_fail = Vec::new();
    if !chase_ok { hard_fail.push("追高"); }
    if !gain_ok { hard_fail.push("历史涨幅过大"); }
    if !liq_ok { hard_fail.push("流动性不足"); }
    let ok = chase_ok && gain_ok && liq_ok;
    let reason = if ok { "过滤通过".to_string() } else { hard_fail.join("、") };
    json!({
        "chase_ok": chase_ok, "gain_ok": gain_ok, "liq_ok": liq_ok,
        "price_ok": price_ok, "cap_ok": cap_ok,
        "d250": d250.map(|x| r2(x * 100.0)),
        "d5": d5.map(|x| r2(x * 100.0)),
        "gain": gain.map(r2),
        "price": price, "mkt_cap": cap,
        "amount20": amt.map(r0),
        "ok": ok, "hard_fail": hard_fail, "reason": reason,
    })
}

fn check_stop(rows: &[Bar], ma: &MaMap, idx: usize, p: &Value) -> Value {
    let brk = p_num(p, "STOP_BREAK", D_STOP_BREAK);
    let consec_n = p_usize(p, "STOP_CONSEC_DAYS", D_STOP_CONSEC_DAYS);
    let buf = p_num(p, "STOP_BUFFER", D_STOP_BUFFER);
    let m250 = ma.get(250).cloned().unwrap_or_default();
    let m_opt = ma_at(&m250, idx);
    if m_opt.is_none() {
        return json!({"triggered": false, "reason": "数据不足", "stop_price": null});
    }
    let m = m_opt.unwrap();
    let c = rows[idx].close;
    let depth = if m > 0.0 { (m - c) / m } else { 0.0 };
    let by_break = depth >= brk;
    let mut consec = 0usize;
    let mut j = idx + 1;
    while j > 0 {
        j -= 1;
        if let Some(mm) = ma_at(&m250, j) {
            if rows[j].close < mm { consec += 1; } else { break; }
        } else { break; }
    }
    let by_consec = consec >= consec_n;
    let triggered = by_break || by_consec;
    let stop_price = r4(m * (1.0 - brk - buf));
    let reason = if by_break {
        format!("有效跌破：收盘破年线{:.2}%≥{:.1}%", depth * 100.0, brk * 100.0)
    } else if by_consec {
        format!("有效跌破：连续{}日收盘低于年线", consec)
    } else { "未有效跌破".to_string() };
    json!({
        "triggered": triggered, "by_break": by_break, "by_consec": by_consec,
        "depth": r3(depth * 100.0), "consec_days": consec, "ma250": r4(m),
        "stop_price": stop_price, "reason": reason,
    })
}

fn last_cross(ma: &MaMap, idx: usize, p: &Value, lookback: usize) -> Option<usize> {
    let cm = p_usize(p, "CROSS_MA", D_CROSS_MA);
    let m5 = ma.get(5).cloned().unwrap_or_default();
    let ml = ma.get(cm).cloned().unwrap_or_default();
    let lo = 1.max(idx.saturating_sub(lookback));
    let mut j = idx + 1;
    while j > 0 {
        j -= 1;
        if j < lo { break; }
        if j < m5.len() && j < ml.len() {
            if let (Some(a), Some(b), Some(a0), Some(b0)) =
                (ma_at(&m5, j), ma_at(&ml, j), ma_at(&m5, j - 1), ma_at(&ml, j - 1)) {
                if a0 <= b0 && a > b { return Some(j); }
            }
        }
    }
    None
}

fn stage(flat: &Value, cluster: &Value, turn: &Value, cross: &Value,
         pullback: &Value, bull_align: bool) -> (usize, &'static str) {
    if !jbool(&obj(flat, "ok")) { return (1, PHASES[0]); }
    if !jbool(&obj(cluster, "ok")) || !jbool(&obj(turn, "ok")) { return (2, PHASES[1]); }
    if !jbool(&obj(cross, "cross")) { return (3, PHASES[2]); }
    if !(jbool(&obj(pullback, "ok")) || bull_align) { return (4, PHASES[3]); }
    (5, PHASES[4])
}

// ---------------- 主入口 ----------------

pub fn evaluate(bars: &Value, params: Option<&Value>, context: Option<&Value>) -> Value {
    let params = params.cloned().unwrap_or(Value::Null);
    let context = context.cloned().unwrap_or(Value::Null);
    let mut rows = normalize_bars(bars);
    let mut out = json!({
        "verdict": "回避", "verdict_reason": "", "stage": 0, "stage_name": PHASES[0],
        "symbol": context.get("symbol").and_then(|v| v.as_str()).unwrap_or(""),
        "name": context.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("未知"),
        "bars": rows.len(), "disclaimer": DISCLAIMER, "motto": MOTTO,
    });
    let min_bars = p_usize(&params, "MIN_BARS", D_MIN_BARS);
    if rows.len() < min_bars {
        out["verdict_reason"] = json!(format!("日K仅{}根，数据不足", rows.len()));
        return out;
    }
    let lookback = p_usize(&params, "LOOKBACK", D_LOOKBACK).min(rows.len());
    let start = rows.len() - lookback;
    rows = rows[start..].to_vec();
    out["bars"] = json!(rows.len());
    let idx = rows.len() - 1;
    let closes: Vec<f64> = rows.iter().map(|r| r.close).collect();
    let vols: Vec<f64> = rows.iter().map(|r| r.volume).collect();
    let amts: Vec<f64> = rows.iter().map(|r| r.amount.unwrap_or(0.0)).collect();

    let mas = parse_mas(&param(&params, "CLUSTER_MAS", json!("5,10,20,25,30,60")));
    let mut need: BTreeMap<usize, bool> = BTreeMap::new();
    for &n in &mas { need.insert(n, true); }
    for n in [5usize, 10, 20, 25, 30, 60, 250,
              p_usize(&params, "CROSS_MA", D_CROSS_MA),
              p_usize(&params, "CROSS_MA_AUX", D_CROSS_MA_AUX)] { need.insert(n, true); }
    let mut nums = BTreeMap::new();
    for n in need.keys() { nums.insert(*n, ma_series(&closes, *n)); }
    let vol5 = ma_series(&vols, 5);
    let vol20 = ma_series(&vols, p_usize(&params, "VOL_MA_N", D_VOL_MA_N));
    let amt20 = ma_series(&amts, 20);
    let ma = MaMap { nums, vol5, vol20, amt20 };

    let flat = assess_flat(&rows, &ma, idx, &params);
    let cluster = assess_cluster(&rows, &ma, idx, &params);
    let turn = assess_turn(&ma, idx, &params);
    let cross = detect_cross(&ma, idx, &params);
    let cross_idx = if jbool(&obj(&cross, "cross")) {
        Some(idx)
    } else { last_cross(&ma, idx, &params, 30) };
    let pullback = if let Some(ci) = cross_idx {
        assess_pullback(&rows, &ma, ci, idx, &params)
    } else {
        json!({"ok": false, "reason": "尚未上穿"})
    };
    let resurge = assess_resurge(&rows, &ma, idx, &params);
    let filt = check_filters(&rows, &ma, idx, &params, &context);
    let stop = check_stop(&rows, &ma, idx, &params);

    let ma5 = ma.get(5).and_then(|m| ma_at(m, idx));
    let ma10 = ma.get(10).and_then(|m| ma_at(m, idx));
    let ma20 = ma.get(20).and_then(|m| ma_at(m, idx));
    let ma60 = ma.get(60).and_then(|m| ma_at(m, idx));
    let ma250 = ma.get(250).and_then(|m| ma_at(m, idx));
    let bull_align = match (ma5, ma10, ma20, ma60, ma250) {
        (Some(a), Some(b), Some(c), Some(d), Some(e)) => a > b && b > c && c > d && d > e,
        _ => false,
    };

    let (stage_no, stage_name) = stage(&flat, &cluster, &turn, &cross, &pullback, bull_align);
    out["stage"] = json!(stage_no);
    out["stage_name"] = json!(stage_name);

    let checks = json!({
        "平": flat, "粘": cluster, "翘": turn, "穿": cross, "踩": pullback,
        "涨": resurge, "筛选": filt, "止损": stop,
    });
    // 去掉各 check 的 mas 字段（Python: {kk:vv for ... if kk!="mas"}）
    let mut checks_clean = Map::new();
    if let Value::Object(m) = &checks {
        for (k, v) in m {
            let mut vm = v.as_object().cloned().unwrap_or_default();
            vm.remove("mas");
            checks_clean.insert(k.clone(), Value::Object(vm));
        }
    }
    out["checks"] = Value::Object(checks_clean);
    out["snap"] = json!({
        "close": r4(closes[idx]), "ma5": ma5.map(r4), "ma10": ma10.map(r4),
        "ma20": ma20.map(r4), "ma60": ma60.map(r4), "ma250": ma250.map(r4),
        "vol": r0(vols[idx]), "date": rows[idx].dt.clone(),
    });
    out["stop_price"] = obj(&stop, "stop_price");
    out["stop_triggered"] = json!(jbool(&obj(&stop, "triggered")));
    out["bull_align"] = json!(bull_align);

    let hard = vec![
        jbool(&obj(&flat, "flat")), jbool(&obj(&cluster, "ok")),
        jbool(&obj(&turn, "ok")), jbool(&obj(&cross, "cross")),
        jbool(&obj(&filt, "chase_ok")), !jbool(&obj(&stop, "triggered")),
    ];
    let soft = vec![
        jbool(&obj(&cross, "cross_aux")), jbool(&obj(&pullback, "ok")),
        bull_align, jbool(&obj(&filt, "gain_ok")),
    ];
    let hard_pass = hard.iter().filter(|x| **x).count();
    let mut rules = Vec::new();
    for (i, (text, sev)) in IRON_RULES.iter().enumerate() {
        let (passed, level) = if i < hard.len() {
            (hard[i], "hard")
        } else if i - hard.len() < soft.len() {
            (soft[i - hard.len()], "soft")
        } else {
            (if *sev == "soft" { jbool(&obj(&filt, "gain_ok")) } else { true }, *sev)
        };
        rules.push(json!({"no": i + 1, "text": text, "severity": level, "passed": passed}));
    }
    out["rules"] = json!(rules);
    out["hard_pass"] = json!(format!("{}/{}", hard_pass, hard.len()));

    let stop_trig = jbool(&obj(&stop, "triggered"));
    let filt_ok = jbool(&obj(&filt, "ok"));
    let flat_ok = jbool(&obj(&flat, "ok"));
    let cluster_ok = jbool(&obj(&cluster, "ok"));
    let cross_cross = jbool(&obj(&cross, "cross"));
    let pullback_ok = jbool(&obj(&pullback, "ok"));
    let (verdict, reason) = if stop_trig {
        ("回避", format!("收盘有效跌破年线，止损退出、绝不恋战：{}", jstr(&stop, "reason")))
    } else if !filt_ok {
        ("回避", format!("筛选未过：{}", jstr(&filt, "reason")))
    } else if hard.iter().all(|x| *x) && (pullback_ok || bull_align || cross_cross) {
        ("候选", "年线走平+均线粘合翘头+MA5上穿MA250，量价与止损齐备".to_string())
    } else if stage_no >= 3 || flat_ok || cluster_ok {
        ("观察", format!("处{}阶段，等待突破/回踩确认", stage_name))
    } else {
        ("回避", if !flat_ok { jstr(&flat, "reason").to_string() }
                 else { "底部结构未成立".to_string() })
    };
    out["verdict"] = json!(verdict);
    out["verdict_reason"] = json!(reason);
    out
}

pub fn compact(a: &Value) -> Value {
    let checks = obj(a, "checks");
    let snap = obj(a, "snap");
    // Python: checks.get(name, {}).get("ok")
    let ck = |name: &str| jbool(&obj(&obj(&checks, name), "ok"));
    json!({
        "verdict": obj(a, "verdict"),
        "verdict_reason": obj(a, "verdict_reason"),
        "stage": obj(a, "stage"),
        "stage_name": obj(a, "stage_name"),
        "close": obj(&snap, "close"),
        "ma250": obj(&snap, "ma250"),
        "date": obj(&snap, "date"),
        "平": ck("平"), "粘": ck("粘"), "翘": ck("翘"), "穿": ck("穿"),
        "穿辅助": jbool(&obj(&obj(&checks, "穿"), "cross_aux")),
        "踩": ck("踩"), "涨": ck("涨"),
        "d250": obj(&obj(&checks, "筛选"), "d250"),
        "gain": obj(&obj(&checks, "筛选"), "gain"),
        "stop": obj(a, "stop_price"), "stop_triggered": obj(a, "stop_triggered"),
        "hard": obj(a, "hard_pass"), "bull_align": obj(a, "bull_align"),
        "disclaimer": DISCLAIMER,
    })
}

// ---------------- 单测 ----------------
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn basics_and_helpers() {
        assert_eq!(r4(1.23456), 1.2346);
        let mas = parse_mas(&json!("5,10,5,25,3"));
        assert_eq!(mas, vec![3, 5, 10, 25]);
        let closes = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let m = ma_series(&closes, 3);
        assert_eq!(m[2], Some(2.0));
        assert_eq!(m[4], Some(4.0));
        assert!(m[1].is_none());
    }
}
