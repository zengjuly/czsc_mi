//! mystery-core::indicators —— 逐字节复刻 Python `mystery.core.indicators.enrich_indicators`。
//!
//! 口径来源：tests/fixtures/indicators_*.json（由 pandas 3.0 金标离线生成）。
//! 关键语义：
//!   - rolling(window).mean()：窗口内全有效才输出，前 window-1 为 None；
//!   - ewm(span, adjust=False)：y0=x0, yt=a*xt+(1-a)*y_{t-1}, a=2/(span+1)；
//!   - MACD_Histogram = MACD - Signal（不乘 2，与通达信口径不同）；
//!   - RSI 用 SMA 均值版（非 Wilder）：gain/loss rolling(14).mean()；
//!   - 成交量突破 down 条件第二项用 i-1 的 MA20（不对称，逐字复刻）。
//! 所有浮点输出中非有限值统一清为 None（对应 JSON 的 null）。

/// K 线输入（与金标 inputs 区块一致）。
#[derive(Debug, Clone)]
pub struct Inputs {
    pub close: Vec<f64>,
    pub high: Vec<f64>,
    pub low: Vec<f64>,
    pub volume: Vec<f64>,
    pub turnover: Vec<f64>,
}

/// enrich_indicators 的 45 个数值列输出，全部 Vec<Option<f64>>（None=NaN/null）。
#[derive(Debug, Clone, Default)]
pub struct IndicatorOutput {
    pub ma5: Vec<Option<f64>>,
    pub ma10: Vec<Option<f64>>,
    pub ma20: Vec<Option<f64>>,
    pub ma60: Vec<Option<f64>>,
    pub ma250: Vec<Option<f64>>,
    pub ma377: Vec<Option<f64>>,
    pub ma610: Vec<Option<f64>>,
    pub ma5_slope: Vec<Option<f64>>,
    pub ma_arrangement: Vec<Option<f64>>,
    pub bull_strength: Vec<Option<f64>>,
    pub ma_signal: Vec<Option<f64>>,
    pub break_signal: Vec<Option<f64>>,
    pub macd: Vec<Option<f64>>,
    pub macd_signal: Vec<Option<f64>>,
    pub macd_hist: Vec<Option<f64>>,
    pub macd_area: Vec<Option<f64>>,
    pub macd_sig: Vec<Option<f64>>,
    pub macd_zero_sig: Vec<Option<f64>>,
    pub macd_hist_sig: Vec<Option<f64>>,
    pub rsi: Vec<Option<f64>>,
    pub rsi_sig: Vec<Option<f64>>,
    pub rsi_trend_sig: Vec<Option<f64>>,
    pub trend_strength: Vec<Option<f64>>,
    pub trend_strength_norm: Vec<Option<f64>>,
    pub volume_ratio: Vec<Option<f64>>,
    pub turnover_ma5: Vec<Option<f64>>,
    pub turnover_ma10: Vec<Option<f64>>,
    pub turnover_ma20: Vec<Option<f64>>,
    pub turnover_chg: Vec<Option<f64>>,
    pub turnover_rel: Vec<Option<f64>>,
    pub chg_1d: Vec<Option<f64>>,
    pub chg_5d: Vec<Option<f64>>,
    pub chg_10d: Vec<Option<f64>>,
    pub chg_20d: Vec<Option<f64>>,
    pub accel_5d: Vec<Option<f64>>,
    pub accel_10d: Vec<Option<f64>>,
    pub price_momentum: Vec<Option<f64>>,
    pub rel_strength: Vec<Option<f64>>,
    pub volatility: Vec<Option<f64>>,
    pub vol_price_fit: Vec<Option<f64>>,
    pub obv: Vec<Option<f64>>,
    pub obv_ma: Vec<Option<f64>>,
    pub obv_sig: Vec<Option<f64>>,
    pub vol_signal: Vec<Option<f64>>,
    pub vol_break_signal: Vec<Option<f64>>,
}

