//! mystery-core::analyze_payload —— analyze_one_stock 完整 payload 编排器（W489）。
//!
//! 把散落在 tests 里的各 core 模块（indicators/scoring/main_wave/platform/
//! patterns_adv/candlestick/display/...）按 Python `pipeline::run_mystery` +
//! `AnalysisResult.to_dict()` 的结构组装成完整 40+ 字段 payload。
//!
//! 纯计算零 IO：所有数据（日K/指数/行业/财务/分钟MACD/名称）由调用方喂入。
//! 与 `w489_full_payload_gold.json` 金标逐字段对拍，目标是 diff=0。

use serde_json::{json, Map, Value};

use crate::chan;
use crate::display::{self, DailyBars};
use crate::indicators::{enrich, rolling_mean_pub, Inputs};
use crate::main_wave::{self, WaveInputs};
use crate::patterns_adv;
use crate::patterns_classic;
use crate::platform_breakthrough;
use crate::scoring;

/// 单根日K输入（编排器最小字段集）。
#[derive(Debug, Clone, Default)]
pub struct Bar {
    pub date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub amount: f64,
    pub turn: f64,
    /// 涨跌幅（来自行情源 BarSeries.bar.pct_chg，生产库可能为 0）——
    /// checklist8 的「主力资金连续流入」直接读它，不可由 close 反推。
    pub pct_chg: f64,
}

/// 完整 payload 编排输入。
#[derive(Debug, Clone, Default)]
pub struct PayloadInput {
    pub symbol: String,
    pub name: String,
    pub bars: Vec<Bar>,
    /// 上证指数日K（大盘腿，close+volume+amount）。
    pub index: Vec<Bar>,
    pub industry_name: String,
    pub industry_score: Option<f64>,
    pub industry_up: Option<bool>,
    pub financial: Value,
    /// 分钟 MACD 状态（30m/60m），由数据层读表喂入。
    pub macd: Value,
    /// 缠论 6C 门控信号：{"1d":{"bs_flag","divergence"},"1w":{...}}。
    /// czsc-core 无 signals 实现，由数据层/Python 快照透传；None 时两字段留空。
    pub chan_signals: Option<Value>,
    /// W587：年线滤网评分规则 {mode, per_pct, cap, ma_period}。
    /// None → 默认 hard（一票否决，历史零回归）。
    pub yl_filter: Option<Value>,
    /// whether to include detail sections (platform/patterns/technical/stage).
    pub include_detail: bool,
}

fn f(v: Option<f64>) -> Value {
    match v {
        Some(x) if x.is_finite() => json!(x),
        _ => Value::Null,
    }
}

/// 解析 YYYY-MM-DD → (year, month, day)；失败返回 None。
fn parse_date(s: &str) -> Option<(i64, i64, i64)> {
    let p: Vec<i64> = s.get(..10).unwrap_or("")
        .split('-').filter_map(|x| x.parse().ok()).collect();
    if p.len() == 3 { Some((p[0], p[1], p[2])) } else { None }
}

/// 天数（howard hinnant civil_from_days 逆向），用于周几计算。
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// 该日期所在周的周五日期（pandas W-FRI 分组 key）。Python 已剔除周末。
/// days since 1970-01-01 → "YYYY-MM-DD"（W-FRI 周线日期回填用）。
fn civil_from_days(days: i64) -> Option<String> {
    use chrono::NaiveDate;
    let d = NaiveDate::from_ymd_opt(1970, 1, 1)?.checked_add_signed(chrono::Duration::days(days))?;
    Some(d.format("%Y-%m-%d").to_string())
}

fn week_key(y: i64, m: i64, d: i64) -> i64 {
    let days = days_from_civil(y, m, d);
    // 1970-01-01 是周四(weekday=3, Mon=0)。周五 weekday=4。
    let weekday = (days + 3).rem_euclid(7); // 0=Mon
    let to_fri = 4 - weekday;
    days + to_fri
}

/// 按 pandas W-FRI / ME 口径重采样（剔除周末；high=max low=min close=last
/// volume/amount/turn=sum；counts<min 丢弃但保留最后一组）。
fn resample_bars(bars: &[Bar], weekly: bool) -> Vec<Bar> {
    if bars.is_empty() { return Vec::new(); }
    let min_bars = if weekly { 3 } else { 10 };
    let mut groups: std::collections::BTreeMap<i64, Vec<&Bar>> = std::collections::BTreeMap::new();
    for b in bars {
        let Some((y, m, d)) = parse_date(&b.date) else { continue };
        // 剔除周末（dayofweek>=5）
        let weekday = (days_from_civil(y, m, d) + 3).rem_euclid(7);
        if weekday >= 5 { continue; }
        let key = if weekly { week_key(y, m, d) } else { y * 12 + m };
        groups.entry(key).or_default().push(b);
    }
    let total = groups.len();
    let mut out: Vec<Bar> = Vec::new();
    for (idx, (_key, g)) in groups.into_iter().enumerate() {
        if g.len() < min_bars && idx + 1 < total { continue; }
        let last = g[g.len() - 1];
        out.push(Bar {
            date: last.date.clone(),
            open: g[0].open,
            high: g.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max),
            low: g.iter().map(|b| b.low).fold(f64::INFINITY, f64::min),
            close: last.close,
            volume: g.iter().map(|b| b.volume).sum(),
            amount: g.iter().map(|b| b.amount).sum(),
            turn: g.iter().map(|b| b.turn).sum(),
            pct_chg: 0.0,
        });
    }
    out
}

fn resample_weekly(bars: &[Bar]) -> Vec<Bar> { resample_bars(bars, true) }
fn resample_monthly(bars: &[Bar]) -> Vec<Bar> { resample_bars(bars, false) }

/// 从裸日K构造 enrich 后的 series JSON（对齐 main_wave gold series）。
fn build_series(bars: &[Bar]) -> Value {
    let close: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let high: Vec<f64> = bars.iter().map(|b| b.high).collect();
    let low: Vec<f64> = bars.iter().map(|b| b.low).collect();
    let volume: Vec<f64> = bars.iter().map(|b| b.volume).collect();
    let turnover: Vec<f64> = bars.iter().map(|b| b.turn).collect();
    let n = close.len();
    let out = enrich(&Inputs {
        close: close.clone(), high, low,
        volume: volume.clone(), turnover,
    });

    // 涨跌幅直接取行情源 pct_chg（Python series_to_df 用 b.pct_chg，
    // 生产库该字段常为 0；不可由 close 反推——checklist8 依赖此口径）。
    let pct: Vec<Option<f64>> = bars.iter().map(|b| Some(b.pct_chg)).collect();
    let g = |k: &str| -> Vec<Option<f64>> {
        out.column(k).map(|v| v.to_vec()).unwrap_or_else(|| vec![None; n])
    };
    json!({
        "收盘价": close.iter().map(|x| f(Some(*x))).collect::<Vec<_>>(),
        "开盘价": bars.iter().map(|b| f(Some(b.open))).collect::<Vec<_>>(),
        "最高价": bars.iter().map(|b| f(Some(b.high))).collect::<Vec<_>>(),
        "最低价": bars.iter().map(|b| f(Some(b.low))).collect::<Vec<_>>(),
        "成交量": volume.iter().map(|x| f(Some(*x))).collect::<Vec<_>>(),
        // W504：turn<=0（Rust 数据层把 NULL 洗成 0）对齐 Python pandas NaN——
        // series 换手率列置 null，rolling MA 遇 NaN 得 None（920839 末尾缺失根），
        // 与其派生（platform/chip/technical.turnover）口径统一。W489 全 0 仍全 null 不变。
        "换手率": bars.iter().map(|b| if b.turn > 0.0 && b.turn.is_finite() { json!(b.turn) } else { Value::Null }).collect::<Vec<_>>(),
        "涨跌幅": pct.iter().map(|x| f(*x)).collect::<Vec<_>>(),
        "MA5": g("MA5"), "MA10": g("MA10"), "MA20": g("MA20"),
        "MA60": g("MA60"), "MA250": g("MA250"), "MA610": g("MA610"),
        "MACD": g("MACD"), "MACD_Signal": g("MACD_Signal"), "MACD_Histogram": g("MACD_Histogram"),
        "MACD_信号": g("MACD_信号"),
        "RSI": g("RSI"), "量比": g("量比"),
        "均线排列": g("均线排列"),
        // technical 快照所需派生列（W489）
        "多头排列强度": g("多头排列强度"), "MA5_斜率": g("MA5_斜率"),
        "均线信号": g("均线信号"), "突破信号": g("突破信号"),
        "量价配合度": g("量价配合度"), "OBV信号": g("OBV信号"),
        "成交量信号": g("成交量信号"), "成交量突破信号": g("成交量突破信号"),
        "价格变化率5日": g("价格变化率5日"), "价格变化率10日": g("价格变化率10日"),
        "价格变化率20日": g("价格变化率20日"),
        "换手率MA5": g("换手率MA5"), "换手率MA10": g("换手率MA10"),
        "换手率MA20": g("换手率MA20"), "换手率相对位置": g("换手率相对位置"),
    })
}

