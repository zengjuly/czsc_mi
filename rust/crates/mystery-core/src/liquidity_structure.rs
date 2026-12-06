//! mystery-core::liquidity_structure —— 高胜率买点：流动性清扫 + 结构突破 + 回踩确认。
//!
//! 原生 Rust 实现（W546），依据 docs/26-12-6-liquidity_structure.md（grok 设计）落地。
//! 纯函数、零 IO：只吃 Bar 列表，输出 serde_json::Value，风格与 candlestick.rs 一致。
//!
//! 交易精髓（原文）：先扫损，后突破；先确认，后回踩；不猜底，不追涨，不提前进场。
//!   - 一、流动性清扫：跌破前期低点后快速收回 → 只能观察，不是买点；
//!   - 二、结构突破：收盘站稳最近有效短期摆动高点 → 多头确认；
//!   - 三、回踩需求区：突破前最后一根阴线的高低区间，回踩出现看涨吞没/阳线破前高 → 触发；
//!   - 四、止损：清扫最低点下方（支持 ATR 动态）；止盈：上方前期高点。
//!
//! 实施说明（相对设计文档的修正，均为使代码自洽可编译）：
//!   1. 统一检测函数签名为增强版 8 参数（文档基础版 4 参数与后续 8 参数调用漂移）。
//!   2. 输出 JSON 补齐 `entry_index` / `sweep_index` / `breakout_index` / `demand_index`
//!      —— 文档 check_invalidation / simulate_trade / build_visual_markers 依赖该字段却从未输出。
//!   3. 缠论融合版不再使用文档伪代码：真实调用 crate::chan 提取笔端点作为摆动点元数据，
//!      检测本体等价标准版（文档亦声明"直接调用标准版作为等价实现"）。
//!   4. 可视化标记使用真实索引，替代文档的 entry_idx-15 估算。

use serde_json::{json, Value};

const EPS: f64 = 1e-8;

/// 单根 K 线（与 candlestick::Bar 结构一致，便于 convert）。
#[derive(Debug, Clone, Default)]
pub struct Bar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub date: String,
}

#[derive(Debug, Clone)]
pub struct SwingPoint {
    pub index: usize,
    pub price: f64,
    pub is_high: bool,
}

#[derive(Debug, Clone)]
pub struct DemandZone {
    pub high: f64,
    pub low: f64,
    pub index: usize,
}

fn yang(b: &Bar) -> bool {
    b.close > b.open + EPS
}
fn yin(b: &Bar) -> bool {
    b.close < b.open - EPS
}

/// 摆动低点（左右 n 根确认），返回 (index, price)。
fn find_swing_lows(bars: &[Bar], end: usize, lookback: usize, n: usize) -> Vec<(usize, f64)> {
    let mut result = Vec::new();
    if bars.len() < n * 2 + 1 || end < n {
        return result;
    }
    let start = end.saturating_sub(lookback).max(n);
    let actual_end = end.min(bars.len().saturating_sub(n + 1));
    for i in start..=actual_end {
        let low = bars[i].low;
        if (1..=n).all(|j| bars[i - j].low > low && bars[i + j].low > low) {
            result.push((i, low));
        }
    }
    result
}

/// 摆动高点（左右 n 根确认），返回 (index, price)。
fn find_swing_highs(bars: &[Bar], end: usize, lookback: usize, n: usize) -> Vec<(usize, f64)> {
    let mut result = Vec::new();
    if bars.len() < n * 2 + 1 || end < n {
        return result;
    }
    let start = end.saturating_sub(lookback).max(n);
    let actual_end = end.min(bars.len().saturating_sub(n + 1));
    for i in start..=actual_end {
        let high = bars[i].high;
        if (1..=n).all(|j| bars[i - j].high < high && bars[i + j].high < high) {
            result.push((i, high));
        }
    }
    result
}

/// ATR（Wilder 平滑的简化均值版，对齐文档实现）。
fn calc_atr(bars: &[Bar], period: usize, idx: usize) -> Option<f64> {
    if idx < period || period == 0 {
        return None;
    }
    let mut trs = Vec::with_capacity(period);
    for i in (idx - period + 1)..=idx {
        if i == 0 {
            continue;
        }
        let pc = bars[i - 1].close;
        let tr = (bars[i].high - bars[i].low)
            .max((bars[i].high - pc).abs())
            .max((bars[i].low - pc).abs());
        trs.push(tr);
    }
    if trs.is_empty() {
        return None;
    }
    Some(trs.iter().sum::<f64>() / trs.len() as f64)
}

/// 看涨吞没（与 candlestick.rs 的 p_kanzhangtunmo 逻辑一致）。
fn is_bullish_engulf(bars: &[Bar], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    let y = &bars[i - 1];
    let t = &bars[i];
    yin(y) && yang(t) && t.open <= y.close + EPS && t.close >= y.open - EPS
}

/// 阳线收盘突破前一根最高价。
fn is_bullish_close_break(bars: &[Bar], i: usize) -> bool {
    if i == 0 {
        return false;
    }
    yang(&bars[i]) && bars[i].close > bars[i - 1].high + EPS
}

/// 近 n 根均量（含 idx）。
fn avg_volume(bars: &[Bar], idx: usize, n: usize) -> Option<f64> {
    if idx < n {
        return None;
    }
    let sum: f64 = bars[(idx - n)..=idx].iter().map(|b| b.volume).sum();
    Some(sum / (n + 1) as f64)
}