impl IndicatorOutput {
    /// 供对拍测试用：按金标列名返回列引用。
    pub fn column(&self, gold_name: &str) -> Option<&[Option<f64>]> {
        let v = match gold_name {
            "MA5" => &self.ma5, "MA10" => &self.ma10, "MA20" => &self.ma20,
            "MA60" => &self.ma60, "MA250" => &self.ma250, "MA377" => &self.ma377,
            "MA610" => &self.ma610, "MA5_斜率" => &self.ma5_slope,
            "均线排列" => &self.ma_arrangement, "多头排列强度" => &self.bull_strength,
            "均线信号" => &self.ma_signal, "突破信号" => &self.break_signal,
            "MACD" => &self.macd, "MACD_Signal" => &self.macd_signal,
            "MACD_Histogram" => &self.macd_hist, "MACD_Area" => &self.macd_area,
            "MACD_信号" => &self.macd_sig, "MACD_零轴信号" => &self.macd_zero_sig,
            "MACD_柱状图信号" => &self.macd_hist_sig,
            "RSI" => &self.rsi, "RSI_信号" => &self.rsi_sig, "RSI_趋势信号" => &self.rsi_trend_sig,
            "趋势强度" => &self.trend_strength, "趋势强度_normalized" => &self.trend_strength_norm,
            "量比" => &self.volume_ratio, "换手率MA5" => &self.turnover_ma5,
            "换手率MA10" => &self.turnover_ma10, "换手率MA20" => &self.turnover_ma20,
            "换手率变化率" => &self.turnover_chg, "换手率相对位置" => &self.turnover_rel,
            "价格变化率1日" => &self.chg_1d, "价格变化率5日" => &self.chg_5d,
            "价格变化率10日" => &self.chg_10d, "价格变化率20日" => &self.chg_20d,
            "价格加速度5日" => &self.accel_5d, "价格加速度10日" => &self.accel_10d,
            "价格动能" => &self.price_momentum, "相对强度" => &self.rel_strength,
            "价格波动率" => &self.volatility, "量价配合度" => &self.vol_price_fit,
            "OBV" => &self.obv, "OBV_MA" => &self.obv_ma, "OBV信号" => &self.obv_sig,
            "成交量信号" => &self.vol_signal, "成交量突破信号" => &self.vol_break_signal,
            _ => return None,
        };
        Some(v)
    }
}

// ---------------- 基础工具（pandas 语义） ----------------

fn to_opt(v: &[f64]) -> Vec<Option<f64>> {
    v.iter().map(|&x| Some(x)).collect()
}

fn sanitize(v: &mut [Option<f64>]) {
    for x in v.iter_mut() {
        if let Some(f) = x {
            if !f.is_finite() {
                *x = None;
            }
        }
    }
}

/// Kahan 单步，用 black_box 锁定每一步中间值，防止 release/LTO 下 LLVM 重排减法
///（Kahan 补偿对 `(t - sum) - y` 的结合顺序极端敏感，重排会产生 ~1e-15 末位漂移，
/// 进而让金叉/排列等严格比较翻转）。
#[inline(never)]
fn kahan_step(val: f64, sum: &mut f64, comp: &mut f64) {
    let y = std::hint::black_box(val - *comp);
    let t = std::hint::black_box(*sum + y);
    *comp = std::hint::black_box(t - *sum - y);
    *sum = t;
}

/// pandas rolling(window).mean() 的精确复刻（pandas 3.0 cython `roll_mean`）。
///
/// 逐字节对齐要点：
///   - 双 Kahan 补偿器：compensation_add（加入）/ compensation_remove（移除）分开维护；
///   - neg_ct（负号计数）修正「全正却得负/全负却得正」的浮点artifact；
///   - num_consecutive_same_value + prev_value：窗口内全同值时直接取 prev_value。
/// 普通「累加-减」或单 Kahan 会产生 ~1e-14 漂移，导致金叉/排列等枚举比较翻转。
pub fn rolling_mean_pub(v: &[f64], w: usize) -> Vec<Option<f64>> {
    let opt: Vec<Option<f64>> = v.iter().map(|&x| Some(x)).collect();
    rolling_mean(&opt, w)
}