/// 周/月线 series（platform_breakthrough 用 close/high/low）。
fn build_period_series(bars: &[Bar]) -> Value {
    json!({
        "close": bars.iter().map(|b| f(Some(b.close))).collect::<Vec<_>>(),
        "high": bars.iter().map(|b| f(Some(b.high))).collect::<Vec<_>>(),
        "low": bars.iter().map(|b| f(Some(b.low))).collect::<Vec<_>>(),
    })
}

fn to_daily_bars(bars: &[Bar]) -> DailyBars {
    DailyBars {
        close: bars.iter().map(|b| b.close).collect(),
        open: bars.iter().map(|b| b.open).collect(),
        high: bars.iter().map(|b| b.high).collect(),
        low: bars.iter().map(|b| b.low).collect(),
        volume: bars.iter().map(|b| b.volume).collect(),
        turnover: bars.iter().map(|b| b.turn).collect(),
    }
}

fn py_round(x: f64, nd: usize) -> f64 {
    let p = 10f64.powi(nd as i32);
    (x * p).round() / p
}

fn mean(v: &[f64]) -> f64 {
    if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 }
}

fn last_opt(v: &[Option<f64>]) -> Option<f64> {
    v.last().copied().flatten()
}

/// Python bool 文本（True/False），用于详情文本逐字对齐。
fn pybool(b: bool) -> &'static str { if b { "True" } else { "False" } }

/// rolling(win).mean()：前 win-1 个为 None。
fn rolling_mean(v: &[f64], win: usize) -> Vec<Option<f64>> {
    let n = v.len();
    let mut out = vec![None; n];
    if win == 0 || n < win { return out; }
    let mut s = 0.0;
    for i in 0..n {
        s += v[i];
        if i >= win { s -= v[i - win]; }
        if i + 1 >= win { out[i] = Some(s / win as f64); }
    }
    out
}

/// 周线锚定（weekly_anchor_check 完整口径）：收盘 > min(60,n)周均线 且斜率≥0。
/// 返回 (锚定, 原因文本)；原因文本与 Python weekly_anchor_check 逐字一致。
fn weekly_anchor_detail(weekly_close: &[f64]) -> (bool, String) {
    let n = weekly_close.len();
    if n < 10 {
        return (false, "周线数据不足".into());
    }
    let win = 60usize.min(n);
    let ma = rolling_mean(weekly_close, win);
    let ma60 = match ma[n - 1] { Some(v) => v, None => return (false, "60周均线数据不足".into()) };
    let close = weekly_close[n - 1];
    let above = close > ma60;
    let slope = if n >= 4 { ma[n - 4].map(|v| ma60 - v).unwrap_or(0.0) } else { 0.0 };
    let anchored = above && slope >= -1e-9;
    let reason = if anchored {
        format!("周线{:.2} > 60周线{:.2}（斜率{:+.3}）", close, ma60, slope)
    } else {
        "周线跌破60周线或60周均线拐头向下".into()
    };
    (anchored, reason)
}

/// 破五反五完整口径：近5根曾破MA5 → ≤2日内收回且MA20向上。
/// 返回 (破五反五, 原因文本)。
fn po5_detail(close: &[f64], ma5: &[Option<f64>], ma20: &[Option<f64>]) -> (bool, String) {
    let n = close.len();
    if n < 5 { return (false, "数据不足".into()); }
    let start = n - 5;
    let mut last_broke: Option<usize> = None;
    for i in start..n {
        if let Some(m) = ma5[i] { if close[i] < m { last_broke = Some(i); } }
    }
    let lb = match last_broke {
        Some(i) => i,
        None => return (false, "未破五（股价始终在MA5上方）".into()),
    };
    if let Some(m) = ma5[n - 1] {
        if close[n - 1] <= m { return (false, "仍处破五状态（未收回MA5）".into()); }
    }
    let days = (n - 1) - lb;
    let slope = if n >= 3 {
        match (ma20[n - 1], ma20[n - 3]) { (Some(a), Some(b)) => Some(a - b), _ => None }
    } else { None };
    let valid = days <= 2 && slope.map(|s| s > 0.0).unwrap_or(false);
    let reason = match slope {
        Some(s) if valid => format!("破五后{}日内收回且MA20向上（斜率{:+.3}）", days, s),
        Some(s) => format!("破五后{}日收回但MA20未向上（斜率{:+.3}）", days, s),
        None => format!("破五后{}日收回但MA20未向上（斜率nan）", days),
    };
    (valid, reason)
}

/// 放量突破大盘腿诊断（analyze_market_trend_volume_break 完整口径）。
/// 返回 (趋势, 位置, 放量突破dict, 三条详情文本)。
fn market_vb_detail(index_close: &[f64], index_volume: &[f64], ratio: f64) -> (String, String, Value, Vec<String>) {
    let n = index_close.len();
    let mut trend = "未知".to_string();
    let mut position = "未知".to_string();
    let mut diag = json!({
        "上涨": false, "量倍增": false, "突破量MA5": false,
        "量比": Value::Null, "当日成交量": Value::Null, "前5日均量": Value::Null,
        "收盘涨跌": Value::Null, "门槛倍数": ratio, "三条件齐备": false,
    });
    if n < 6 || index_volume.len() < n {
        return (trend, position, diag, vec![]);
    }
    let close = index_close[n - 1];
    let prev = index_close[n - 2];
    let vol_today = index_volume[n - 1];
    let vol_ma5_prev = mean(&index_volume[n - 6..n - 1]);
    let pct = if prev > 0.0 { (close / prev - 1.0) * 100.0 } else { 0.0 };
    let up = close > prev;
    let vol_ratio = if vol_ma5_prev > 0.0 { vol_today / vol_ma5_prev } else { 0.0 };
    let vol_boost = vol_ma5_prev > 0.0 && vol_today >= vol_ma5_prev * ratio;
    let vol_break = vol_ma5_prev > 0.0 && vol_today > vol_ma5_prev;
    let three_ok = up && vol_boost && vol_break;
    diag = json!({
        "上涨": up, "量倍增": vol_boost, "突破量MA5": vol_break,
        "量比": py_round(vol_ratio, 2),
        "当日成交量": py_round(vol_today, 2),
        "前5日均量": py_round(vol_ma5_prev, 2),
        "收盘涨跌": py_round(pct, 2),
        "门槛倍数": ratio, "三条件齐备": three_ok,
    });
    let ma20 = rolling_mean(index_close, 20);
    let ma60 = rolling_mean(index_close, 60);
    let st20 = match ma20[n - 1] { Some(m) => if close > m { "上方" } else { "下方" }, None => "未知" };
    let st60 = match ma60[n - 1] { Some(m) => if close > m { "上方" } else { "下方" }, None => "未知" };
    trend = if three_ok { "向上" }
        else if st20 == "下方" && st60 == "下方" { "向下" }
        else { "震荡" }.to_string();
    if n >= 120 {
        let hi = index_close[n - 120..].iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let lo = index_close[n - 120..].iter().cloned().fold(f64::INFINITY, f64::min);
        if hi > lo {
            let pos = (close - lo) / (hi - lo);
            position = if pos >= 0.85 { "高位" } else if pos <= 0.15 { "低位" } else { "中位" }.to_string();
        }
    }
    let digits_ratio = if (ratio - ratio.round()).abs() < 1e-9 { format!("{:.0}", ratio) } else { format!("{}", ratio) };
    let details = vec![
        format!("放量突破：收盘{:.2}→{:.2}({:+.2}%) 上涨={}", prev, close, pct, pybool(up)),
        format!("量倍增：当日{:.0} vs 前5均量{:.0} = {:.2}x ≥{}x → {}", vol_today, vol_ma5_prev, vol_ratio, digits_ratio, pybool(vol_boost)),
        format!("破量5日均线：{}；三条件齐备={} → {}", pybool(vol_break), pybool(three_ok), trend),
    ];
    (trend, position, diag, details)
}

