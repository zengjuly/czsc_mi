//! mystery-core::native_analyze —— scan_market 原生化评分编排入口（W242 阶段2）。
//!
//! 把散落在测试里的「裸日K + 指数 → 评分结果」编排固化为生产可复用纯函数，
//! 是 `analyze_one_stock` Rust 等价物的评分层骨架。口径与 W241 金标测试完全同源：
//!   - `indicators::enrich` 算 MA5/10/20/60/250 + 均线排列；
//!   - 日K按自然周重采样为周线收盘（周线锚定用）；
//!   - `scoring::evaluate_with_options` 按生产覆盖层口径（volume_break / 1.2 /
//!     阈值80 / 高位off）产出 ScoreResult。
//!
//! 边界：本模块只做纯计算编排（与 mystery-core 其余模块一致，零 I/O）；
//! 数据读取（SQLite-over-HTTP / K线 / 财务 / 行业）由 server 层负责并喂入。

use crate::indicators::{enrich, Inputs};
use crate::scoring::{evaluate_with_options, ScoreInputs, ScoreOptions, ScoreResult};

/// 单根日K（评分编排所需的最小字段集）。
#[derive(Debug, Clone, Default)]
pub struct DailyBar {
    pub date: String,       // "YYYY-MM-DD"
    pub close: f64,
    pub high: f64,
    pub low: f64,
    pub volume: f64,
    pub amount: f64,
    pub turnover: f64,
}

/// 指数序列（大盘腿用：收盘 + 成交量）。
#[derive(Debug, Clone, Default)]
pub struct IndexSeries {
    pub close: Vec<f64>,
    pub volume: Vec<f64>,
}

/// 评分编排输入。
#[derive(Debug, Clone, Default)]
pub struct AnalyzeInput {
    pub bars: Vec<DailyBar>,
    pub index: IndexSeries,
    pub industry_score: f64,
    pub industry_up: Option<bool>,
}

/// 生产默认评分口径（W241/W100 覆盖层）：volume_break / 放量倍增 1.2 /
/// 真三振阈值 80 / 高位风控 off。指数成交量由调用方经 AnalyzeInput 提供。
pub fn production_score_options(index_volume: Vec<f64>) -> ScoreOptions {
    ScoreOptions {
        market_mode: "volume_break".into(),
        volume_boost_ratio: 1.2,
        true_threshold: 80.0,
        high_position_gate: "off".into(),
        index_volume,
    }
}

/// 日K按自然周（相邻日期间隔 ≥ 7 天）重采样为周线收盘序列。
/// 与 W241 金标测试 `resample_weekly_last` 逐字同源，保证周线锚定口径一致。
pub fn resample_weekly_last(bars: &[DailyBar]) -> Vec<f64> {
    if bars.is_empty() { return Vec::new(); }
    let day_index = |s: &str| -> i64 {
        let p: Vec<i64> = s.get(..10).unwrap_or("1970-01-01")
            .split('-').filter_map(|x| x.parse().ok()).collect();
        if p.len() == 3 { p[0] * 372 + p[1] * 31 + p[2] } else { 0 }
    };
    let mut out = Vec::new();
    let mut cur = bars[0].close;
    for i in 1..bars.len() {
        let ja = day_index(&bars[i - 1].date);
        let jb = day_index(&bars[i].date);
        if jb - ja >= 7 { out.push(cur); }
        cur = bars[i].close;
    }
    out.push(cur);
    out
}

/// 从裸日K编排评分链，产出与 Python 现跑口径对齐的 `ScoreResult`。
///
/// 典型用法：server 读取个股日K + 上证指数日K（含成交量）+ 行业评分，
/// 组装 `AnalyzeInput` 后调用本函数，即可得到 score / 共振 / 年线 / 主升浪
/// 等全部评分层结论（40+ 字段 payload 的评分部分）。
pub fn analyze_bars(input: &AnalyzeInput) -> ScoreResult {
    let bars = &input.bars;
    if bars.len() < 6 {
        return ScoreResult::default();
    }
    let close: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let high: Vec<f64> = bars.iter().map(|b| b.high).collect();
    let low: Vec<f64> = bars.iter().map(|b| b.low).collect();
    let volume: Vec<f64> = bars.iter().map(|b| b.volume).collect();
    let amount: Vec<f64> = bars.iter().map(|b| b.amount).collect();
    let turnover: Vec<f64> = bars.iter().map(|b| b.turnover).collect();

    let out = enrich(&Inputs {
        close: close.clone(), high, low,
        volume: volume.clone(), turnover: turnover.clone(),
    });
    let col = |k: &str| out.column(k).map(|v| v.to_vec()).unwrap_or_default();
    let weekly_close = resample_weekly_last(bars);

    let inputs = ScoreInputs {
        close, volume, amount, turnover,
        ma5: col("MA5"), ma10: col("MA10"), ma20: col("MA20"),
        ma60: col("MA60"), ma250: col("MA250"), arrangement: col("均线排列"),
        index_close: input.index.close.clone(),
        weekly_close,
        industry_score: input.industry_score,
        industry_up: input.industry_up,
    };
    let opts = production_score_options(input.index.volume.clone());
    evaluate_with_options(&inputs, &opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_weekly_basic() {
        let bars = vec![
            DailyBar { date: "2026-01-05".into(), close: 10.0, ..Default::default() },
            DailyBar { date: "2026-01-06".into(), close: 11.0, ..Default::default() }, // 与上根间隔1
            DailyBar { date: "2026-01-13".into(), close: 12.0, ..Default::default() }, // 与上根间隔7→切分
        ];
        let w = resample_weekly_last(&bars);
        // 01-05→01-06 间隔1 不切分；01-06→01-13 间隔7 切分（push 前一周末值11）；
        // 循环结束补最后一根12。
        assert_eq!(w, vec![11.0, 12.0]);
    }

    #[test]
    fn analyze_bars_empty_safe() {
        let r = analyze_bars(&AnalyzeInput::default());
        assert_eq!(r.final_score, 0.0);
    }
}