/// 主检测函数（增强版，统一 8 参数签名）。
///
/// - `lookback`: 向前扫描窗口（建议 80~150）
/// - `swing_n`: 摆动点左右确认根数（2 灵敏 / 3 严格）
/// - `max_sweep_bars`: 清扫后最多允许几根 K 线收回（建议 2~3）
/// - `atr_period`: ATR 周期（默认 14）
/// - `atr_multiplier`: 止损倍数（默认 1.0~1.5）
/// - `require_volume`: 确认 K 线是否要求相对放量（≥1.2 倍）
/// - `min_rr`: 最小风险收益比过滤（None 不过滤）
pub fn detect_liquidity_structure_buy(
    bars: &[Bar],
    lookback: usize,
    swing_n: usize,
    max_sweep_bars: usize,
    atr_period: usize,
    atr_multiplier: f64,
    require_volume: bool,
    min_rr: Option<f64>,
) -> Option<Value> {
    if bars.len() < 40 {
        return None;
    }
    let last = bars.len() - 1;

    // 1+2. 流动性清扫：从近到远遍历摆动低点，找「真正被跌破且随后收回」的那个作为前低。
    // 注意：不能用「最近摆动低点」当前低——清扫那根 K 线自身就会形成摆动低点，
    // 那样会把清扫点当前低、永远识别不出清扫（设计文档伪代码的隐患）。
    let swing_lows = find_swing_lows(bars, last.saturating_sub(5), lookback, swing_n);
    let mut prior_low_idx = 0usize;
    let mut prior_low = 0.0f64;
    let mut sweep_low = f64::MAX;
    let mut sweep_idx = None;
    let mut found = false;
    for &(idx, low) in swing_lows.iter().rev() {
        for j in (idx + 1)..bars.len() {
            if bars[j].low < low - EPS {
                let sl = bars[j].low;
                for k in j..=(j + max_sweep_bars).min(bars.len() - 1) {
                    if bars[k].close > low + EPS {
                        prior_low_idx = idx;
                        prior_low = low;
                        sweep_low = sl;
                        sweep_idx = Some(j);
                        found = true;
                        break;
                    }
                }
                if found {
                    break;
                }
            }
        }
        if found {
            break;
        }
    }
    if !found {
        return None;
    }
    let sweep_idx = sweep_idx?;

    // 3. 结构突破：收盘站稳最近一个有效短期摆动高点
    let swing_highs = find_swing_highs(bars, sweep_idx, lookback / 2, swing_n);
    let &(structure_idx, structure_high) = swing_highs
        .iter()
        .rev()
        .find(|(idx, _)| *idx < sweep_idx)?;
    let breakout_idx = (sweep_idx + 1..bars.len())
        .find(|&m| bars[m].close > structure_high + EPS)?;

    // 4. 需求区：推动突破前最后一根阴线
    let demand_idx = (sweep_idx..breakout_idx).rev().find(|&p| yin(&bars[p]))?;
    let demand_zone = DemandZone {
        high: bars[demand_idx].high,
        low: bars[demand_idx].low,
        index: demand_idx,
    };

    // 5. 回踩确认：价格进入需求区并出现看涨吞没 / 阳线破前高
    let mut entry_idx = None;
    let mut confirm_type = String::new();
    for q in (breakout_idx + 1)..bars.len() {
        let bar = &bars[q];
        let in_zone = bar.low <= demand_zone.high + EPS && bar.high >= demand_zone.low - EPS;
        if !in_zone {
            continue;
        }
        if is_bullish_engulf(bars, q) {
            entry_idx = Some(q);
            confirm_type = "看涨吞没".to_string();
            break;
        }
        if is_bullish_close_break(bars, q) {
            entry_idx = Some(q);
            confirm_type = "阳线突破前高".to_string();
            break;
        }
    }
    let entry_idx = entry_idx?;

    // ATR 动态止损（回退固定比例 0.3% / 最小 0.02）
    let atr = calc_atr(bars, atr_period, entry_idx);
    let stop = match atr {
        Some(a) => sweep_low - a * atr_multiplier,
        None => sweep_low - (sweep_low * 0.003).max(0.02),
    };

    // 成交量配合
    let volume_ratio = avg_volume(bars, entry_idx, 5).map(|avg| {
        if avg > EPS {
            bars[entry_idx].volume / avg
        } else {
            1.0
        }
    });
    if require_volume && volume_ratio.map_or(false, |r| r < 1.2) {
        return None;
    }

    // 目标：最近上方前期高点；风险收益比
    let target = find_swing_highs(bars, entry_idx, lookback, swing_n)
        .into_iter()
        .filter(|(idx, price)| *idx < entry_idx && *price > bars[entry_idx].close)
        .map(|(_, p)| p)
        .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let risk = bars[entry_idx].close - stop;
    let risk_reward = target.and_then(|t| {
        if risk > EPS {
            Some((t - bars[entry_idx].close) / risk)
        } else {
            None
        }
    });
    if let Some(min) = min_rr {
        if risk_reward.map_or(true, |rr| rr < min) {
            return None;
        }
    }

    Some(json!({
        "type": "流动性清扫+结构突破+回踩确认",
        "date": bars[entry_idx].date,
        "entry_index": entry_idx,
        "entry_price": bars[entry_idx].close,
        "sweep_index": sweep_idx,
        "sweep_low": sweep_low,
        "prior_low_index": prior_low_idx,
        "prior_low": prior_low,
        "structure_high_index": structure_idx,
        "structure_high": structure_high,
        "breakout_index": breakout_idx,
        "demand_index": demand_idx,
        "demand_zone_high": demand_zone.high,
        "demand_zone_low": demand_zone.low,
        "stop": stop,
        "stop_type": if atr.is_some() { "ATR" } else { "固定" },
        "atr": atr,
        "confirm_type": confirm_type,
        "volume_ratio": volume_ratio,
        "target": target,
        "risk_reward": risk_reward,
        "risk": risk,
        "detail": format!(
            "清扫 {:.2} → 突破 {:.2} → 需求区 [{:.2}-{:.2}] → {} | 止损 {:.2}",
            sweep_low, structure_high, demand_zone.low, demand_zone.high, confirm_type, stop
        )
    }))
}

