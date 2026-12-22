//! mystery-core::yaogu —— 「妖股四标准 + 首板复盘战法」观测条件（W592）。
//!
//! 四大硬性门槛：
//!   1. 市值小：流通市值 < 50 亿（float_shares × 最新收盘价）
//!   2. 股价低：最新收盘价 < 10 元
//!   3. 不看基本面（筹码洗得干净）：仅以换手率/无连板/波动收敛刻画，不引入 PE/PB/ROE
//!   4. 底部横盘时间够久（未走过主升）：近 120 日涨幅、距 MA250 偏离、近 60 日振幅、横盘天数
//!
//! 首板复盘铁律：
//!   - 只复盘首板涨停股（连板数 == 1），坚决放弃 2 板以上高位接力
//!   - 大周期趋势向好（MA60 / MA250）
//!   - 首板后两天缩量回踩不破 5 日线 → 第三天低吸、博弈第四天二板
//!
//! 宽严两套口径均计算并展示：
//!   - 宽松：两日量均 < 首板量；收盘价 >= MA5；120日涨幅<30%、距MA250<20%
//!   - 严格：逐日缩量且最低价 >= MA5；60日振幅<20%、距MA250<10%

use crate::sma;
use serde_json::{json, Value};

#[derive(Debug, Clone, Default)]
pub struct DailyBar {
    pub date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub turn: f64,
}

/// 涨停幅度（按代码前缀：北交所 30%、创业板/科创板 20%、主板 10%）。
pub fn limit_ratio(symbol: &str) -> f64 {
    let s = symbol.to_ascii_lowercase();
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if s.contains(".bj") || s.starts_with("bj.") { return 0.30; }
    if digits.starts_with("688") || digits.starts_with("30") { return 0.20; }
    0.10
}

/// 第 i 根是否涨停：相对前收达到涨停阈值（容差 0.3 个百分点）且收盘封在最高价附近。
pub fn is_limit_up(bars: &[DailyBar], i: usize, symbol: &str) -> bool {
    if i == 0 || i >= bars.len() { return false; }
    let pc = bars[i - 1].close;
    if pc <= 0.0 || bars[i].high <= 0.0 || bars[i].close <= 0.0 { return false; }
    let pct = (bars[i].close / pc - 1.0) * 100.0;
    let thr = limit_ratio(symbol) * 100.0;
    pct >= thr - 0.3 && bars[i].close >= bars[i].high * 0.999
}

/// 从最新一根往前连续涨停数；以及最近一次「首板」位置（当天涨停且前一天不涨停）。
pub fn streak_and_first_board(bars: &[DailyBar], symbol: &str) -> (usize, Option<usize>) {
    let n = bars.len();
    if n == 0 { return (0, None); }
    let mut streak = 0usize;
    let mut i = n - 1;
    while i > 0 && is_limit_up(bars, i, symbol) {
        streak += 1;
        if i == 0 { break; }
        i -= 1;
    }
    let mut first: Option<usize> = None;
    for j in (1..n).rev() {
        if is_limit_up(bars, j, symbol) && !is_limit_up(bars, j - 1, symbol) {
            first = Some(j);
            break;
        }
    }
    (streak, first)
}

fn ma_at(closes: &[f64], period: usize, idx: usize) -> Option<f64> {
    if period == 0 || idx + 1 < period { return None; }
    let s: f64 = closes[idx + 1 - period..=idx].iter().sum();
    Some(s / period as f64)
}

fn max_of(v: &[f64]) -> f64 { v.iter().copied().fold(0.0f64, f64::max) }
fn min_pos_of(v: &[f64]) -> f64 {
    v.iter().copied().filter(|&x| x > 0.0).fold(f64::INFINITY, f64::min)
}

