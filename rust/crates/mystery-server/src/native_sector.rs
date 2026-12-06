//! mystery-server::native_sector —— W254 个股详情「一级行业板块/行业趋势」原生兜底。
//!
//! 背景：原版 analyze_one_stock 的 sector 字段取自
//! mystery.adapters.sector.SectorClient.get_industry → db.get_primary_industry
//! （stock_sector_rel.is_primary=1）。生产库绝大多数个股从未回填 is_primary，
//! 导致个股详情「一级行业板块: 未知 / 行业趋势—」。
//!
//! 本模块只读兜底：当 payload.sector.行业名称 为空/「未知」时，
//! 从 stock_sector_rel 的 881（一级行业）/884（细分行业）板块关系实时解析主行业，
//! 用 mystery_core::sector_strength::industry_score 计算行业趋势分（>12.5 向上），
//! 回填 payload.sector，口径与原版 get_industry 完全一致（同一强度函数、同一 0~25 分档）。
//! 不修改生产库、不改原版 payload 其它字段，快照/live 两条路径统一经此 enrich。

use serde_json::{json, Value};

use crate::data::{db_code_of, sector_kline_code, sector_ti_code, RowSet, SqlClient};

/// 行业名称占位（原版 SectorClient.get_industry 缺省）。
const UNKNOWN: &str = "未知";

fn is_unknown(s: &str) -> bool {
    let s = s.trim();
    s.is_empty() || s == UNKNOWN || s == "—" || s == "-"
}

/// 板块代码是否行业类（881 一级行业 / 884 细分行业）。
/// stock_sector_rel 存 `881166.TI` / `884183.TI`；概念类 885/886 不取。
fn is_industry_code(code: &str) -> bool {
    let base = code.split('.').next().unwrap_or("");
    (base.starts_with("881") || base.starts_with("884"))
        && base.len() >= 6
        && base.chars().all(|c| c.is_ascii_digit())
}

/// 行业优先级：881（一级行业）优先于 884（细分行业）。
fn priority(code: &str) -> u8 {
    if code.starts_with("881") { 0 } else if code.starts_with("884") { 1 } else { 9 }
}

/// 兜底解析个股主行业：计算行业趋势分并回填所需数据。
/// W504：`pub(crate)` 供 native_scan 个股实时兜底路径取一级行业 name/score/up
/// 注入 PayloadInput（对齐 Python build_market_context → sector.get_industry 口径）。
pub(crate) fn resolve_primary_industry(sql: &SqlClient, symbol: &str) -> Option<(String, String, f64, bool)> {
    if !sql.enabled() { return None; }

    // W548：优先从「个股主板块归属单表」读取（带 source 标记，通达信优先）。
    // 解耦后切换口径只需改单表 source 或配置，不改本函数签名/调用方。
    let (code, name) = if let Some((sc, nm, _src)) = crate::native_industry::resolve(sql, symbol) {
        (sc, nm)
    } else {
        // 回退：单表未回填时沿用原 stock_sector_rel（881 一级行业优先）。
        let db_code = db_code_of(symbol);
        let rs: RowSet = sql.exec_blocking(
            "SELECT r.sector_code, m.sector_name FROM stock_sector_rel r \
             LEFT JOIN sector_meta m ON m.sector_code=r.sector_code \
             WHERE r.stock_code=? ORDER BY r.is_primary DESC, r.sector_code ASC",
            vec![json!(db_code)],
        ).ok()?;
        let mut best: Option<(String, String, u8)> = None;
        for row in &rs.rows {
            let c = rs.str_at(row, "sector_code").unwrap_or_default();
            let n = rs.str_at(row, "sector_name").unwrap_or_default();
            // 回退路径仍只认 881/884；tdx_ 代码由单表路径提供。
            if !is_industry_code(&c) || is_unknown(&n) { continue; }
            let p = priority(&c);
            if best.as_ref().map(|(_, _, bp)| p < *bp).unwrap_or(true) {
                best = Some((c, n, p));
            }
        }
        let (c, n, _) = best?;
        (c, n)
    };
    if is_unknown(&name) { return None; }

    // 板块 K 线（最近 120 根）算行业趋势分，口径同原版 industry_score。
    // tdx_880xxx 原样保留，881xxx.TI 归一为 ths_881xxx。
    let kl_code = sector_kline_code(&code);
    // 内层按日期倒序取最近 120 根，外层按日期正序恢复时间顺序（industry_score 依赖升序）。
    let bars: RowSet = sql.exec_blocking(
        "SELECT close, amount FROM \
         (SELECT trade_date, close, amount FROM sector_kline WHERE sector_code=? \
          ORDER BY trade_date DESC LIMIT 120) ORDER BY trade_date ASC",
        vec![json!(kl_code)],
    ).ok()?;
    let mut closes = Vec::new();
    let mut amounts = Vec::new();
    for row in &bars.rows {
        if let Some(c) = rs_f64(&bars, row, "close") {
            closes.push(c);
            amounts.push(rs_f64(&bars, row, "amount").unwrap_or(0.0));
        }
    }
    if closes.len() < 20 { return None; }
    let score = mystery_core::sector_strength::industry_score(&closes, &amounts);
    let up = score > 12.5;
    Some((code, name, score, up))
}

fn rs_f64(rs: &RowSet, row: &[Value], key: &str) -> Option<f64> {
    rs.f64_at(row, key)
}

/// 个股详情 sector 字段兜底 enrich（幂等：已有真实行业名则不改）。
/// 返回是否发生了回填。
pub fn enrich(payload: &mut Value, sql: &SqlClient) -> bool {
    let sector = match payload.get("sector") {
        Some(v) if v.is_object() => v.clone(),
        _ => json!({}),
    };
    let name = sector.get("行业名称").and_then(|x| x.as_str()).unwrap_or("");
    if !is_unknown(name) { return false; }
    let symbol = payload.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
    let Some((code, ind_name, score, up)) = resolve_primary_industry(sql, symbol) else {
        return false;
    };
    // W548：tdx_880xxx 原样透出（前端据此直接调 /api/sector/analysis），
    // 同花顺 881xxx.TI 走 sector_ti_code 归一。板块源单独标记，便于前端/后期切换。
    let sector_code = if code.starts_with("tdx_") { code.clone() } else { sector_ti_code(&code) };
    let source = crate::native_industry::resolve(sql, symbol)
        .map(|(_, _, s)| s)
        .unwrap_or_else(|| "ths_881_fallback".to_string());
    payload["sector"] = json!({
        "行业名称": ind_name,
        "行业代码": sector_code,
        "行业趋势分": score,
        "行业趋势": up,
        "板块源": source,
        "来源": "native_fallback",
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn industry_code_and_priority() {
        assert!(is_industry_code("881166.TI"));
        assert!(is_industry_code("884183.TI"));
        assert!(!is_industry_code("885338.TI"));
        assert!(!is_industry_code("886045.TI"));
        assert_eq!(priority("881166.TI"), 0);
        assert_eq!(priority("884183.TI"), 1);
    }

    #[test]
    fn unknown_names() {
        assert!(is_unknown(""));
        assert!(is_unknown("未知"));
        assert!(is_unknown("—"));
        assert!(!is_unknown("军工装备"));
    }

    #[test]
    fn enrich_skips_known_industry() {
        let sql = SqlClient::from_env();
        let mut payload = json!({"symbol":"600519.SH","sector":{"行业名称":"白酒","行业趋势分":20,"行业趋势":true}});
        assert_eq!(enrich(&mut payload, &sql), false);
        assert_eq!(payload["sector"]["行业名称"], "白酒");
    }
}