/// 资金活跃度完整口径（analyze_capital_flow）。返回 (active, score, ratio, detail)。
fn capital_detail(volume: &[f64], amount: &[f64], turnover: &[f64]) -> (bool, i32, f64, String) {
    let n = volume.len();
    if n < 6 { return (false, 0, 0.0, "资金平淡".into()); }
    let vol_ma5 = mean(&volume[n - 6..n - 1]);
    let ratio = volume[n - 1] / (vol_ma5 + 1e-8);
    let mut score = 0i32;
    let mut reasons: Vec<String> = Vec::new();
    if ratio >= 1.8 { score += 12; reasons.push(format!("量比{:.1}", ratio)); }
    else if ratio >= 1.5 { score += 8; reasons.push(format!("量比{:.1}", ratio)); }
    if amount.len() >= 6 {
        let amount_ma5 = mean(&amount[n - 6..n - 1]);
        if amount_ma5 > 0.0 && amount[n - 1] / amount_ma5 >= 1.6 {
            score += 5; reasons.push("成交额放大".into());
        }
    }
    if !turnover.is_empty() {
        let t = turnover[n - 1];
        if t.is_finite() && t >= 3.0 { score += 3; reasons.push(format!("换手{:.1}%", t)); }
    }
    score = score.min(20);
    let active = (score as f64) >= 8.0 || ratio >= 1.5;
    let detail = if reasons.is_empty() { "资金平淡".into() } else { reasons.join(" | ") };
    (active, score, py_round(ratio, 2), detail)
}

/// 指数滞后天数：个股最新交易日 − 指数最新交易日（自然日差）。
fn index_lag_days(bars: &[Bar], index: &[Bar]) -> Option<i64> {
    if bars.is_empty() || index.is_empty() { return None; }
    let (sy, sm, sd) = parse_date(&bars[bars.len() - 1].date)?;
    let (iy, im, id) = parse_date(&index[index.len() - 1].date)?;
    Some(days_from_civil(sy, sm, sd) - days_from_civil(iy, im, id))
}

/// 单周期方向（multi_period::period_direction 口径）。
fn period_direction(close: &[f64], win: usize) -> (String, i32, f64) {
    if close.len() < 20 { return ("数据不足".into(), 0, 0.0); }
    let ma5 = rolling_mean(close, 5);
    let ma10 = rolling_mean(close, 10);
    let ma20 = rolling_mean(close, 20);
    let n = close.len();
    let m5 = ma5[n - 1];
    let m10 = ma10[n - 1];
    let m20 = ma20[n - 1];
    if m5.is_none() || m10.is_none() || m20.is_none() { return ("数据不足".into(), 0, 0.0); }
    let (m5, m10, m20) = (m5.unwrap(), m10.unwrap(), m20.unwrap());
    let c = close[n - 1];
    let bull = m5 > m10 && m10 > m20 && c > m20;
    let bear = m5 < m10 && m10 < m20;
    let (trend, dir) = if bull { ("多头", 1) } else if bear { ("空头", -1) } else { ("震荡", 0) };
    let mut slope = 0.0;
    if n > win {
        if let Some(prev) = ma20[n - 1 - win] {
            if prev != 0.0 { slope = (m20 - prev) / prev * 100.0; }
        }
    }
    (trend.to_string(), dir, py_round(slope, 2))
}

/// 多周期方向因子（compute_multi_period_factor 完整口径）。
fn multi_period_factor(daily: &[f64], weekly: &[f64], monthly: &[f64]) -> Value {
    let (mt, md, ms) = period_direction(monthly, 6);
    let (wt, wd, ws) = period_direction(weekly, 8);
    let (dt, dd, ds) = period_direction(daily, 20);
    let mut notes: Vec<String> = Vec::new();
    let tc = |t: &str| match t { "多头" => "bull", "空头" => "bear", _ => "neutral" };
    let baseline: f64;
    if mt != "数据不足" {
        let sign = if ms > 1.0 { "up" } else if ms < -1.0 { "down" } else { "flat" };
        baseline = match (tc(&mt), sign) {
            ("bull", "up") => 1.15, ("bull", "flat") => 1.05, ("bull", "down") => 1.00,
            ("neutral", "up") => 1.05, ("neutral", "flat") => 1.00, ("neutral", "down") => 0.95,
            ("bear", "up") => 0.95, ("bear", "flat") => 0.85, ("bear", "down") => 0.70,
            _ => 1.0,
        };
        let btxt = if (baseline - baseline.round()).abs() < 1e-9 { format!("{:.1}", baseline) } else { format!("{}", baseline) };
        notes.push(format!("月线{}(斜率{:+.1}%)→基线权重{}", mt, ms, btxt));
    } else {
        baseline = 1.0;
        notes.push("月线数据不足→基线权重1.0(中性)".into());
    }
    let mut bonus = 0.0f64;
    let mut penalty = 0.0f64;
    let pairs: Vec<(&str, &str, i32, i32)> = vec![
        ("周线", "月线", wd, md), ("日线", "月线", dd, md), ("周线", "日线", wd, dd),
    ];
    for (na, nb, da, db) in pairs {
        if da == 0 || db == 0 { continue; }
        if da == db { bonus += 4.0; notes.push(format!("{}与{}同向(+4)", na, nb)); }
        else { penalty += 9.0; notes.push(format!("{}逆{}大周期(-9)", na, nb)); }
    }
    json!({
        "月线方向": mt, "周线方向": wt, "日线方向": dt,
        "月线斜率%": ms, "周线斜率%": ws, "日线斜率%": ds,
        "基线权重": py_round(baseline, 3),
        "同向共振加分": py_round(bonus, 1), "逆势降权": py_round(penalty, 1),
        "因子说明": notes,
        "数据完整": !mt.contains("不足") && !wt.contains("不足") && !dt.contains("不足"),
    })
}

/// 破五反五完整 dict（check_po5_fan5 口径：含破五天数/MA20斜率/原因）。
fn po5_detail_full(close: &[f64], ma5: &[Option<f64>], ma20: &[Option<f64>]) -> Value {
    let n = close.len();
    let base = json!({"破五反五": false, "破五天数": Value::Null, "MA20斜率": Value::Null, "原因": "数据不足"});
    if n < 5 { return base; }
    let start = n - 5;
    let mut last_broke: Option<usize> = None;
    for i in start..n {
        if let Some(m) = ma5[i] { if close[i] < m { last_broke = Some(i); } }
    }
    let lb = match last_broke {
        Some(i) => i,
        None => return json!({"破五反五": false, "破五天数": Value::Null, "MA20斜率": Value::Null, "原因": "未破五（股价始终在MA5上方）"}),
    };
    if let Some(m) = ma5[n - 1] {
        if close[n - 1] <= m {
            return json!({"破五反五": false, "破五天数": Value::Null, "MA20斜率": Value::Null, "原因": "仍处破五状态（未收回MA5）"});
        }
    }
    let days = (n - 1) - lb;
    let slope = if n >= 3 {
        match (ma20[n - 1], ma20[n - 3]) { (Some(a), Some(b)) => Some(a - b), _ => None }
    } else { None };
    let slope_up = slope.map(|s| s > 0.0).unwrap_or(false);
    let valid = days <= 2 && slope_up;
    let reason = match slope {
        Some(s) if valid => format!("破五后{}日内收回且MA20向上（斜率{:+.3}）", days, s),
        Some(s) => format!("破五后{}日收回但MA20未向上（斜率{:+.3}）", days, s),
        None => format!("破五后{}日收回但MA20未向上（斜率nan）", days),
    };
    json!({
        "破五反五": valid,
        "破五天数": days,
        "MA20斜率": slope.map(|s| py_round(s, 3)).map(|x| json!(x)).unwrap_or(Value::Null),
        "原因": reason,
    })
}

/// 多周期趋势文本（_multi_period_trend 口径）。weekly=true 用 MA5/10/20，monthly 用 MA5/10。
fn multi_period_trend(close: &[f64], weekly: bool) -> Value {
    let n = close.len();
    let min_n = if weekly { 20 } else { 10 };
    if n < min_n { return json!({"趋势": "数据不足"}); }
    let latest = close[n - 1];
    let ma5 = mean(&close[n - 5..]);
    let ma10 = mean(&close[n - 10..]);
    if weekly {
        let ma20 = mean(&close[n - 20..]);
        let trend = if ma5 > ma10 && ma10 > ma20 && latest > ma20 { "多头排列" }
            else if ma5 < ma10 && ma10 < ma20 { "空头排列" } else { "震荡整理" };
        json!({
            "趋势": trend, "最新价": py_round(latest, 2),
            "MA5": py_round(ma5, 2), "MA10": py_round(ma10, 2), "MA20": py_round(ma20, 2),
        })
    } else {
        let trend = if ma5 > ma10 && latest > ma10 { "多头排列" }
            else if ma5 < ma10 { "空头排列" } else { "震荡整理" };
        json!({
            "趋势": trend, "最新价": py_round(latest, 2),
            "MA5": py_round(ma5, 2), "MA10": py_round(ma10, 2),
        })
    }
}

