//! W549：港股指数跟踪（用对应 ETF 行情驱动）。
//!
//! 设计要点：
//! - 映射来自 src/hk_index_etfs.json（编译期 include_str!），Python 同步脚本读同一份文件，
//!   避免两处维护；新增指数只改 JSON + 跑 `--cli etf-sync`。
//! - 不在 Rust 侧拉行情：ETF 日 K 仍由外部 Python 工具（tdx-api）同步进 stock_kline_data，
//!   本模块只提供「指数 ↔ ETF」映射与类型判定，供 indices / search / watchlist / watch rules 复用。
//! - ETF 代码统一用 K 线表口径 `sz.159742`；展示名用指数名（恒生科技指数），
//!   同时输出 etf_name 让前端能标注「ETF 跟踪」。

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Mapping {
    pub index_code: String,
    pub index_name: String,
    pub etf_code: String,
    pub etf_name: String,
    pub tdx_code: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct Config {
    #[allow(dead_code)]
    version: u32,
    #[allow(dead_code)]
    note: Option<String>,
    items: Vec<Mapping>,
}

fn config() -> &'static Config {
    static CFG: std::sync::OnceLock<Config> = std::sync::OnceLock::new();
    CFG.get_or_init(|| {
        serde_json::from_str(include_str!("hk_index_etfs.json")).unwrap_or_else(|e| {
            eprintln!("[hk_index] bad hk_index_etfs.json: {}", e);
            Config { version: 0, note: None, items: Vec::new() }
        })
    })
}

/// 启用的港股指数→ETF 映射（静态切片）。
pub fn entries() -> &'static [Mapping] {
    &config().items
}

/// 该代码是否是已配置的跟踪 ETF（sz.159742 / SZ159742 / 159742.SZ 均可）。
pub fn is_tracking_etf(code: &str) -> bool {
    let pure = normalize_pure(code);
    config().items.iter().any(|m| m.enabled && normalize_pure(&m.etf_code) == pure)
}

/// 提取纯数字代码：sz.159742 / 159742.SZ / SZ159742 / 159742 → "159742"。
fn normalize_pure(c: &str) -> String {
    c.trim().chars().filter(|ch| ch.is_ascii_digit()).collect()
}

/// 由 ETF 代码取映射。
pub fn by_etf_code(code: &str) -> Option<&'static Mapping> {
    let pure = normalize_pure(code);
    config().items.iter().find(|m| m.enabled && normalize_pure(&m.etf_code) == pure)
}

/// 前端展示名：优先指数名（恒生科技指数），无映射时返回空。
pub fn display_name(code: &str) -> Option<&'static str> {
    by_etf_code(code).map(|m| m.index_name.as_str())
}

/// 供 /api/indices 使用：返回带 ETF 行情的港股指数条目。
/// 只返回在 stock_kline_data 里有日 K 的 ETF（避免列出空行）。
pub async fn index_items(sql: &crate::data::SqlClient) -> Vec<serde_json::Value> {
    use serde_json::json;
    let mut out = Vec::new();
    for m in entries() {
        if !m.enabled { continue; }
        let rs = match sql.query(
            "SELECT k.date, k.close FROM stock_kline_data k \
             JOIN (SELECT MAX(date) AS md FROM stock_kline_data \
                   WHERE code=? AND period='daily') t ON k.date=t.md \
             WHERE k.code=? AND k.period='daily' LIMIT 1",
            vec![json!(m.etf_code), json!(m.etf_code)],
        ).await {
            Ok(v) => v,
            Err(_) => continue,
        };
        let Some(row) = rs.rows.first() else { continue };
        out.push(json!({
            "code": m.etf_code,
            "name": m.index_name,
            "index_code": m.index_code,
            "etf_code": m.etf_code,
            "etf_name": m.etf_name,
            "kind": "hk_index",
            "sec_type": "etf",
            "date": rs.str_at(row, "date").unwrap_or_default(),
            "close": rs.f64_at(row, "close").unwrap_or(0.0),
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_loaded() {
        assert!(entries().len() >= 1);
        let e = entries().iter().find(|m| m.index_code == "HSTECH").expect("HSTECH mapping");
        assert_eq!(e.etf_code, "sz.159742");
        assert_eq!(e.index_name, "恒生科技指数");
    }

    #[test]
    fn recognize_etf_formats() {
        for c in ["sz.159742", "SZ159742", "159742.SZ", "159742"] {
            assert!(is_tracking_etf(c), "{} should be recognized", c);
        }
        assert!(!is_tracking_etf("600519.SH"));
        assert_eq!(display_name("159742.SZ"), Some("恒生科技指数"));
    }
}