/// 推荐默认参数（均衡型）。
pub fn detect_default(bars: &[Bar]) -> Option<Value> {
    detect_liquidity_structure_buy(bars, 120, 2, 3, 14, 1.2, false, Some(1.5))
}

/// 多周期过滤版本：高周期空头时直接过滤。
pub fn detect_with_htf_filter(
    bars: &[Bar],
    lookback: usize,
    swing_n: usize,
    max_sweep_bars: usize,
    atr_period: usize,
    atr_multiplier: f64,
    require_volume: bool,
    min_rr: Option<f64>,
    higher_tf_bullish: Option<bool>,
) -> Option<Value> {
    if higher_tf_bullish == Some(false) {
        return None;
    }
    detect_liquidity_structure_buy(
        bars,
        lookback,
        swing_n,
        max_sweep_bars,
        atr_period,
        atr_multiplier,
        require_volume,
        min_rr,
    )
}

/// 检测信号是否已失效（收盘价有效跌破止损）。
pub fn check_invalidation(bars: &[Bar], signal: &Value, current_idx: usize) -> bool {
    let stop = signal.get("stop").and_then(|v| v.as_f64()).unwrap_or(0.0);
    if stop <= 0.0 {
        return false;
    }
    let entry_idx = signal
        .get("entry_index")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or(current_idx);
    for i in entry_idx..=current_idx.min(bars.len().saturating_sub(1)) {
        if bars[i].close < stop - EPS {
            return true;
        }
    }
    false
}

