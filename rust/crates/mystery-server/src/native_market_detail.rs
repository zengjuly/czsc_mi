//! mystery-server::native_market_detail —— 指数/板块「研判详情」原生化（W506）。
//!
//! 去除 `market_detail_panel.py` 最后一块活跃业务桥接（`analyze_index` /
//! `analyze_sector`），全部改用 Rust 原生取数 + mystery-core 纯计算：
//!   - 指数：日K/周K 全量 → 年线/MA 排列/涨跌/形态/吸筹（纯价格口径）。
//!   - 板块：板块指数K线全量 → 价格面 + 强度分 + 形态 + 吸筹 + 强相关个股 topN。
//!
//! 字段契约与 Python `index_analysis.py` / `sector_analysis.py` 严格对齐
//! （金标 `fixtures/w506_*.json`，浮点容差 1e-6）。Web 桥接调用 analyze_sector
//! 不传 results，故 related 的 analyzed/score/advice/accumulation_level 恒为
//! false/null/"—"/"—"（无需关联个股 payload）。

use serde_json::{json, Value};

use crate::data::{db_code_of, sector_kline_code, sector_ti_code, RowSet, SqlClient};
use mystery_core::accumulation::{accumulation_label, analyze_accumulation, AccumBar};
use mystery_core::candlestick;
use mystery_core::sector_strength::industry_score;

// ---------------------------------------------------------------------------
// 日期 / 周K重采样（对齐 analyze_payload 私有实现：剔除周末、W-FRI 分组、
// 日期取组内最后交易日；形态用 W-FRI 周五日历日单独改写）。
// ---------------------------------------------------------------------------

fn parse_date(s: &str) -> Option<(i64, i64, i64)> {
    let p: Vec<&str> = s.split('-').collect();
    if p.len() != 3 { return None; }
    Some((p[0].parse().ok()?, p[1].parse().ok()?, p[2].parse().ok()?))
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = m + if m > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(days: i64) -> Option<String> {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    Some(format!("{:04}-{:02}-{:02}", y, m, d))
}

fn week_key(y: i64, m: i64, d: i64) -> i64 {
    let days = days_from_civil(y, m, d);
    // 该周周五的 days 值作 key（与 analyze_payload week_key 同口径：ISO 周序号）。
    (days + 3) / 7
}

/// 日K → 周K（W-FRI 聚合，date 取组内最后交易日；剔除周末）。
#[derive(Debug, Clone, Default)]
struct KBar {
    date: String,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    amount: f64,
}

/// `keep_short=true`（板块 `_weekly_bars`）：保留任意根数的周（只要收盘非 NaN，
/// pandas resample('W-FRI') 行为）；false（指数 `market.fetch_index(1w)` 的
/// resample）：过滤不足 3 根的周。
fn resample_weekly(bars: &[KBar], keep_short: bool) -> Vec<KBar> {
    if bars.is_empty() { return Vec::new(); }
    let mut groups: std::collections::BTreeMap<i64, Vec<&KBar>> = std::collections::BTreeMap::new();
    for b in bars {
        let Some((y, m, d)) = parse_date(&b.date) else { continue };
        let weekday = (days_from_civil(y, m, d) + 3).rem_euclid(7);
        if weekday >= 5 { continue; }
        groups.entry(week_key(y, m, d)).or_default().push(b);
    }
    let total = groups.len();
    let mut out: Vec<KBar> = Vec::new();
    for (idx, (_key, g)) in groups.into_iter().enumerate() {
        if !keep_short && g.len() < 3 && idx + 1 < total { continue; }
        let last = g[g.len() - 1];
        out.push(KBar {
            date: last.date.clone(),
            open: g[0].open,
            high: g.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max),
            low: g.iter().map(|b| b.low).fold(f64::INFINITY, f64::min),
            close: last.close,
            volume: g.iter().map(|b| b.volume).sum(),
            amount: g.iter().map(|b| b.amount).sum(),
        });
    }
    out
}

