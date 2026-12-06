//! W546：流动性清扫+结构突破+回踩确认 —— CLI 编排层。
//!
//! 核心算法在 mystery-core::liquidity_structure（纯函数）。本模块负责：
//!   读真实日K → 转 Bar → 调核心检测/评分/回测 → 输出 JSON。
//!
//! CLI 用法：
//!   mystery-server --cli liquidity --code 002286.SZ [--style balanced] [--days 200] [--visual] [--backtest]
//!   mystery-server --cli liquidity --watchlist [--style balanced] [--min-grade B] [--limit 20]
//!
//! 环境变量（可选）：MYSTERY_LIQUIDITY_STYLE / MYSTERY_LIQUIDITY_MIN_SCORE / MYSTERY_LIQUIDITY_MIN_RR

use serde_json::{json, Value};

use crate::data::{db_code_of, RowSet, SqlClient};
use mystery_core::liquidity_structure as ls;

fn arg<'a>(args: &'a [&'a str], key: &str) -> Option<&'a str> {
    args.iter()
        .position(|s| *s == key)
        .and_then(|i| args.get(i + 1))
        .copied()
}
fn has_flag(args: &[&str], flag: &str) -> bool {
    args.iter().any(|s| *s == flag)
}

fn f64_at(rs: &RowSet, row: &[Value], key: &str) -> f64 {
    rs.f64_at(row, key).unwrap_or(0.0)
}

/// 读单只股票日K → liquidity_structure::Bar
fn load_bars(sql: &SqlClient, symbol: &str, days: usize) -> Result<Vec<ls::Bar>, String> {
    let dbc = db_code_of(symbol);
    let rs = sql.exec_blocking(
        "SELECT date, open, high, low, close, volume FROM stock_kline_data \
         WHERE code=? AND period='daily' ORDER BY date DESC LIMIT ?",
        vec![json!(dbc), json!(days as i64)],
    )?;
    let mut bars: Vec<ls::Bar> = rs
        .rows
        .iter()
        .map(|r| ls::Bar {
            date: rs.str_at(r, "date").unwrap_or_default().chars().take(10).collect(),
            open: f64_at(&rs, r, "open"),
            high: f64_at(&rs, r, "high"),
            low: f64_at(&rs, r, "low"),
            close: f64_at(&rs, r, "close"),
            volume: f64_at(&rs, r, "volume"),
        })
        .filter(|b| b.close > 0.0 && b.high >= b.low)
        .collect();
    bars.reverse(); // 升序：时间从早到晚
    Ok(bars)
}

fn detect_one(
    bars: &[ls::Bar],
    style: &str,
    visual: bool,
    min_rr: Option<f64>,
    min_score: Option<f64>,
    raw: bool,
) -> Option<Value> {
    let mut params = ls::StrategyParams::by_style(style);
    if let Some(rr) = min_rr {
        params.min_rr = Some(rr);
    }
    if let Some(ms) = min_score {
        params.min_score = ms;
    }
    // raw=true 绕过 min_rr/min_score 过滤，仅验证核心形态识别（诊断用）。
    let mut sig = if raw {
        ls::detect_liquidity_structure_buy(
            bars,
            params.lookback,
            params.swing_n,
            params.max_sweep_bars,
            params.atr_period,
            params.atr_multiplier,
            params.require_volume,
            None,
        )?
    } else {
        ls::detect_with_params(bars, &params)?
    };
    if visual && sig.get("visual").is_none() {
        let v = ls::build_visual_markers(bars, &sig);
        if let Some(obj) = sig.as_object_mut() {
            obj.insert("visual".to_string(), v);
        }
    }
    Some(sig)
}

/// CLI 入口：由 native_cli_orch::run 分发。
pub fn run(args: &[&str]) -> Result<Value, String> {
    if args.is_empty() {
        return Err("liquidity 需要 --code SYMBOL 或 --watchlist".into());
    }
    let style = arg(args, "--style").unwrap_or("balanced");
    let days = arg(args, "--days").and_then(|s| s.parse::<usize>().ok()).unwrap_or(220);
    let visual = has_flag(args, "--visual");
    let backtest = has_flag(args, "--backtest");
    let min_grade = arg(args, "--min-grade").unwrap_or("");
    let min_rr = arg(args, "--min-rr").and_then(|s| s.parse::<f64>().ok());
    let min_score = arg(args, "--min-score").and_then(|s| s.parse::<f64>().ok());
    let raw = has_flag(args, "--raw");
    let limit = arg(args, "--limit").and_then(|s| s.parse::<usize>().ok()).unwrap_or(20);

    let sql = SqlClient::from_env();

    // 单只模式
    if let Some(code) = arg(args, "--code") {
        let symbol = if code.contains('.') {
            code.to_string()
        } else {
            // 6 位裸代码：0/3 开头按深市，6 开头按沪市
            if code.starts_with('6') {
                format!("{}.SH", code)
            } else {
                format!("{}.SZ", code)
            }
        };
        let bars = load_bars(&sql, &symbol, days)?;
        if bars.len() < 40 {
            return Ok(json!({
                "ok": false, "code": symbol, "n_bars": bars.len(),
                "note": "K线不足40根，无法检测"
            }));
        }
        let signal = detect_one(&bars, style, visual, min_rr, min_score, raw);
        let mut out = json!({
            "ok": true,
            "type": "liquidity_structure",
            "code": symbol,
            "style": style,
            "n_bars": bars.len(),
            "last_date": bars.last().map(|b| b.date.as_str()).unwrap_or(""),
            "signal": signal,
        });
        if backtest {
            let stats = ls::run_backtest(&bars, 120, 20);
            out["backtest"] = json!({
                "total_trades": stats.total_trades,
                "win_rate": (stats.win_rate * 10.0).round() / 10.0,
                "avg_pnl": (stats.avg_pnl * 100.0).round() / 100.0,
                "profit_factor": (stats.profit_factor * 100.0).round() / 100.0,
                "report": ls::backtest_report(&stats),
            });
        }
        return Ok(out);
    }

    // 自选股/多只模式
    if has_flag(args, "--watchlist") {
        // 读 watchlist.json（沿用 MYSTERY_WATCHLIST 环境变量）
        let wl_path = std::env::var("MYSTERY_WATCHLIST")
            .unwrap_or_else(|_| "/home/ubuntu/stock/mystery-runtime/data/watchlist.json".into());
        let txt = std::fs::read_to_string(&wl_path)
            .map_err(|e| format!("读取 watchlist 失败: {}", e))?;
        let arr: Value = serde_json::from_str(&txt).map_err(|e| format!("watchlist JSON 解析失败: {}", e))?;
        let items = arr.as_array().cloned().unwrap_or_default();
        let mut signals = Vec::new();
        let mut scanned = 0usize;
        for item in items.iter().take(limit * 3) {
            if signals.len() >= limit {
                break;
            }
            let symbol = item.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
            if symbol.is_empty() {
                continue;
            }
            scanned += 1;
            let bars = match load_bars(&sql, symbol, days) {
                Ok(b) => b,
                Err(_) => continue,
            };
            if bars.len() < 40 {
                continue;
            }
            if let Some(mut sig) = detect_one(&bars, style, false, min_rr, min_score, raw) {
                let grade = sig
                    .get("score")
                    .and_then(|s| s.get("grade"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("D")
                    .to_string();
                let pass = match min_grade {
                    "A" => grade == "A",
                    "B" => grade == "A" || grade == "B",
                    _ => true,
                };
                if !pass {
                    continue;
                }
                if let Some(obj) = sig.as_object_mut() {
                    obj.insert("code".to_string(), json!(symbol));
                    obj.insert(
                        "name".to_string(),
                        json!(item.get("name").and_then(|v| v.as_str()).unwrap_or("")),
                    );
                }
                signals.push(sig);
            }
        }
        signals.sort_by(|a, b| {
            let sa = a.get("score").and_then(|s| s.get("total")).and_then(|v| v.as_f64()).unwrap_or(0.0);
            let sb = b.get("score").and_then(|s| s.get("total")).and_then(|v| v.as_f64()).unwrap_or(0.0);
            sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
        });
        return Ok(json!({
            "ok": true,
            "type": "liquidity_structure_scan",
            "style": style,
            "min_grade": min_grade,
            "scanned": scanned,
            "count": signals.len(),
            "signals": signals,
        }));
    }

    Err("liquidity 参数需 --code SYMBOL 或 --watchlist".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_args() {
        assert!(run(&[]).is_err());
    }

    #[test]
    fn rejects_bad_mode() {
        assert!(run(&["--bogus"]).is_err());
    }
}
