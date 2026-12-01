//! mystery-core::candlestick —— 典型 K 线组合形态识别（W244，阶段3展示规则原生化）。
//!
//! 与 `mystery/core/candlestick_patterns.py` 逐字对齐：纯函数、零 IO，只吃 Bar 列表。
//! 14 个检测器（多方炮/仙人指路/早晨之星/…/多方炮4变体），日 K / 周 K 各自独立调用。
//! 结果仅展示、不进综合评分、不改任何信号。
//!
//! 对齐要点：
//!   - `round(x, n)` Python correctly-rounded（half-even）→ 用 `format!("{:.n}", x)` 再 parse；
//!   - detail 内数值用 serde_json::Value，int 与 float 分别产出，保证 JSON 形态一致；
//!   - hits 按 date 降序，每形态保留最近 `per` 个。

use serde_json::{json, Value};

const EPS: f64 = 1e-9;

/// 单根 K 线（date 对应 Python Bar.dt，取前10位）。
#[derive(Debug, Clone, Default)]
pub struct Bar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub date: String,
}

/// 形态元数据（code / 名称 / 方向 / 最少 K 线数），顺序即注册表顺序。
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub code: &'static str,
    pub name: &'static str,
    pub direction: &'static str,
    pub min_bars: usize,
}

pub const PATTERN_SPECS: &[Spec] = &[
    Spec { code: "duofangpao", name: "多方炮", direction: "看涨", min_bars: 3 },
    Spec { code: "xianrenzhilu", name: "仙人指路", direction: "看涨", min_bars: 21 },
    Spec { code: "zaochenzhixing", name: "早晨之星", direction: "看涨", min_bars: 3 },
    Spec { code: "huanghunzhixing", name: "黄昏之星", direction: "看跌", min_bars: 3 },
    Spec { code: "hongsanbing", name: "红三兵", direction: "看涨", min_bars: 3 },
    Spec { code: "sanzhiwuya", name: "三只乌鸦", direction: "看跌", min_bars: 3 },
    Spec { code: "chuitouxian", name: "锤头线", direction: "看涨", min_bars: 11 },
    Spec { code: "shejizhixing", name: "射击之星", direction: "看跌", min_bars: 21 },
    Spec { code: "kanzhangtunmo", name: "看涨吞没", direction: "看涨", min_bars: 2 },
    Spec { code: "kandietunmo", name: "看跌吞没", direction: "看跌", min_bars: 2 },
    Spec { code: "gap_duofangpao", name: "跳空多方炮", direction: "看涨", min_bars: 6 },
    Spec { code: "liangyang_liangyin", name: "两阳夹两阴", direction: "看涨", min_bars: 5 },
    Spec { code: "diedie_duofangpao", name: "叠叠多方炮", direction: "看涨", min_bars: 7 },
    Spec { code: "duofangpao_pending", name: "多方炮蓄势(待确认)", direction: "中性", min_bars: 8 },
];

/// 注册表顺序的全部 code。
pub fn pattern_codes() -> Vec<String> {
    PATTERN_SPECS.iter().map(|s| s.code.to_string()).collect()
}

/// 多方炮变体分组（code 列表）。
pub fn pattern_group_variants() -> Vec<String> {
    ["gap_duofangpao", "liangyang_liangyin", "diedie_duofangpao", "duofangpao_pending"]
        .iter().map(|s| s.to_string()).collect()
}

fn spec_of(code: &str) -> Option<&'static Spec> {
    PATTERN_SPECS.iter().find(|s| s.code == code)
}

/// 归一化启用列表：None/空 → 全部；非法 code 忽略；保持注册表顺序去重。
pub fn resolve_enabled(enabled: Option<&[String]>) -> Vec<String> {
    match enabled {
        None => pattern_codes(),
        Some(list) if list.is_empty() => pattern_codes(),
        Some(list) => {
            let wanted: Vec<&str> = list.iter().map(|x| x.trim()).filter(|x| !x.is_empty()).collect();
            PATTERN_SPECS.iter()
                .filter(|s| wanted.contains(&s.code))
                .map(|s| s.code.to_string())
                .collect()
        }
    }
}

