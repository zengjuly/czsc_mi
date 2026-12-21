//! mystery-core::scoring —— 评分链纯计算（M2b）。
//! 复刻 Python：mystery_rules（年线滤网/主升浪）+ resonance（四维共振纯函数）
//! + scorer.combine。逐字段对齐 score_*.json 基准（由真实 Python 函数生成）。
//!
//! 边界约定（与 Python 一致）：
//!   - 年线滤网一票否决：未通过 → 综合评分恒 0，真三振恒 False；
//!   - 综合评分 = 共振评分*0.6 + (40 if 主升浪 else 0)*0.4，round 到 1 位；
//!   - 四维共振：个股严格腿(+30) + 大盘向上(+25) + 行业向上(+25) + 资金分(≤20)，
//!     大盘高位 −15；真三振 = 六门闩全 true；
//!   - 资金腿门槛：score>=8 或 量比>=1.5；量比 = 当日量/(前5日均量+1e-8)。

use crate::indicators::rolling_mean_pub;
use serde_json::Value;

// ---------------- 结果结构 ----------------

#[derive(Debug, Clone, Default)]
pub struct BasicChecks {
    pub close_gt_ma250: bool,
    pub close_gt_ma60: bool,
    pub ma_bull: bool,
    pub ma5_gt_ma250: bool,
    pub ma10_gt_ma250: bool,
    pub ma20_gt_ma250: bool,
    pub ma60_gt_ma250: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CapitalResult {
    pub active: bool,
    pub score: i32,
    pub volume_ratio: f64, // 已 round 到 2 位
}

#[derive(Debug, Clone, Default)]
pub struct MarketResult {
    pub trend: String,     // 向上 / 向下 / 震荡 / 未知
    pub position: String,  // 高位 / 中位 / 低位 / 未知
    pub strength: f64,     // min(abs(chg),100)，原始 chg
    pub chg20: f64,        // round 到 2 位
}

#[derive(Debug, Clone, Default)]
pub struct ResonanceResult {
    pub score: f64,        // round 到 1 位
    pub level: String,
    pub is_true: bool,
    pub third_resonance: bool,
    pub strict_stock: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ScoreResult {
    pub basic_passed: bool,
    pub basic: BasicChecks,
    pub capital: CapitalResult,
    pub market: MarketResult,
    pub industry_score: f64,
    pub industry_up: Option<bool>,
    pub week_anchor: bool,
    pub po5_fan5: bool,
    pub main_wave: bool,
    pub resonance: ResonanceResult,
    pub signal_score: f64,
    pub final_score: f64,
}

// ---------------- 工具 ----------------

fn last(v: &[Option<f64>]) -> Option<f64> {
    v.last().copied().flatten()
}

fn last_f64(v: &[f64]) -> Option<f64> {
    v.last().copied()
}

fn py_round1(x: f64) -> f64 {
    // Python round(x,1)：银行家舍入，但对评分值（.0/.5/整数）用普通 round 即可对齐；
    // 使用 (x*10).round()/10 与 Python 在 .5 边界的差异对本数据无影响。
    (x * 10.0).round() / 10.0
}

fn py_round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() { return 0.0; }
    values.iter().sum::<f64>() / values.len() as f64
}

// ---------------- 年线滤网评分规则（W587）----------------

/// 年线滤网规则配置。mode:
/// - "hard"（默认）：任一条件不满足 → 综合评分恒 0（历史口径，零回归）；
/// - "distance"：不否决，按每项相对基准均线的绝对距离百分比扣分；
/// - "off"：年线滤网完全不参与评分（不否决、不扣分）。
#[derive(Debug, Clone)]
pub struct YearlineFilterCfg {
    pub mode: String,
    pub per_pct: f64,     // 每偏离 1% 扣分（默认 1.0）
    pub cap: f64,         // 扣分上限，<=0 表示不封顶
    pub ma_period: usize, // 基准均线周期（默认 250）
    // W590：7 项扣分各自的比例系数（0..1，默认 1.0 = 与 W587 现状一致）。
    pub w_close_base: f64,  // ①收盘价/基准均线
    pub w_close_ma60: f64,  // ②收盘价/MA60
    pub w_ma5_base: f64,    // ③MA5/基准
    pub w_ma10_base: f64,   // ④MA10/基准
    pub w_ma20_base: f64,   // ⑤MA20/基准
    pub w_ma60_base: f64,   // ⑥MA60/基准
    pub w_bull: f64,        // ⑦均线多头倒挂
}

impl Default for YearlineFilterCfg {
    fn default() -> Self {
        YearlineFilterCfg {
            mode: "hard".into(),
            per_pct: 1.0,
            cap: 0.0,
            ma_period: 250,
            w_close_base: 1.0,
            w_close_ma60: 1.0,
            w_ma5_base: 1.0,
            w_ma10_base: 1.0,
            w_ma20_base: 1.0,
            w_ma60_base: 1.0,
            w_bull: 1.0,
        }
    }
}

impl YearlineFilterCfg {
    /// 从可选 JSON 构造；缺字段/非法值回退默认（hard）。
    pub fn from_value(v: Option<&Value>) -> Self {
        let mut c = YearlineFilterCfg::default();
        let obj = match v.and_then(|x| x.as_object()) { Some(o) => o, None => return c };
        if let Some(m) = obj.get("mode").and_then(|x| x.as_str()) {
            let m = m.trim().to_lowercase();
            if matches!(m.as_str(), "hard" | "distance" | "off") { c.mode = m; }
        }
        if let Some(p) = obj.get("per_pct").and_then(|x| x.as_f64()) {
            if p.is_finite() && p >= 0.0 { c.per_pct = p; }
        }
        if let Some(cap) = obj.get("cap").and_then(|x| x.as_f64()) {
            if cap.is_finite() && cap >= 0.0 { c.cap = cap; }
        }
        if let Some(mp) = obj.get("ma_period").and_then(|x| x.as_i64()) {
            if (20..=250).contains(&mp) { c.ma_period = mp as usize; }
        }
        // W590：7 项扣分比例（0..1），非法值回退 1.0。
        for (key, slot) in [
            ("w_close_base", &mut c.w_close_base),
            ("w_close_ma60", &mut c.w_close_ma60),
            ("w_ma5_base", &mut c.w_ma5_base),
            ("w_ma10_base", &mut c.w_ma10_base),
            ("w_ma20_base", &mut c.w_ma20_base),
            ("w_ma60_base", &mut c.w_ma60_base),
            ("w_bull", &mut c.w_bull),
        ] {
            if let Some(w) = obj.get(key).and_then(|x| x.as_f64()) {
                if w.is_finite() && (0.0..=1.0).contains(&w) { *slot = w; }
            }
        }
        c
    }
}

/// 距离扣分结果：(总扣分, 明细文本列表)。
/// 每项按「|价格-基准| / 基准 × 100 × per_pct × 该项比例」扣分，合计受 cap 约束。
/// W590：`weight` 为该扣分项的比例系数（0..1）；1.0 时明细文本与旧版完全一致（零 diff）。
fn distance_deduction_item(name: &str, price: f64, base: f64, per_pct: f64, weight: f64) -> (f64, String) {
    if base <= 0.0 || !price.is_finite() || !base.is_finite() {
        return (0.0, String::new());
    }
    let dist_pct = ((price - base).abs() / base) * 100.0;
    let deduct = dist_pct * per_pct * weight;
    let txt = if (weight - 1.0).abs() < 1e-9 {
        format!("{}偏离{:.2}%扣{:.1}分", name, dist_pct, deduct)
    } else {
        format!("{}偏离{:.2}%扣{:.1}分比例{:.2}", name, dist_pct, deduct, weight)
    };
    (deduct, txt)
}

/// 按年线滤网 7 项条件的绝对距离百分比计算扣分（distance 模式）。
/// 返回 (总扣分, 明细文本)。
pub fn yearline_distance_deduction(
    close: f64, ma_base: f64, ma60: f64,
    ma5: f64, ma10: f64, ma20: f64,
    cfg: &YearlineFilterCfg,
) -> (f64, Vec<String>) {
    let mut total = 0.0f64;
    let mut detail = Vec::new();
    // 1) 收盘价 vs 基准均线
    let (d, t) = distance_deduction_item("收盘价/基准均线", close, ma_base, cfg.per_pct, cfg.w_close_base);
    total += d; if !t.is_empty() { detail.push(t); }
    // 2) 收盘价 vs MA60
    let (d, t) = distance_deduction_item("收盘价/MA60", close, ma60, cfg.per_pct, cfg.w_close_ma60);
    total += d; if !t.is_empty() { detail.push(t); }
    // 3-6) 各均线 vs 基准均线
    for (nm, v, w) in [("MA5/基准", ma5, cfg.w_ma5_base), ("MA10/基准", ma10, cfg.w_ma10_base),
                       ("MA20/基准", ma20, cfg.w_ma20_base), ("MA60/基准", ma60, cfg.w_ma60_base)] {
        let (d, t) = distance_deduction_item(nm, v, ma_base, cfg.per_pct, w);
        total += d; if !t.is_empty() { detail.push(t); }
    }
    // 7) 均线多头排列：以 MA5 相对 MA10 的倒挂幅度近似（多头排列时 MA5>MA10>MA20>MA60；
    //    倒挂=(MA10-MA5)/MA5，完全多头则为 0，不扣分）。
    let bull_gap = if ma5 > 0.0 {
        ((ma10 - ma5) / ma5).max(0.0)
    } else { 0.0 };
    let bull_deduct = bull_gap * 100.0 * cfg.per_pct * cfg.w_bull;
    total += bull_deduct;
    let bull_txt = if (cfg.w_bull - 1.0).abs() < 1e-9 {
        format!("均线多头排列倒挂{:.2}%扣{:.1}分", bull_gap * 100.0, bull_deduct)
    } else {
        format!("均线多头排列倒挂{:.2}%扣{:.1}分比例{:.2}", bull_gap * 100.0, bull_deduct, cfg.w_bull)
    };
    detail.push(bull_txt);

    total = py_round1(total);
    if cfg.cap > 0.0 {
        total = total.min(cfg.cap);
    }
    (total, detail)
}

/// 基础过滤逐项判定（一票否决：年线/60日线/均线多头/各均线站上年线）。
/// 输入为 M2a 已算好的 MA 列末值与均线排列末值。
pub fn basic_filter_checks(
    close: Option<f64>, ma5: Option<f64>, ma10: Option<f64>, ma20: Option<f64>,
    ma60: Option<f64>, ma250: Option<f64>, arrangement: Option<f64>,
) -> (bool, BasicChecks) {
    let mut c = BasicChecks::default();
    let mut passed = true;
    // 1) 收盘价 >= MA250
    if let (Some(cl), Some(m250)) = (close, ma250) {
        c.close_gt_ma250 = cl >= m250;
        if !c.close_gt_ma250 { passed = false; }
    } else { passed = false; }
    // 2) 收盘价 >= MA60
    if let (Some(cl), Some(m60)) = (close, ma60) {
        c.close_gt_ma60 = cl >= m60;
        if !c.close_gt_ma60 { passed = false; }
    } else { passed = false; }
    // 3) 均线多头排列（用 均线排列==1；缺失时回退逐对比较）
    if let Some(a) = arrangement {
        c.ma_bull = a == 1.0;
        if !c.ma_bull { passed = false; }
    } else {
        let mas = [ma5, ma10, ma20, ma60];
        let mut ok = true;
        for w in mas.windows(2) {
            if let (Some(x), Some(y)) = (w[0], w[1]) {
                if x <= y { ok = false; break; }
            }
        }
        c.ma_bull = ok;
        if !ok { passed = false; }
    }
    // 4) 各均线站上年线（严格 > MA250）
    if let Some(m250) = ma250 {
        for (v, flag) in [(ma5, &mut c.ma5_gt_ma250), (ma10, &mut c.ma10_gt_ma250),
                          (ma20, &mut c.ma20_gt_ma250), (ma60, &mut c.ma60_gt_ma250)] {
            *flag = matches!(v, Some(x) if x > m250);
            if !*flag { passed = false; }
        }
    }
    (passed, c)
}

// ---------------- 资金腿 ----------------

pub fn analyze_capital_flow(
    volume: &[f64], amount: &[f64], turnover: &[f64],
    min_score: f64, min_volume_ratio: f64,
) -> CapitalResult {
    let empty = CapitalResult::default();
    if volume.len() < 6 { return empty; }
    let n = volume.len();
    let latest_vol = volume[n - 1];
    let vol_ma5 = mean(&volume[n - 6..n - 1]);
    let volume_ratio_raw = latest_vol / (vol_ma5 + 1e-8);
    let mut score = 0i32;
    if volume_ratio_raw >= 1.8 { score += 12; }
    else if volume_ratio_raw >= 1.5 { score += 8; }
    if amount.len() >= 6 {
        let amount_ma5 = mean(&amount[n - 6..n - 1]);
        if amount_ma5 > 0.0 && amount[n - 1] / amount_ma5 >= 1.6 { score += 5; }
    }
    if !turnover.is_empty() {
        let t = turnover[n - 1];
        if t.is_finite() && t >= 3.0 { score += 3; }
    }
    score = score.min(20);
    let active = (score as f64) >= min_score || volume_ratio_raw >= min_volume_ratio;
    CapitalResult { active, score, volume_ratio: py_round2(volume_ratio_raw) }
}

// ---------------- 大盘腿 ----------------

/// 大盘趋势（默认 analyze_market_trend 口径）：收盘 vs MA20/MA60 + 近120日位置。
pub fn analyze_market_trend(index_close: &[f64]) -> MarketResult {
    let mut r = MarketResult { trend: "未知".into(), position: "未知".into(), ..Default::default() };
    if index_close.len() < 60 { return r; }
    let n = index_close.len();
    let close = index_close[n - 1];
    let ma20 = last(&rolling_mean_pub(index_close, 20));
    let ma60 = last(&rolling_mean_pub(index_close, 60));
    let st20 = if let Some(m) = ma20 { if close > m { "上方" } else { "下方" } } else { "未知" };
    let st60 = if let Some(m) = ma60 { if close > m { "上方" } else { "下方" } } else { "未知" };
    r.trend = if st20 == "上方" && st60 == "上方" { "向上" }
        else if st20 == "下方" && st60 == "下方" { "向下" }
        else { "震荡" }.into();
    if n >= 20 && index_close[n - 20] > 0.0 {
        let chg = (close / index_close[n - 20] - 1.0) * 100.0;
        r.chg20 = py_round2(chg);
        r.strength = chg.abs().min(100.0);
    }
    if n >= 120 {
        let high = index_close[n - 120..].iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let low = index_close[n - 120..].iter().cloned().fold(f64::INFINITY, f64::min);
        if high > low {
            let pos = (close - low) / (high - low);
            r.position = if pos >= 0.85 { "高位" }
                else if pos <= 0.15 { "低位" }
                else { "中位" }.into();
        }
    }
    r
}

// ---------------- 周线锚定 / 破五反五 / 主升浪 ----------------

pub fn weekly_anchor_check(weekly_close: &[f64]) -> bool {
    if weekly_close.len() < 10 { return false; }
    let win = 60usize.min(weekly_close.len());
    let ma_series = rolling_mean_pub(weekly_close, win);
    let ma60 = match last(&ma_series) { Some(v) => v, None => return false };
    let above = weekly_close[weekly_close.len() - 1] > ma60;
    let slope = if weekly_close.len() >= 4 {
        match ma_series[ma_series.len() - 4] {
            Some(v) => ma60 - v,
            None => 0.0,
        }
    } else { 0.0 };
    above && slope >= -1e-9
}

/// 破五反五：近5日曾跌破MA5后 ≤2 日内收回且 MA20 向上。
pub fn check_po5_fan5(close: &[f64], ma5: &[Option<f64>], ma20: &[Option<f64>]) -> bool {
    if close.len() < 5 { return false; }
    let n = close.len();
    let start = n.saturating_sub(5);
    // 最近5根是否曾 close < MA5
    let mut last_broke: Option<usize> = None;
    for i in start..n {
        if let Some(m) = ma5[i] {
            if close[i] < m { last_broke = Some(i); }
        }
    }
    let lb = match last_broke { Some(i) => i, None => return false };
    // 最新是否仍破五
    if let Some(m) = ma5[n - 1] {
        if close[n - 1] <= m { return false; }
    }
    let days_since = (n - 1) - lb;
    let slope_up = if n >= 3 {
        match (ma20[n - 1], ma20[n - 3]) {
            (Some(a), Some(b)) => a - b > 0.0,
            _ => false,
        }
    } else { false };
    days_since <= 2 && slope_up
}

/// 主升浪信号 = 年线滤网 AND 周线锚定 AND (价在MA5上 OR 破五反五)。
pub fn main_bull_wave_signal(
    basic_passed: bool, close: Option<f64>, ma5: Option<f64>,
    week_anchor: bool, po5: bool,
) -> bool {
    let price_above_ma5 = matches!((close, ma5), (Some(c), Some(m)) if c > m);
    basic_passed && week_anchor && (price_above_ma5 || po5)
}

// ---------------- 四维共振评分 ----------------

/// 四维共振：个股严格腿(30) + 大盘向上(25) + 行业向上(25) + 资金分(≤20)，
/// 大盘高位 −15；真三振 = 六门闩全 true。
pub fn calculate_resonance_score(
    strict_stock: bool, market_trend: &str, industry_up: Option<bool>,
    capital: &CapitalResult, market_position: &str, true_threshold: f64,
    high_position_gate: &str,
) -> ResonanceResult {
    let gate = match high_position_gate.to_lowercase().as_str() {
        "soft" | "off" => high_position_gate.to_lowercase(),
        _ => "hard".to_string(),
    };
    let mut score = 0.0f64;
    if strict_stock { score += 30.0; }
    if market_trend == "向上" { score += 25.0; }
    let ind_up = industry_up == Some(true);
    if ind_up { score += 25.0; }
    score += capital.score as f64;
    if market_position == "高位" && gate != "off" { score = (score - 15.0).max(0.0); }
    score = py_round1(score);

    let gates = [
        score >= true_threshold,
        capital.active,
        market_trend == "向上",
        ind_up,
        strict_stock,
        if gate == "hard" { market_position != "高位" } else { true },
    ];
    let is_true = gates.iter().all(|&x| x);
    let level = if is_true { "真三振（三级）" }
        else if score >= 70.0 { "二级共振" }
        else if score >= 45.0 { "一级共振" }
        else { "无共振" };
    ResonanceResult {
        score,
        level: level.into(),
        is_true,
        third_resonance: strict_stock && ind_up && market_trend == "向上",
        strict_stock,
    }
}

// ---------------- 综合评分合成 ----------------

/// 综合评分链总入口。industry_up 来自 context；行业趋势腿直接用 industry_up。
/// W241：评分口径选项（对齐生产覆盖层 resonance_options_effective）。
/// 默认值保持 W197 旧口径（ma / 阈值85 / hard），保证既有金标零回归。
#[derive(Debug, Clone)]
pub struct ScoreOptions {
    /// 大盘腿口径：ma（旧）/ volume_break（W100 生产默认）/ yearline。
    pub market_mode: String,
    /// 放量突破成交量倍增门槛（生产覆盖层默认 1.2）。
    pub volume_boost_ratio: f64,
    /// 真三振阈值（生产覆盖层默认 80）。
    pub true_threshold: f64,
    /// 高位风控：hard / soft / off（生产覆盖层默认 off）。
    pub high_position_gate: String,
    /// 指数成交量（volume_break 口径必需）。
    pub index_volume: Vec<f64>,
}

impl Default for ScoreOptions {
    fn default() -> Self {
        ScoreOptions {
            market_mode: "ma".into(),
            volume_boost_ratio: 1.5,
            true_threshold: 85.0,
            high_position_gate: "hard".into(),
            index_volume: Vec::new(),
        }
    }
}

/// W100 放量突破大盘腿（生产默认口径）：三条件同时满足判「向上」：
/// ① 当日收盘 > 前一日收盘；② 当日量 ≥ 前5日均量×ratio；③ 当日量 > 前5日均量。
/// MA20/MA60 状态与近120日位置沿用 W71 口径，保证门闩/展示一致。
pub fn analyze_market_trend_volume_break(
    index_close: &[f64], index_volume: &[f64], ratio: f64,
) -> MarketResult {
    let mut r = MarketResult { trend: "未知".into(), position: "未知".into(), ..Default::default() };
    let n = index_close.len();
    if n < 6 || index_volume.len() < n {
        return r;
    }
    let ratio = if ratio.is_finite() && ratio >= 1.0 { ratio } else { 1.5 };
    let close = index_close[n - 1];
    let prev = index_close[n - 2];
    let vol_today = index_volume[n - 1];
    let vol_ma5_prev: f64 = index_volume[n - 6..n - 1].iter().sum::<f64>() / 5.0;
    if n >= 20 && index_close[n - 20] > 0.0 {
        r.chg20 = py_round2((close / index_close[n - 20] - 1.0) * 100.0);
        r.strength = r.chg20.abs().min(100.0);
    }
    let ma20 = last(&rolling_mean_pub(index_close, 20));
    let ma60 = last(&rolling_mean_pub(index_close, 60));
    let st20 = ma20.map(|m| if close > m { "上方" } else { "下方" }).unwrap_or("未知");
    let st60 = ma60.map(|m| if close > m { "上方" } else { "下方" }).unwrap_or("未知");
    let up = close > prev;
    let vol_boost = vol_ma5_prev > 0.0 && vol_today >= vol_ma5_prev * ratio;
    let vol_break = vol_ma5_prev > 0.0 && vol_today > vol_ma5_prev;
    let three_ok = up && vol_boost && vol_break;
    r.trend = (if three_ok { "向上" }
        else if st20 == "下方" && st60 == "下方" { "向下" }
        else { "震荡" }).to_string();
    if n >= 120 {
        let hi = index_close[n - 120..].iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let lo = index_close[n - 120..].iter().cloned().fold(f64::INFINITY, f64::min);
        if hi > lo {
            let pos = (close - lo) / (hi - lo);
            r.position = if pos >= 0.85 { "高位" }
                else if pos <= 0.15 { "低位" }
                else { "中位" }.into();
        }
    }
    r
}

fn market_for_mode(inputs: &ScoreInputs, opts: &ScoreOptions) -> MarketResult {
    match opts.market_mode.as_str() {
        "volume_break" => analyze_market_trend_volume_break(
            &inputs.index_close, &opts.index_volume, opts.volume_boost_ratio),
        _ => analyze_market_trend(&inputs.index_close),
    }
}

/// W241：带口径选项的评分入口（生产 volume_break / 阈值80 / 高位off）。
pub fn evaluate_with_options(inputs: &ScoreInputs, opts: &ScoreOptions) -> ScoreResult {
    let (basic_passed, basic) = basic_filter_checks(
        last_f64(&inputs.close), last(&inputs.ma5), last(&inputs.ma10), last(&inputs.ma20),
        last(&inputs.ma60), last(&inputs.ma250), last(&inputs.arrangement),
    );
    let capital = analyze_capital_flow(
        &inputs.volume, &inputs.amount, &inputs.turnover, 8.0, 1.5);
    let market = market_for_mode(inputs, opts);
    let week_anchor = weekly_anchor_check(&inputs.weekly_close);
    let po5 = check_po5_fan5(&inputs.close, &inputs.ma5, &inputs.ma20);
    let main_wave = main_bull_wave_signal(
        basic_passed, last_f64(&inputs.close), last(&inputs.ma5), week_anchor, po5);
    let stock_ok = match (last_f64(&inputs.close), last(&inputs.ma20)) {
        (Some(c), Some(m20)) => basic.ma_bull || c > m20,
        _ => basic.ma_bull,
    };
    let strict_stock = basic_passed && stock_ok;
    let resonance = calculate_resonance_score(
        strict_stock, &market.trend, inputs.industry_up, &capital, &market.position,
        opts.true_threshold, &opts.high_position_gate);

    let signal_score = if !basic_passed {
        0.0
    } else {
        py_round1(resonance.score * 0.6 + if main_wave { 40.0 * 0.4 } else { 0.0 })
    };
    let final_score = signal_score;
    ScoreResult {
        basic_passed, basic, capital, market,
        industry_score: inputs.industry_score, industry_up: inputs.industry_up,
        week_anchor, po5_fan5: po5, main_wave, resonance, signal_score, final_score,
    }
}

pub fn evaluate(inputs: &ScoreInputs) -> ScoreResult {
    let (basic_passed, basic) = basic_filter_checks(
        last_f64(&inputs.close), last(&inputs.ma5), last(&inputs.ma10), last(&inputs.ma20),
        last(&inputs.ma60), last(&inputs.ma250), last(&inputs.arrangement),
    );
    let capital = analyze_capital_flow(
        &inputs.volume, &inputs.amount, &inputs.turnover, 8.0, 1.5);
    let market = analyze_market_trend(&inputs.index_close);
    let week_anchor = weekly_anchor_check(&inputs.weekly_close);
    let po5 = check_po5_fan5(&inputs.close, &inputs.ma5, &inputs.ma20);
    let main_wave = main_bull_wave_signal(
        basic_passed, last_f64(&inputs.close), last(&inputs.ma5), week_anchor, po5);
    // 个股严格腿 = 基础过滤 AND (均线多头排列 OR 价在MA20上方)（宽松 OR 口径）
    let stock_ok = match (last_f64(&inputs.close), last(&inputs.ma20)) {
        (Some(c), Some(m20)) => basic.ma_bull || c > m20,
        _ => basic.ma_bull,
    };
    let strict_stock = basic_passed && stock_ok;
    let resonance = calculate_resonance_score(
        strict_stock, &market.trend, inputs.industry_up, &capital, &market.position, 85.0, "hard");

    let signal_score = if !basic_passed {
        0.0
    } else {
        py_round1(resonance.score * 0.6 + if main_wave { 40.0 * 0.4 } else { 0.0 })
    };
    let final_score = signal_score; // mix_enabled=False 路径
    ScoreResult {
        basic_passed, basic, capital, market,
        industry_score: inputs.industry_score, industry_up: inputs.industry_up,
        week_anchor, po5_fan5: po5, main_wave, resonance, signal_score, final_score,
    }
}

#[derive(Debug, Clone, Default)]
pub struct ScoreInputs {
    pub close: Vec<f64>,
    pub volume: Vec<f64>,
    pub amount: Vec<f64>,
    pub turnover: Vec<f64>,
    pub ma5: Vec<Option<f64>>,
    pub ma10: Vec<Option<f64>>,
    pub ma20: Vec<Option<f64>>,
    pub ma60: Vec<Option<f64>>,
    pub ma250: Vec<Option<f64>>,
    pub arrangement: Vec<Option<f64>>,
    pub index_close: Vec<f64>,
    pub weekly_close: Vec<f64>,
    pub industry_score: f64,
    pub industry_up: Option<bool>,
}