fn rolling_mean(v: &[Option<f64>], w: usize) -> Vec<Option<f64>> {
    let n = v.len();
    let mut out = vec![None; n];
    if w == 0 {
        return out;
    }
    let minp = w;
    let mut comp_add = 0.0f64;
    let mut comp_rem = 0.0f64;
    let mut sum_x = 0.0f64;
    let mut nobs: i64 = 0;
    let mut neg_ct: i64 = 0;
    let mut prev_value = 0.0f64;
    let mut num_same: i64 = 0;

    for i in 0..n {
        let s = (i + 1).saturating_sub(w); // start
        let e = i + 1; // end (exclusive)
        if i == 0 {
            comp_add = 0.0; comp_rem = 0.0; sum_x = 0.0;
            nobs = 0; neg_ct = 0;
            prev_value = v[s].unwrap_or(f64::NAN);
            num_same = 0;
            for j in s..e {
                if let Some(val) = v[j] {
                    nobs += 1;
                    kahan_step(val, &mut sum_x, &mut comp_add);
                    if val.is_sign_negative() { neg_ct += 1; }
                    if val == prev_value { num_same += 1; } else { num_same = 1; }
                    prev_value = val;
                }
            }
        } else {
            let ps = i.saturating_sub(w); // (i-1+1).saturating_sub(w)
            let pe = i; // 上一窗口 end
            // deletes: range(start[i-1], s)
            for j in ps..s {
                if let Some(val) = v[j] {
                    nobs -= 1;
                    kahan_step(-val, &mut sum_x, &mut comp_rem);
                    if val.is_sign_negative() { neg_ct -= 1; }
                }
            }
            // adds: range(end[i-1], e)
            for j in pe..e {
                if let Some(val) = v[j] {
                    nobs += 1;
                    kahan_step(val, &mut sum_x, &mut comp_add);
                    if val.is_sign_negative() { neg_ct += 1; }
                    if val == prev_value { num_same += 1; } else { num_same = 1; }
                    prev_value = val;
                }
            }
        }
        // calc_mean
        if nobs >= minp as i64 && nobs > 0 {
            let mut res = sum_x / nobs as f64;
            if num_same >= nobs {
                res = prev_value;
            } else if neg_ct == 0 && res < 0.0 {
                res = 0.0;
            } else if neg_ct == nobs && res > 0.0 {
                res = 0.0;
            }
            out[i] = Some(res);
        }
    }
    out
}

/// pandas rolling(window).std(ddof) 样本标准差。
fn rolling_std(v: &[f64], w: usize, ddof: usize) -> Vec<Option<f64>> {
    let n = v.len();
    let mut out = vec![None; n];
    if w <= ddof {
        return out;
    }
    for i in (w - 1)..n {
        let win = &v[i + 1 - w..=i];
        let mean = win.iter().sum::<f64>() / w as f64;
        let ss = win.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>();
        out[i] = Some((ss / (w - ddof) as f64).sqrt());
    }
    out
}

/// ewm(span, adjust=False)：y0=x0, yt=a*xt+(1-a)*y_{t-1}, a=2/(span+1)。
fn ema_false(v: &[f64], span: usize) -> Vec<f64> {
    if v.is_empty() {
        return vec![];
    }
    let a = 2.0 / (span as f64 + 1.0);
    let mut out = Vec::with_capacity(v.len());
    out.push(v[0]);
    for &x in &v[1..] {
        out.push(a * x + (1.0 - a) * out[out.len() - 1]);
    }
    out
}

/// pandas Series.diff(n)：前 n 个 None。
fn diff(v: &[Option<f64>], n: usize) -> Vec<Option<f64>> {
    let m = v.len();
    let mut o = vec![None; m];
    for i in n..m {
        if let (Some(a), Some(b)) = (v[i], v[i - n]) {
            o[i] = Some(a - b);
        }
    }
    o
}

/// pandas pct_change(n)*100（Vec<f64> 版）。
fn pct_change(v: &[f64], n: usize) -> Vec<Option<f64>> {
    let m = v.len();
    let mut o = vec![None; m];
    for i in n..m {
        o[i] = Some((v[i] / v[i - n] - 1.0) * 100.0);
    }
    o
}

/// pandas pct_change(n)*100（Vec<Option<f64>> 版）。
fn pct_change_opt(v: &[Option<f64>], n: usize) -> Vec<Option<f64>> {
    let m = v.len();
    let mut o = vec![None; m];
    for i in n..m {
        if let (Some(a), Some(b)) = (v[i], v[i - n]) {
            o[i] = Some((a / b - 1.0) * 100.0);
        }
    }
    o
}

/// a 上穿/下穿 b（有限值守卫），首项 0。+1 金叉 / -1 死叉。
fn cross_series(a: &[Option<f64>], b: &[Option<f64>]) -> Vec<i64> {
    let n = a.len();
    let mut o = vec![0i64; n];
    for i in 1..n {
        if let (Some(pa), Some(pb), Some(ca), Some(cb)) = (a[i - 1], b[i - 1], a[i], b[i]) {
            if pa <= pb && ca > cb {
                o[i] = 1;
            } else if pa >= pb && ca < cb {
                o[i] = -1;
            }
        }
    }
    o
}