// ---------------- 数值/字符串对齐工具 ----------------

/// Python `round(x, n)`：先按 n 位小数格式化（correctly-rounded, half-even）再解析回 f64。
fn py_round(x: f64, n: usize) -> f64 {
    if !x.is_finite() { return x; }
    let s = format!("{:.*}", n, x);
    s.parse::<f64>().unwrap_or(x)
}

fn f2(x: f64) -> String { format!("{:.2}", x) }

// ---------------- 基础量（逐字对齐 Python） ----------------

fn body(b: &Bar) -> f64 { (b.close - b.open).abs() }
fn amp(b: &Bar) -> f64 { (b.high - b.low).max(EPS) }
fn up_shadow(b: &Bar) -> f64 { (b.high - b.open.max(b.close)).max(0.0) }
fn dn_shadow(b: &Bar) -> f64 { (b.open.min(b.close) - b.low).max(0.0) }
fn yang(b: &Bar) -> bool { b.close > b.open + EPS }
fn yin(b: &Bar) -> bool { b.close < b.open - EPS }

/// idx（含）往前 n 根收盘均价；不足返回 None。
fn ma(bs: &[Bar], n: usize, idx: usize) -> Option<f64> {
    if idx + 1 < n || n == 0 { return None; }
    // 先加后减，避免 (idx - n) 在 idx==n-1 时下溢（Rust 左结合）。
    let start = (idx + 1) - n;
    let sum: f64 = bs[start..=idx].iter().map(|b| b.close).sum();
    Some(sum / n as f64)
}

fn avg_body(bs: &[Bar], n: usize, idx: usize) -> f64 {
    if idx + 1 < n || n == 0 { return 0.0; }
    let start = (idx + 1) - n;
    let sum: f64 = bs[start..=idx].iter().map(body).sum();
    sum / n as f64
}

/// 近 n 根涨幅(%)，基准为 idx-n 的收盘。
fn pct_chg(bs: &[Bar], n: usize, idx: usize) -> f64 {
    if idx < n { return 0.0; }
    let j = idx - n;
    if bs[j].close <= 0.0 { return 0.0; }
    (bs[idx].close / bs[j].close - 1.0) * 100.0
}

/// 现价在近 n 根最高/最低区间中的位置（0=最低, 1=最高）。
fn high_pos(bs: &[Bar], n: usize, idx: usize) -> f64 {
    let lo = bs[idx.saturating_sub(n - 1)..=idx].iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let hi = bs[idx.saturating_sub(n - 1)..=idx].iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
    if hi - lo <= EPS { return 0.5; }
    (bs[idx].close - lo) / (hi - lo)
}

/// 今量 / 前 n 日均量（不含当日）；无数据返回 0。
fn vol_ratio(bs: &[Bar], idx: usize, n: usize) -> f64 {
    let j0 = idx.saturating_sub(n);
    let prev = &bs[j0..idx];
    if prev.is_empty() { return 0.0; }
    let avg: f64 = prev.iter().map(|b| b.volume).sum::<f64>() / prev.len() as f64;
    if avg > 0.0 { bs[idx].volume / avg } else { 0.0 }
}

// ---------------- 14 个检测器：(bs, i) -> Option<detail Value> ----------------

fn p_duofangpao(bs: &[Bar], i: usize) -> Option<Value> {
    let (a, b, c) = (&bs[i - 2], &bs[i - 1], &bs[i]);
    if !(yang(a) && yin(b) && yang(c)) { return None; }
    if c.close <= a.close { return None; }
    if body(c) < body(b) { return None; }
    if b.low < a.open - body(a) * 0.5 { return None; }
    let vr = if b.volume > 0.0 { c.volume / b.volume } else { 0.0 };
    if vr < 1.0 { return None; }
    Some(json!({
        "三根": format!("{}/{} → {}/{} → {}/{}", f2(a.open), f2(a.close), f2(b.open), f2(b.close), f2(c.open), f2(c.close)),
        "量比(三/二)": py_round(vr, 2),
        "收盘创新高": true,
    }))
}