/// 形态摘要（对齐 Python detect_combo_patterns(lookback=120).summary）。
/// weekly=true 时把 date 改写为 W-FRI 周五日历日（休市也照打）。
fn candle_summary(bars: &[KBar], period: &str) -> String {
    use mystery_core::candlestick::Bar as CBar;
    let mut cb: Vec<CBar> = bars.iter().map(|b| CBar {
        date: b.date.clone(), open: b.open, high: b.high, low: b.low,
        close: b.close, volume: b.volume,
    }).collect();
    if period == "weekly" {
        for c in &mut cb {
            if let Some((y, m, d)) = parse_date(&c.date) {
                let days = days_from_civil(y, m, d);
                let fri = days + (4 - (days + 3).rem_euclid(7));
                if let Some(ds) = civil_from_days(fri) { c.date = ds; }
            }
        }
    }
    let r = candlestick::detect_combo_patterns(&cb, period, None, 120, 2);
    r.get("summary").and_then(|v| v.as_str()).filter(|s| !s.is_empty())
        .unwrap_or("—").to_string()
}

fn to_accum(bars: &[KBar]) -> Vec<AccumBar> {
    bars.iter().map(|b| AccumBar {
        date: b.date.clone(), high: b.high, low: b.low,
        close: b.close, volume: b.volume,
    }).collect()
}

fn py_round(x: f64, n: usize) -> f64 {
    if !x.is_finite() { return x; }
    format!("{:.*}", n, x).parse::<f64>().unwrap_or(x)
}

fn sma_last(closes: &[f64], n: usize) -> Option<f64> {
    if closes.len() < n { return None; }
    Some(py_round(closes[closes.len() - n..].iter().sum::<f64>() / n as f64, 4))
}

fn pct_change(closes: &[f64], n: usize) -> Option<f64> {
    if closes.len() < n + 1 { return None; }
    let base = closes[closes.len() - n - 1];
    if base == 0.0 { return None; }
    Some(py_round((closes[closes.len() - 1] - base) / base * 100.0, 2))
}

fn year_line_state(closes: &[f64]) -> (Option<bool>, Option<f64>) {
    let Some(ma250) = sma_last(closes, 250) else { return (None, None); };
    if ma250 == 0.0 { return (None, None); }
    let close = closes[closes.len() - 1];
    (Some(close > ma250), Some(py_round((close - ma250) / ma250 * 100.0, 2)))
}

fn ma_aligned(closes: &[f64]) -> Option<bool> {
    let (m5, m10, m20, m60) = (sma_last(closes, 5), sma_last(closes, 10),
                               sma_last(closes, 20), sma_last(closes, 60));
    match (m5, m10, m20, m60) {
        (Some(a), Some(b), Some(c), Some(d)) => Some(a >= b && b >= c && c >= d),
        _ => None,
    }
}

/// `_price_view`（sector）/ 指数同口径：年线/MA/涨跌（close round 2）。
fn price_view(closes: &[f64]) -> Value {
    let mut out = json!({
        "close": null, "chg_5d": null, "chg_20d": null,
        "above_year": null, "year_dist_pct": null, "ma_aligned": null,
    });
    let c: Vec<f64> = closes.iter().copied().filter(|x| x.is_finite() && *x > 0.0).collect();
    if c.len() < 6 { return out; }
    out["close"] = json!(py_round(c[c.len() - 1], 2));
    out["chg_5d"] = json!(pct_change(&c, 5));
    out["chg_20d"] = json!(pct_change(&c, 20));
    if c.len() >= 250 {
        let ma250 = c[c.len() - 250..].iter().sum::<f64>() / 250.0;
        if ma250 > 0.0 {
            out["above_year"] = json!(c[c.len() - 1] > ma250);
            out["year_dist_pct"] = json!(py_round((c[c.len() - 1] - ma250) / ma250 * 100.0, 2));
        }
    }
    if c.len() >= 60 {
        let ma5 = c[c.len() - 5..].iter().sum::<f64>() / 5.0;
        let ma10 = c[c.len() - 10..].iter().sum::<f64>() / 10.0;
        let ma20 = c[c.len() - 20..].iter().sum::<f64>() / 20.0;
        let ma60 = c[c.len() - 60..].iter().sum::<f64>() / 60.0;
        out["ma_aligned"] = json!(ma5 >= ma10 && ma10 >= ma20 && ma20 >= ma60);
    }
    out
}

fn rs_bars(rs: &RowSet) -> Vec<KBar> {
    rs.rows.iter().map(|r| KBar {
        date: rs.str_at(r, "date").or_else(|| rs.str_at(r, "trade_date")).unwrap_or_default(),
        open: rs.f64_at(r, "open").unwrap_or(0.0),
        high: rs.f64_at(r, "high").unwrap_or(0.0),
        low: rs.f64_at(r, "low").unwrap_or(0.0),
        close: rs.f64_at(r, "close").unwrap_or(0.0),
        volume: rs.f64_at(r, "volume").unwrap_or(0.0),
        amount: rs.f64_at(r, "amount").unwrap_or(0.0),
    }).collect()
}

