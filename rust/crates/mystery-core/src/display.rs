//! mystery-core::display —— 展示型规则（不进综合评分）。
//! M2c 第一批：多周期方向因子 / 换手风格标签 / 自适应 VAP-ATR 平台。
//! 全部为纯函数，输入由调用方从 K 线构造，输出与 Python 快照逐字段对齐。

use crate::indicators::rolling_mean_pub;

// ---------------------------------------------------------------------------
// 通用工具
// ---------------------------------------------------------------------------

/// Python round(x, ndigits)：基于真实二进制值的 half-to-even。
/// 用格式化实现以避免 `(x*10^n).round()/10^n` 的二次舍入误差
/// （例：round(68.35,1)=68.3，而 (x*10).round_ties_even()/10=68.4）。
fn round_n(x: f64, n: i32) -> f64 {
    format!("{:.*}", n as usize, x).parse::<f64>().unwrap()
}

/// min_periods 可配置的滚动均值（朴素增量；用于 ATR 中间量，末尾会 round，误差无影响）。
fn rolling_mean_minp(v: &[Option<f64>], w: usize, minp: usize) -> Vec<Option<f64>> {
    let n = v.len();
    let mut out = vec![None; n];
    if w == 0 { return out; }
    let mut sum = 0.0f64;
    let mut cnt = 0i64;
    for i in 0..n {
        if let Some(x) = v[i] { sum += x; cnt += 1; }
        if i >= w {
            if let Some(x) = v[i - w] { sum -= x; cnt -= 1; }
        }
        if cnt >= minp as i64 && cnt > 0 {
            out[i] = Some(sum / cnt as f64);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 多周期方向因子（mystery.core.multi_period）
// ---------------------------------------------------------------------------

const MPD_BONUS_PAIR: f64 = 4.0;
const MPD_PENALTY_PAIR: f64 = 9.0;
const MPD_SLOPE_THRESHOLD: f64 = 1.0;

#[derive(Debug, Clone)]
pub struct PeriodDir {
    pub trend: String,
    pub dir: i32,
    pub slope_pct: f64,
    pub ma_bull: bool,
}

impl PeriodDir {
    fn empty() -> Self {
        PeriodDir { trend: "数据不足".into(), dir: 0, slope_pct: 0.0, ma_bull: false }
    }
}

/// 单周期方向：MA 多头排列 + MA20 斜率（%）。
pub fn period_direction(close: &[f64], freq: &str) -> PeriodDir {
    if close.len() < 20 {
        return PeriodDir::empty();
    }
    let ma5 = rolling_mean_pub(close, 5);
    let ma10 = rolling_mean_pub(close, 10);
    let ma20 = rolling_mean_pub(close, 20);
    let (m5, m10, m20, c) = match (ma5.last().copied().flatten(),
                                   ma10.last().copied().flatten(),
                                   ma20.last().copied().flatten(),
                                   close.last().copied()) {
        (Some(a), Some(b), Some(cc), Some(d)) => (a, b, cc, d),
        _ => return PeriodDir::empty(),
    };
    let bull = m5 > m10 && m10 > m20 && c > m20;
    let bear = m5 < m10 && m10 < m20;
    let trend = if bull { "多头" } else if bear { "空头" } else { "震荡" };
    let dir = if bull { 1 } else if bear { -1 } else { 0 };

    let win = match freq { "1M" => 6, "1w" => 8, _ => 20 };
    let mut slope = 0.0f64;
    if ma20.len() > win {
        if let Some(prev) = ma20[ma20.len() - 1 - win] {
            if prev != 0.0 {
                slope = (m20 - prev) / prev * 100.0;
            }
        }
    }
    PeriodDir { trend: trend.into(), dir, slope_pct: round_n(slope, 2), ma_bull: bull }
}

fn trend_class(trend: &str) -> &'static str {
    match trend { "多头" => "bull", "空头" => "bear", _ => "neutral" }
}

#[derive(Debug, Clone)]
pub struct MpdFactor {
    pub month_trend: String,
    pub week_trend: String,
    pub day_trend: String,
    pub month_slope: f64,
    pub week_slope: f64,
    pub day_slope: f64,
    pub baseline: f64,
    pub bonus: f64,
    pub penalty: f64,
    pub notes: Vec<String>,
    pub complete: bool,
}

/// 多周期方向因子：月线基线权重 + 周/日同向加分 − 逆势降权。
pub fn compute_multi_period_factor(
    daily: Option<&[f64]>,
    weekly: Option<&[f64]>,
    monthly: Option<&[f64]>,
) -> MpdFactor {
    let has = |s: Option<&[f64]>| s.map(|x| x.len() >= 20).unwrap_or(false);
    let m = if has(monthly) { Some(period_direction(monthly.unwrap(), "1M")) } else { None };
    let w = if has(weekly) { Some(period_direction(weekly.unwrap(), "1w")) } else { None };
    let d = if has(daily) { Some(period_direction(daily.unwrap(), "1d")) } else { None };

    let mut notes: Vec<String> = Vec::new();
    let (baseline, baseline_note) = match &m {
        Some(md) if md.trend != "数据不足" => {
            let sign = if md.slope_pct > MPD_SLOPE_THRESHOLD { "up" }
                else if md.slope_pct < -MPD_SLOPE_THRESHOLD { "down" } else { "flat" };
            let b = match (trend_class(&md.trend), sign) {
                ("bull", "up") => 1.15, ("bull", "flat") => 1.05, ("bull", "down") => 1.00,
                ("neutral", "up") => 1.05, ("neutral", "flat") => 1.00, ("neutral", "down") => 0.95,
                ("bear", "up") => 0.95, ("bear", "flat") => 0.85, ("bear", "down") => 0.70,
                _ => 1.0,
            };
            // Python f-string 对 float 始终带小数点（1.0 而非 1）
            let b_py = if b == (b as i64) as f64 { format!("{:.1}", b) } else { format!("{}", b) };
            (b, format!("月线{}(斜率{:+.1}%)→基线权重{}", md.trend, md.slope_pct, b_py))
        }
        _ => (1.0, "月线数据不足→基线权重1.0(中性)".to_string()),
    };
    notes.push(baseline_note);

    let mut pairs: Vec<(String, String, i32, i32)> = Vec::new();
    if let (Some(wv), Some(mv)) = (&w, &m) { pairs.push(("周线".into(), "月线".into(), wv.dir, mv.dir)); }
    if let (Some(dv), Some(mv)) = (&d, &m) { pairs.push(("日线".into(), "月线".into(), dv.dir, mv.dir)); }
    if let (Some(wv), Some(dv)) = (&w, &d) { pairs.push(("周线".into(), "日线".into(), wv.dir, dv.dir)); }

    let mut bonus = 0.0f64;
    let mut penalty = 0.0f64;
    for (na, nb, da, db) in pairs {
        if da == 0 || db == 0 { continue; }
        if da == db {
            bonus += MPD_BONUS_PAIR;
            notes.push(format!("{}与{}同向(+{:.0})", na, nb, MPD_BONUS_PAIR));
        } else {
            penalty += MPD_PENALTY_PAIR;
            notes.push(format!("{}逆{}大周期(-{:.0})", na, nb, MPD_PENALTY_PAIR));
        }
    }

    MpdFactor {
        month_trend: m.as_ref().map(|x| x.trend.clone()).unwrap_or_else(|| "数据不足".into()),
        week_trend: w.as_ref().map(|x| x.trend.clone()).unwrap_or_else(|| "数据不足".into()),
        day_trend: d.as_ref().map(|x| x.trend.clone()).unwrap_or_else(|| "数据不足".into()),
        month_slope: m.as_ref().map(|x| x.slope_pct).unwrap_or(0.0),
        week_slope: w.as_ref().map(|x| x.slope_pct).unwrap_or(0.0),
        day_slope: d.as_ref().map(|x| x.slope_pct).unwrap_or(0.0),
        baseline: round_n(baseline, 3),
        bonus: round_n(bonus, 1),
        penalty: round_n(penalty, 1),
        notes,
        complete: m.is_some() && w.is_some() && d.is_some(),
    }
}

/// 将因子应用到基准分；base<=0 原样返回（不复活否决股）。
pub fn apply_factor(base_score: f64, f: &MpdFactor) -> f64 {
    if base_score <= 0.0 { return base_score; }
    let modv = base_score * f.baseline + f.bonus - f.penalty;
    round_n(modv.min(100.0).max(0.0), 1)
}

// ---------------------------------------------------------------------------
// 换手 / 风格标签（mystery.core.turnover_tag）
// ---------------------------------------------------------------------------

/// 近端 20 日均换手(%) → 分档键。
pub fn turnover_tag(turn: Option<f64>) -> &'static str {
    let v = match turn { Some(x) if x.is_finite() => x, _ => return "unknown" };
    if v <= 0.0 { return "unknown"; }
    if v >= 70.0 { return "flee"; }
    if v >= 25.0 { return "heavy"; }
    if (8.0..=15.0).contains(&v) { return "inflow"; }
    if (3.0..=5.0).contains(&v) { return "absorb"; }
    "other"
}

pub fn turnover_tag_cn(turn: Option<f64>) -> &'static str {
    match turnover_tag(turn) {
        "unknown" => "未知", "absorb" => "吸筹区(3-5)", "inflow" => "流入(8-15)",
        "heavy" => "高换手(≥25)", "flee" => "极端换手(≥70)", _ => "常规",
    }
}

