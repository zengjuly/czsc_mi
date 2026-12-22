//! mystery-core：czsc_mi 纯计算核心。
//! 无网络、无 DB、无 I/O —— 可在 native 与 wasm 双端复用。
//! M2a：迁入 indicators 指标层（45 列，逐字节对齐 pandas 金标）。

pub mod accumulation;
pub mod analyze_payload;
pub mod candlestick;
pub mod canonical_code; // W572: 归一化证券编码（股票/板块/指数），各 adapter 转换唯一真相源
pub mod chan;
pub mod display;
pub mod indicators;
pub mod liquidity_structure; // W546: 流动性清扫+结构突破+回踩确认（grok 设计）
pub mod main_wave;
pub mod native_analyze;
pub mod native_signals;
pub mod patterns_adv;
pub mod patterns_classic;
pub mod platform_breakthrough;
pub mod scan_signals;
pub mod scoring;
pub mod sector_strength;
pub mod watch_eval;
pub mod wave3;
pub mod yaogu;
pub mod yearline_wave;

/// 简单移动平均。输出与输入等长，前 `period-1` 项为 None。
pub fn sma(values: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut out = Vec::with_capacity(values.len());
    if period == 0 {
        return vec![None; values.len()];
    }
    let mut sum = 0.0f64;
    for (i, &v) in values.iter().enumerate() {
        sum += v;
        if i >= period {
            sum -= values[i - period];
        }
        out.push(if i + 1 >= period { Some(sum / period as f64) } else { None });
    }
    out
}

/// 指数移动平均，首值以第一个样本初始化。
pub fn ema(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(values.len());
    if values.is_empty() {
        return out;
    }
    if period == 0 {
        return values.to_vec();
    }
    let k = 2.0 / (period as f64 + 1.0);
    let mut prev = values[0];
    out.push(prev);
    for &v in &values[1..] {
        prev = v * k + prev * (1.0 - k);
        out.push(prev);
    }
    out
}

/// MACD(fast, slow, signal)，返回 (dif, dea, hist)，hist = (dif-dea)*2。
pub fn macd(
    values: &[f64],
    fast: usize,
    slow: usize,
    signal: usize,
) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let ef = ema(values, fast);
    let es = ema(values, slow);
    let dif: Vec<f64> = ef.iter().zip(es.iter()).map(|(a, b)| a - b).collect();
    let dea = ema(&dif, signal);
    let hist: Vec<f64> = dif
        .iter()
        .zip(dea.iter())
        .map(|(d, s)| (d - s) * 2.0)
        .collect();
    (dif, dea, hist)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sma_basic() {
        let v = [1.0, 2.0, 3.0, 4.0, 5.0];
        let r = sma(&v, 3);
        assert_eq!(r[0], None);
        assert_eq!(r[1], None);
        assert_eq!(r[2], Some(2.0));
        assert_eq!(r[3], Some(3.0));
        assert_eq!(r[4], Some(4.0));
    }

    #[test]
    fn ema_basic() {
        let v = [1.0, 2.0, 3.0];
        let r = ema(&v, 3);
        assert_eq!(r[0], 1.0);
        assert!((r[1] - 1.5).abs() < 1e-9);
    }

    #[test]
    fn macd_lengths() {
        let v: Vec<f64> = (0..60).map(|i| i as f64).collect();
        let (dif, dea, hist) = macd(&v, 12, 26, 9);
        assert_eq!(dif.len(), v.len());
        assert_eq!(dea.len(), v.len());
        assert_eq!(hist.len(), v.len());
    }
}
