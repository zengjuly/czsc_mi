//! mystery-server::native_industry —— 个股主板块归属单表 + 板块划分源解耦（W548）。
//!
//! 背景：原有个股详情「一级行业板块」取自 stock_sector_rel（同花顺 881/884），
//! 与日报/板块强度表/个股详情已统一的「通达信经典二级 56 行业」口径不一致；
//! 且归属关系与 stock_sector_rel 混存，无法标记板块划分源、难以切换。
//!
//! 本模块提供独立单表 `stock_primary_industry`（code → 主板块 + source 标记）：
//!   - source='tdx_classic_56'：通达信经典二级行业（首选，与全站口径一致）
//!   - source='ths_881'       ：同花顺一级行业（回退/对照）
//! 读取入口按可配置 source 优先级选择，后期切换口径只改配置、不改调用方。
//!
//! 不改动 stock_sector_rel / tdx_industry_member 原表；本表是可重建的派生单表。

use serde_json::{json, Value};

use crate::data::{db_code_of, RowSet, SqlClient};
use crate::tdx_industries;

/// 首选板块划分源（与全站日报/强度表口径一致）。
pub const SOURCE_TDX: &str = "tdx_classic_56";
/// 回退板块划分源（同花顺 881 一级行业）。
pub const SOURCE_THS: &str = "ths_881";

/// 建表（幂等）。放在派生单表，不污染原表。
pub fn ensure_table(sql: &SqlClient) -> Result<(), String> {
    sql.exec_blocking(
        "CREATE TABLE IF NOT EXISTS stock_primary_industry (
            code        TEXT PRIMARY KEY,
            sector_code TEXT NOT NULL,
            sector_name TEXT,
            source      TEXT NOT NULL,
            updated_at  TEXT
         )",
        vec![],
    )?;
    sql.exec_blocking(
        "CREATE INDEX IF NOT EXISTS idx_spi_source ON stock_primary_industry(source)",
        vec![],
    )?;
    Ok(())
}

/// 从 tdx_industry_member + 通达信 56 清单回填通达信主板块。
///
/// 一只股票可能落在多个 880 板块；取清单内（经典 56）且代码最小者为主板块，
/// 保证确定性与可复现。返回写入条数。
pub fn backfill_tdx(sql: &SqlClient) -> Result<usize, String> {
    ensure_table(sql)?;
    // 清单 code(6位) → name。仅经典 56 内的 880 板块参与。
    let manifest: Vec<(String, String)> = tdx_industries::list()
        .iter()
        .map(|(name, code, _)| (format!("tdx_{}", code), name.to_string()))
        .collect();

    let rs: RowSet = sql.exec_blocking(
        "SELECT sector_code, stock_code FROM tdx_industry_member \
         WHERE sector_code LIKE 'tdx_880%' ORDER BY stock_code, sector_code",
        vec![],
    )?;
    let mut rows: Vec<(String, String, String)> = Vec::new(); // (code, sector_code, name)
    let mut last_code = String::new();
    for r in &rs.rows {
        let sc = rs.str_at(r, "sector_code").unwrap_or_default();
        let code = rs.str_at(r, "stock_code").unwrap_or_default();
        if code.is_empty() || sc.is_empty() { continue; }
        // 仅取清单内行业；每只股票取代码最小（首个）为主板块。
        if !manifest.iter().any(|(c, _)| c == &sc) { continue; }
        if code == last_code { continue; }
        let name = manifest.iter().find(|(c, _)| c == &sc)
            .map(|(_, n)| n.clone()).unwrap_or_default();
        rows.push((code.clone(), sc.clone(), name));
        last_code = code;
    }

    let now = crate::data::local_iso_now();
    // 分批 upsert，避免单条 SQL 过长。
    for chunk in rows.chunks(200) {
        let mut values: Vec<String> = Vec::with_capacity(chunk.len());
        let mut params: Vec<Value> = Vec::with_capacity(chunk.len() * 5);
        for (code, sc, name) in chunk {
            values.push("(?,?,?,?,?)".to_string());
            params.extend([
                json!(code), json!(sc), json!(name),
                json!(SOURCE_TDX), json!(now.clone()),
            ]);
        }
        let stmt = format!(
            "INSERT OR REPLACE INTO stock_primary_industry \
             (code, sector_code, sector_name, source, updated_at) VALUES {}",
            values.join(",")
        );
        sql.exec_blocking(&stmt, params)?;
    }
    Ok(rows.len())
}

/// 从 stock_sector_rel（同花顺 881 一级行业）回填回退源。
pub fn backfill_ths(sql: &SqlClient) -> Result<usize, String> {
    ensure_table(sql)?;
    let rs: RowSet = sql.exec_blocking(
        "SELECT r.stock_code AS code, r.sector_code AS sc, m.sector_name AS name \
         FROM stock_sector_rel r LEFT JOIN sector_meta m ON m.sector_code=r.sector_code \
         WHERE r.sector_code LIKE '881%' AND r.is_primary=1 \
         ORDER BY r.stock_code, r.sector_code",
        vec![],
    )?;
    let now = crate::data::local_iso_now();
    let mut n = 0usize;
    let mut seen = std::collections::HashSet::new();
    for r in &rs.rows {
        let code = rs.str_at(r, "code").unwrap_or_default();
        let sc = rs.str_at(r, "sc").unwrap_or_default();
        let name = rs.str_at(r, "name").unwrap_or_default();
        if code.is_empty() || sc.is_empty() || name.is_empty() || !seen.insert(code.clone()) {
            continue;
        }
        // 仅在该 code 尚无 tdx 主板块时写入 ths 回退（不覆盖通达信口径）。
        let exists: RowSet = sql.exec_blocking(
            "SELECT 1 FROM stock_primary_industry WHERE code=? AND source=? LIMIT 1",
            vec![json!(code), json!(SOURCE_TDX)],
        )?;
        if !exists.rows.is_empty() { continue; }
        sql.exec_blocking(
            "INSERT OR REPLACE INTO stock_primary_industry \
             (code, sector_code, sector_name, source, updated_at) VALUES (?,?,?,?,?)",
            vec![json!(code), json!(sc), json!(name), json!(SOURCE_THS), json!(now.clone())],
        )?;
        n += 1;
    }
    Ok(n)
}