/// 阶段识别 detail 文本（Python stage._decide_stage 逐字复刻）。
/// 输入为 display::analyze_stage 已算好的 metrics，判定与其内部一致。
fn stage_detail(st: &crate::display::StageResult) -> Vec<String> {
    let t20 = st.price_trend_20;
    let t5 = st.price_trend_5;
    let vol = st.vol_trend;
    let amp = st.amplitude_20;
    let poc20 = st.poc_slope_20;
    let up = t20.map(|x| x > 0.08).unwrap_or(false);
    let flat = t20.map(|x| x.abs() <= 0.05).unwrap_or(false);
    let vol_up = vol.map(|x| x > 1.10).unwrap_or(false);
    let vol_down = vol.map(|x| x < 0.90).unwrap_or(false);
    if st.near_top && !st.near_bottom && vol_up && t20.map(|x| x < 0.05).unwrap_or(false) {
        return vec!["高位放量但价格滞涨：筹码峰随放量上移而价未跟，疑似派发".into()];
    }
    if t20.map(|x| x < -0.03).unwrap_or(false) && vol_up {
        return vec!["价跌量增：高位出货特征".into()];
    }
    if t20.map(|x| x > 0.03).unwrap_or(false) && t5.map(|x| x < -0.01).unwrap_or(false)
        && vol_down && poc20.map(|x| x > -0.02).unwrap_or(true) {
        return vec!["上升趋势中缩量回调：清洗浮筹，筹码峰稳定".into()];
    }
    if up && vol.map(|x| x >= 0.9).unwrap_or(true) && poc20.map(|x| x > 0.02).unwrap_or(true) {
        return vec!["价升量随、筹码成本中心上移：主升段".into()];
    }
    if flat && vol_up && (st.near_bottom || poc20.map(|x| x > 0.0).unwrap_or(false))
        && amp.map(|x| x < 0.20).unwrap_or(true) {
        return vec!["低位/低波动横盘且温和放量：筹码沉淀吸筹".into()];
    }
    if flat && amp.map(|x| x < 0.15).unwrap_or(false) {
        return vec!["窄幅横盘".into()];
    }
    vec!["无明显阶段特征".into()]
}

/// 组装 technical 快照区（build_technical_snapshot 口径）。
/// series 需含 technical 派生列；weekly/monthly 为重采样 Bar；platform 用于箱体复用。
fn build_technical(series: &Value, bars: &[Bar], weekly: &[Bar], monthly: &[Bar], platform: &Value) -> Value {
    let n = bars.len();
    let col_last = |k: &str| -> Option<f64> {
        series.get(k).and_then(|v| v.as_array()).and_then(|a| a.last()).and_then(|x| x.as_f64())
    };
    let trade_date = bars[n - 1].date.get(..10).unwrap_or("").to_string();

    // ---- ma ----
    let arrangement = col_last("均线排列").unwrap_or(f64::NAN);
    let arr_text = if arrangement == 1.0 { "多头排列" }
        else if arrangement == -1.0 { "空头排列" } else { "混合整理" };
    let ma = json!({
        "排列状态": arr_text,
        "多头排列强度": col_last("多头排列强度").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "MA5": col_last("MA5").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "MA10": col_last("MA10").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "MA20": col_last("MA20").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "MA60": col_last("MA60").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "MA250": col_last("MA250").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "MA610": col_last("MA610").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "MA5斜率": col_last("MA5_斜率").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "均线信号": col_last("均线信号").map(|x| json!(x as i64)).unwrap_or(json!(0)),
        "突破信号": col_last("突破信号").map(|x| json!(x as i64)).unwrap_or(json!(0)),
    });

    // ---- po5 ----
    let close: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let cs = |k: &str| -> Vec<Option<f64>> {
        series.get(k).and_then(|v| v.as_array()).map(|a| a.iter().map(|x| x.as_f64()).collect()).unwrap_or_default()
    };
    let ma5 = cs("MA5"); let ma20 = cs("MA20");
    let po5 = po5_detail_full(&close, &ma5, &ma20);

    // ---- chip（筹码集中度：换手率有效值口径）----
    let turn_all: Vec<f64> = bars.iter().map(|b| b.turn).collect();
    let start20 = n.saturating_sub(20);
    // W504：排除 turn=0（Rust 数据层把 K 线 turn 的 NULL 洗成 0.0，Python pandas
    // 换手率有效口径 >0）。W489 金标换手全 0 → 走 else「数据缺失」分支，已对拍不变；
    // 920839 末尾一根 turn 缺失时排除它，avg 1.21→1.28 与 Python 对齐。
    let recent20: Vec<f64> = turn_all[start20..].iter().cloned().filter(|t| t.is_finite() && *t > 0.0).collect();
    let avg_turn = if recent20.is_empty() { 0.0 } else { mean(&recent20) };
    let chip = if avg_turn > 0.0 {
        let (level, detail) = if avg_turn < 2.0 { ("高度集中", format!("筹码高度集中（近20日平均换手率{:.2}%<2%）", avg_turn)) }
            else if avg_turn < 5.0 { ("相对集中", format!("筹码相对集中（近20日平均换手率{:.2}%，2-5%）", avg_turn)) }
            else if avg_turn < 10.0 { ("分散", format!("筹码分散（近20日平均换手率{:.2}%，5-10%）", avg_turn)) }
            else { ("高度分散", format!("筹码高度分散（近20日平均换手率{:.2}%>10%）", avg_turn)) };
        let mut details = vec![detail];
        // W504：筹码趋势（对齐 Python mystery_rules.check_shakeout_chip）。
        // 近20根里后10日换手均值 < 前10日 → 趋于集中；>= → 趋于分散。
        // W489 金标 bars 换手全 0 走 else 分支（趋势仍「未知」）不受影响；
        // W503 实时兜底生产换手有值，补出真实趋势，消除 chip 区 10 处差异。
        let win = &turn_all[start20..];
        let (trend, extra) = if win.len() >= 10 {
            let m = win.len();
            // 近10/前10 按位置切分后排除 0（NULL 洗成 0），对齐 pandas mean 跳 NaN。
            let r10v: Vec<f64> = win[m - 10..].iter().copied().filter(|t| *t > 0.0).collect();
            let e10v: Vec<f64> = win[..10].iter().copied().filter(|t| *t > 0.0).collect();
            let r10 = if r10v.is_empty() { 0.0 } else { mean(&r10v) };
            let e10 = if e10v.is_empty() { 0.0 } else { mean(&e10v) };
            if r10 < e10 {
                ("趋于集中", Some(format!("筹码呈集中趋势（近10日换手{:.2}%<前10日{:.2}%）", r10, e10)))
            } else {
                ("趋于分散", Some(format!("筹码呈分散趋势（近10日换手{:.2}%>=前10日{:.2}%）", r10, e10)))
            }
        } else { ("未知", None) };
        if let Some(x) = extra { details.push(x); }
        json!({"破五反五": false, "筹码集中度": level, "筹码集中度数值": py_round(avg_turn, 2), "筹码趋势": trend, "详情": details})
    } else {
        json!({"破五反五": false, "筹码集中度": "数据缺失", "筹码集中度数值": Value::Null, "筹码趋势": "未知", "详情": ["换手率数据缺失，筹码集中度无法判定（不伪造）"]})
    };

    // ---- volume_price ----
    let chg5 = col_last("价格变化率5日").unwrap_or(0.0);
    let chg10 = col_last("价格变化率10日").unwrap_or(0.0);
    let momentum = if col_last("价格变化率5日").is_some() && col_last("价格变化率10日").is_some() {
        chg5 * 0.6 + chg10 * 0.4
    } else { 0.0 };
    let momentum = if momentum.is_finite() { momentum } else { 0.0 };
    let state = if momentum > 5.0 { "强势" } else if momentum > 0.0 { "温和" } else if momentum > -5.0 { "弱势" } else { "低迷" };
    let volume_price = json!({
        "量比": col_last("量比").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "量价配合度": col_last("量价配合度").map(|x| json!(x as i64)).unwrap_or(json!(0)),
        "OBV信号": col_last("OBV信号").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "成交量信号": col_last("成交量信号").map(|x| json!(x as i64)).unwrap_or(json!(0)),
        "成交量突破信号": col_last("成交量突破信号").map(|x| json!(x as i64)).unwrap_or(json!(0)),
        "动能状态": state,
        "价格变化率5日": col_last("价格变化率5日").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "价格变化率20日": col_last("价格变化率20日").map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
    });

    // ---- turnover（生产库换手率全 0 → 全 null）----
    let cur_turn = turn_all[n - 1];
    let valid_turn = cur_turn.is_finite() && cur_turn > 0.0;
    let tma5 = col_last("换手率MA5").filter(|x| x.is_finite() && *x > 0.0);
    let tma10 = col_last("换手率MA10").filter(|x| x.is_finite() && *x > 0.0);
    let tma20 = col_last("换手率MA20").filter(|x| x.is_finite() && *x > 0.0);
    let trel = col_last("换手率相对位置").filter(|x| x.is_finite());
    let zone = if valid_turn {
        if cur_turn < 1.0 { "低迷" } else if cur_turn < 3.0 { "温和" } else if cur_turn < 5.0 { "吸筹" }
        else if cur_turn < 8.0 { "活跃" } else { "放量" }
    } else { "未知" };
    let turnover = json!({
        "换手率": if valid_turn { json!(py_round(cur_turn, 3)) } else { Value::Null },
        "换手率区域": zone,
        "换手率MA5": tma5.map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "换手率MA10": tma10.map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "换手率MA20": tma20.map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
        "换手率相对位置": trel.map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
    });

    // ---- multi_period ----
    let wclose: Vec<f64> = weekly.iter().map(|b| b.close).collect();
    let mclose: Vec<f64> = monthly.iter().map(|b| b.close).collect();
    let (anchor, anchor_reason) = weekly_anchor_detail(&wclose);
    let wma = rolling_mean(&wclose, 60);
    let w_ma60 = wma[wclose.len() - 1];
    let w_slope = if wclose.len() >= 4 { wma[wclose.len() - 4].map(|v| w_ma60.unwrap_or(0.0) - v).unwrap_or(0.0) } else { 0.0 };
    let multi_period = json!({
        "周线": multi_period_trend(&wclose, true),
        "月线": multi_period_trend(&mclose, false),
        "周线箱体": platform.get("周线箱体").cloned().unwrap_or(Value::Null),
        "月线箱体": platform.get("月线箱体").cloned().unwrap_or(Value::Null),
        "周线锚定": {
            "锚定": anchor,
            "原因": anchor_reason,
            "收盘价": py_round(wclose[wclose.len() - 1], 3),
            "MA60_W": w_ma60.map(|x| json!(py_round(x, 3))).unwrap_or(Value::Null),
            "斜率": py_round(w_slope, 3),
        },
    });

    json!({
        "latest_date": trade_date,
        "ma": ma, "po5": po5, "chip": chip,
        "volume_price": volume_price, "turnover": turnover,
        "multi_period": multi_period,
    })
}