fn long_upper_small_body(b: &Bar) -> bool {
    let (bd, am) = (body(b), amp(b));
    let (up, dn) = (up_shadow(b), dn_shadow(b));
    up >= 2.0 * bd && up >= 0.55 * am && bd <= 0.35 * am && dn <= up * 0.35 + EPS
}

fn p_xianrenzhilu(bs: &[Bar], i: usize) -> Option<Value> {
    let b = &bs[i];
    if !long_upper_small_body(b) || !yang(b) { return None; }
    let chg20 = pct_chg(bs, 20, i);
    let pos60 = high_pos(bs, 60, i);
    let ma20 = ma(bs, 20, i);
    if !(chg20 > 0.0 && chg20 < 15.0 && pos60 < 0.85 && ma20.is_some() && b.close >= ma20.unwrap()) {
        return None;
    }
    Some(json!({
        "上影/实体": py_round(up_shadow(b) / body(b).max(EPS), 2),
        "近20日涨幅%": py_round(chg20, 1),
        "近60日位置": py_round(pos60, 2),
        "量比(前5日)": py_round(vol_ratio(bs, i, 5), 2),
        "站上MA20": true,
    }))
}

fn p_shejizhixing(bs: &[Bar], i: usize) -> Option<Value> {
    let b = &bs[i];
    if !long_upper_small_body(b) { return None; }
    let chg20 = pct_chg(bs, 20, i);
    let pos60 = high_pos(bs, 60, i);
    if !(chg20 >= 15.0 || pos60 >= 0.85) { return None; }
    Some(json!({
        "上影/实体": py_round(up_shadow(b) / body(b).max(EPS), 2),
        "近20日涨幅%": py_round(chg20, 1),
        "近60日位置": py_round(pos60, 2),
        "量比(前5日)": py_round(vol_ratio(bs, i, 5), 2),
    }))
}

fn p_zaochenzhixing(bs: &[Bar], i: usize) -> Option<Value> {
    let (a, b, c) = (&bs[i - 2], &bs[i - 1], &bs[i]);
    let reference = avg_body(bs, 10, i - 2);
    if !(yin(a) && body(a) >= reference.max(EPS) * 0.9) { return None; }
    if body(b) > body(a) * 0.45 { return None; }
    if b.close > a.close + EPS { return None; }
    if !(yang(c) && c.close >= (a.open + a.close) / 2.0) { return None; }
    let mid = (a.open + a.close) / 2.0;
    Some(json!({
        "深入阴线实体%": py_round((c.close - mid) / body(a).max(EPS) * 100.0, 1),
        "星线实体": py_round(body(b), 2),
        "大阴实体": py_round(body(a), 2),
    }))
}

fn p_huanghunzhixing(bs: &[Bar], i: usize) -> Option<Value> {
    let (a, b, c) = (&bs[i - 2], &bs[i - 1], &bs[i]);
    let reference = avg_body(bs, 10, i - 2);
    if !(yang(a) && body(a) >= reference.max(EPS) * 0.9) { return None; }
    if body(b) > body(a) * 0.45 { return None; }
    if b.close < a.close - EPS { return None; }
    if !(yin(c) && c.close <= (a.open + a.close) / 2.0) { return None; }
    let mid = (a.open + a.close) / 2.0;
    Some(json!({
        "深入阳线实体%": py_round((mid - c.close) / body(a).max(EPS) * 100.0, 1),
        "星线实体": py_round(body(b), 2),
        "大阳实体": py_round(body(a), 2),
    }))
}

fn p_hongsanbing(bs: &[Bar], i: usize) -> Option<Value> {
    let (a, b, c) = (&bs[i - 2], &bs[i - 1], &bs[i]);
    if !(yang(a) && yang(b) && yang(c)) { return None; }
    if !(a.close < b.close && b.close < c.close) { return None; }
    if !(b.open >= a.open && b.open <= a.close + EPS) { return None; }
    if !(c.open >= b.open && c.open <= b.close + EPS) { return None; }
    if body(c) > body(a) * 2.5 { return None; }
    Some(json!({
        "三连阳收盘": format!("{} → {} → {}", f2(a.close), f2(b.close), f2(c.close)),
        "实体比(末/首)": py_round(body(c) / body(a).max(EPS), 2),
    }))
}