/// 计算完整「妖股观测」对象。 bars 需按日期升序；float_shares 为流通股本（股）。
pub fn compute(bars: &[DailyBar], float_shares: Option<f64>, symbol: &str) -> Value {
    let n = bars.len();
    let empty = json!({
        "数据状态": "日K不足（需≥30根）",
        "流通市值(亿)": null, "最新价": null,
        "市值<50亿": false, "股价<10元": false, "筹码洗净": false,
        "底部横盘_宽松": false, "底部横盘_严格": false,
        "首板涨停": false, "连板数": 0, "高位接力回避": false,
        "大周期趋势_宽松": false, "大周期趋势_严格": false,
        "缩量回踩5日线_宽松": false, "缩量回踩5日线_严格": false,
        "第三天低吸窗口": false, "选妖四标准_宽松": "0/4", "选妖四标准_严格": "0/4",
        "战法结论": "样本不足", "观测明细": {}
    });
    if n < 30 { return empty; }

    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let vols: Vec<f64> = bars.iter().map(|b| b.volume).collect();
    let last = n - 1;
    let price = closes[last];
    let mcap_yi = float_shares.filter(|&s| s > 0.0).map(|s| price * s / 1e8);
    let small_cap = mcap_yi.map(|m| m < 50.0).unwrap_or(false);
    let low_price = price < 10.0;

    // ---- 大周期趋势（MA60 / MA250）----
    let ma5 = ma_at(&closes, 5, last);
    let ma60 = ma_at(&closes, 60, last);
    let ma250 = ma_at(&closes, 250, last);
    let ma250_prev = if n >= 251 { ma_at(&closes, 250, last - 10) } else { None };
    let ma250_up = match (ma250, ma250_prev) { (Some(a), Some(b)) => a > b, _ => false };
    let dist_ma250 = ma250.filter(|&m| m > 0.0).map(|m| (price / m - 1.0) * 100.0);
    let trend_loose = match (ma60, ma250) {
        (Some(m60), Some(m250)) => price > m60 || m60 > m250,
        (Some(m60), None) => price > m60,
        _ => false,
    };
    let trend_strict = match (ma60, ma250) {
        (Some(m60), Some(m250)) => price > m60 && m60 > m250 && ma250_up,
        _ => false,
    };

    // ---- 底部横盘 / 未走主升 ----
    let win120 = n.min(120);
    let c120 = &closes[n - win120..];
    let gain120 = if win120 > 1 && c120[0] > 0.0 { (price / c120[0] - 1.0) * 100.0 } else { 0.0 };
    let win60 = n.min(60);
    let h60 = max_of(&bars[n - win60..].iter().map(|b| b.high).collect::<Vec<_>>());
    let l60 = min_pos_of(&bars[n - win60..].iter().map(|b| b.low).collect::<Vec<_>>());
    let amp60 = if l60.is_finite() && l60 > 0.0 { (h60 / l60 - 1.0) * 100.0 } else { 999.0 };
    // 横盘天数：从最新往前，收盘价处于近60日 [l60, l60 + (h60-l60)*0.7] 下半区且未出现连板的连续天数
    let mut flat_days = 0usize;
    if l60.is_finite() && h60 > l60 {
        let upper = l60 + (h60 - l60) * 0.7;
        for i in (0..n).rev() {
            if closes[i] >= l60 * 0.98 && closes[i] <= upper && !is_limit_up(bars, i, symbol) {
                flat_days += 1;
            } else { break; }
        }
    }
    let (streak, first_board) = streak_and_first_board(bars, symbol);
    let had_multi_board_120 = {
        let mut hit = false;
        let mut run = 0usize;
        for i in (n - win120)..n {
            if is_limit_up(bars, i, symbol) { run += 1; if run >= 2 { hit = true; break; } }
            else { run = 0; }
        }
        hit
    };
    let base_loose = n >= 120 && gain120 < 30.0
        && dist_ma250.map(|d| d.abs() < 20.0).unwrap_or(false)
        && !had_multi_board_120;
    let base_strict = n >= 120 && amp60 < 20.0
        && dist_ma250.map(|d| d.abs() < 10.0).unwrap_or(false)
        && !had_multi_board_120;

    // ---- 筹码洗净（不看基本面，仅换手率/波动收敛）----
    let turn20: Vec<f64> = bars[n - n.min(20)..].iter().map(|b| b.turn).collect();
    let turn60: Vec<f64> = bars[n - win60..].iter().map(|b| b.turn).collect();
    let avg_turn20 = if turn20.is_empty() { 0.0 } else { turn20.iter().sum::<f64>() / turn20.len() as f64 };
    let avg_turn60 = if turn60.is_empty() { 0.0 } else { turn60.iter().sum::<f64>() / turn60.len() as f64 };
    let chip_clean = avg_turn20 > 0.0
        && avg_turn20 <= 10.0
        && avg_turn20 <= (avg_turn60 * 1.3).max(2.0)
        && !had_multi_board_120;

    // ---- 涨停与连板 / 首板复盘 ----
    let is_zt_today = is_limit_up(bars, last, symbol);
    let is_first_board = is_zt_today && streak == 1;
    let avoid_high = streak >= 2;

    // ---- 缩量回踩不破 5 日线（以最近首板 T0 为基准观察 T+1 / T+2）----
    let mut pull_loose = false;
    let mut pull_strict = false;
    let mut pull_state = "无首板样本".to_string();
    let mut first_board_date = String::new();
    let mut d1 = json!({});
    let mut d2 = json!({});
    if let Some(t0) = first_board {
        first_board_date = bars[t0].date.clone();
        let v0 = vols[t0];
        let t1 = t0 + 1;
        let t2 = t0 + 2;
        if t2 >= n {
            pull_state = format!("首板后第{}天观察中", n - 1 - t0);
        } else {
            let ma5_1 = ma_at(&closes, 5, t1).unwrap_or(0.0);
            let ma5_2 = ma_at(&closes, 5, t2).unwrap_or(0.0);
            let v1 = vols[t1];
            let v2 = vols[t2];
            let c1 = closes[t1];
            let c2 = closes[t2];
            let l1 = bars[t1].low;
            let l2 = bars[t2].low;
            d1 = json!({"日期": bars[t1].date, "量比首板": if v0>0.0 { (v1/v0*100.0).round()/100.0 } else { 0.0 },
                        "收盘": c1, "最低": l1, "MA5": (ma5_1*100.0).round()/100.0});
            d2 = json!({"日期": bars[t2].date, "量比首板": if v0>0.0 { (v2/v0*100.0).round()/100.0 } else { 0.0 },
                        "收盘": c2, "最低": l2, "MA5": (ma5_2*100.0).round()/100.0});
            let loose = v1 < v0 * 0.95 && v2 < v0 * 0.95
                && ma5_1 > 0.0 && c1 >= ma5_1 && ma5_2 > 0.0 && c2 >= ma5_2;
            let strict = v1 > v2 && v2 < v0
                && ma5_1 > 0.0 && l1 >= ma5_1 && ma5_2 > 0.0 && l2 >= ma5_2;
            pull_loose = loose;
            pull_strict = strict;
            pull_state = if strict { "严格缩量回踩达标".into() }
                         else if loose { "宽松缩量回踩达标".into() }
                         else { "未满足缩量回踩".into() };
        }
    }

    let standards_loose = [small_cap, low_price, chip_clean, base_loose].iter().filter(|x| **x).count();
    let standards_strict = [small_cap, low_price, chip_clean, base_strict].iter().filter(|x| **x).count();
    // 第三天低吸窗口：最近首板恰好发生在 T0，且 T+1/T+2 已完成回踩（今天是 T+2，明天 T+3 低吸）
    let buy_loose = first_board == Some(last.saturating_sub(2)) && pull_loose && trend_loose;
    let buy_strict = first_board == Some(last.saturating_sub(2)) && pull_strict && trend_strict;

    let conclusion = if avoid_high {
        format!("⛔ {}连板高位，坚决放弃接力", streak)
    } else if buy_strict {
        "🐉 严格口径：第三天低吸窗口（博弈第四天二板）".into()
    } else if buy_loose {
        "🐉 宽松口径：第三天低吸窗口（博弈第四天二板）".into()
    } else if is_first_board {
        "✅ 首板确认，观察随后两天缩量回踩不破5日线".into()
    } else if let Some(t0) = first_board {
        if last - t0 <= 2 {
            format!("⏳ 首板后第{}天观察中（{}）", last - t0, pull_state)
        } else {
            "— 近两日无有效首板，不进入低吸流程".into()
        }
    } else {
        "— 未出现首板涨停".into()
    };

    let r2 = |x: f64| (x * 100.0).round() / 100.0;
    json!({
        "数据状态": format!("{} 根日K，最新 {}", n, bars[last].date),
        "流通市值(亿)": mcap_yi.map(r2),
        "最新价": r2(price),
        "市值<50亿": small_cap,
        "股价<10元": low_price,
        "筹码洗净": chip_clean,
        "底部横盘_宽松": base_loose,
        "底部横盘_严格": base_strict,
        "横盘天数": flat_days,
        "首板涨停": is_first_board,
        "连板数": streak,
        "最近涨停日": first_board_date,
        "高位接力回避": avoid_high,
        "大周期趋势_宽松": trend_loose,
        "大周期趋势_严格": trend_strict,
        "缩量回踩5日线_宽松": pull_loose,
        "缩量回踩5日线_严格": pull_strict,
        "回踩状态": pull_state,
        "第三天低吸窗口": buy_loose || buy_strict,
        "选妖四标准_宽松": format!("{}/4", standards_loose),
        "选妖四标准_严格": format!("{}/4", standards_strict),
        "战法结论": conclusion,
        "观测明细": {
            "流通股本(亿股)": float_shares.filter(|&s| s > 0.0).map(|s| r2(s / 1e8)),
            "近120日涨幅%": r2(gain120),
            "近60日振幅%": r2(amp60),
            "距MA250%": dist_ma250.map(r2),
            "MA250上行": ma250_up,
            "20日均换手%": r2(avg_turn20),
            "60日均换手%": r2(avg_turn60),
            "近120日出现连板": had_multi_board_120,
            "回踩第1日": d1,
            "回踩第2日": d2,
            "口径说明": "不看基本面(PE/PB/ROE)，仅用换手/波动刻画筹码；宽松=两日量均<首板量且收盘≥MA5、120日涨幅<30%距MA250<20%；严格=逐日缩量且最低≥MA5、60日振幅<20%距MA250<10%"
        }
    })
}

