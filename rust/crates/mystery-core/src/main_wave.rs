//! mystery-core::main_wave —— Mystery 主升浪展示规则原生化（W248）。
//!
//! 对齐原版 `mystery/core/mystery_rules.py`：
//!   - `MysteryLogic.main_bull_wave_analysis`  主升浪状态（持股/空中加油/强势/观望）
//!   - `MysteryLogic.main_bull_wave_checklist` 主升浪 8 项指标对比表
//! 两个函数均为纯计算、零 IO；输入为已算好的指标序列（对齐 pandas DataFrame 列），
//! 输出 JSON 对象（键名/文本/数值格式逐字复刻，供 payload 展示与金标对拍）。
//!
//! 口径要点：
//!   - Python `round()` correctly-rounded half-even → format!("{:.*}").parse()
//!   - pandas `tail(n).dropna()` 取末尾 n 项再丢 NaN；`max/min/mean` 默认 skipna
//!   - f-string `{:.2f}`/`{:.1f}` → Rust format!("{:.2}")/`{:.1}`（同一银行家舍入）

use serde_json::{json, Value};

// ---------------- 数值/格式工具 ----------------

/// Python round(x, ndigits) half-even；转成 f64。
fn py_round(x: f64, ndigits: usize) -> f64 {
    format!("{:.*}", ndigits, x).parse::<f64>().unwrap_or(x)
}

/// 把 Option<f64> 判为 pandas notna：Some 且有限。
fn notna(v: Option<f64>) -> bool {
    v.map(|x| x.is_finite()).unwrap_or(false)
}

/// f64 安全取数（None/NaN → 0.0），仅用于已知 notna 之后的取值。
fn fv(v: Option<f64>) -> f64 {
    v.filter(|x| x.is_finite()).unwrap_or(0.0)
}

/// 末尾 n 项，丢掉 NaN（对齐 df[col].tail(n).dropna()）。
fn tail_dropna(v: &[Option<f64>], n: usize) -> Vec<f64> {
    let start = v.len().saturating_sub(n);
    v[start..].iter().copied().filter(|x| notna(*x)).map(fv).collect()
}

/// 末尾 n 项原始 Option（对齐 df[col].tail(n)，不 dropna）。
fn tail(v: &[Option<f64>], n: usize) -> Vec<Option<f64>> {
    let start = v.len().saturating_sub(n);
    v[start..].to_vec()
}

/// skipna 的 max/min/mean（全 NaN → None）。
fn smax(v: &[Option<f64>]) -> Option<f64> {
    let vals: Vec<f64> = v.iter().copied().filter(|x| notna(*x)).map(fv).collect();
    vals.into_iter().fold(None, |a, x| Some(a.map_or(x, |y: f64| y.max(x))))
}
fn smin(v: &[Option<f64>]) -> Option<f64> {
    let vals: Vec<f64> = v.iter().copied().filter(|x| notna(*x)).map(fv).collect();
    vals.into_iter().fold(None, |a, x| Some(a.map_or(x, |y: f64| y.min(x))))
}
fn smean(v: &[Option<f64>]) -> Option<f64> {
    let vals: Vec<f64> = v.iter().copied().filter(|x| notna(*x)).map(fv).collect();
    if vals.is_empty() { None } else { Some(vals.iter().sum::<f64>() / vals.len() as f64) }
}

// ---------------- 输入结构 ----------------

/// 主升浪展示规则输入（已算好的指标序列，逐列对齐 pandas DataFrame）。
#[derive(Debug, Clone, Default)]
pub struct WaveInputs {
    pub close: Vec<Option<f64>>,
    pub high: Vec<Option<f64>>,
    pub low: Vec<Option<f64>>,
    pub volume: Vec<Option<f64>>,
    pub turnover: Vec<Option<f64>>,
    pub pct_chg: Vec<Option<f64>>,
    pub ma5: Vec<Option<f64>>,
    pub ma20: Vec<Option<f64>>,
    pub ma60: Vec<Option<f64>>,
    pub macd: Vec<Option<f64>>,
    pub macd_signal: Vec<Option<f64>>,
    pub rsi: Vec<Option<f64>>,
    pub volume_ratio: Vec<Option<f64>>,
}