fn p_sanzhiwuya(bs: &[Bar], i: usize) -> Option<Value> {
    let (a, b, c) = (&bs[i - 2], &bs[i - 1], &bs[i]);
    if !(yin(a) && yin(b) && yin(c)) { return None; }
    if !(a.close > b.close && b.close > c.close) { return None; }
    Some(json!({
        "三连阴收盘": format!("{} → {} → {}", f2(a.close), f2(b.close), f2(c.close)),
        "近20日涨幅%": py_round(pct_chg(bs, 20, i), 1),
    }))
}

fn p_chuitouxian(bs: &[Bar], i: usize) -> Option<Value> {
    let b = &bs[i];
    let (bd, am) = (body(b), amp(b));
    let (up, dn) = (up_shadow(b), dn_shadow(b));
    if !(dn >= 2.0 * bd && dn >= 0.55 * am && bd <= 0.35 * am && up <= dn * 0.35 + EPS) {
        return None;
    }
    let ma5 = ma(bs, 5, i);
    let pos60 = high_pos(bs, 60, i);
    let below_ma5 = ma5.is_some() && b.close < ma5.unwrap();
    if !(below_ma5 || pos60 <= 0.25) { return None; }
    Some(json!({
        "下影/实体": py_round(dn / bd.max(EPS), 2),
        "近60日位置": py_round(pos60, 2),
        "收盘低于MA5": below_ma5,
    }))
}

fn p_kanzhangtunmo(bs: &[Bar], i: usize) -> Option<Value> {
    let (y, t) = (&bs[i - 1], &bs[i]);
    if !(yin(y) && yang(t)) { return None; }
    if !(t.open <= y.close + EPS && t.close >= y.open - EPS) { return None; }
    Some(json!({
        "昨阴": format!("{}→{}", f2(y.open), f2(y.close)),
        "今阳": format!("{}→{}", f2(t.open), f2(t.close)),
        "量比(前5日)": py_round(vol_ratio(bs, i, 5), 2),
    }))
}

fn p_kandietunmo(bs: &[Bar], i: usize) -> Option<Value> {
    let (y, t) = (&bs[i - 1], &bs[i]);
    if !(yang(y) && yin(t)) { return None; }
    if !(t.open >= y.close - EPS && t.close <= y.open + EPS) { return None; }
    Some(json!({
        "昨阳": format!("{}→{}", f2(y.open), f2(y.close)),
        "今阴": format!("{}→{}", f2(t.open), f2(t.close)),
        "量比(前5日)": py_round(vol_ratio(bs, i, 5), 2),
    }))
}

fn p_gap_duofangpao(bs: &[Bar], i: usize) -> Option<Value> {
    if i < 3 { return None; }
    let (prev, a, b, c) = (&bs[i - 3], &bs[i - 2], &bs[i - 1], &bs[i]);
    let gap_lo = prev.high;
    let gap_hi = a.low;
    if !(yang(a) && yin(b) && yang(c)) { return None; }
    if gap_hi <= gap_lo + EPS { return None; }
    if c.close <= a.close { return None; }
    if body(c) < body(b) { return None; }
    if b.low < gap_lo - EPS { return None; }
    let later = &bs[i + 1..];
    let support_lo = std::iter::once(b.low)
        .chain(std::iter::once(c.low))
        .chain(later.iter().map(|x| x.low))
        .fold(f64::INFINITY, f64::min);
    let held = support_lo >= gap_lo - EPS;
    let verdict = if later.is_empty() {
        format!("突破缺口 {}~{} 暂获支撑（回踩最低 {}，尚无后续K线，待验证）",
                f2(gap_lo), f2(gap_hi), f2(support_lo))
    } else if held {
        format!("突破缺口 {}~{} 得到支撑（后续 {} 根最低 {}，未回补）",
                f2(gap_lo), f2(gap_hi), later.len(), f2(support_lo))
    } else {
        format!("突破缺口 {}~{} 已回补（最低 {} 跌破 {}），支撑失效",
                f2(gap_lo), f2(gap_hi), f2(support_lo), f2(gap_lo))
    };
    Some(json!({
        "重点观察": verdict,
        "缺口区间": format!("{}~{}", f2(gap_lo), f2(gap_hi)),
        "缺口幅度%": if gap_lo > 0.0 { py_round((gap_hi / gap_lo - 1.0) * 100.0, 2) } else { 0.0 },
        "缺口支撑": if held { "守住" } else { "回补" },
        "后续根数": later.len() as i64,
        "回踩最低": py_round(support_lo, 2),
        "三根收盘": format!("{} → {} → {}", f2(a.close), f2(b.close), f2(c.close)),
    }))
}