/// 指数研判（对齐 analyze_index）：纯价格 + 形态 + 吸筹。
/// 全量日K（覆盖 250 年线 + 120 形态）；周K由日K W-FRI 重采样。
pub fn analyze_index_native(sql: &SqlClient, code: &str, name: &str) -> Value {
    let base = json!({
        "name": name, "code": code, "date": "", "close": null,
        "chg_5d": null, "chg_20d": null, "above_year": null,
        "year_dist_pct": null, "ma_aligned": null,
        "candle_daily": "—", "candle_weekly": "—",
        "accumulation": null, "accumulation_level": "—",
        "has_data": false,
    });
    let dbc = db_code_of(code);
    let rs = match sql.exec_blocking(
        "SELECT date, open, high, low, close, volume FROM stock_kline_data \
         WHERE code=? AND period='daily' ORDER BY date ASC",
        vec![json!(dbc)]) {
        Ok(v) => v, Err(_) => return base,
    };
    let bars = rs_bars(&rs);
    let closes: Vec<f64> = bars.iter().map(|b| b.close).filter(|x| x.is_finite() && *x > 0.0).collect();
    if closes.len() < 6 { return base; }
    let weekly = resample_weekly(&bars, false);
    let (above, dist) = year_line_state(&closes);
    let acc = analyze_accumulation(&to_accum(&bars), "daily", 120, None, None, None, name);
    let mut out = base;
    out["date"] = json!(bars.last().map(|b| b.date.chars().take(10).collect::<String>()).unwrap_or_default());
    out["close"] = json!(py_round(closes[closes.len() - 1], 2));
    out["chg_5d"] = json!(pct_change(&closes, 5));
    out["chg_20d"] = json!(pct_change(&closes, 20));
    out["above_year"] = json!(above);
    out["year_dist_pct"] = json!(dist);
    out["ma_aligned"] = json!(ma_aligned(&closes));
    out["candle_daily"] = json!(candle_summary(&bars, "daily"));
    out["candle_weekly"] = json!(if weekly.is_empty() { "—".to_string() } else { candle_summary(&weekly, "weekly") });
    out["accumulation"] = acc.clone();
    out["accumulation_level"] = json!(accumulation_label(&acc));
    out["has_data"] = json!(true);
    out
}

/// W591：扫描表/Excel「指数研判」列个股行的大盘研判兜底。
/// 取上证指数（sh.000001）的研判，返回可供 index_analysis_cell 渲染的对象
/// （含 above_year / year_dist_pct / ma_aligned）。无数据时返回 Null。
pub fn market_judge_value(sql: &SqlClient) -> Value {
    let d = analyze_index_native(sql, "sh.000001", "上证指数");
    if !d.get("has_data").and_then(|v| v.as_bool()).unwrap_or(false) {
        return Value::Null;
    }
    json!({
        "above_year": d.get("above_year").cloned().unwrap_or(Value::Null),
        "year_dist_pct": d.get("year_dist_pct").cloned().unwrap_or(Value::Null),
        "ma_aligned": d.get("ma_aligned").cloned().unwrap_or(Value::Null),
    })
}

/// Pearson 相关系数（对齐 numpy.corrcoef）。
fn pearson(a: &[f64], b: &[f64]) -> Option<f64> {
    if a.len() != b.len() || a.len() < 15 { return None; }
    let n = a.len() as f64;
    let ma = a.iter().sum::<f64>() / n;
    let mb = b.iter().sum::<f64>() / n;
    let mut cov = 0.0; let mut va = 0.0; let mut vb = 0.0;
    for i in 0..a.len() {
        let da = a[i] - ma; let db = b[i] - mb;
        cov += da * db; va += da * da; vb += db * db;
    }
    if va <= 0.0 || vb <= 0.0 { return None; }
    let r = cov / (va.sqrt() * vb.sqrt());
    if r.is_finite() { Some(r) } else { None }
}