pub fn style_tag(turn: Option<f64>, yearline_pass: Option<bool>, main_bull: Option<bool>) -> &'static str {
    let t = turnover_tag(turn);
    let high_turn = t == "heavy" || t == "flee"
        || (turn.is_some() && t != "unknown" && turn.unwrap() >= 15.0);
    let trend_side = yearline_pass.unwrap_or(false) || main_bull.unwrap_or(false);
    if t == "unknown" && yearline_pass.is_none() && main_bull.is_none() { return "unknown"; }
    if high_turn && trend_side { return "mixed"; }
    if high_turn { return "sentiment"; }
    if trend_side { return "trend"; }
    "unknown"
}

pub fn style_tag_cn(turn: Option<f64>, yearline_pass: Option<bool>, main_bull: Option<bool>) -> &'static str {
    match style_tag(turn, yearline_pass, main_bull) {
        "unknown" => "未知", "sentiment" => "情绪", "trend" => "趋势", _ => "混合",
    }
}

// ---------------------------------------------------------------------------
// 自适应 VAP-ATR 平台（mystery.core.platform）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DailyBars {
    pub close: Vec<f64>,
    pub open: Vec<f64>,
    pub high: Vec<f64>,
    pub low: Vec<f64>,
    pub volume: Vec<f64>,
    pub turnover: Vec<f64>,
}