fn p_liangyang_liangyin(bs: &[Bar], i: usize) -> Option<Value> {
    if i < 3 { return None; }
    let (a, b, c, d) = (&bs[i - 3], &bs[i - 2], &bs[i - 1], &bs[i]);
    if !(yang(a) && yin(b) && yin(c) && yang(d)) { return None; }
    if d.close <= a.close { return None; }
    if b.low.min(c.low) < a.open - body(a) * 0.5 { return None; }
    let va = a.volume;
    if va <= 0.0 { return None; }
    let avg_adj = (b.volume + c.volume) / 2.0;
    let ratio = avg_adj / va;
    let shrunk = ratio <= 0.85;
    let verdict = format!("调整期{}（两阴均量/首阳量 {:.2}{}）",
        if shrunk { "缩量" } else { "未缩量" },
        ratio,
        if shrunk { "，浮筹清洗充分" } else { "，抛压仍存需警惕" });
    Some(json!({
        "重点观察": verdict,
        "调整缩量": if shrunk { "是" } else { "否" },
        "两阴均量/首阳量": py_round(ratio, 2),
        "首阳量": py_round(va, 0),
        "两阴均量": py_round(avg_adj, 0),
        "末阳量/首阳量": py_round(d.volume / va, 2),
        "四根收盘": format!("{} → {} → {} → {}", f2(a.close), f2(b.close), f2(c.close), f2(d.close)),
    }))
}

fn p_diedie_duofangpao(bs: &[Bar], i: usize) -> Option<Value> {
    // 4 阳=7 根 / 3 阳=5 根；优先更长结构
    for n_yang in [4usize, 3usize] {
        let n_bars = 2 * n_yang - 1;
        if i + 1 < n_bars { continue; }
        let start = (i + 1) - n_bars;
        let w = &bs[start..=i];
        let yangs: Vec<&Bar> = w.iter().step_by(2).collect();
        let yins: Vec<&Bar> = w.iter().skip(1).step_by(2).collect();
        if !yangs.iter().all(|x| yang(x)) || !yins.iter().all(|x| yin(x)) { continue; }
        let closes: Vec<f64> = yangs.iter().map(|x| x.close).collect();
        if !(1..closes.len()).all(|k| closes[k] > closes[k - 1] + EPS) { continue; }
        let lows: Vec<f64> = yins.iter().map(|x| x.low).collect();
        let rising = (1..lows.len()).all(|k| lows[k] > lows[k - 1] + EPS);
        let seq = lows.iter().map(|x| f2(*x)).collect::<Vec<_>>().join(" → ");
        let verdict = format!("每次回调低点{}（{}）{}",
            if rising { "逐级抬高" } else { "未逐级抬高" },
            seq,
            if rising { "，上攻节奏健康" } else { "，动能有衰减风险" });
        return Some(json!({
            "重点观察": verdict,
            "回调低点抬高": if rising { "是" } else { "否" },
            "回调低点序列": seq,
            "叠加组数": yins.len() as i64,
            "上攻收盘": closes.iter().map(|x| f2(*x)).collect::<Vec<_>>().join(" → "),
            "区间涨幅%": if closes[0] > 0.0 { py_round((closes[closes.len()-1] / closes[0] - 1.0) * 100.0, 2) } else { 0.0 },
        }));
    }
    None
}