/// 组装 signal + resonance 区（评分链 + 详情文本 + 多周期方向因子）。
/// 返回 (signal, resonance, mpd, score, advice, true_resonance)。
fn build_signal_resonance(
    bars: &[Bar], weekly: &[Bar], monthly: &[Bar], index: &[Bar],
    industry_up: Option<bool>, yl_cfg: &scoring::YearlineFilterCfg,
) -> (Value, Value, Value, f64, String, bool) {
    let n = bars.len();
    let close: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let high: Vec<f64> = bars.iter().map(|b| b.high).collect();
    let low: Vec<f64> = bars.iter().map(|b| b.low).collect();
    let volume: Vec<f64> = bars.iter().map(|b| b.volume).collect();
    let amount: Vec<f64> = bars.iter().map(|b| b.amount).collect();
    let turnover: Vec<f64> = bars.iter().map(|b| b.turn).collect();
    let out = enrich(&Inputs { close: close.clone(), high, low, volume: volume.clone(), turnover: turnover.clone() });
    let col = |k: &str| out.column(k).map(|v| v.to_vec()).unwrap_or_else(|| vec![None; n]);
    let ma5 = col("MA5"); let ma10 = col("MA10"); let ma20 = col("MA20");
    let ma60 = col("MA60"); let ma250 = col("MA250"); let arrangement = col("均线排列");

    let last_close = close[n - 1];
    let (basic_passed, basic) = scoring::basic_filter_checks(
        Some(last_close), last_opt(&ma5), last_opt(&ma10), last_opt(&ma20), last_opt(&ma60), last_opt(&ma250), last_opt(&arrangement));
    let checks = json!({
        "收盘价>MA250": basic.close_gt_ma250,
        "收盘价>MA60": basic.close_gt_ma60,
        "均线多头排列": basic.ma_bull,
        "MA5>MA250": basic.ma5_gt_ma250,
        "MA10>MA250": basic.ma10_gt_ma250,
        "MA20>MA250": basic.ma20_gt_ma250,
        "MA60>MA250": basic.ma60_gt_ma250,
    });
    // 年线滤网错误文本（basic_filter 口径，按 errors 顺序）
    let mut basic_errors: Vec<String> = Vec::new();
    if !basic.close_gt_ma250 { basic_errors.push("股价未运行在250日均线上方".into()); }
    if !basic.close_gt_ma60 { basic_errors.push("股价未运行在60日均线上方".into()); }
    if !basic.ma_bull { basic_errors.push("均线未呈现多头顺次排列".into()); }
    if !basic.ma5_gt_ma250 { basic_errors.push("MA5未运行在年线(MA250)上方".into()); }
    if !basic.ma10_gt_ma250 { basic_errors.push("MA10未运行在年线(MA250)上方".into()); }
    if !basic.ma20_gt_ma250 { basic_errors.push("MA20未运行在年线(MA250)上方".into()); }
    if !basic.ma60_gt_ma250 { basic_errors.push("MA60未运行在年线(MA250)上方".into()); }
    // Python list repr：comprehensive_signal_analysis 用 basic[1][:3]（仅前3条）
    let errs_repr = format!("[{}]", basic_errors.iter().take(3).map(|e| format!("'{}'", e)).collect::<Vec<_>>().join(", "));

    // 周线锚定 + 破五反五（完整原因文本）
    let weekly_close: Vec<f64> = weekly.iter().map(|b| b.close).collect();
    let (week_anchor, week_reason) = weekly_anchor_detail(&weekly_close);
    let (po5, po5_reason) = po5_detail(&close, &ma5, &ma20);
    let main_wave_sig = scoring::main_bull_wave_signal(basic_passed, Some(last_close), last_opt(&ma5), week_anchor, po5);

    // 大盘腿：volume_break（生产默认 1.2）
    let index_close: Vec<f64> = index.iter().map(|b| b.close).collect();
    let index_volume: Vec<f64> = index.iter().map(|b| b.volume).collect();
    let (market_trend, market_position, vb_diag, vb_details) = market_vb_detail(&index_close, &index_volume, 1.2);
    // 资金腿
    let (cap_active, cap_score, _cap_ratio, cap_detail) = capital_detail(&volume, &amount, &turnover);
    // 指数滞后天数
    let lag = index_lag_days(bars, index).unwrap_or(0);

    // 个股严格腿：基础过滤 AND 均线多头（= 个股共振 30）。
    let strict_stock = basic_passed && basic.ma_bull;
    let ind_up = industry_up == Some(true);
    let mut rscore = 0.0f64;
    let mut resonance_details: Vec<String> = Vec::new();
    if strict_stock { rscore += 30.0; resonance_details.push("个股趋势✓(+30)".into()); }
    else { resonance_details.push("个股趋势✗".into()); }
    if market_trend == "向上" { rscore += 25.0; resonance_details.push("大盘向上✓(+25)".into()); }
    else { resonance_details.push(format!("大盘{}", market_trend)); }
    if ind_up { rscore += 25.0; resonance_details.push("行业向上✓(+25) [行业板块同步走强]".into()); }
    else { resonance_details.push("行业未知".into()); }
    rscore += cap_score as f64;
    resonance_details.push(format!("资金(+{}) {}", cap_score, cap_detail));
    // gate=off：无高位惩罚，非高位门闩恒 true（生产默认 off）
    rscore = py_round(rscore, 1);
    let true_thr = 80.0f64;
    let third_resonance = strict_stock && ind_up && market_trend == "向上";
    let is_true = rscore >= true_thr && cap_active && market_trend == "向上" && ind_up && strict_stock;
    let resonance_level = if is_true { "真三振（三级）" }
        else if rscore >= 70.0 { "二级共振" }
        else if rscore >= 45.0 { "一级共振" }
        else { "无共振" }.to_string();
    let resonance_advice = if is_true { "强烈建议关注！可能是大级别行情启动窗口，大资金跨层级共振" }
        else if rscore >= 70.0 { "可关注，需持续观察资金与板块持续性" }
        else if rscore >= 45.0 { "观望为主，等待更明确的资金与板块信号" }
        else { "建议观望，留住本金，等待真正的三振机会" }.to_string();
    if is_true {
        resonance_details.push("✅ 真三振（三级）成立：四维共振+资金活跃(高位风控=off，未作否决门闩)".into());
    } else if third_resonance {
        resonance_details.push("✅ 三级共振成立（未达真三振：资金活跃、大盘向上）".into());
    } else {
        resonance_details.push("❌ 三振共振不成立".into());
    }

    // resonance 详情（three_resonance_analysis 前半段）
    let mut res_detail: Vec<String> = Vec::new();
    // 个股趋势（宽松 OR：均线多头 或 收盘>MA20）
    let stock_trend = basic.ma_bull || matches!((Some(last_close), last_opt(&ma20)), (Some(c), Some(m)) if c > m);
    if basic.ma_bull { res_detail.push("个股均线多头排列".into()); }
    if matches!((Some(last_close), last_opt(&ma20)), (Some(c), Some(m)) if c > m) {
        res_detail.push("股价运行在20日均线上方".into());
    }
    if !stock_trend { res_detail.push("个股趋势：均线未多头排列或股价在20日线下方".into()); }
    // 行业趋势（industry_data=None → 仅 industry_trend 布尔）
    match industry_up {
        Some(true) => res_detail.push("行业板块同步走强".into()),
        Some(false) => res_detail.push("行业板块走弱".into()),
        None => res_detail.push("行业趋势数据缺失".into()),
    }
    // 大盘趋势 + 放量突破诊断
    res_detail.push(format!("大盘上证指数 {}（位置:{}）", market_trend, market_position));
    res_detail.extend(vb_details.clone());
    // 资金
    res_detail.push(format!("资金: {}(得分{})", cap_detail, cap_score));
    // 共振评分 details
    res_detail.extend(resonance_details.clone());

    let resonance = json!({
        "个股趋势": stock_trend,
        "行业趋势": ind_up,
        "大盘趋势": market_trend == "向上",
        "三级共振": third_resonance,
        "共振评分": rscore,
        "共振级别": resonance_level,
        "共振建议": resonance_advice,
        "资金活跃": cap_active,
        "最强板块": [],
        "大盘位置": market_position,
        "真三振": is_true,
        "详情": res_detail,
        "共振口径": {
            "大盘口径": "volume_break",
            "真三振阈值": true_thr,
            "资金门槛分": 8.0,
            "资金量比门槛": 1.5,
            "指数滞后上限": Value::Null,
            "高位风控": "off",
            "放量倍增倍数": 1.2,
        },
        "指数滞后天数": lag,
        "大盘腿降级": false,
        "放量突破": vb_diag,
        "个股严格腿": strict_stock,
    });

    // ---- signal（综合信号）----
    // W587：年线滤网评分规则三模式。
    // 基础分 = 共振分*0.6 + 主升浪40*0.4（不再因 basic_passed 直接归零）。
    let base_score = py_round(rscore * 0.6 + if main_wave_sig { 40.0 * 0.4 } else { 0.0 }, 1);
    let (score, vetoed, yl_deduct, yl_detail) = match yl_cfg.mode.as_str() {
        "off" => (base_score, false, 0.0, Vec::new()),
        "distance" => {
            // 按可配基准周期现算年线基准（默认 MA250）。
            let ma_base_series = rolling_mean_pub(&close, yl_cfg.ma_period);
            let ma_base = last_opt(&ma_base_series).unwrap_or(last_opt(&ma250).unwrap_or(0.0));
            let (ded, det) = scoring::yearline_distance_deduction(
                last_close, ma_base, last_opt(&ma60).unwrap_or(0.0),
                last_opt(&ma5).unwrap_or(0.0), last_opt(&ma10).unwrap_or(0.0),
                last_opt(&ma20).unwrap_or(0.0), yl_cfg);
            let s = (base_score - ded).max(0.0);
            (py_round(s, 1), false, ded, det)
        }
        _ => {
            // hard（默认，历史口径）：年线滤网未通过 → 综合评分恒 0。
            if basic_passed { (base_score, false, 0.0, Vec::new()) }
            else { (0.0, true, 0.0, Vec::new()) }
        }
    };
    let advice = if vetoed {
        "观望（未通过年线滤网）".to_string()
    } else if is_true && main_wave_sig {
        "强烈关注（真三振 + 主升浪）".to_string()
    } else if is_true {
        "重点关注（真三振）".to_string()
    } else if main_wave_sig {
        "可关注（主升浪持股期）".to_string()
    } else {
        resonance_advice.clone()
    };
    // signal 详情 = main_wave 详情 + resonance 详情；年线否决走专用前缀。
    let mut signal_detail: Vec<String> = Vec::new();
    if vetoed {
        signal_detail.push(format!("年线滤网未通过: {}", errs_repr));
    } else if yl_cfg.mode == "distance" {
        signal_detail.push(format!("年线滤网距离扣分(基准MA{}): -{:.1}分 [{}]",
            yl_cfg.ma_period, yl_deduct, yl_detail.join("; ")));
        signal_detail.push(week_reason);
        signal_detail.push(po5_reason);
    } else {
        signal_detail.push(week_reason);
        signal_detail.push(po5_reason);
    }
    signal_detail.extend(res_detail.clone());

    // 多周期方向因子
    let daily_close: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let weekly_close: Vec<f64> = weekly.iter().map(|b| b.close).collect();
    let monthly_close: Vec<f64> = monthly.iter().map(|b| b.close).collect();
    let mpd = multi_period_factor(&daily_close, &weekly_close, &monthly_close);

    // 高信噪比形态（signal 级布尔）
    let pbars: Vec<Value> = bars.iter().map(|b| json!({
        "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume,
    })).collect();
    let pset = patterns_adv::bars_from_json(&Value::Array(pbars));
    let eng = patterns_adv::detect_bullish_engulfing(&pset);
    let gap = patterns_adv::detect_gap(&pset);
    let low = patterns_adv::detect_low_ground_volume(&pset);
    let eng_hit = eng.get("hit").and_then(|v| v.as_bool()).unwrap_or(false);
    let gap_up = gap.get("gap_up").and_then(|v| v.as_bool()).unwrap_or(false);
    let gap_type = gap.get("gap_type").cloned().unwrap_or(Value::Null);
    let low_hit = low.get("hit").and_then(|v| v.as_bool()).unwrap_or(false);

    let mut signal = json!({
        "综合评分": score,
        "操作建议": advice,
        "主升浪信号": main_wave_sig,
        "年线滤网": basic_passed,
        "周线锚定": week_anchor,
        "破五反五": po5,
        "真三振": is_true,
        "共振评分": rscore,
        "共振级别": resonance_level,
        "资金活跃": cap_active,
        "最强板块": [],
        "年线条件": checks,
        "详情": signal_detail,
        "多周期方向因子": mpd,
        "强势反包阳": eng_hit,
        "向上跳空": gap_up,
        "缺口类型": gap_type,
        "低位地量": low_hit,
    });
    // W587：非 hard 模式才附加展示字段（hard 默认路径字段与金标完全一致，零回归）。
    if yl_cfg.mode != "hard" {
        if let Value::Object(ref mut so) = signal {
            so.insert("年线滤网模式".into(), json!(yl_cfg.mode.clone()));
            so.insert("年线滤网扣分".into(), json!(yl_deduct));
        }
    }
    // Python comprehensive_signal_analysis：年线否决路径额外带「共振建议」字段。
    if vetoed {
        if let Value::Object(ref mut so) = signal {
            so.insert("共振建议".into(), json!(resonance_advice));
        }
    }

    (signal, resonance, mpd, score, advice, is_true)
}