#[derive(Debug, Clone)]
pub struct PlatformResult {
    pub poc: Option<f64>,
    pub upper: Option<f64>,
    pub lower: Option<f64>,
    pub atr: Option<f64>,
    pub breakout: bool,
    pub adaptive_n: usize,
    pub atr_m: usize,
    pub k: f64,
    pub avg_turnover: Option<f64>,
    pub theoretical_n: Option<f64>,
}

/// get_cn_poc：50-bin 成交量加权 POC。
fn cn_poc(pcore: &[f64], vol: &[f64]) -> Option<f64> {
    if pcore.is_empty() { return None; }
    let mut lo_v = f64::INFINITY;
    let mut hi_v = f64::NEG_INFINITY;
    for &x in pcore { if x < lo_v { lo_v = x; } if x > hi_v { hi_v = x; } }
    if !(lo_v < hi_v) { return Some((lo_v + hi_v) / 2.0); }
    const NB: usize = 49; // 50 个边界 → 49 个 bin
    let step = (hi_v - lo_v) / NB as f64;
    let mut bins = vec![0.0f64; NB + 1];
    for i in 0..NB { bins[i] = lo_v + (i as f64) * step; }
    bins[NB] = hi_v;
    let mut hist = vec![0.0f64; NB];
    for (&v, &w) in pcore.iter().zip(vol.iter()) {
        let idx = if v >= bins[NB] {
            NB - 1
        } else {
            // searchsorted(bins, v, side="right") - 1
            let mut a = 0usize;
            let mut b = bins.len();
            while a < b {
                let mid = (a + b) / 2;
                if bins[mid] <= v { a = mid + 1; } else { b = mid; }
            }
            (a.saturating_sub(1)).min(NB - 1)
        };
        hist[idx] += w;
    }
    let mut max_idx = 0usize;
    for i in 1..NB { if hist[i] > hist[max_idx] { max_idx = i; } }
    Some((bins[max_idx] + bins[max_idx + 1]) / 2.0)
}