/// a 上穿/下穿 0，首项 0。
fn cross_zero(a: &[Option<f64>]) -> Vec<i64> {
    let n = a.len();
    let mut o = vec![0i64; n];
    for i in 1..n {
        if let (Some(p), Some(c)) = (a[i - 1], a[i]) {
            if p <= 0.0 && c > 0.0 {
                o[i] = 1;
            } else if p >= 0.0 && c < 0.0 {
                o[i] = -1;
            }
        }
    }
    o
}

/// a 上穿 lo / 下穿 hi（RSI 超卖/超买），首项 0。
fn cross_level(a: &[Option<f64>], lo: f64, hi: f64) -> Vec<i64> {
    let n = a.len();
    let mut o = vec![0i64; n];
    for i in 1..n {
        if let (Some(p), Some(c)) = (a[i - 1], a[i]) {
            if p <= lo && c > lo {
                o[i] = 1;
            } else if p >= hi && c < hi {
                o[i] = -1;
            }
        }
    }
    o
}

/// 三点单调信号，首两项 0。
fn trend_signal(a: &[Option<f64>]) -> Vec<i64> {
    let n = a.len();
    let mut o = vec![0i64; n];
    for i in 2..n {
        if let (Some(x), Some(y), Some(z)) = (a[i - 2], a[i - 1], a[i]) {
            if x < y && y < z {
                o[i] = 1;
            } else if x > y && y > z {
                o[i] = -1;
            }
        }
    }
    o
}

fn i64_to_opt(v: Vec<i64>) -> Vec<Option<f64>> {
    v.into_iter().map(|x| Some(x as f64)).collect()
}

fn f64_to_opt(v: Vec<f64>) -> Vec<Option<f64>> {
    v.into_iter().map(Some).collect()
}

// ---------------- 加工链 ----------------