/// 观测条件规则引擎用：判定单条妖股/首板指标条件。
/// 返回与 watch_eval::eval_one 同结构的 {metric, op, note, ok, reason, detail}。
pub fn eval_condition(cond: &Value, bars: &[DailyBar], float_shares: Option<f64>, symbol: &str) -> Value {
    let metric = cond.get("metric").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let op = cond.get("op").and_then(|v| v.as_str()).unwrap_or("").to_lowercase();
    let note = cond.get("note").and_then(|v| v.as_str()).unwrap_or("");
    let mut base = json!({"metric": metric, "op": op, "note": note, "ok": false, "reason": "", "detail": ""});
    if bars.len() < 30 {
        base["reason"] = json!("无K线数据或样本不足");
        return base;
    }
    let o = compute(bars, float_shares, symbol);
    let thr = cond.get("threshold").and_then(|v| v.as_f64()).unwrap_or(50.0);
    let strict = op == "strict" || note.contains("严格");
    let (ok, detail) = match metric.as_str() {
        "mcap_lt" => {
            let m = o.get("流通市值(亿)").and_then(|v| v.as_f64());
            match m {
                Some(v) => (v < thr, format!("流通市值 {:.2}亿 {} {:.0}亿", v, "<", thr)),
                None => (false, "无流通股本数据".into()),
            }
        }
        "price_lt" => {
            let p = o.get("最新价").and_then(|v| v.as_f64()).unwrap_or(0.0);
            (p < thr, format!("最新价 {:.2}元 < {:.0}元", p, thr))
        }
        "chip_clean" => {
            let okv = o["筹码洗净"].as_bool().unwrap_or(false);
            let t20 = o["观测明细"]["20日均换手%"].as_f64().unwrap_or(0.0);
            (okv, format!("筹码洗净={}（20日均换手 {:.2}%，不看基本面）", if okv {"是"} else {"否"}, t20))
        }
        "base_consolidation" => {
            let key = if strict { "底部横盘_严格" } else { "底部横盘_宽松" };
            let okv = o[key].as_bool().unwrap_or(false);
            let d = o["观测明细"].clone();
            let fv = |k: &str| d[k].as_f64().unwrap_or(0.0);
            (okv, format!("底部横盘({})={}（{}日横盘，120日涨幅{:.2}%，距MA250{:.2}%，60日振幅{:.2}%）",
                if strict {"严格"} else {"宽松"}, if okv {"是"} else {"否"},
                o["横盘天数"].as_i64().unwrap_or(0),
                fv("近120日涨幅%"), fv("距MA250%"), fv("近60日振幅%")))
        }
        "first_limit_up" => {
            let okv = o["首板涨停"].as_bool().unwrap_or(false);
            (okv, format!("首板涨停={}（连板{}，最近涨停日{}）",
                if okv {"是"} else {"否"}, o["连板数"], o["最近涨停日"].as_str().unwrap_or("—")))
        }
        "limit_streak" => {
            let s = o["连板数"].as_i64().unwrap_or(0);
            let (okv, word) = match op.as_str() {
                "gte" => (s as f64 >= thr, ">="),
                "lte" => (s as f64 <= thr, "<="),
                _ => (s == thr as i64, "="),
            };
            (okv, format!("连板数 {} {} {:.0}{}", s, word, thr,
                if o["高位接力回避"].as_bool().unwrap_or(false) {"（高位回避）"} else {""}))
        }
        "major_trend" => {
            let key = if strict { "大周期趋势_严格" } else { "大周期趋势_宽松" };
            let okv = o[key].as_bool().unwrap_or(false);
            (okv, format!("大周期趋势({})={}", if strict {"严格"} else {"宽松"}, if okv {"向好"} else {"未向好"}))
        }
        "pullback_ma5" => {
            let key = if strict { "缩量回踩5日线_严格" } else { "缩量回踩5日线_宽松" };
            let okv = o[key].as_bool().unwrap_or(false);
            (okv, format!("缩量回踩不破5日线({})={}（{}）",
                if strict {"严格"} else {"宽松"}, if okv {"是"} else {"否"},
                o["回踩状态"].as_str().unwrap_or("")))
        }
        "yaogu_buy" => {
            let okv = o["第三天低吸窗口"].as_bool().unwrap_or(false);
            (okv, format!("第三天低吸窗口={}（{}）",
                if okv {"是"} else {"否"}, o["战法结论"].as_str().unwrap_or("")))
        }
        "yaogu_avoid" => {
            let okv = o["高位接力回避"].as_bool().unwrap_or(false);
            (okv, format!("高位接力回避={}（连板{}）",
                if okv {"是"} else {"否"}, o["连板数"]))
        }
        _ => {
            base["reason"] = json!(format!("未知妖股观测指标 {}", metric));
            return base;
        }
    };
    base["ok"] = json!(ok);
    base["detail"] = json!(detail);
    if note.is_empty() { base["reason"] = json!(detail.clone()); }
    else { base["reason"] = json!(format!("{}。{}", note, detail)); }
    base
}