fn p_duofangpao_pending(bs: &[Bar], i: usize) -> Option<Value> {
    if i != bs.len() - 1 || i < 4 { return None; }
    let (a, b, c) = (&bs[i - 2], &bs[i - 1], &bs[i]);
    if !yang(a) { return None; }
    let ref_body = avg_body(bs, 10, i - 3);
    if body(a) < ref_body.max(EPS) * 1.3 { return None; }
    let vr = vol_ratio(bs, i - 2, 5);
    if vr < 1.2 { return None; }
    if body(b).max(body(c)) > body(a) * 0.5 { return None; }
    if b.volume.max(c.volume) > a.volume * 0.85 { return None; }
    let guard = a.open + body(a) * 0.3;
    if b.close.min(c.close) < guard { return None; }
    if b.low.min(c.low) < a.low - amp(a) * 0.1 { return None; }
    let trigger = a.high.max(b.high).max(c.high);
    let verdict = format!("下周一若放量阳线收盘站上 {} 则确认多方炮；跌破 {}（首阳实体下沿）则蓄势失败",
        f2(trigger), f2(a.open));
    Some(json!({
        "重点观察": verdict,
        "状态": "待确认",
        "确认位": py_round(trigger, 2),
        "失守位": py_round(a.open, 2),
        "首阳量比(前5日)": py_round(vr, 2),
        "两日缩量比": py_round(((b.volume + c.volume) / 2.0) / a.volume.max(EPS), 2),
        "两日实体/首阳": py_round(((body(b) + body(c)) / 2.0) / body(a).max(EPS), 2),
        "三根收盘": format!("{} → {} → {}", f2(a.close), f2(b.close), f2(c.close)),
        "首阳日期": a.date.clone(),
    }))
}

fn detect(code: &str, bs: &[Bar], i: usize) -> Option<Value> {
    match code {
        "duofangpao" => p_duofangpao(bs, i),
        "xianrenzhilu" => p_xianrenzhilu(bs, i),
        "zaochenzhixing" => p_zaochenzhixing(bs, i),
        "huanghunzhixing" => p_huanghunzhixing(bs, i),
        "hongsanbing" => p_hongsanbing(bs, i),
        "sanzhiwuya" => p_sanzhiwuya(bs, i),
        "chuitouxian" => p_chuitouxian(bs, i),
        "shejizhixing" => p_shejizhixing(bs, i),
        "kanzhangtunmo" => p_kanzhangtunmo(bs, i),
        "kandietunmo" => p_kandietunmo(bs, i),
        "gap_duofangpao" => p_gap_duofangpao(bs, i),
        "liangyang_liangyin" => p_liangyang_liangyin(bs, i),
        "diedie_duofangpao" => p_diedie_duofangpao(bs, i),
        "duofangpao_pending" => p_duofangpao_pending(bs, i),
        _ => None,
    }
}

// ---------------- 对外主入口 ----------------

/// hits → 简短中文摘要（按 code 去重取最近 limit 个）；无命中返回 "—"。
pub fn format_summary(hits: &[Value], limit: usize) -> String {
    if hits.is_empty() { return "—".into(); }
    let mut seen = std::collections::HashSet::new();
    let mut uniq: Vec<&Value> = Vec::new();
    for h in hits {
        let code = h.get("code").and_then(|v| v.as_str()).unwrap_or("");
        if seen.contains(code) { continue; }
        seen.insert(code.to_string());
        uniq.push(h);
    }
    let parts: Vec<String> = uniq.into_iter().take(limit.max(1)).map(|h| {
        let date = h.get("date").and_then(|v| v.as_str()).unwrap_or("");
        let d = if date.len() > 5 { &date[5..] } else { "-" };
        let arrow = match h.get("direction").and_then(|v| v.as_str()) {
            Some("看涨") => "多", Some("看跌") => "空", _ => "中",
        };
        let name = h.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        format!("{}({}·{})", name, if d.is_empty() { "-" } else { d }, arrow)
    }).collect();
    if parts.is_empty() { "—".into() } else { parts.join("、") }
}