/// 日K指纹（对齐 Python mystery.store.cache.bars_fingerprint，取前8位）。
fn bars_fingerprint8(bars: &[Bar]) -> String {
    if bars.is_empty() { return "empty".into(); }
    use sha1::{Sha1, Digest};
    let first = &bars[0];
    let mid = &bars[bars.len() / 2];
    let last = &bars[bars.len() - 1];
    let vol_sum: f64 = bars.iter().map(|b| b.volume).sum();
    let parts = format!("{}|{}|{}|{}|{}|{}|{}",
        first.date.chars().take(19).collect::<String>(),
        repr_float(mid.close),
        last.date.chars().take(19).collect::<String>(),
        repr_float(last.close),
        repr_float(last.volume),
        repr_float((vol_sum * 100.0).round() / 100.0),
        bars.len(),
    );
    let mut h = Sha1::new();
    h.update(parts.as_bytes());
    let hex = h.finalize().iter().map(|b| format!("{:02x}", b)).collect::<String>();
    hex.chars().take(8).collect()
}

/// Python repr(float) 近似：Rust Display 默认已最短往返表示，特殊处理整数尾。
fn repr_float(v: f64) -> String {
    if v == 0.0 { return "0.0".into(); }
    let s = v.to_string();
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        format!("{}.0", s)
    } else { s }
}