/// 读取个股主板块：按 source 优先级（tdx_classic_56 > ths_881）返回唯一一条。
/// 返回 (sector_code, sector_name, source)。
///
/// W591：主表无通达信源时（典型：北交所股票在 tdx_industry_member 里被错标为
/// sz./sh. 前缀，backfill 写入主表成为 sz.920xxx，与 db_code_of 的 bj.920xxx
/// 不匹配，只剩 ths 回退源），按裸代码兜底查成员表；命中经典56清单则以 tdx
/// 口径返回，保证扫描表/Excel/个股详情的「所属板块」统一为通达信行业名。
/// 已有 tdx 源的股票直接返回，金标零 diff。
pub fn resolve(sql: &SqlClient, symbol: &str) -> Option<(String, String, String)> {
    if !sql.enabled() { return None; }
    let code = db_code_of(symbol);
    let rs: RowSet = sql.exec_blocking(
        "SELECT sector_code, sector_name, source FROM stock_primary_industry \
         WHERE code=? ORDER BY CASE source WHEN ? THEN 0 WHEN ? THEN 1 ELSE 9 END LIMIT 1",
        vec![json!(code), json!(SOURCE_TDX), json!(SOURCE_THS)],
    ).ok()?;
    let mut primary: Option<(String, String, String)> = None;
    if let Some(r) = rs.rows.first() {
        let sc = rs.str_at(r, "sector_code").unwrap_or_default();
        let name = rs.str_at(r, "sector_name").unwrap_or_default();
        let source = rs.str_at(r, "source").unwrap_or_default();
        if !sc.is_empty() && !name.is_empty() {
            // 已是通达信口径 → 直接返回（沪深绝大多数股票，零回归）
            if source == SOURCE_TDX { return Some((sc, name, source)); }
            primary = Some((sc, name, source));
        }
    }
    // 主表无 tdx 源：按裸代码从成员表兜底解析通达信行业。
    if let Some(hit) = resolve_from_members(sql, &code) { return Some(hit); }
    primary
}

/// 从 tdx_industry_member 按裸代码兜底解析通达信主行业（W591）。
/// 成员表里北交所 920xxx 被错标为 sz./sh. 前缀，故用 substr(stock_code,-6)
/// 做裸代码匹配；仅接受经典56清单内的 tdx_880 板块，取代码最小者为主板块。
fn resolve_from_members(sql: &SqlClient, db_code: &str) -> Option<(String, String, String)> {
    let bare = db_code.rsplit('.').next().unwrap_or(db_code);
    if bare.len() != 6 || !bare.bytes().all(|b| b.is_ascii_digit()) { return None; }
    let rs: RowSet = sql.exec_blocking(
        "SELECT sector_code FROM tdx_industry_member \
         WHERE substr(stock_code,-6)=? AND sector_code LIKE 'tdx_880%' \
         ORDER BY sector_code LIMIT 1",
        vec![json!(bare)],
    ).ok()?;
    let r = rs.rows.first()?;
    let sc = rs.str_at(r, "sector_code").unwrap_or_default(); // tdx_880360
    let code6 = sc.strip_prefix("tdx_").unwrap_or(&sc);
    let (name, _, _) = tdx_industries::list().iter().find(|(_, c, _)| *c == code6)?;
    Some((sc, name.to_string(), SOURCE_TDX.to_string()))
}

/// CLI：回填主板块单表。
///   --cli industry-backfill [--source tdx|ths|all]
pub fn run(args: &[&str]) -> Result<Value, String> {
    let sql = SqlClient::from_env();
    ensure_table(&sql)?;
    let source = args.iter().position(|s| *s == "--source")
        .and_then(|i| args.get(i + 1)).copied().unwrap_or("all");
    let mut out = json!({"ok": true, "source": source});
    match source {
        "tdx" => { out["tdx_rows"] = json!(backfill_tdx(&sql)?); }
        "ths" => { out["ths_rows"] = json!(backfill_ths(&sql)?); }
        _ => {
            out["tdx_rows"] = json!(backfill_tdx(&sql)?);
            out["ths_rows"] = json!(backfill_ths(&sql)?);
        }
    }
    let cnt: RowSet = sql.exec_blocking(
        "SELECT source, COUNT(*) AS n FROM stock_primary_industry GROUP BY source", vec![]
    )?;
    out["by_source"] = json!(cnt.as_items());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_priority_constants() {
        assert_eq!(SOURCE_TDX, "tdx_classic_56");
        assert_eq!(SOURCE_THS, "ths_881");
    }

    #[test]
    fn manifest_covers_600519_sector() {
        // 600519 通达信主板块 tdx_880380 应在清单内
        let hit = tdx_industries::list().iter().any(|(_, c, _)| c == &"880380");
        assert!(hit);
    }
}