/// hits → 「重点观察」聚合文本（按 code 去重，分号连接）；无返回 "—"。
pub fn format_focus(hits: &[Value], limit: usize) -> String {
    if hits.is_empty() { return "—".into(); }
    let mut seen = std::collections::HashSet::new();
    let mut parts: Vec<String> = Vec::new();
    for h in hits {
        let code = h.get("code").and_then(|v| v.as_str()).unwrap_or("");
        if seen.contains(code) { continue; }
        let focus = h.get("detail").and_then(|d| d.get("重点观察")).and_then(|v| v.as_str());
        let Some(focus) = focus else { continue; };
        if focus.is_empty() { continue; }
        seen.insert(code.to_string());
        let name = h.get("name").and_then(|v| v.as_str()).unwrap_or("?");
        parts.push(format!("{}：{}", name, focus));
        if parts.len() >= limit.max(1) { break; }
    }
    if parts.is_empty() { "—".into() } else { parts.join("；") }
}

/// 在最近 lookback 根 K 线内检测启用的组合形态。
/// 返回与 Python `detect_combo_patterns` 同构的 Value。
pub fn detect_combo_patterns(
    bars: &[Bar],
    period: &str,
    enabled: Option<&[String]>,
    lookback: usize,
    max_hits_per_pattern: usize,
) -> Value {
    let codes = resolve_enabled(enabled);
    let lb = lookback.max(5);
    let per = max_hits_per_pattern.max(1);
    if bars.is_empty() || codes.is_empty() {
        return json!({
            "period": period, "lookback": lb, "n_bars": bars.len(),
            "enabled": codes, "n_hits": 0, "hits": [], "summary": "—", "focus": "—",
        });
    }

    let start = bars.len().saturating_sub(lb);
    let mut per_code: std::collections::HashMap<&str, Vec<Value>> = std::collections::HashMap::new();
    for c in &codes { per_code.insert(c.as_str(), Vec::new()); }

    for code in &codes {
        let Some(sp) = spec_of(code) else { continue; };
        let i0 = start.max(sp.min_bars.saturating_sub(1));
        if i0 >= bars.len() { continue; }
        let got = per_code.get_mut(code.as_str()).unwrap();
        for i in i0..bars.len() {
            let Some(det) = detect(code, bars, i) else { continue; };
            got.push(json!({
                "code": code,
                "name": sp.name,
                "direction": sp.direction,
                "date": bars[i].date,
                "detail": det,
            }));
            if got.len() >= per * 4 {
                let keep = got.len() - per;
                got.drain(0..keep);
            }
        }
    }

    let mut hits: Vec<Value> = Vec::new();
    for code in &codes {
        if let Some(got) = per_code.get_mut(code.as_str()) {
            let tail: Vec<Value> = got.split_off(got.len().saturating_sub(per));
            let mut rev = tail;
            rev.reverse();
            hits.extend(rev);
        }
    }
    hits.sort_by(|a, b| {
        let da = a.get("date").and_then(|v| v.as_str()).unwrap_or("");
        let db = b.get("date").and_then(|v| v.as_str()).unwrap_or("");
        db.cmp(da)
    });
    let summary = format_summary(&hits, 3);
    let focus = format_focus(&hits, 3);
    let n_hits = hits.len();
    json!({
        "period": period, "lookback": lb, "n_bars": bars.len(),
        "enabled": codes, "n_hits": n_hits, "hits": hits,
        "summary": summary, "focus": focus,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_enabled_basic() {
        assert_eq!(resolve_enabled(None).len(), 14);
        let sel = vec!["duofangpao".to_string(), "bogus".to_string()];
        assert_eq!(resolve_enabled(Some(&sel)), vec!["duofangpao".to_string()]);
    }

    #[test]
    fn empty_safe() {
        let r = detect_combo_patterns(&[], "daily", None, 60, 2);
        assert_eq!(r["n_hits"], 0);
        assert_eq!(r["summary"], "—");
    }
}