/// 复刻 enrich_indicators() 全部 45 列。
pub fn enrich(inputs: &Inputs) -> IndicatorOutput {
    let n = inputs.close.len();
    let close_opt = to_opt(&inputs.close);
    let vol_opt = to_opt(&inputs.volume);
    let turn_opt = to_opt(&inputs.turnover);
    let close = &inputs.close;
    let volume = &inputs.volume;

    // 均线
    let ma5 = rolling_mean(&close_opt, 5);
    let ma10 = rolling_mean(&close_opt, 10);
    let ma20 = rolling_mean(&close_opt, 20);
    let ma60 = rolling_mean(&close_opt, 60);
    let ma250 = rolling_mean(&close_opt, 250);
    let ma377 = rolling_mean(&close_opt, 377);
    let ma610 = rolling_mean(&close_opt, 610);

    // 均线排列 + 多头排列强度
    let mas = [&ma5, &ma10, &ma20, &ma60];
    let mut ma_arrangement = vec![None; n];
    let mut bull_strength = vec![None; n];
    for i in 0..n {
        let vals: Vec<f64> = mas.iter().filter_map(|m| m[i]).collect();
        if vals.len() >= 3 {
            let bull = vals.windows(2).all(|w| w[0] > w[1]);
            let bear = vals.windows(2).all(|w| w[0] < w[1]);
            ma_arrangement[i] = Some(if bull { 1.0 } else if bear { -1.0 } else { 0.0 });
        }
        let mut sc = 0.0f64;
        for &(a, b) in &[(0usize, 1usize), (1, 2), (2, 3)] {
            if let (Some(x), Some(y)) = (mas[a][i], mas[b][i]) {
                if x > y {
                    sc += 1.0;
                }
            }
        }
        bull_strength[i] = match ma_arrangement[i] {
            Some(1.0) => Some(sc),
            Some(_) => Some(0.0),
            None => None,
        };
    }

    // MA5 斜率
    let ma5_slope: Vec<Option<f64>> = diff(&ma5, 5).iter().map(|o| o.map(|x| x / 5.0)).collect();

    // 均线金叉死叉 / 突破 MA20
    let ma_signal = i64_to_opt(cross_series(&ma5, &ma10));
    let break_signal = i64_to_opt(cross_series(&close_opt, &ma20));

    // MACD（金标口径：Histogram = MACD - Signal，不乘 2）
    let ef = ema_false(close, 12);
    let es = ema_false(close, 26);
    let macd_f: Vec<f64> = ef.iter().zip(es.iter()).map(|(a, b)| a - b).collect();
    let sig_f = ema_false(&macd_f, 9);
    let hist_f: Vec<f64> = macd_f.iter().zip(sig_f.iter()).map(|(a, b)| a - b).collect();
    let mut area_f = Vec::with_capacity(n);
    let mut acc = 0.0f64;
    for &x in &macd_f {
        acc += x;
        area_f.push(acc);
    }
    let macd = f64_to_opt(macd_f);
    let macd_signal = f64_to_opt(sig_f);
    let macd_hist = f64_to_opt(hist_f);
    let macd_area = f64_to_opt(area_f);
    let macd_sig = i64_to_opt(cross_series(&macd, &macd_signal));
    let macd_zero_sig = i64_to_opt(cross_zero(&macd));
    let macd_hist_sig = i64_to_opt(cross_zero(&macd_hist));

    // RSI（SMA 均值版）
    let delta = diff(&close_opt, 1);
    let gain: Vec<Option<f64>> = (0..n)
        .map(|i| match delta[i] {
            Some(v) if v > 0.0 => Some(v),
            _ => Some(0.0),
        })
        .collect();
    let loss: Vec<Option<f64>> = (0..n)
        .map(|i| match delta[i] {
            Some(v) if v < 0.0 => Some(-v),
            _ => Some(0.0),
        })
        .collect();
    let avg_gain = rolling_mean(&gain, 14);
    let avg_loss = rolling_mean(&loss, 14);
    let rsi: Vec<Option<f64>> = (0..n)
        .map(|i| match (avg_gain[i], avg_loss[i]) {
            (Some(g), Some(l)) => Some(100.0 - 100.0 / (1.0 + g / l)),
            _ => None,
        })
        .collect();
    let rsi_sig = i64_to_opt(cross_level(&rsi, 30.0, 70.0));
    let rsi_trend_sig = i64_to_opt(trend_signal(&rsi));

    // 趋势强度
    let mut dist_sum = vec![0.0f64; n];
    let mut dist_cnt = vec![0usize; n];
    for ma in [&ma5, &ma10, &ma20, &ma60] {
        for i in 0..n {
            if let Some(m) = ma[i] {
                if m != 0.0 {
                    dist_sum[i] += (((close[i] - m) / m.abs()) * 100.0).abs();
                    dist_cnt[i] += 1;
                }
            }
        }
    }
    let mut trend_f = vec![0.0f64; n];
    for i in 0..n {
        if dist_cnt[i] > 0 {
            trend_f[i] = dist_sum[i] / dist_cnt[i] as f64 * 0.7;
            if let Some(a) = ma_arrangement[i] {
                trend_f[i] += a * 30.0;
            }
        }
    }
    let tmin = trend_f.iter().cloned().fold(f64::INFINITY, f64::min);
    let tmax = trend_f.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let trend_strength = f64_to_opt(trend_f.clone());
    let trend_strength_norm = if tmax > tmin {
        trend_f.iter().map(|&t| Some((t - tmin) / (tmax - tmin) * 100.0)).collect()
    } else {
        vec![Some(0.0); n]
    };

    // 量比
    let vma = rolling_mean(&vol_opt, 5);
    let volume_ratio: Vec<Option<f64>> = (0..n)
        .map(|i| match (vol_opt[i], vma[i]) {
            (Some(v), Some(m)) => Some(v / m),
            _ => None,
        })
        .collect();

    // 换手率
    let turnover_ma5 = rolling_mean(&turn_opt, 5);
    let turnover_ma10 = rolling_mean(&turn_opt, 10);
    let turnover_ma20 = rolling_mean(&turn_opt, 20);
    let turnover_chg = pct_change_opt(&turn_opt, 1);
    let turnover_rel: Vec<Option<f64>> = (0..n)
        .map(|i| match (turn_opt[i], turnover_ma20[i]) {
            (Some(t), Some(m)) => Some((t - m) / m * 100.0),
            _ => None,
        })
        .collect();

    // 价格动能
    let chg_1d = pct_change(close, 1);
    let chg_5d = pct_change(close, 5);
    let chg_10d = pct_change(close, 10);
    let chg_20d = pct_change(close, 20);
    let accel_5d = diff(&chg_5d, 1);
    let accel_10d = diff(&chg_10d, 1);
    let price_momentum: Vec<Option<f64>> = (0..n)
        .map(|i| match (chg_5d[i], chg_10d[i]) {
            (Some(a), Some(b)) => Some(a * 0.6 + b * 0.4),
            _ => None,
        })
        .collect();
    let rel_strength: Vec<Option<f64>> = (0..n)
        .map(|i| match (close_opt[i], ma20[i]) {
            (Some(c), Some(m)) => Some((c - m) / m * 100.0),
            _ => None,
        })
        .collect();
    let rstd = rolling_std(close, 20, 1);
    let rmean = rolling_mean(&close_opt, 20);
    let volatility: Vec<Option<f64>> = (0..n)
        .map(|i| match (rstd[i], rmean[i]) {
            (Some(s), Some(m)) => Some(s / m * 100.0),
            _ => None,
        })
        .collect();

    // 量价配合度 + OBV
    let mut fit_f = vec![0.0f64; n];
    let mut obv_f = vec![0.0f64; n];
    for i in 1..n {
        let pc = close[i] - close[i - 1];
        let vc = volume[i] - volume[i - 1];
        if pc > 0.0 && vc > 0.0 {
            fit_f[i] = 1.0;
        } else if pc > 0.0 && vc <= 0.0 {
            fit_f[i] = -1.0;
        } else if pc <= 0.0 && vc > 0.0 {
            fit_f[i] = -1.0;
        }
        obv_f[i] = if pc > 0.0 {
            obv_f[i - 1] + volume[i]
        } else if pc < 0.0 {
            obv_f[i - 1] - volume[i]
        } else {
            obv_f[i - 1]
        };
    }
    let vol_price_fit = f64_to_opt(fit_f);
    let obv = f64_to_opt(obv_f);
    let obv_ma = rolling_mean(&obv, 20);
    let obv_sig = i64_to_opt(cross_series(&obv, &obv_ma));

    // 成交量信号 / 突破信号
    let vol_signal: Vec<Option<f64>> = (0..n)
        .map(|i| match volume_ratio[i] {
            Some(v) if v > 1.5 => Some(1.0),
            Some(v) if v < 0.5 => Some(-1.0),
            _ => Some(0.0),
        })
        .collect();
    let vol_ma20 = rolling_mean(&vol_opt, 20);
    let mut vbreak = vec![0i64; n];
    for i in 1..n {
        if let (Some(vp), Some(mp), Some(vc), Some(mc)) =
            (vol_opt[i - 1], vol_ma20[i - 1], vol_opt[i], vol_ma20[i])
        {
            if vp <= 1.5 * mp && vc > 1.5 * mc {
                vbreak[i] = 1;
            } else if vp >= 0.5 * mp && vc < 0.5 * mp {
                // down 条件第二项逐字复刻用 i-1 的 MA20
                vbreak[i] = -1;
            }
        }
    }
    let vol_break_signal = i64_to_opt(vbreak);

    let mut out = IndicatorOutput {
        ma5, ma10, ma20, ma60, ma250, ma377, ma610,
        ma5_slope, ma_arrangement, bull_strength, ma_signal, break_signal,
        macd, macd_signal, macd_hist, macd_area,
        macd_sig, macd_zero_sig, macd_hist_sig,
        rsi, rsi_sig, rsi_trend_sig,
        trend_strength, trend_strength_norm,
        volume_ratio, turnover_ma5, turnover_ma10, turnover_ma20, turnover_chg, turnover_rel,
        chg_1d, chg_5d, chg_10d, chg_20d, accel_5d, accel_10d,
        price_momentum, rel_strength, volatility,
        vol_price_fit, obv, obv_ma, obv_sig, vol_signal, vol_break_signal,
    };
    // 非有限值统一清为 None
    sanitize(&mut out.macd); sanitize(&mut out.macd_signal); sanitize(&mut out.macd_hist);
    sanitize(&mut out.macd_area); sanitize(&mut out.rsi); sanitize(&mut out.ma5_slope);
    sanitize(&mut out.volume_ratio); sanitize(&mut out.turnover_chg); sanitize(&mut out.turnover_rel);
    sanitize(&mut out.chg_1d); sanitize(&mut out.chg_5d); sanitize(&mut out.chg_10d);
    sanitize(&mut out.chg_20d); sanitize(&mut out.accel_5d); sanitize(&mut out.accel_10d);
    sanitize(&mut out.price_momentum); sanitize(&mut out.rel_strength); sanitize(&mut out.volatility);
    out
}