/// 近 N 根最高价（round 4）。
fn high_n(bars: &[Bar], n: usize) -> Option<f64> {
    if bars.is_empty() { return None; }
    let s = if bars.len() > n { &bars[bars.len() - n..] } else { bars };
    let h = s.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
    Some((h * 10000.0).round() / 10000.0)
}

/// 近20根有效换手率均值（>0 才算有效，全无效→None）。
fn turnover_20(bars: &[Bar]) -> Option<f64> {
    if bars.is_empty() { return None; }
    let s = if bars.len() > 20 { &bars[bars.len() - 20..] } else { bars };
    let valid: Vec<f64> = s.iter().map(|b| b.turn).filter(|v| *v > 0.0).collect();
    if valid.is_empty() { None } else { Some(valid.iter().sum::<f64>() / valid.len() as f64) }
}

/// 周线是否站上5周均线（用已重采样的周K收盘）。
fn above_5w(weekly: &[Bar]) -> Option<bool> {
    if weekly.len() < 5 { return None; }
    let last = weekly.last()?.close;
    let ma5: f64 = weekly[weekly.len() - 5..].iter().map(|b| b.close).sum::<f64>() / 5.0;
    Some(last > ma5)
}

/// chan 缠论结构区（对齐 Python CzscAdapter._extract 的 16 字段）。
///
/// - 日线：直接用 bars；周线：由 bars 按 W-FRI 重采样，日期为周五日历日。
/// - min_bi_len=7 / max_bi_num=50：与生产 venv 默认一致（CZSC_MIN_BI_LEN=7）。
/// - signal_flags（bs_flag/divergence）属 Python 6C 门控层，czsc-core 无
///   signals 实现，由调用方从金标/快照透传；默认 ("","")。
/// - 输出 `{"1d": <16字段>, "1w": <16字段>}`，对齐 payload["chan"]。
fn build_chan(
    bars: &[Bar],
    flags_1d: Option<(&str, &str)>,
    flags_1w: Option<(&str, &str)>,
) -> Value {
    let to_cb = |src: &[Bar], wfri: bool| -> Vec<chan::ChanBar> {
        src.iter().map(|b| {
            let mut dt = b.date.clone();
            if wfri {
                // 周线日期改写为 W-FRI 日历日（同 candlestick 口径）。
                if let Some((y, m, d)) = parse_date(&b.date) {
                    let days = days_from_civil(y, m, d);
                    let fri = days + (4 - (days + 3).rem_euclid(7));
                    if let Some(ds) = civil_from_days(fri) { dt = ds; }
                }
            }
            chan::ChanBar {
                dt, open: b.open, high: b.high, low: b.low, close: b.close,
                vol: b.volume, amount: b.amount,
            }
        }).collect()
    };
    let daily_cb = to_cb(bars, false);
    let weekly_cb = to_cb(&resample_weekly(bars), true);
    json!({
        "1d": chan::extract_structure(&daily_cb, "1d", 7, 50, flags_1d),
        "1w": chan::extract_structure(&weekly_cb, "1w", 7, 50, flags_1w),
    })
}

/// candlestick 区（对齐 Python services.candlestick_scan.analyze_candlestick）。
fn build_candlestick(bars: &[Bar], weekly: &[Bar]) -> Value {
    use crate::candlestick::{self, Bar as CBar};
    let to_cbars = |src: &[Bar]| -> Vec<CBar> {
        src.iter().map(|b| CBar {
            date: b.date.clone(), open: b.open, high: b.high, low: b.low,
            close: b.close, volume: b.volume,
        }).collect()
    };
    let lb = 60usize;
    let patterns: Vec<String> = candlestick::pattern_codes();
    let daily_bars = to_cbars(bars);
    // 周线日期口径：Python pandas resample('W-FRI') 打的是该周周五「日历日」
    // （节假日休市也照打），而非最后交易日。candlestick 用日期做命中标记，
    // 必须对齐；platform/technical 只用 OHLC 不受影响，故仅此处改写。
    let mut weekly_bars = to_cbars(weekly);
    for cb in &mut weekly_bars {
        if let Some((y, m, d)) = parse_date(&cb.date) {
            let fri = days_from_civil(y, m, d) + (4 - (days_from_civil(y, m, d) + 3).rem_euclid(7));
            if let Some(ds) = civil_from_days(fri) { cb.date = ds; }
        }
    }
    let daily = candlestick::detect_combo_patterns(&daily_bars, "daily", Some(&patterns), lb, 2);
    let weekly_r = candlestick::detect_combo_patterns(&weekly_bars, "weekly", Some(&patterns), lb, 2);

    let s = |v: &Value, k: &str| -> String {
        v.get(k).and_then(|x| x.as_str()).filter(|x| !x.is_empty())
            .unwrap_or("—").to_string()
    };
    let summary_daily = s(&daily, "summary");
    let summary_weekly = s(&weekly_r, "summary");
    let focus_daily = s(&daily, "focus");
    let focus_weekly = s(&weekly_r, "focus");
    let focus = if focus_daily != "—" { focus_daily.clone() } else { focus_weekly.clone() };
    let n_hits = daily.get("n_hits").and_then(|v| v.as_i64()).unwrap_or(0)
        + weekly_r.get("n_hits").and_then(|v| v.as_i64()).unwrap_or(0);
    let mut direction = "—".to_string();
    for part in [&daily, &weekly_r] {
        if let Some(hits) = part.get("hits").and_then(|v| v.as_array()) {
            if let Some(h) = hits.first() {
                direction = h.get("direction").and_then(|v| v.as_str())
                    .filter(|x| !x.is_empty()).unwrap_or("—").to_string();
                break;
            }
        }
    }
    json!({
        "enabled": true,
        "config": {"daily": true, "weekly": true, "lookback": lb, "patterns": patterns},
        "daily": daily,
        "weekly": weekly_r,
        "summary_daily": summary_daily,
        "summary_weekly": summary_weekly,
        "focus_daily": focus_daily,
        "focus_weekly": focus_weekly,
        "focus": focus,
        "direction": direction,
        "n_hits": n_hits,
    })
}