/// 换手率自适应周期：theoretical_n = 70/avg_turnover，clip 到 [10,60]。
fn adaptive_lookback(turnover: &[f64]) -> (usize, Option<f64>, Option<f64>) {
    if turnover.len() < 20 { return (30, None, None); }
    let tail = &turnover[turnover.len() - 20..];
    // W504：Rust 数据层把 K 线 turn 的 NULL 洗成 0.0，而 Python pandas mean 会跳过
    // NaN。全 0（如 W489 金标换手缺失）仍走 default 30，已对拍口径不变；
    // 生产库末尾一根 turn 缺失（0.0）时排除它，避免均值被拉低（920839：
    // 1.21→1.28，adaptive_n 58→55，与 Python 对齐）。有效换手口径 >0。
    let valid: Vec<f64> = tail.iter().copied().filter(|x| x.is_finite() && *x > 0.0).collect();
    if valid.is_empty() { return (30, None, None); }
    let avg = valid.iter().sum::<f64>() / valid.len() as f64;
    if !(avg > 0.0) { return (30, None, None); }
    let theoretical = 70.0 / avg;
    let n = theoretical.round_ties_even().min(60.0).max(10.0) as usize;
    (n, Some(round_n(avg, 2)), Some(round_n(theoretical, 1)))
}

/// 自适应 VAP-ATR 平台（latest_only）。
pub fn analyze_platform(bars: &DailyBars, code: &str) -> PlatformResult {
    let len = bars.close.len();
    let (adaptive_n, avg_turnover, theoretical_n) = adaptive_lookback(&bars.turnover);
    let n = adaptive_n.max(1).min(len);
    let atr_m = (n as f64 / 4.0).round_ties_even().min(14.0).max(10.0) as usize;
    let k = match avg_turnover {
        Some(at) if at >= 10.0 => 2.2,
        Some(at) if at >= 3.0 => 1.8,
        Some(_) => 1.5,
        None => 1.8,
    };
    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).take(6).collect();
    let limit_ratio = if digits.starts_with("300") || digits.starts_with("301") || digits.starts_with("688") {
        0.2
    } else { 0.1 };

    if len < 30 {
        return PlatformResult { poc: None, upper: None, lower: None, atr: None, breakout: false,
            adaptive_n: n, atr_m, k, avg_turnover, theoretical_n };
    }

    // TR / 涨停判定
    let mut raw_tr: Vec<Option<f64>> = Vec::with_capacity(len);
    let mut is_limit_up = vec![false; len];
    for i in 0..len {
        let prev = if i == 0 { None } else { Some(bars.close[i - 1]) };
        let tr = match prev {
            None => None,
            Some(pc) => {
                let a = (bars.high[i] - bars.low[i]).abs();
                let b = (bars.high[i] - pc).abs();
                let c = (bars.low[i] - pc).abs();
                Some(a.max(b).max(c))
            }
        };
        raw_tr.push(tr);
        if let Some(pc) = prev {
            let thr = round_n(pc * (1.0 + limit_ratio), 2);
            is_limit_up[i] = bars.close[i] >= thr;
        }
    }

    // ma_tr = raw_tr.rolling(atr_m, min_periods=1).mean()
    let ma_tr = rolling_mean_minp(&raw_tr, atr_m, 1);
    // mtr = where(is_limit_up, ma_tr, raw_tr)
    let mtr: Vec<Option<f64>> = (0..len).map(|i| {
        if is_limit_up[i] { ma_tr[i] } else { raw_tr[i] }
    }).collect();
    // matr = mtr.rolling(atr_m).mean()（精确 pandas 语义，minp=atr_m）
    let matr = rolling_mean_pub_opt(&mtr, atr_m);

    // gravity / p_core
    let mut gravity = vec![0.0f64; len];
    let mut pcore = vec![0.0f64; len];
    for i in 0..len {
        let rng = bars.high[i] - bars.low[i];
        let adj = if rng == 0.0 { 0.001 } else { rng };
        gravity[i] = (bars.close[i] - bars.low[i]) / adj;
        pcore[i] = bars.low[i] + gravity[i] * (bars.high[i] - bars.low[i]);
    }

    let start = len - n;
    let poc = cn_poc(&pcore[start..], &bars.volume[start..]);
    let atr_last = matr[len - 1];
    let (upper, lower) = match (poc, atr_last) {
        (Some(p), Some(a)) => (Some(p + k * a), Some(p - k * a)),
        _ => (None, None),
    };
    let breakout = match (poc, upper) {
        (Some(_p), Some(u)) => {
            let prev_limit = if len >= 2 { is_limit_up[len - 2] } else { false };
            bars.close[len - 1] > u && bars.close[len - 1] > bars.open[len - 1]
                && gravity[len - 1] > 0.5 && !prev_limit
        }
        _ => false,
    };

    PlatformResult {
        poc: poc.map(|x| round_n(x, 2)),
        upper: upper.map(|x| round_n(x, 2)),
        lower: lower.map(|x| round_n(x, 2)),
        atr: atr_last.map(|x| round_n(x, 4)),
        breakout,
        adaptive_n: n, atr_m, k, avg_turnover, theoretical_n,
    }
}