/// 强相关个股（对齐 `_related_stocks`）：板块指数日收益率 vs 成分股近 N 日收益率。
/// Web 桥接无 results，关联字段恒 false/null/"—"。
fn related_stocks(sql: &SqlClient, sector_ths: &str, closes: &[f64], dates: &[String],
                  top_n: usize, corr_window: usize) -> Vec<Value> {
    const CORR_MAX_STOCKS: usize = 250;
    if closes.len() < 16 { return Vec::new(); }
    // 板块日收益率（pct_change）→ 取尾部 corr_window 个，带日期。
    let mut ret_dates: Vec<String> = Vec::new();
    let mut ret_vals: Vec<f64> = Vec::new();
    for i in 1..closes.len() {
        if closes[i - 1] != 0.0 {
            ret_dates.push(dates.get(i).cloned().unwrap_or_default());
            ret_vals.push(closes[i] / closes[i - 1] - 1.0);
        }
    }
    let start = ret_dates.len().saturating_sub(15.max(corr_window));
    let rd = &ret_dates[start..];
    let rv = &ret_vals[start..];
    if rd.len() < 15 { return Vec::new(); }
    let min_date = rd.iter().min().cloned().unwrap_or_default();

    // W536：通达信行业（tdx_880xxx）走独立成分表 tdx_industry_member；
    // 同花顺（ths_/880xxx.TI）保持原 stock_sector_rel 路径，两体系严格隔离。
    let (query, qparam) = if sector_ths.starts_with("tdx_") {
        ("SELECT stock_code FROM tdx_industry_member WHERE sector_code=? \
          ORDER BY stock_code LIMIT ?".to_string(), sector_ths.to_string())
    } else {
        ("SELECT stock_code FROM stock_sector_rel WHERE sector_code=? \
          ORDER BY is_primary DESC LIMIT ?".to_string(), sector_ti_code(sector_ths))
    };
    let rel = match sql.exec_blocking(&query,
        vec![json!(qparam), json!(CORR_MAX_STOCKS)]) {
        Ok(v) => v, Err(_) => return Vec::new(),
    };
    let codes: Vec<String> = rel.rows.iter()
        .filter_map(|r| rel.str_at(r, "stock_code")).collect();
    if codes.is_empty() { return Vec::new(); }

    // 成分股近 N 日收盘价（date >= min_date）。
    let ph = codes.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let mut params: Vec<Value> = vec![json!(min_date)];
    params.extend(codes.iter().map(|c| json!(c)));
    let krs = match sql.exec_blocking(
        &format!("SELECT code, date, close FROM stock_kline_data \
                  WHERE period='daily' AND date>=? AND code IN ({})", ph), params) {
        Ok(v) => v, Err(_) => return Vec::new(),
    };
    let mut frame: std::collections::HashMap<String, std::collections::HashMap<String, f64>> =
        std::collections::HashMap::new();
    for r in &krs.rows {
        if let (Some(c), Some(d), Some(px)) = (krs.str_at(r, "code"), krs.str_at(r, "date"), krs.f64_at(r, "close")) {
            if px > 0.0 { frame.entry(c).or_default().insert(d.chars().take(10).collect(), px); }
        }
    }
    // 名称表。
    let mut names: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    if let Ok(nrs) = sql.exec_blocking("SELECT code, code_name FROM stock_industry_info", vec![]) {
        for r in &nrs.rows {
            if let (Some(c), Some(n)) = (nrs.str_at(r, "code"), nrs.str_at(r, "code_name")) {
                names.insert(c, n);
            }
        }
    }

    let mut scored: Vec<(String, String, f64)> = Vec::new();
    for (code, series) in &frame {
        let mut sv = Vec::new(); let mut sr = Vec::new();
        for (d, px) in series {
            if let Some(idx) = rd.iter().position(|x| x == d) {
                sv.push(*px); sr.push(rv[idx]);
            }
        }
        if let Some(corr) = pearson(&sv, &sr) {
            scored.push((code.clone(), names.get(code).cloned().unwrap_or_default(), py_round(corr, 3)));
        }
    }
    // corr 相等时按 code 字典序兜底，保证排序确定性（与 Python 对拍一致）。
    scored.sort_by(|a, b| {
        b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });
    scored.truncate(top_n.max(1));
    scored.into_iter().map(|(code, nm, corr)| json!({
        "symbol": code,
        "name": nm,
        "corr": corr,
        "analyzed": false,
        "score": Value::Null,
        "advice": "—",
        "accumulation_level": "—",
    })).collect()
}