/// 组装完整 payload。
pub fn assemble_payload(input: &PayloadInput) -> Value {
    if input.bars.is_empty() {
        return json!({"ok": false, "error": "no bars"});
    }
    let bars = &input.bars;
    let n = bars.len();
    let last = &bars[n - 1];
    let trade_date = last.date.get(..10).unwrap_or("").to_string();

    let weekly = resample_weekly(bars);
    let monthly = resample_monthly(bars);
    let series = build_series(bars);
    let weekly_series = build_period_series(&weekly);
    let monthly_series = build_period_series(&monthly);
    let dbars = to_daily_bars(bars);

    // ---- mystery 区（先做已原生化模块）----
    let mut mystery = Map::new();

    // signal + resonance（评分链 + 详情 + 多周期方向因子）
    let yl_cfg = scoring::YearlineFilterCfg::from_value(input.yl_filter.as_ref());
    let (signal, resonance, _mpd, score, advice, true_resonance) =
        build_signal_resonance(bars, &weekly, &monthly, &input.index, input.industry_up, &yl_cfg);
    mystery.insert("signal".into(), signal);
    mystery.insert("resonance".into(), resonance);

    // main_wave + checklist8
    let wi = WaveInputs::from_json(&series);
    mystery.insert("main_wave".into(), main_wave::main_bull_wave_analysis(&wi));
    mystery.insert("checklist8".into(), main_wave::main_bull_wave_checklist(&wi, input.industry_up));

    // 突破质量（stage.breakout，Python pipeline 后挂到 platform）
    let breakout = display::analyze_breakout(&dbars, &input.symbol);

    // platform + vap_atr（platform_breakthrough 输出完整 dict，W250 已对拍）
    let platform = if input.include_detail {
        let mut p = platform_breakthrough::platform_breakthrough_analysis(
            &series, &input.symbol, Some(&weekly_series), Some(&monthly_series));
        // vap_atr = platform 的「自适应平台」子结构（Python analyze_adaptive_platform latest_only）
        let vap_atr = p.get("自适应平台").cloned().unwrap_or_else(|| json!({"详情": []}));
        // Python pipeline: bd.platform['突破质量'] = bd.stage['breakout']
        if let Value::Object(ref mut po) = p {
            po.insert("突破质量".into(), breakout.clone());
        }
        mystery.insert("vap_atr".into(), vap_atr);
        mystery.insert("platform".into(), p.clone());
        p
    } else {
        json!({})
    };

    // patterns_adv 三函数（高信噪比形态）
    let pbars_json: Vec<Value> = bars.iter().map(|b| json!({
        "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume,
    })).collect();
    let pbars = patterns_adv::bars_from_json(&Value::Array(pbars_json));
    let eng = patterns_adv::detect_bullish_engulfing(&pbars);
    let gap = patterns_adv::detect_gap(&pbars);
    let low = patterns_adv::detect_low_ground_volume(&pbars);
    let mut patterns = Map::new();
    // W491：四大经典形态（对齐 Python pipeline: bd.patterns = recognize_all_patterns(daily_df)）
    let highs: Vec<f64> = bars.iter().map(|b| b.high).collect();
    let lows: Vec<f64> = bars.iter().map(|b| b.low).collect();
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    if let Value::Object(m) = patterns_classic::recognize_all(&highs, &lows, &closes) {
        for (k, v) in m { patterns.insert(k, v); }
    }
    patterns.insert("强势反包阳".into(), eng.clone());
    patterns.insert("缺口".into(), gap.clone());
    patterns.insert("低位地量".into(), low.clone());
    mystery.insert("patterns".into(), Value::Object(patterns));

    // stage（阶段识别，metrics + breakout；detail 由 Python _decide_stage 生成，
    // 本批先给空 detail，后续批次补 detail 文本）
    let st = display::analyze_stage(&dbars, &input.symbol);
    mystery.insert("stage".into(), json!({
        "stage": st.stage,
        "stage_confidence": st.confidence,
        "metrics": {
            "price_trend_20": st.price_trend_20,
            "price_trend_5": st.price_trend_5,
            "price_trend_60": st.price_trend_60,
            "vol_trend": st.vol_trend,
            "amplitude_20": st.amplitude_20,
            "poc_now": st.poc_now,
            "poc_slope_20": st.poc_slope_20,
            "poc_slope_60": st.poc_slope_60,
            "near_top": st.near_top,
            "near_bottom": st.near_bottom,
        },
        "detail": stage_detail(&st),
        "breakout": breakout,
    }));

    // technical（技术面明细快照，箱体复用 platform）
    if input.include_detail {
        let tech = build_technical(&series, bars, &weekly, &monthly, &platform);
        mystery.insert("technical".into(), tech);
    }

    // chan 6C 门控信号：透传优先（金标对拍/快照路径），无透传时 W500 原生计算
    // （czsc-signals vendor，与生产 _native.abi3.so 同源）。惰性计算避免快照
    // 路径浪费算力（生产全市场 5590 只，每只 4 信号 × 2 freq）。
    let native = if input.chan_signals.is_none() {
        let to_chan = |src: &[Bar]| -> Vec<chan::ChanBar> {
            src.iter().map(|b| chan::ChanBar {
                dt: b.date.clone(), open: b.open, high: b.high, low: b.low,
                close: b.close, vol: b.volume, amount: b.amount,
            }).collect()
        };
        Some(crate::native_signals::chan_signals_json(&to_chan(bars), &to_chan(&weekly)))
    } else {
        None
    };
    let sig = |freq: &str| -> Option<(&str, &str)> {
        let src = input.chan_signals.as_ref().or(native.as_ref())?;
        let c = src.get(freq)?;
        Some((
            c.get("bs_flag").and_then(|v| v.as_str()).unwrap_or(""),
            c.get("divergence").and_then(|v| v.as_str()).unwrap_or(""),
        ))
    };
    let chan = build_chan(bars, sig("1d"), sig("1w"));

    // W571：当前价相对 MA250/MA610 的差距百分比（正=价在均线上方，负=下方）。
    // 口径：(close - MA) / MA * 100，保留 2 位；MA 缺失（如 MA610 需 610 根）则为 null。
    let ma_gap_pct = |k: &str| -> Value {
        series.get(k)
            .and_then(|v| v.as_array())
            .and_then(|a| a.iter().rev().find_map(|x| x.as_f64()))
            .and_then(|ma| if ma.is_finite() && ma > 0.0 { Some(py_round((last.close - ma) / ma * 100.0, 2)) } else { None })
            .map(|v| json!(v))
            .unwrap_or(Value::Null)
    };
    let ma250_gap_pct = ma_gap_pct("MA250");
    let ma610_gap_pct = ma_gap_pct("MA610");

    // 顶层字段
    json!({
        "symbol": input.symbol,
        "name": input.name,
        "trade_date": trade_date,
        "price": last.close,
        "ma250_gap_pct": ma250_gap_pct,
        "ma610_gap_pct": ma610_gap_pct,
        "score": score,
        "advice": advice,
        "true_resonance": true_resonance,
        "turnover_20": turnover_20(bars).map(|v| json!(v)).unwrap_or(Value::Null),
        "high_120": high_n(bars, 120).map(|v| json!(v)).unwrap_or(Value::Null),
        "mystery": Value::Object(mystery),
        "chan": chan,
        "sector": json!({
            "行业名称": input.industry_name,
            "行业趋势分": f(input.industry_score),
            "行业趋势": input.industry_up.map(|b| json!(b)).unwrap_or(Value::Null),
        }),
        "financial": input.financial,
        "rule_ver": "mystery-1.22.30-compat-patgate",
        "czsc_ver": "1.0.2",
        "bars_fingerprint": bars_fingerprint8(bars),
        "data_source": "db",
        "candlestick": build_candlestick(bars, &weekly),
        "macd": input.macd,
        "above_5w": above_5w(&weekly).map(|v| json!(v)).unwrap_or(Value::Null),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assemble_empty_safe() {
        let v = assemble_payload(&PayloadInput::default());
        assert_eq!(v.get("ok"), Some(&json!(false)));
    }

    /// W504：筹码趋势口径（对齐 Python mystery_rules.check_shakeout_chip）。
    /// 近10日换手均值 < 前10日 → 趋于集中；>= → 趋于分散。
    /// 末尾一根 turn=0（Rust 数据层 NULL 洗成 0）应排除，不拉低均值。
    #[test]
    fn w504_chip_trend_excludes_zero_turn() {
        let mk = |turns: &[f64]| -> Vec<Bar> {
            turns.iter().enumerate().map(|(i, t)| Bar {
                date: format!("2026-01-{:02}", (i % 28) + 1),
                open: 10.0, high: 11.0, low: 9.0, close: 10.5,
                volume: 1000.0, amount: 10000.0, turn: *t, pct_chg: 0.0,
            }).collect()
        };
        // 前10日换手 3.0（高）→ 后10日 1.0（低），末根 0 排除：趋于集中。
        let mut turns = vec![3.0; 10];
        turns.extend(vec![1.0; 10]);
        turns.push(0.0); // NULL 洗成 0 的缺失根
        let v = assemble_payload(&PayloadInput {
            symbol: "TEST".into(), bars: mk(&turns), include_detail: true,
            ..Default::default()
        });
        let chip = &v["mystery"]["technical"]["chip"];
        assert_eq!(chip["筹码趋势"], json!("趋于集中"), "chip={}", chip);
        // 窗口为后20根（跳过首根）：9个3.0 + 10个1.0 + 末根0(排除) → 19根均值≈1.95
        assert_eq!(chip["筹码集中度数值"], json!(1.95), "chip={}", chip);
        // 详情 2 条：集中度 + 趋势
        assert_eq!(chip["详情"].as_array().map(|a| a.len()), Some(2), "chip={}", chip);

        // 全部 turn=0（W489 金标场景）→ 数据缺失、趋势未知，不受 W504 影响。
        let v0 = assemble_payload(&PayloadInput {
            symbol: "TEST".into(), bars: mk(&vec![0.0; 21]), include_detail: true,
            ..Default::default()
        });
        let chip0 = &v0["mystery"]["technical"]["chip"];
        assert_eq!(chip0["筹码集中度"], json!("数据缺失"));
        assert_eq!(chip0["筹码趋势"], json!("未知"));
        assert_eq!(chip0["详情"].as_array().map(|a| a.len()), Some(1));
    }

    /// W504：series 换手率列把 turn<=0 置 null，technical.turnover 派生走 None。
    #[test]
    fn w504_series_turnover_null_for_zero() {
        let turns: Vec<f64> = vec![2.0; 19];
        let mut turns = turns;
        turns.push(0.0); // 末根缺失
        let bars: Vec<Bar> = turns.iter().enumerate().map(|(i, t)| Bar {
            date: format!("2026-01-{:02}", (i % 28) + 1),
            open: 10.0, high: 11.0, low: 9.0, close: 10.5,
            volume: 1000.0, amount: 10000.0, turn: *t, pct_chg: 0.0,
        }).collect();
        let series = build_series(&bars);
        let arr = series["换手率"].as_array().unwrap();
        assert_eq!(arr.len(), 20);
        assert_eq!(arr[19], Value::Null, "末根 turn=0 应为 null");
        assert_eq!(arr[18], json!(2.0));
    }
}