/// 对 Option 序列做 minp=w 的精确滚动均值（复用 pandas 语义的朴素实现，
/// 末尾 round 到 4 位，误差无影响）。
fn rolling_mean_pub_opt(v: &[Option<f64>], w: usize) -> Vec<Option<f64>> {
    rolling_mean_minp(v, w, w)
}

// ---------------------------------------------------------------------------
// 阶段识别（mystery.core.stage）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct StageResult {
    pub stage: String,
    pub confidence: f64,
    pub price_trend_20: Option<f64>,
    pub price_trend_5: Option<f64>,
    pub price_trend_60: Option<f64>,
    pub vol_trend: Option<f64>,
    pub amplitude_20: Option<f64>,
    pub poc_now: Option<f64>,
    pub poc_slope_20: Option<f64>,
    pub poc_slope_60: Option<f64>,
    pub near_top: bool,
    pub near_bottom: bool,
}

fn pct(a: f64, b: f64) -> Option<f64> {
    if b == 0.0 { None } else { Some((a - b) / b) }
}

/// 计算 p_core（VAP 重心价）序列——与 platform 内一致。
fn pcore_series(bars: &DailyBars) -> Vec<f64> {
    let n = bars.close.len();
    let mut out = vec![0.0f64; n];
    for i in 0..n {
        let rng = bars.high[i] - bars.low[i];
        let adj = if rng == 0.0 { 0.001 } else { rng };
        let gravity = (bars.close[i] - bars.low[i]) / adj;
        out[i] = bars.low[i] + gravity * (bars.high[i] - bars.low[i]);
    }
    out
}

/// VAP-ATR 全序列 POC（latest_only=False），取 tail(120)。
/// 返回与 work 等长的 Vec<Option<f64>>（前 n-1 项为 None）。
fn vap_poc_series(bars: &DailyBars, code: &str) -> Vec<Option<f64>> {
    let len = bars.close.len();
    if len < 30 { return vec![None; len]; }
    let start = len - 120.min(len);
    let work_close = &bars.close[start..];
    let work_high = &bars.high[start..];
    let work_low = &bars.low[start..];
    let work_vol = &bars.volume[start..];
    let work_turn = &bars.turnover[start..];
    let m = work_close.len();
    let (n, _, _) = adaptive_lookback(work_turn);
    let n = n.max(1).min(m);
    let pcore = pcore_series(&DailyBars {
        close: work_close.to_vec(), open: bars.open[start..].to_vec(),
        high: work_high.to_vec(), low: work_low.to_vec(),
        volume: work_vol.to_vec(), turnover: work_turn.to_vec(),
    });
    let mut out = vec![None; m];
    for i in (n - 1)..m {
        out[i] = cn_poc(&pcore[i + 1 - n..=i], &work_vol[i + 1 - n..=i]);
    }
    // 对齐到原始长度（前面补 None）
    let mut full = vec![None; start];
    full.extend(out);
    let _ = code;
    full
}