impl WaveInputs {
    /// 从 JSON 对象（金标 series）构造，缺失列视为全 None。
    pub fn from_json(v: &Value) -> Self {
        let col = |k: &str| -> Vec<Option<f64>> {
            v.get(k)
                .and_then(|x| x.as_array())
                .map(|a| a.iter().map(|e| e.as_f64()).collect())
                .unwrap_or_default()
        };
        Self {
            close: col("收盘价"), high: col("最高价"), low: col("最低价"),
            volume: col("成交量"), turnover: col("换手率"), pct_chg: col("涨跌幅"),
            ma5: col("MA5"), ma20: col("MA20"), ma60: col("MA60"),
            macd: col("MACD"), macd_signal: col("MACD_Signal"),
            rsi: col("RSI"), volume_ratio: col("量比"),
        }
    }
    fn n(&self) -> usize { self.close.len() }
    fn at(v: &[Option<f64>], i: usize) -> Option<f64> { v.get(i).copied().flatten() }
}

// ---------------- 主升浪状态 ----------------

/// 复刻 `MysteryLogic.main_bull_wave_analysis`。
pub fn main_bull_wave_analysis(input: &WaveInputs) -> Value {
    let n = input.n();
    let mut detail: Vec<String> = Vec::new();
    let mut basis: Vec<String> = Vec::new();

    // 缺列检查：Python 检查 required_cols 是否存在于 columns。金标序列均含全部列，
    // 这里用「列为空向量」近似“缺列”（from_json 缺失列 → 空 Vec）。
    let required_empty = input.close.is_empty()
        || input.ma5.is_empty() || input.ma20.is_empty()
        || input.volume_ratio.is_empty() || input.turnover.is_empty();
    if required_empty {
        detail.push("缺少必要列: ['收盘价', 'MA5', 'MA20', '量比', '换手率']".to_string());
        return json!({
            "主升浪状态": "未知", "持股状态": false, "空中加油": false,
            "MA5斜率": 0, "判定依据": basis, "详情": detail,
        });
    }

    // MA5 斜率 = (tail(5).dropna 末 - 首) / 4
    let mut slope = 0.0f64;
    if n >= 5 {
        let m5 = tail_dropna(&input.ma5, 5);
        if m5.len() >= 2 {
            slope = (m5[m5.len() - 1] - m5[0]) / 4.0;
            if slope > 0.5 {
                detail.push("MA5斜率强劲，处于加速段".into());
                basis.push(format!("MA5斜率{:.2}>0.5，加速上行", slope));
            } else if slope > 0.0 {
                detail.push("MA5斜率温和，处于上升段".into());
                basis.push(format!("MA5斜率{:.2}>0，温和上行", slope));
            } else {
                detail.push("MA5斜率平缓或下降".into());
                basis.push(format!("MA5斜率{:.2}<=0，未上行", slope));
            }
        }
    }

    let mut holding = false;
    let last_close = WaveInputs::at(&input.close, n - 1);
    let last_ma5 = WaveInputs::at(&input.ma5, n - 1);
    if notna(last_close) && notna(last_ma5) && fv(last_close) > fv(last_ma5) {
        let c5 = tail(&input.close, 5);
        let m5 = tail(&input.ma5, 5);
        let mut above = 0usize;
        for i in 0..c5.len() {
            if notna(c5[i]) && notna(m5[i]) && fv(c5[i]) > fv(m5[i]) {
                above += 1;
            }
        }
        if above >= 3 {
            holding = true;
            detail.push("✅ 主升持股期：股价沿MA5上涨".into());
            basis.push(format!("近5日{}日收盘价>MA5，站稳MA5", above));
        }
    }

    let mut air_refuel = false;
    let last_ma20 = WaveInputs::at(&input.ma20, n - 1);
    if notna(last_close) && notna(last_ma20) && fv(last_close) > fv(last_ma20) {
        let c20 = tail(&input.close, 20);
        if c20.len() >= 10 {
            let high20 = smax(&tail(&input.high, 20));
            let low20 = smin(&tail(&input.low, 20));
            let avg20 = smean(&c20);
            if let (Some(h), Some(l), Some(a)) = (high20, low20, avg20) {
                if a > 0.0 {
                    let amplitude = (h - l) / a * 100.0;
                    if amplitude < 15.0 {
                        let vr = WaveInputs::at(&input.volume_ratio, n - 1);
                        if notna(vr) && fv(vr) < 1.0 {
                            air_refuel = true;
                            detail.push("✅ 空中加油形态：缩量横盘整理".into());
                            basis.push(format!(
                                "20日振幅{:.1}%<15%且量比{:.2}<1，缩量横盘", amplitude, fv(vr)));
                        }
                    }
                }
            }
        }
    }

    let status = if holding {
        "主升持股期"
    } else if air_refuel {
        "空中加油"
    } else if slope > 0.0 {
        if basis.is_empty() {
            basis.push("MA5斜率>0，处于上升趋势".into());
        }
        "强势上升"
    } else {
        basis.push("MA5斜率<=0且未站稳MA5，趋势不明".into());
        "观望"
    };

    let mut all_basis = vec![format!("判定结果: {}", status)];
    all_basis.extend(basis);

    json!({
        "主升浪状态": status,
        "持股状态": holding,
        "空中加油": air_refuel,
        "MA5斜率": slope,
        "判定依据": all_basis,
        "详情": detail,
    })
}