/// 是否属于妖股观测指标（供检测链路按需加载完整日K/流通股本）。
pub fn is_yaogu_metric(metric: &str) -> bool {
    matches!(metric.to_lowercase().as_str(),
        "mcap_lt" | "price_lt" | "chip_clean" | "base_consolidation" |
        "first_limit_up" | "limit_streak" | "major_trend" |
        "pullback_ma5" | "yaogu_buy" | "yaogu_avoid")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars(n: usize, price: f64) -> Vec<DailyBar> {
        (0..n).map(|i| DailyBar {
            date: format!("2026-{:02}-{:02}", 1 + i / 28, 1 + i % 28),
            open: price, high: price, low: price, close: price,
            volume: 1000.0, turn: 1.0,
        }).collect()
    }

    #[test]
    fn limit_ratio_by_board() {
        assert_eq!(limit_ratio("000001.SZ"), 0.10);
        assert_eq!(limit_ratio("300750.SZ"), 0.20);
        assert_eq!(limit_ratio("688981.SH"), 0.20);
        assert_eq!(limit_ratio("920087.BJ"), 0.30);
    }

    #[test]
    fn first_board_and_streak() {
        let mut bs = bars(40, 5.0);
        bs[38].close = 5.5; bs[38].high = 5.5;   // +10% 首板
        bs[39].close = 6.05; bs[39].high = 6.05; // +10% 二板
        let (streak, first) = streak_and_first_board(&bs, "000001.SZ");
        assert_eq!(streak, 2);
        assert_eq!(first, Some(38));
    }

    #[test]
    fn compute_small_cap_low_price() {
        let bs = bars(150, 5.0);
        let o = compute(&bs, Some(2e8), "000001.SZ");
        assert_eq!(o["流通市值(亿)"], 10.0);
        assert_eq!(o["市值<50亿"], true);
        assert_eq!(o["股价<10元"], true);
    }
}