/// 阶段识别：量价趋势 + 筹码峰位移。
pub fn analyze_stage(bars: &DailyBars, code: &str) -> StageResult {
    let nb = bars.close.len();
    if nb < 30 {
        return StageResult { stage: "未知".into(), confidence: 0.0,
            price_trend_20: None, price_trend_5: None, price_trend_60: None,
            vol_trend: None, amplitude_20: None, poc_now: None,
            poc_slope_20: None, poc_slope_60: None, near_top: false, near_bottom: false };
    }
    let price_now = bars.close[nb - 1];
    let t20 = if nb >= 21 { pct(price_now, bars.close[nb - 21]) } else { None };
    let t5 = if nb >= 6 { pct(price_now, bars.close[nb - 6]) } else { None };
    let t60 = if nb >= 61 { pct(price_now, bars.close[nb - 61]) } else { None };

    let tail120 = &bars.close[nb - 120.min(nb)..];
    let hi120 = tail120.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let lo120 = tail120.iter().copied().fold(f64::INFINITY, f64::min);
    let near_top = price_now >= 0.9 * hi120;
    let near_bottom = price_now <= 1.1 * lo120;

    let vol_trend = if nb >= 25 {
        let v_recent = bars.volume[nb - 5..].iter().sum::<f64>() / 5.0;
        let v_prev = bars.volume[nb - 25..nb - 5].iter().sum::<f64>() / 20.0;
        if v_prev > 0.0 { Some(round_n(v_recent / v_prev, 3)) } else { None }
    } else { None };

    let amplitude_20 = if nb >= 20 {
        let hh = bars.high[nb - 20..].iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let ll = bars.low[nb - 20..].iter().copied().fold(f64::INFINITY, f64::min);
        let avg = bars.close[nb - 20..].iter().sum::<f64>() / 20.0;
        if avg > 0.0 { Some(round_n((hh - ll) / avg, 4)) } else { None }
    } else { None };

    let poc_series = vap_poc_series(bars, code);
    let ps = poc_series.len();
    let poc_last = if ps >= 1 { poc_series[ps - 1] } else { None };
    let poc20 = match (poc_last, if ps >= 21 { poc_series[ps - 21] } else { None }) {
        (Some(a), Some(b)) => pct(a, b), _ => None,
    };
    let poc60 = match (poc_last, if ps >= 61 { poc_series[ps - 61] } else { None }) {
        (Some(a), Some(b)) => pct(a, b), _ => None,
    };

    let up = t20.map(|x| x > 0.08).unwrap_or(false);
    let flat = t20.map(|x| x.abs() <= 0.05).unwrap_or(false);
    let vol_up = vol_trend.map(|x| x > 1.10).unwrap_or(false);
    let vol_down = vol_trend.map(|x| x < 0.90).unwrap_or(false);

    let (stage, confidence) = if near_top && !near_bottom && vol_up && t20.map(|x| x < 0.05).unwrap_or(false) {
        ("派发", 0.70)
    } else if t20.map(|x| x < -0.03).unwrap_or(false) && vol_up {
        ("派发", 0.70)
    } else if t20.map(|x| x > 0.03).unwrap_or(false) && t5.map(|x| x < -0.01).unwrap_or(false)
        && vol_down && poc20.map(|x| x > -0.02).unwrap_or(true) {
        ("洗盘", 0.70)
    } else if up && vol_trend.map(|x| x >= 0.9).unwrap_or(true) && poc20.map(|x| x > 0.02).unwrap_or(true) {
        ("拉升", 0.75)
    } else if flat && vol_up && (near_bottom || poc20.map(|x| x > 0.0).unwrap_or(false))
        && amplitude_20.map(|x| x < 0.20).unwrap_or(true) {
        ("吸筹", 0.70)
    } else if flat && amplitude_20.map(|x| x < 0.15).unwrap_or(false) {
        ("震荡", 0.60)
    } else {
        ("震荡", 0.50)
    };

    StageResult {
        stage: stage.into(), confidence,
        price_trend_20: t20.map(|x| round_n(x, 4)),
        price_trend_5: t5.map(|x| round_n(x, 4)),
        price_trend_60: t60.map(|x| round_n(x, 4)),
        vol_trend, amplitude_20,
        poc_now: poc_last.map(|x| round_n(x, 2)),
        poc_slope_20: poc20.map(|x| round_n(x, 4)),
        poc_slope_60: poc60.map(|x| round_n(x, 4)),
        near_top, near_bottom,
    }
}