/// 板块研判（对齐 analyze_sector）：价格面 + 强度分 + 形态 + 吸筹 + 强相关个股。
pub fn analyze_sector_native(sql: &SqlClient, code: &str, name: &str,
                             top_n: usize, corr_window: usize) -> Value {
    let c = sector_kline_code(code);
    let label = if name.is_empty() { c.clone() } else { name.to_string() };
    let base = json!({
        "name": label, "code": c, "date": "", "close": null,
        "chg_5d": null, "chg_20d": null, "above_year": null,
        "year_dist_pct": null, "ma_aligned": null,
        "strength_score": null, "strength_up": null,
        "candle_daily": "—", "candle_weekly": "—",
        "accumulation": null, "accumulation_level": "—",
        "related": [], "has_data": false,
    });
    // 名称兜底：从 sector_kline 取最新 sector_name。
    let name_final = if name.is_empty() {
        match sql.exec_blocking(
            "SELECT sector_name FROM sector_kline WHERE sector_code=? \
             ORDER BY trade_date DESC LIMIT 1", vec![json!(c.clone())]) {
            Ok(v) => v.rows.first().and_then(|r| v.str_at(r, "sector_name"))
                .filter(|s| !s.is_empty()).unwrap_or_else(|| c.clone()),
            Err(_) => c.clone(),
        }
    } else { name.to_string() };

    let rs = match sql.exec_blocking(
        "SELECT trade_date, open, high, low, close, volume, amount \
         FROM sector_kline WHERE sector_code=? ORDER BY trade_date ASC",
        vec![json!(c.clone())]) {
        Ok(v) => v, Err(_) => return base,
    };
    let bars = rs_bars(&rs);
    let closes: Vec<f64> = bars.iter().map(|b| b.close).filter(|x| x.is_finite() && *x > 0.0).collect();
    if closes.len() < 30 { return base; }
    let pv = price_view(&closes);
    let weekly = resample_weekly(&bars, true);
    // 强度分：收盘/成交额按同一行对齐（dropna）后取尾 60。
    let mut aligned: Vec<(f64, f64)> = bars.iter()
        .filter(|b| b.close > 0.0 && b.amount > 0.0 && b.close.is_finite() && b.amount.is_finite())
        .map(|b| (b.close, b.amount)).collect();
    if aligned.len() > 60 { aligned.drain(..aligned.len() - 60); }
    let (sc, sa): (Vec<f64>, Vec<f64>) = if aligned.len() >= 20 {
        (aligned.iter().map(|x| x.0).collect(), aligned.iter().map(|x| x.1).collect())
    } else { (vec![], vec![]) };
    let score = industry_score(&sc, &sa);
    let acc = analyze_accumulation(&to_accum(&bars), "daily", 120, None, None, None, &name_final);
    let dates: Vec<String> = bars.iter().map(|b| b.date.chars().take(10).collect()).collect();
    let related = related_stocks(sql, &c, &closes, &dates, top_n, corr_window);

    let mut out = base;
    out["name"] = json!(name_final);
    out["date"] = json!(bars.last().map(|b| b.date.chars().take(10).collect::<String>()).unwrap_or_default());
    out["close"] = pv["close"].clone();
    out["chg_5d"] = pv["chg_5d"].clone();
    out["chg_20d"] = pv["chg_20d"].clone();
    out["above_year"] = pv["above_year"].clone();
    out["year_dist_pct"] = pv["year_dist_pct"].clone();
    out["ma_aligned"] = pv["ma_aligned"].clone();
    out["strength_score"] = json!(py_round(score, 2));
    out["strength_up"] = json!(score > 12.5);
    out["candle_daily"] = json!(candle_summary(&bars, "daily"));
    out["candle_weekly"] = json!(if weekly.is_empty() { "—".to_string() } else { candle_summary(&weekly, "weekly") });
    out["accumulation"] = acc.clone();
    out["accumulation_level"] = json!(accumulation_label(&acc));
    out["related"] = json!(related);
    out["has_data"] = json!(true);
    out
}

/// 统一入口：kind=index|sector → {ok, kind, code, data}。
pub fn market_detail(sql: &SqlClient, kind: &str, code: &str, name: &str) -> Value {
    let code = {
        let parts: Vec<&str> = code.split('.').collect();
        if parts.len() == 2 && matches!(parts[0].to_ascii_lowercase().as_str(), "sh" | "sz" | "bj")
            && parts[1].chars().all(|c| c.is_ascii_digit()) {
            format!("{}.{}", parts[1], parts[0].to_ascii_uppercase())
        } else { code.to_string() }
    };
    let data = if kind == "index" {
        analyze_index_native(sql, &code, name)
    } else {
        analyze_sector_native(sql, &code, name, 8, 60)
    };
    let has = data.get("has_data").and_then(|v| v.as_bool()).unwrap_or(false);
    json!({
        "ok": has,
        "kind": kind,
        "code": code,
        "data": data,
    })
}
