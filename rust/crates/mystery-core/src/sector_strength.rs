//! mystery-core::sector_strength —— 行业板块强度分 + 近 N 日涨跌（P1-b）。
//! 对齐原版 `core/resonance.py::calculate_industry_score_from_sector` +
//! `views/sector.py::_sector_change_pct`。纯数学、零 IO。
//!
//! 强度分 = bias(MA20) + 近10日涨幅 + 量能比（近5日均额/近20日均额），0~25。
//! 输入：板块指数 K 线（升序）的 close/amount 序列（已按同一行对齐）。

/// 行业强度分（0~25，>12.5 向上）。closes/amounts 已按同一行对齐、升序。
pub fn industry_score(closes: &[f64], amounts: &[f64]) -> f64 {
    if closes.len() < 20 {
        return 12.5;
    }
    let n = closes.len().min(60);
    let c = &closes[closes.len() - n..];
    let a = if amounts.len() >= n { &amounts[amounts.len() - n..] } else { &[] };
    let cur = c[c.len() - 1];
    let ma20: f64 = c[c.len() - 20..].iter().sum::<f64>() / 20.0;
    let bias = if ma20 > 0.0 { (cur - ma20) / ma20 } else { 0.0 };
    let bias_score = (bias * 100.0 + 5.0).clamp(0.0, 10.0);
    let prev10 = c[c.len() - 10];
    let ret10 = if prev10 > 0.0 { (cur - prev10) / prev10 } else { 0.0 };
    let ret_score = (ret10 * 100.0 + 3.75).clamp(0.0, 7.5);
    let vol_score = if a.len() >= 20 {
        let recent: f64 = a[a.len() - 5..].iter().sum::<f64>() / 5.0;
        let hist: f64 = a[a.len() - 20..].iter().sum::<f64>() / 20.0;
        let ratio = recent / (hist + 1e-6);
        (ratio * 3.75).clamp(0.0, 7.5)
    } else {
        0.0
    };
    round2(bias_score + ret_score + vol_score)
}

/// 近 N 日涨跌 %（末值相对倒数第 N+1 根）。
pub fn change_pct(closes: &[f64], days: usize) -> Option<f64> {
    if closes.len() < 2 { return None; }
    let start = closes.len().saturating_sub(days + 1);
    let c0 = *closes.get(start)?;
    let c1 = closes[closes.len() - 1];
    if c0 == 0.0 { return None; }
    Some(round2((c1 / c0 - 1.0) * 100.0))
}

fn round2(v: f64) -> f64 { (v * 100.0).round() / 100.0 }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn industry_score_gold_caidian() {
        // 金标：彩电 884117.TI strength=23.66（用真实 K 线在集成测试里对拍）
        // 这里用构造序列验证量纲与边界：全平 → bias=5,ret=3.75,vol=3.75 → 12.5
        let closes = vec![100.0; 30];
        let amounts = vec![1000.0; 30];
        assert_eq!(industry_score(&closes, &amounts), 12.5);
    }

    #[test]
    fn change_pct_basic() {
        let c = vec![100.0, 105.0, 110.0];
        assert_eq!(change_pct(&c, 2), Some(10.0));
        assert_eq!(change_pct(&c, 1), Some(4.76));
        assert_eq!(change_pct(&[100.0], 5), None);
    }

    #[test]
    fn too_short_default() {
        assert_eq!(industry_score(&[1.0, 2.0], &[1.0, 2.0]), 12.5);
    }
}