/// 突破质量判定（对齐 Python stage._eval_breakout + compute_vap_series）。
/// 基于近 120 根 VAP-ATR 全序列（close/platform_upper/is_breakout），
/// 取近 60 根内最后一次突破，判定 回踩确认/假突破/直接突破/无。
pub fn analyze_breakout(bars: &DailyBars, code: &str) -> serde_json::Value {
    use serde_json::{json, Value};
    let no = || json!({
        "has_breakout": false, "quality": "无",
        "detail": ["无突破信号"], "support": Value::Null, "breakout_idx": Value::Null,
    });
    let len = bars.close.len();
    if len < 30 { return no(); }

    // 取 tail(120)
    let start = len - 120.min(len);
    // Python compute_vap_series 用 tail(120) 的 turnover 算 adaptive_lookback
    let turn_tail = &bars.turnover[start..];
    let (adaptive_n, avg_turnover, _) = adaptive_lookback(turn_tail);
    let n = adaptive_n.max(1);
    let atr_m = (n as f64 / 4.0).round_ties_even().min(14.0).max(10.0) as usize;
    // Python compute_vap_series：k = 2.2 if (at and at>=10) else (1.8 if (at and at>=3) else 1.5)
    // at=None 时两个条件都 falsy → k=1.5（与 analyze_adaptive_platform 的 None=>1.8 不同）
    let k = match avg_turnover {
        Some(at) if at >= 10.0 => 2.2,
        Some(at) if at >= 3.0 => 1.8,
        _ => 1.5,
    };
    let digits: String = code.chars().filter(|c| c.is_ascii_digit()).take(6).collect();
    let limit_ratio = if digits.starts_with("300") || digits.starts_with("301") || digits.starts_with("688") {
        0.2
    } else { 0.1 };

    let cl = &bars.close[start..];
    let op = &bars.open[start..];
    let hi = &bars.high[start..];
    let lo = &bars.low[start..];
    let vol = &bars.volume[start..];
    let m = cl.len();
    let nn = n.min(m);

    // TR / 涨停 / matr / gravity / pcore（与 analyze_platform 同口径）
    let mut raw_tr = vec![None; m];
    let mut is_limit_up = vec![false; m];
    for i in 0..m {
        let prev = if i == 0 { None } else { Some(cl[i - 1]) };
        if let Some(pc) = prev {
            let a = (hi[i] - lo[i]).abs();
            let b = (hi[i] - pc).abs();
            let c = (lo[i] - pc).abs();
            raw_tr[i] = Some(a.max(b).max(c));
            let thr = round_n(pc * (1.0 + limit_ratio), 2);
            is_limit_up[i] = cl[i] >= thr;
        }
    }
    let ma_tr = rolling_mean_minp(&raw_tr, atr_m, 1);
    let mtr: Vec<Option<f64>> = (0..m).map(|i| if is_limit_up[i] { ma_tr[i] } else { raw_tr[i] }).collect();
    let matr = rolling_mean_pub_opt(&mtr, atr_m);
    let mut gravity = vec![0.0f64; m];
    let mut pcore = vec![0.0f64; m];
    for i in 0..m {
        let rng = hi[i] - lo[i];
        let adj = if rng == 0.0 { 0.001 } else { rng };
        gravity[i] = (cl[i] - lo[i]) / adj;
        pcore[i] = lo[i] + gravity[i] * (hi[i] - lo[i]);
    }
    // 逐日 poc / platform_upper / is_breakout
    let mut is_breakout = vec![false; m];
    let mut upper = vec![None; m];
    for i in (nn - 1)..m {
        let poc = cn_poc(&pcore[i + 1 - nn..=i], &vol[i + 1 - nn..=i]);
        let ma = matr[i];
        if let (Some(p), Some(a)) = (poc, ma) {
            if a.is_finite() {
                let up = p + k * a;
                upper[i] = Some(up);
                let prev_limit = if i > 0 { is_limit_up[i - 1] } else { false };
                is_breakout[i] = cl[i] > up && cl[i] > op[i] && gravity[i] > 0.5 && !prev_limit;
            }
        }
    }

    // 近 60 根内最后一次突破
    let lookback = 60usize.min(m);
    let lo_i = m - lookback;
    let idxs: Vec<usize> = (lo_i..m).filter(|&i| is_breakout[i]).collect();
    if idxs.is_empty() {
        return json!({
            "has_breakout": false, "quality": "无",
            "detail": ["近期无 VAP-ATR 突破"], "support": Value::Null, "breakout_idx": Value::Null,
        });
    }
    let bi = *idxs.last().unwrap();
    let support = upper[bi];
    let current = cl[m - 1];
    let r2 = |x: f64| round_n(x, 2);
    let sup = match support { Some(s) if s.is_finite() => s, _ => {
        return json!({"has_breakout": true, "quality": "直接突破",
            "detail": ["刚突破上轨，尚未回踩确认"], "support": Value::Null,
            "breakout_idx": bi as i64});
    }};
    if bi + 1 >= m {
        return json!({"has_breakout": true, "quality": "直接突破",
            "detail": ["刚突破上轨，尚未回踩确认"], "support": r2(sup), "breakout_idx": bi as i64});
    }
    let post = &cl[bi + 1..];
    let min_post = post.iter().copied().fold(f64::INFINITY, f64::min);
    let false_break = current < sup * 0.985 || min_post < sup * 0.985;
    if false_break {
        return json!({"has_breakout": true, "quality": "假突破",
            "detail": ["突破后回落跌破上轨支撑，疑似假突破"],
            "support": r2(sup), "breakout_idx": bi as i64});
    }
    let pullback = min_post <= sup * 1.02;
    let held = current >= sup * 0.985;
    if pullback && held {
        return json!({"has_breakout": true, "quality": "回踩确认",
            "detail": ["突破后回踩上轨不破并企稳，回踩确认可进"],
            "support": r2(sup), "breakout_idx": bi as i64});
    }
    json!({"has_breakout": true, "quality": "直接突破",
        "detail": ["突破后维持上轨上方，待回踩确认"],
        "support": r2(sup), "breakout_idx": bi as i64})
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn turnover_tags_boundaries() {
        assert_eq!(turnover_tag(Some(-1.0)), "unknown");
        assert_eq!(turnover_tag(Some(0.0)), "unknown");
        assert_eq!(turnover_tag(Some(2.9)), "other");
        assert_eq!(turnover_tag(Some(3.0)), "absorb");
        assert_eq!(turnover_tag(Some(5.0)), "absorb");
        assert_eq!(turnover_tag(Some(5.1)), "other");
        assert_eq!(turnover_tag(Some(8.0)), "inflow");
        assert_eq!(turnover_tag(Some(15.0)), "inflow");
        assert_eq!(turnover_tag(Some(24.9)), "other");
        assert_eq!(turnover_tag(Some(25.0)), "heavy");
        assert_eq!(turnover_tag(Some(70.0)), "flee");
        assert_eq!(turnover_tag(None), "unknown");
        assert_eq!(style_tag(Some(20.0), Some(true), None), "mixed");
        assert_eq!(style_tag(Some(20.0), Some(false), None), "sentiment");
        assert_eq!(style_tag(Some(4.0), Some(true), None), "trend");
        assert_eq!(style_tag(None, None, None), "unknown");
    }

    #[test]
    fn apply_factor_veto_and_clamp() {
        let f = MpdFactor {
            month_trend: "多头".into(), week_trend: "多头".into(), day_trend: "多头".into(),
            month_slope: 2.0, week_slope: 2.0, day_slope: 2.0,
            baseline: 1.15, bonus: 8.0, penalty: 0.0, notes: vec![], complete: true,
        };
        assert_eq!(apply_factor(0.0, &f), 0.0);       // 否决不复活
        assert_eq!(apply_factor(49.0, &f), round_n(49.0 * 1.15 + 8.0, 1));
        assert_eq!(apply_factor(100.0, &f), 100.0);   // clamp
    }
}