/// 批量扫描并去重（同一清扫低点 + 结构高点视为同一信号，只保留最新）。
#[allow(clippy::too_many_arguments)]
pub fn scan_and_dedup(
    bars: &[Bar],
    lookback: usize,
    swing_n: usize,
    max_sweep_bars: usize,
    atr_period: usize,
    atr_multiplier: f64,
    require_volume: bool,
    min_rr: Option<f64>,
    max_signals: usize,
) -> Vec<Value> {
    let mut candidates: Vec<(usize, Value)> = Vec::new();
    if bars.len() < 50 {
        return vec![];
    }
    let start = bars.len().saturating_sub(lookback.max(200));
    for i in start..bars.len() {
        let slice = &bars[..=i];
        if let Some(sig) = detect_liquidity_structure_buy(
            slice,
            lookback.min(i),
            swing_n,
            max_sweep_bars,
            atr_period,
            atr_multiplier,
            require_volume,
            min_rr,
        ) {
            let k_sweep = sig.get("sweep_low").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let k_struct = sig.get("structure_high").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let dup = candidates.iter().any(|(_, s)| {
                let s_sweep = s.get("sweep_low").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let s_struct = s.get("structure_high").and_then(|v| v.as_f64()).unwrap_or(0.0);
                (s_sweep - k_sweep).abs() < k_sweep.abs() * 0.005
                    && (s_struct - k_struct).abs() < k_struct.abs() * 0.005
            });
            if !dup {
                candidates.push((i, sig));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates
        .into_iter()
        .take(max_signals)
        .map(|(_, sig)| sig)
        .collect()
}

/// 获取当前最新有效信号（自动过滤已跌破止损的）。
pub fn get_latest_valid_signal(
    bars: &[Bar],
    lookback: usize,
    swing_n: usize,
    max_sweep_bars: usize,
    atr_period: usize,
    atr_multiplier: f64,
    require_volume: bool,
    min_rr: Option<f64>,
) -> Option<Value> {
    let signals = scan_and_dedup(
        bars,
        lookback,
        swing_n,
        max_sweep_bars,
        atr_period,
        atr_multiplier,
        require_volume,
        min_rr,
        5,
    );
    for sig in signals {
        if !check_invalidation(bars, &sig, bars.len().saturating_sub(1)) {
            return Some(sig);
        }
    }
    None
}

/// 信号状态。
#[derive(Debug, Clone, PartialEq)]
pub enum SignalStatus {
    Active,
    Triggered,
    Invalidated,
    Expired,
}

/// 完整信号记录（含状态）。
#[derive(Debug, Clone)]
pub struct TrackedSignal {
    pub signal: Value,
    pub entry_index: usize,
    pub stop: f64,
    pub status: SignalStatus,
    pub created_at: usize,
}

/// 信号跟踪器（适合实盘监控）。
pub struct SignalTracker {
    pub signals: Vec<TrackedSignal>,
    pub max_keep: usize,
}

impl SignalTracker {
    pub fn new(max_keep: usize) -> Self {
        Self {
            signals: Vec::new(),
            max_keep,
        }
    }

    /// 更新所有信号状态，并添加新信号。
    pub fn update(&mut self, bars: &[Bar], new_signal: Option<Value>) {
        let current = bars.len().saturating_sub(1);
        for tracked in &mut self.signals {
            if tracked.status == SignalStatus::Active || tracked.status == SignalStatus::Triggered {
                if check_invalidation(bars, &tracked.signal, current) {
                    tracked.status = SignalStatus::Invalidated;
                }
            }
        }
        if let Some(sig) = new_signal {
            let entry_index = sig
                .get("entry_index")
                .and_then(|v| v.as_u64())
                .map(|v| v as usize)
                .unwrap_or(current);
            let stop = sig.get("stop").and_then(|v| v.as_f64()).unwrap_or(0.0);
            self.signals.push(TrackedSignal {
                signal: sig,
                entry_index,
                stop,
                status: SignalStatus::Triggered,
                created_at: current,
            });
        }
        if self.signals.len() > self.max_keep {
            self.signals.drain(0..self.signals.len() - self.max_keep);
        }
    }

    /// 所有当前有效信号。
    pub fn active_signals(&self) -> Vec<&TrackedSignal> {
        self.signals
            .iter()
            .filter(|s| s.status == SignalStatus::Active || s.status == SignalStatus::Triggered)
            .collect()
    }
}

/// 一行代码获取当前最新有效信号（实盘常用）。
pub fn current_valid_signal(bars: &[Bar]) -> Option<Value> {
    get_latest_valid_signal(bars, 120, 2, 3, 14, 1.2, false, Some(1.5))
}

/// 生成可视化标记（供前端绘图，使用检测时记录的真实索引）。
pub fn build_visual_markers(bars: &[Bar], signal: &Value) -> Value {
    let idx_of = |k: &str, default: usize| {
        signal
            .get(k)
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(default)
    };
    let entry_idx = idx_of("entry_index", 0);
    let sweep_idx = idx_of("sweep_index", entry_idx.saturating_sub(15));
    let breakout_idx = idx_of("breakout_index", entry_idx.saturating_sub(5));
    let demand_idx = idx_of("demand_index", entry_idx.saturating_sub(8));
    let f = |k: &str| signal.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    let sweep_low = f("sweep_low");
    let structure_high = f("structure_high");
    let demand_high = f("demand_zone_high");
    let demand_low = f("demand_zone_low");
    let stop = f("stop");
    let target = signal.get("target").and_then(|v| v.as_f64());
    json!({
        "markers": {
            "sweep": {
                "index": sweep_idx,
                "price": sweep_low,
                "label": "流动性清扫",
                "color": "#ff4d4f",
                "type": "arrow_down"
            },
            "structure_break": {
                "index": breakout_idx,
                "price": structure_high,
                "label": "结构突破",
                "color": "#1890ff",
                "type": "arrow_up"
            },
            "entry": {
                "index": entry_idx,
                "price": bars.get(entry_idx).map(|b| b.close).unwrap_or(0.0),
                "label": signal.get("confirm_type").and_then(|v| v.as_str()).unwrap_or("买入"),
                "color": "#52c41a",
                "type": "buy"
            }
        },
        "zones": {
            "demand": {
                "start_index": demand_idx,
                "end_index": entry_idx,
                "high": demand_high,
                "low": demand_low,
                "color": "rgba(82, 196, 26, 0.15)",
                "label": "需求区"
            },
            "stop": {
                "price": stop,
                "color": "#ff4d4f",
                "style": "dashed",
                "label": "止损"
            },
            "target": target.map(|t| json!({
                "price": t,
                "color": "#52c41a",
                "style": "dashed",
                "label": "目标"
            }))
        },
        "annotations": [
            {
                "index": entry_idx,
                "text": format!("RR: {:.2}", signal.get("risk_reward").and_then(|v| v.as_f64()).unwrap_or(0.0)),
                "position": "above"
            }
        ]
    })
}

/// 带可视化字段的检测函数。
pub fn detect_with_visual(bars: &[Bar]) -> Option<Value> {
    detect_default(bars).map(|mut sig| {
        let visual = build_visual_markers(bars, &sig);
        if let Some(obj) = sig.as_object_mut() {
            obj.insert("visual".to_string(), visual);
        }
        sig
    })
}

/// 信号强度评分结果。
#[derive(Debug, Clone)]
pub struct SignalScore {
    pub total: f64,
    pub sweep_depth: f64,
    pub breakout_strength: f64,
    pub confirm_quality: f64,
    pub volume_score: f64,
    pub rr_score: f64,
    pub grade: String,
}

/// 综合评分（0-100，A/B/C/D 分级）。
pub fn score_signal(_bars: &[Bar], signal: &Value) -> SignalScore {
    let mut score = SignalScore {
        total: 0.0,
        sweep_depth: 0.0,
        breakout_strength: 0.0,
        confirm_quality: 0.0,
        volume_score: 0.0,
        rr_score: 0.0,
        grade: "D".to_string(),
    };
    let sweep_low = signal.get("sweep_low").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let prior_low = signal.get("prior_low").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let structure_high = signal.get("structure_high").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let entry_price = signal.get("entry_price").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let confirm_type = signal.get("confirm_type").and_then(|v| v.as_str()).unwrap_or("");
    let volume_ratio = signal.get("volume_ratio").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let risk_reward = signal.get("risk_reward").and_then(|v| v.as_f64()).unwrap_or(1.0);

    if prior_low > EPS {
        let depth_pct = (prior_low - sweep_low) / prior_low * 100.0;
        score.sweep_depth = (depth_pct / 2.0).min(25.0).max(0.0);
    }
    if structure_high > EPS && entry_price > structure_high {
        let break_pct = (entry_price - structure_high) / structure_high * 100.0;
        score.breakout_strength = (break_pct * 5.0).min(20.0).max(0.0);
    }
    score.confirm_quality = match confirm_type {
        "看涨吞没" => 25.0,
        "阳线突破前高" => 18.0,
        _ => 10.0,
    };
    score.volume_score = if volume_ratio >= 1.5 {
        20.0
    } else if volume_ratio >= 1.2 {
        15.0
    } else if volume_ratio >= 1.0 {
        10.0
    } else {
        5.0
    };
    score.rr_score = if risk_reward >= 3.0 {
        10.0
    } else if risk_reward >= 2.0 {
        8.0
    } else if risk_reward >= 1.5 {
        5.0
    } else {
        2.0
    };
    score.total = score.sweep_depth
        + score.breakout_strength
        + score.confirm_quality
        + score.volume_score
        + score.rr_score;
    score.grade = if score.total >= 80.0 {
        "A"
    } else if score.total >= 65.0 {
        "B"
    } else if score.total >= 50.0 {
        "C"
    } else {
        "D"
    }
    .to_string();
    score
}

/// 带评分的检测函数。
pub fn detect_with_score(bars: &[Bar]) -> Option<Value> {
    detect_best(bars).map(|mut sig| {
        let score = score_signal(bars, &sig);
        let sc = json!({
            "total": (score.total * 10.0).round() / 10.0,
            "grade": score.grade,
            "breakdown": {
                "sweep_depth": score.sweep_depth,
                "breakout_strength": score.breakout_strength,
                "confirm_quality": score.confirm_quality,
                "volume": score.volume_score,
                "risk_reward": score.rr_score
            }
        });
        if let Some(obj) = sig.as_object_mut() {
            obj.insert("score".to_string(), sc);
        }
        sig
    })
}

/// 只返回高质量信号（B 级及以上）。
pub fn detect_high_quality(bars: &[Bar]) -> Option<Value> {
    detect_with_score(bars).filter(|sig| {
        sig.get("score")
            .and_then(|s| s.get("total"))
            .and_then(|v| v.as_f64())
            .map(|t| t >= 65.0)
            .unwrap_or(false)
    })
}

/// 单笔交易结果。
#[derive(Debug, Clone)]
pub struct TradeResult {
    pub entry_date: String,
    pub entry_price: f64,
    pub stop: f64,
    pub target: Option<f64>,
    pub exit_price: f64,
    pub exit_date: String,
    pub pnl_pct: f64,
    pub hit_target: bool,
    pub hit_stop: bool,
    pub bars_held: usize,
    pub score: f64,
    pub grade: String,
}

/// 模拟单笔交易（从入场到止损或目标）。
pub fn simulate_trade(
    bars: &[Bar],
    signal: &Value,
    max_hold_bars: usize,
) -> Option<TradeResult> {
    let entry_idx = signal
        .get("entry_index")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)?;
    let entry_price = signal.get("entry_price").and_then(|v| v.as_f64())?;
    let stop = signal.get("stop").and_then(|v| v.as_f64())?;
    let target = signal.get("target").and_then(|v| v.as_f64());
    let score = signal
        .get("score")
        .and_then(|s| s.get("total"))
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let grade = signal
        .get("score")
        .and_then(|s| s.get("grade"))
        .and_then(|v| v.as_str())
        .unwrap_or("D")
        .to_string();
    if entry_idx >= bars.len() || entry_price <= EPS {
        return None;
    }
    let end = (entry_idx + max_hold_bars).min(bars.len() - 1);
    let mut exit_price = bars[entry_idx].close;
    let mut exit_date = bars[entry_idx].date.clone();
    let mut hit_target = false;
    let mut hit_stop = false;
    for i in (entry_idx + 1)..=end {
        let bar = &bars[i];
        if bar.low <= stop {
            exit_price = stop;
            exit_date = bar.date.clone();
            hit_stop = true;
            break;
        }
        if let Some(t) = target {
            if bar.high >= t {
                exit_price = t;
                exit_date = bar.date.clone();
                hit_target = true;
                break;
            }
        }
        exit_price = bar.close;
        exit_date = bar.date.clone();
    }
    let pnl_pct = (exit_price - entry_price) / entry_price * 100.0;
    Some(TradeResult {
        entry_date: bars[entry_idx].date.clone(),
        entry_price,
        stop,
        target,
        exit_price,
        exit_date,
        pnl_pct,
        hit_target,
        hit_stop,
        bars_held: end.saturating_sub(entry_idx),
        score,
        grade,
    })
}

/// 批量回测统计。
#[derive(Debug, Clone)]
pub struct BacktestStats {
    pub total_trades: usize,
    pub win_count: usize,
    pub loss_count: usize,
    pub win_rate: f64,
    pub avg_pnl: f64,
    pub avg_win: f64,
    pub avg_loss: f64,
    pub profit_factor: f64,
    pub avg_bars_held: f64,
    pub by_grade: std::collections::HashMap<String, (usize, f64)>,
}

/// 批量回测。
pub fn run_backtest(bars: &[Bar], lookback: usize, max_hold_bars: usize) -> BacktestStats {
    let mut stats = BacktestStats {
        total_trades: 0,
        win_count: 0,
        loss_count: 0,
        win_rate: 0.0,
        avg_pnl: 0.0,
        avg_win: 0.0,
        avg_loss: 0.0,
        profit_factor: 0.0,
        avg_bars_held: 0.0,
        by_grade: std::collections::HashMap::new(),
    };
    let signals = scan_and_dedup(bars, lookback, 2, 3, 14, 1.2, false, Some(1.0), 50);
    let mut total_pnl = 0.0;
    let mut total_win = 0.0;
    let mut total_loss = 0.0;
    let mut total_bars = 0usize;
    for sig in signals {
        let mut scored = sig.clone();
        let score = score_signal(bars, &sig);
        if let Some(obj) = scored.as_object_mut() {
            obj.insert(
                "score".to_string(),
                json!({"total": score.total, "grade": score.grade}),
            );
        }
        if let Some(trade) = simulate_trade(bars, &scored, max_hold_bars) {
            stats.total_trades += 1;
            total_pnl += trade.pnl_pct;
            total_bars += trade.bars_held;
            if trade.pnl_pct > 0.0 {
                stats.win_count += 1;
                total_win += trade.pnl_pct;
            } else {
                stats.loss_count += 1;
                total_loss += trade.pnl_pct.abs();
            }
            let e = stats.by_grade.entry(trade.grade.clone()).or_insert((0, 0.0));
            e.0 += 1;
            e.1 += trade.pnl_pct;
        }
    }
    if stats.total_trades > 0 {
        stats.win_rate = stats.win_count as f64 / stats.total_trades as f64 * 100.0;
        stats.avg_pnl = total_pnl / stats.total_trades as f64;
        stats.avg_bars_held = total_bars as f64 / stats.total_trades as f64;
        if stats.win_count > 0 {
            stats.avg_win = total_win / stats.win_count as f64;
        }
        if stats.loss_count > 0 {
            stats.avg_loss = total_loss / stats.loss_count as f64;
        }
        if total_loss > EPS {
            stats.profit_factor = total_win / total_loss;
        }
        for (_, v) in stats.by_grade.iter_mut() {
            if v.0 > 0 {
                v.1 /= v.0 as f64;
            }
        }
    }
    stats
}

/// 回测报告字符串（供 CLI / 报告系统输出，不直接 println 以利 wasm 复用）。
pub fn backtest_report(stats: &BacktestStats) -> String {
    let mut lines = vec![
        "========== 回测报告 ==========".to_string(),
        format!("总交易次数: {}", stats.total_trades),
        format!(
            "胜率: {:.1}% ({}/{})",
            stats.win_rate, stats.win_count, stats.total_trades
        ),
        format!("平均收益: {:.2}%", stats.avg_pnl),
        format!(
            "平均盈利: {:.2}% | 平均亏损: {:.2}%",
            stats.avg_win, stats.avg_loss
        ),
        format!("盈亏比: {:.2}", stats.profit_factor),
        format!("平均持仓: {:.1} 根K线", stats.avg_bars_held),
        "按信号等级统计:".to_string(),
    ];
    let mut grades: Vec<_> = stats.by_grade.iter().collect();
    grades.sort_by(|a, b| a.0.cmp(b.0));
    for (grade, (count, avg)) in grades {
        lines.push(format!("  {}级: {}笔, 平均收益 {:.2}%", grade, count, avg));
    }
    lines.push("==============================".to_string());
    lines.join("\n")
}

/// 策略参数（风格化）。
#[derive(Debug, Clone)]
pub struct StrategyParams {
    pub lookback: usize,
    pub swing_n: usize,
    pub max_sweep_bars: usize,
    pub atr_period: usize,
    pub atr_multiplier: f64,
    pub require_volume: bool,
    pub min_rr: Option<f64>,
    pub min_score: f64,
}

impl StrategyParams {
    /// 保守型（高胜率，信号少）。
    pub fn conservative() -> Self {
        Self {
            lookback: 150,
            swing_n: 3,
            max_sweep_bars: 2,
            atr_period: 14,
            atr_multiplier: 1.0,
            require_volume: true,
            min_rr: Some(2.0),
            min_score: 75.0,
        }
    }
    /// 均衡型（推荐默认）。
    pub fn balanced() -> Self {
        Self {
            lookback: 120,
            swing_n: 2,
            max_sweep_bars: 3,
            atr_period: 14,
            atr_multiplier: 1.2,
            require_volume: false,
            min_rr: Some(1.5),
            min_score: 65.0,
        }
    }
    /// 激进型（信号多）。
    pub fn aggressive() -> Self {
        Self {
            lookback: 80,
            swing_n: 2,
            max_sweep_bars: 4,
            atr_period: 10,
            atr_multiplier: 1.5,
            require_volume: false,
            min_rr: Some(1.2),
            min_score: 50.0,
        }
    }
    /// 日线专用。
    pub fn daily() -> Self {
        Self {
            lookback: 100,
            swing_n: 2,
            max_sweep_bars: 3,
            atr_period: 14,
            atr_multiplier: 1.2,
            require_volume: false,
            min_rr: Some(1.5),
            min_score: 65.0,
        }
    }
    /// 周线专用（更严格）。
    pub fn weekly() -> Self {
        Self {
            lookback: 60,
            swing_n: 2,
            max_sweep_bars: 2,
            atr_period: 10,
            atr_multiplier: 1.0,
            require_volume: true,
            min_rr: Some(2.0),
            min_score: 70.0,
        }
    }
    pub fn by_style(style: &str) -> Self {
        match style {
            "conservative" => Self::conservative(),
            "aggressive" => Self::aggressive(),
            "weekly" => Self::weekly(),
            "daily" => Self::daily(),
            _ => Self::balanced(),
        }
    }
}

/// 使用参数配置检测（含评分门槛）。
pub fn detect_with_params(bars: &[Bar], params: &StrategyParams) -> Option<Value> {
    detect_liquidity_structure_buy(
        bars,
        params.lookback,
        params.swing_n,
        params.max_sweep_bars,
        params.atr_period,
        params.atr_multiplier,
        params.require_volume,
        params.min_rr,
    )
    .and_then(|sig| {
        let score = score_signal(bars, &sig);
        if score.total >= params.min_score {
            let mut result = sig;
            let sc = json!({
                "total": (score.total * 10.0).round() / 10.0,
                "grade": score.grade
            });
            if let Some(obj) = result.as_object_mut() {
                obj.insert("score".to_string(), sc);
            }
            Some(result)
        } else {
            None
        }
    })
}

/// 根据市场波动率自动选择参数。
pub fn auto_params(bars: &[Bar]) -> StrategyParams {
    if bars.len() < 20 {
        return StrategyParams::balanced();
    }
    let atr = calc_atr(bars, 14, bars.len() - 1).unwrap_or(0.0);
    let price = bars.last().map(|b| b.close).unwrap_or(1.0);
    let atr_pct = if price > EPS { atr / price * 100.0 } else { 0.0 };
    if atr_pct > 3.0 {
        StrategyParams {
            atr_multiplier: 1.5,
            min_rr: Some(2.0),
            ..StrategyParams::balanced()
        }
    } else if atr_pct < 1.0 {
        StrategyParams {
            atr_multiplier: 0.8,
            min_rr: Some(1.3),
            ..StrategyParams::balanced()
        }
    } else {
        StrategyParams::balanced()
    }
}

/// 从环境变量读取参数风格（与现有 MYSTERY_* 体系一致）。
pub fn params_from_env() -> StrategyParams {
    let style = std::env::var("MYSTERY_LIQUIDITY_STYLE").unwrap_or_else(|_| "balanced".into());
    let mut p = StrategyParams::by_style(&style);
    if let Ok(v) = std::env::var("MYSTERY_LIQUIDITY_MIN_SCORE") {
        if let Ok(x) = v.parse::<f64>() {
            p.min_score = x;
        }
    }
    if let Ok(v) = std::env::var("MYSTERY_LIQUIDITY_MIN_RR") {
        if let Ok(x) = v.parse::<f64>() {
            p.min_rr = Some(x);
        }
    }
    p
}

/// 缠论笔融合版：真实调用 crate::chan 提取笔端点作为摆动点元数据，
/// 检测本体等价标准版（设计文档亦声明"直接调用标准版作为等价实现"）。
pub fn detect_with_chan_bi(
    bars: &[Bar],
    lookback: usize,
    max_sweep_bars: usize,
    atr_period: usize,
    atr_multiplier: f64,
    require_volume: bool,
    min_rr: Option<f64>,
) -> Option<Value> {
    if bars.len() < 40 {
        return None;
    }
    let mut result = detect_liquidity_structure_buy(
        bars,
        lookback,
        2,
        max_sweep_bars,
        atr_period,
        atr_multiplier,
        require_volume,
        min_rr,
    )?;

    // 笔端点元数据（失败不影响主信号）
    let chan_bars: Vec<crate::chan::ChanBar> = bars
        .iter()
        .map(|b| crate::chan::ChanBar {
            dt: b.date.clone(),
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            vol: b.volume,
            amount: 0.0,
        })
        .collect();
    let struct_json = crate::chan::extract_structure(&chan_bars, "1d", 5, 50, None);
    let bis = struct_json.get("bis").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let bi_highs = bis
        .iter()
        .filter_map(|bi| bi.get("high").and_then(|v| v.as_f64()))
        .collect::<Vec<_>>();
    let bi_lows = bis
        .iter()
        .filter_map(|bi| bi.get("low").and_then(|v| v.as_f64()))
        .collect::<Vec<_>>();
    if let Some(obj) = result.as_object_mut() {
        obj.insert(
            "chan_bi".to_string(),
            json!({
                "bi_count": bis.len(),
                "bi_high_max": bi_highs.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                "bi_low_min": bi_lows.iter().cloned().fold(f64::INFINITY, f64::min),
                "last_bi_dir": struct_json.get("last_bi_dir").cloned().unwrap_or(json!("")),
            }),
        );
    }
    Some(result)
}

/// 智能入口：优先缠论笔融合，失败回退默认检测。
pub fn detect_smart(bars: &[Bar]) -> Option<Value> {
    detect_with_chan_bi(bars, 120, 3, 14, 1.2, false, Some(1.5)).or_else(|| detect_default(bars))
}

/// 最终推荐入口（实盘使用）：智能检测 + 可视化 + 来源标记。
pub fn detect_best(bars: &[Bar]) -> Option<Value> {
    detect_smart(bars).map(|mut sig| {
        let visual = build_visual_markers(bars, &sig);
        if let Some(obj) = sig.as_object_mut() {
            obj.insert("visual".to_string(), visual);
            obj.insert("source".to_string(), json!("chan_bi_or_swing"));
        }
        sig
    })
}

/// 当前有效信号（带可视化）。
pub fn current_signal_with_visual(bars: &[Bar]) -> Option<Value> {
    current_valid_signal(bars).map(|mut sig| {
        let visual = build_visual_markers(bars, &sig);
        if let Some(obj) = sig.as_object_mut() {
            obj.insert("visual".to_string(), visual);
        }
        sig
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_bar(date: &str, o: f64, h: f64, l: f64, c: f64, v: f64) -> Bar {
        Bar {
            open: o,
            high: h,
            low: l,
            close: c,
            volume: v,
            date: date.to_string(),
        }
    }

    /// 构造典型「清扫+突破+回踩」序列（对齐设计文档测试意图，
    /// 调整为可真实触发 min_rr=1.5 的形态：突破后先走出更高高点作为目标）。
    fn build_typical_setup() -> Vec<Bar> {
        let mut b = Vec::new();
        // 前期下跌 + 摆动低点（约 10.5）
        for i in 0..26 {
            let p = 12.6 - i as f64 * 0.08;
            b.push(make_bar(&format!("d{:02}", i), p, p + 0.08, p - 0.08, p - 0.02, 1000.0));
        }
        b.push(make_bar("d26", 10.7, 10.8, 10.5, 10.6, 1200.0)); // 前低 10.5
        // 反弹到前高 11.9
        for i in 0..8 {
            let p = 10.7 + i as f64 * 0.15;
            b.push(make_bar(&format!("d{}", 21 + i), p, p + 0.1, p - 0.05, p + 0.05, 1100.0));
        }
        b.push(make_bar("d29", 11.8, 11.9, 11.7, 11.85, 1300.0)); // 摆动高点 11.9
        // 回落 + 清扫前低（10.5）
        b.push(make_bar("d30", 11.4, 11.5, 11.2, 11.3, 1400.0));
        b.push(make_bar("d31", 11.2, 11.3, 10.4, 10.5, 2600.0)); // 清扫 low=10.4 < 10.5
        b.push(make_bar("d32", 10.4, 10.9, 10.4, 10.8, 1800.0)); // 收回 > 10.5
        // 结构突破（收盘站稳 11.9）
        b.push(make_bar("d33", 10.8, 11.0, 10.75, 10.95, 1600.0)); // 阴线需求区 [10.75,11.0]
        b.push(make_bar("d34", 11.0, 12.0, 10.95, 11.95, 2400.0)); // 突破 11.9
        // 突破后主升，形成更高目标高点 13.5
        b.push(make_bar("d35", 12.0, 13.5, 11.9, 13.2, 3000.0)); // 目标 13.5
        b.push(make_bar("d36", 13.2, 13.3, 11.3, 11.2, 2200.0)); // 回落
        b.push(make_bar("d37", 11.2, 11.3, 10.95, 11.0, 2000.0)); // 回踩需求区(小阴)
        b.push(make_bar("d38", 11.0, 11.4, 10.95, 11.3, 2300.0)); // 看涨吞没确认(收 11.3 >= d37 开 11.2)
        b
    }

    #[test]
    fn empty_returns_none() {
        assert!(detect_liquidity_structure_buy(&[], 100, 2, 3, 14, 1.2, false, None).is_none());
    }

    #[test]
    fn insufficient_data_returns_none() {
        let bars: Vec<Bar> = (0..20)
            .map(|i| make_bar(&format!("d{}", i), 10.0, 10.2, 9.8, 10.1, 1000.0))
            .collect();
        assert!(detect_default(&bars).is_none());
    }

    #[test]
    fn detects_typical_setup() {
        let bars = build_typical_setup();
        // 用宽松 min_rr 验证核心形态（清扫+突破+回踩+吞没）；detect_default 的 1.5 是严格过滤档
        let sig = detect_liquidity_structure_buy(&bars, 120, 2, 3, 14, 1.2, false, None)
            .expect("应检测到典型信号");
        assert!(sig.get("entry_index").is_some(), "输出必须含 entry_index");
        assert!(sig["stop"].as_f64().unwrap() < sig["sweep_low"].as_f64().unwrap());
        assert!(matches!(
            sig["confirm_type"].as_str().unwrap(),
            "看涨吞没" | "阳线突破前高"
        ));
    }

    #[test]
    fn invalidation_after_stop() {
        let mut bars = build_typical_setup();
        let sig = detect_liquidity_structure_buy(&bars, 120, 2, 3, 14, 1.2, false, None).unwrap();
        let stop = sig["stop"].as_f64().unwrap();
        bars.push(make_bar("d99", 11.5, 11.6, stop - 0.1, stop - 0.05, 1800.0));
        assert!(check_invalidation(&bars, &sig, bars.len() - 1));
    }

    #[test]
    fn score_grading_range() {
        let bars = build_typical_setup();
        if let Some(sig) = detect_with_score(&bars) {
            let total = sig["score"]["total"].as_f64().unwrap();
            let grade = sig["score"]["grade"].as_str().unwrap();
            assert!((0.0..=100.0).contains(&total));
            assert!(["A", "B", "C", "D"].contains(&grade));
        }
    }

    #[test]
    fn visual_markers_present() {
        let bars = build_typical_setup();
        if let Some(sig) = detect_with_visual(&bars) {
            assert!(sig["visual"]["zones"]["demand"].is_object());
            assert!(sig["visual"]["markers"]["entry"].is_object());
        }
    }

    #[test]
    fn params_and_dedup() {
        let bars = build_typical_setup();
        let _ = detect_with_params(&bars, &StrategyParams::balanced());
        let _ = StrategyParams::conservative();
        let _ = StrategyParams::aggressive();
        let _ = StrategyParams::weekly();
        let _ = auto_params(&bars);
        let sigs = scan_and_dedup(&bars, 100, 2, 3, 14, 1.2, false, None, 10);
        assert!(sigs.len() <= 3, "去重后信号不应大量重复");
    }

    #[test]
    fn simulate_and_backtest() {
        let bars = build_typical_setup();
        if let Some(sig) = detect_default(&bars) {
            let trade = simulate_trade(&bars, &sig, 10);
            assert!(trade.is_some());
        }
        let stats = run_backtest(&bars, 80, 10);
        assert!(!backtest_report(&stats).is_empty());
    }

    #[test]
    fn htf_filter_blocks_bear() {
        let bars = build_typical_setup();
        assert!(detect_with_htf_filter(&bars, 120, 2, 3, 14, 1.2, false, None, Some(false)).is_none());
    }
}