// ---------------- 主升浪 8 项 ----------------

/// 复刻 `MysteryLogic.main_bull_wave_checklist`。
pub fn main_bull_wave_checklist(input: &WaveInputs, industry_trend: Option<bool>) -> Value {
    let n = input.n();
    let mut detail: Vec<String> = Vec::new();

    if n == 0 {
        detail.push("数据为空".into());
        return json!({
            "长期横盘3个月以上": false, "60日均线开始向上": false,
            "股价突破平台": false, "放量超20日均量2倍": false,
            "回踩不破+MACD零轴金叉": false, "RSI>50继续走强": false,
            "主力资金连续流入": false, "行业板块同步走强": false,
            "平台范围": Value::Null, "详情": detail, "满足数量": 0,
        });
    }

    // 1 长期横盘：60 日振幅 < 25%
    let mut flat60 = false;
    if n >= 60 {
        let h = smax(&tail(&input.high, 60));
        let l = smin(&tail(&input.low, 60));
        let a = smean(&tail(&input.close, 60));
        if let (Some(h), Some(l), Some(a)) = (h, l, a) {
            if a > 0.0 {
                let amp = (h - l) / a * 100.0;
                if amp < 25.0 {
                    flat60 = true;
                    detail.push(format!("60日振幅{:.1}%（<25%）", amp));
                } else {
                    detail.push(format!("60日振幅{:.1}%（>=25%，未横盘）", amp));
                }
            }
        }
    } else {
        detail.push("数据不足60日，无法判断横盘".into());
    }

    // 2 MA60 近 5 日上行
    let mut ma60_up = false;
    if !input.ma60.is_empty() && n >= 65 {
        let s = tail_dropna(&input.ma60, usize::MAX);
        if s.len() >= 6 {
            let slope = s[s.len() - 1] - s[s.len() - 6];
            if slope > 0.0 {
                ma60_up = true;
                detail.push(format!("MA60近5日上行{:.2}", slope));
            } else {
                detail.push(format!("MA60近5日{:.2}（未向上）", slope));
            }
        }
    } else {
        detail.push("MA60数据不足".into());
    }

    // 3 股价突破近 20 日平台 + 平台范围
    let mut breakout = false;
    let mut platform = Value::Null;
    if n >= 21 {
        let h20 = smax(&tail(&input.high, 20));
        let l20 = smin(&tail(&input.low, 20));
        if let (Some(h), Some(l)) = (h20, l20) {
            platform = json!({
                "上沿": py_round(h, 2), "下沿": py_round(l, 2), "周期": 20
            });
        }
        let last = WaveInputs::at(&input.close, n - 1);
        if let (Some(h), Some(l), Some(c)) = (h20, l20, last) {
            if c >= h {
                breakout = true;
                detail.push(format!(
                    "收盘价{:.2}突破近20日箱体上沿{:.2}(箱体{:.2}-{:.2})", c, h, l, h));
            } else {
                detail.push(format!(
                    "未突破近20日箱体上沿{:.2}(箱体{:.2}-{:.2})", h, l, h));
            }
        }
    } else {
        detail.push("数据不足20日".into());
    }

    // 4 当日量 / 20 日均量 >= 2
    let mut vol2x = false;
    if !input.volume.is_empty() && n >= 21 {
        let avg20 = smean(&tail(&input.volume, 20));
        let last = WaveInputs::at(&input.volume, n - 1);
        if let (Some(a), Some(v)) = (avg20, last) {
            if a > 0.0 {
                let ratio = v / a;
                if ratio >= 2.0 {
                    vol2x = true;
                    detail.push(format!("当日量/20日均量={:.2}（>=2倍）", ratio));
                } else {
                    detail.push(format!("当日量/20日均量={:.2}（<2倍）", ratio));
                }
            }
        }
    } else {
        detail.push("成交量数据不足".into());
    }

    // 5 回踩不破 + MACD 零轴金叉
    let mut pullback_macd = false;
    if n >= 2 {
        let yesterday_low = WaveInputs::at(&input.low, n - 2);
        let p_low = if n >= 20 {
            smin(&tail(&input.low, 20))
        } else {
            smin(&input.low)
        };
        let p_high = if n >= 20 {
            smax(&tail(&input.high, 20))
        } else {
            smax(&input.high)
        };
        let mut pullback_ok = false;
        if let (Some(yl), Some(pl)) = (yesterday_low, p_low) {
            if pl > 0.0 {
                pullback_ok = yl >= pl * 0.98;
            }
        }
        let mut macd_golden = false;
        if !input.macd.is_empty() && !input.macd_signal.is_empty() {
            let macd_now = WaveInputs::at(&input.macd, n - 1).unwrap_or(f64::NAN);
            let signal_now = WaveInputs::at(&input.macd_signal, n - 1).unwrap_or(f64::NAN);
            let macd_prev = WaveInputs::at(&input.macd, n - 2).unwrap_or(f64::NAN);
            let signal_prev = WaveInputs::at(&input.macd_signal, n - 2).unwrap_or(f64::NAN);
            let lastc = WaveInputs::at(&input.close, n - 1);
            let near_zero = lastc.map(|c| macd_now.abs() < c * 0.01).unwrap_or(false);
            let golden_cross = macd_now > signal_now && macd_prev <= signal_prev;
            if golden_cross || (macd_now > signal_now && near_zero) {
                macd_golden = true;
            }
        }
        if pullback_ok && macd_golden {
            pullback_macd = true;
            let pl = p_low.unwrap_or(0.0);
            let ph = p_high.unwrap_or(0.0);
            detail.push(format!(
                "回踩平台支撑{:.2}未破(箱体{:.2}-{:.2})，MACD零轴附近金叉", pl, pl, ph));
        } else {
            let pl = p_low.unwrap_or(0.0);
            let ph = p_high.unwrap_or(0.0);
            detail.push(format!(
                "回踩{}平台支撑{:.2}(箱体{:.2}-{:.2})/MACD{}",
                if pullback_ok { "未破" } else { "破位" }, pl, pl, ph,
                if macd_golden { "金叉" } else { "未金叉" }));
        }
    } else {
        detail.push("数据不足2日".into());
    }

    // 6 RSI > 50 且上行
    let mut rsi_up = false;
    if !input.rsi.is_empty() && n >= 6 {
        let rsi_now = WaveInputs::at(&input.rsi, n - 1);
        let rsi_5ago = WaveInputs::at(&input.rsi, n - 6); // 原始序列倒数第 6（不 dropna）
        if notna(rsi_now) && notna(rsi_5ago) {
            let rn = fv(rsi_now);
            let r5 = fv(rsi_5ago);
            if rn > 50.0 && rn >= r5 {
                rsi_up = true;
                detail.push(format!("RSI={:.1}（>50且上行）", rn));
            } else {
                let tag = if rn <= 50.0 { "<50" } else { "走弱" };
                detail.push(format!("RSI={:.1}（{}）", rn, tag));
            }
        } else {
            detail.push("RSI缺失（数据不足，不按0处理）".into());
        }
    } else {
        detail.push("RSI数据不足".into());
    }

    // 7 近 3 日至少 2 日上涨（主力资金连续流入）
    let mut inflow = false;
    if n >= 4 && !input.volume.is_empty() && !input.pct_chg.is_empty() {
        let recent3 = tail(&input.pct_chg, 3);
        let cnt = recent3.iter().filter(|x| notna(**x) && fv(**x) > 0.0).count();
        if cnt >= 2 {
            inflow = true;
            detail.push(format!("近3日{}日上涨", cnt));
        } else {
            detail.push(format!("近3日仅{}日上涨", cnt));
        }
    } else {
        detail.push("涨跌幅数据不足".into());
    }

    // 8 行业板块同步走强
    let mut industry_up = false;
    match industry_trend {
        Some(true) => {
            industry_up = true;
            detail.push("行业板块走强".into());
        }
        Some(false) => detail.push("行业板块走弱".into()),
        None => detail.push("行业趋势数据缺失".into()),
    }

    let flags = [flat60, ma60_up, breakout, vol2x, pullback_macd, rsi_up, inflow, industry_up];
    let satisfied = flags.iter().filter(|x| **x).count();
    let ratio = satisfied as f64 / flags.len() as f64;
    let verdict = if satisfied >= 6 {
        "主升浪高概率"
    } else if satisfied >= 4 {
        "主升浪中概率"
    } else if satisfied >= 2 {
        "关注观察"
    } else {
        "暂不参与"
    };

    json!({
        "长期横盘3个月以上": flat60,
        "60日均线开始向上": ma60_up,
        "股价突破平台": breakout,
        "放量超20日均量2倍": vol2x,
        "回踩不破+MACD零轴金叉": pullback_macd,
        "RSI>50继续走强": rsi_up,
        "主力资金连续流入": inflow,
        "行业板块同步走强": industry_up,
        "平台范围": platform,
        "详情": detail,
        "满足数量": satisfied,
        "满足占比": ratio,
        "综合判断": verdict,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn py_round_half_even() {
        // 与 Python round() 逐位对齐（Python 3 浮点表示 + banker's rounding）：
        assert_eq!(py_round(1.005, 2), 1.0);  // 1.005 实际略小 → 1.00
        assert_eq!(py_round(2.675, 2), 2.67); // 2.675 实际略小 → 2.67（非 2.68）
        assert_eq!(py_round(2.5, 0), 2.0);    // 银行家舍入偶数
        assert_eq!(py_round(3.5, 0), 4.0);
        assert_eq!(py_round(10.0, 2), 10.0);
    }

    #[test]
    fn empty_inputs() {
        let inp = WaveInputs::default();
        let a = main_bull_wave_analysis(&inp);
        assert_eq!(a["主升浪状态"], json!("未知"));
        let c = main_bull_wave_checklist(&inp, Some(true));
        assert_eq!(c["满足数量"], json!(0));
    }
}
