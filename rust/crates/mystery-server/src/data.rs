//! mystery-server::data —— 只读数据访问层（M3）。
//! 通过 SQL-over-HTTP 通道（Python sql_server.py）读真实 SQLite 主库，
//! 不直连 DB、不写库。用 std::net::TcpStream 手写极简 HTTP/1.1 POST，
//! 零新增第三方依赖（通道为本机/内网明文 HTTP）。

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

#[derive(Clone)]
pub struct SqlClient {
    host: String,
    port: u16,
    path: String,
    token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SqlResp {
    ok: bool,
    #[serde(default)]
    columns: Vec<String>,
    #[serde(default)]
    rows: Vec<Vec<serde_json::Value>>,
    #[serde(default)]
    rowcount: i64,
    #[serde(default)]
    lastrowid: i64,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
pub struct RowSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub rowcount: i64,
    pub lastrowid: i64,
}

impl RowSet {
    fn cell<'a>(&'a self, row: &'a [serde_json::Value], key: &str) -> Option<&'a serde_json::Value> {
        self.columns.iter().position(|c| c == key).and_then(|i| row.get(i))
    }
    pub fn f64_at(&self, row: &[serde_json::Value], key: &str) -> Option<f64> {
        self.cell(row, key).and_then(|v| v.as_f64())
    }
    pub fn str_at(&self, row: &[serde_json::Value], key: &str) -> Option<String> {
        self.cell(row, key).and_then(|v| v.as_str()).map(|s| s.to_string())
    }

    /// 把每一行转成 JSON 对象；SQLite json_extract 返回的对象/数组是文本，这里尝试还原。
    pub fn as_items(&self) -> Vec<serde_json::Value> {
        self.rows.iter().map(|row| {
            let mut m = serde_json::Map::new();
            for (i, col) in self.columns.iter().enumerate() {
                if let Some(v) = row.get(i) {
                    let parsed = match v {
                        serde_json::Value::String(s)
                            if s.starts_with('{') || s.starts_with('[') =>
                        {
                            serde_json::from_str(s).unwrap_or_else(|_| v.clone())
                        }
                        _ => v.clone(),
                    };
                    m.insert(col.clone(), parsed);
                }
            }
            serde_json::Value::Object(m)
        }).collect()
    }
}

/// W572：内部代码格式互转：600519.SH → sh.600519（库内格式）。
/// 委托给 mystery_core::canonical_code（唯一真相源），行为与旧实现逐条等价。
/// 已是库内格式 sh.600519 时原样返回（点号后是数字，不是交易所）。
pub fn db_code_of(symbol: &str) -> String {
    let s = symbol.trim();
    // 兼容旧行为：纯6位且无点号、无交易所前缀时原样返回（部分旧调用传裸代码）。
    if !s.contains('.') && s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()) {
        return s.to_string();
    }
    match mystery_core::canonical_code::CanonicalCode::parse(s, None) {
        Ok(c) => c.to_db(),
        // 非证券码（前端偶传的中文/占位符等）原样返回，保持旧行为
        Err(_) => s.to_string(),
    }
}

/// W572：展示/业务代码 → macd_state 存储格式（600519.SH / 000001.SH / 513130.SH）。
/// 委托给 CanonicalCode.to_macd：库内 sh.000001 → 000001.SH；纯6位指数/ETF按段补交易所。
/// 供 stock_detail_handler 查分钟 MACD 时归一 code（前端指数传 sh.000001、ETF 传 513130）。
pub fn display_code_of(symbol: &str) -> String {
    let s = symbol.trim();
    match mystery_core::canonical_code::CanonicalCode::parse(s, None) {
        Ok(c) => c.to_macd(),
        Err(_) => s.to_string(),
    }
}

#[cfg(test)]
mod w568_display_code_tests {
    use super::*;
    #[test]
    fn display_code_of_variants() {
        assert_eq!(display_code_of("sh.000001"), "000001.SH");
        assert_eq!(display_code_of("sz.399001"), "399001.SZ");
        assert_eq!(display_code_of("513130"), "513130.SH");
        assert_eq!(display_code_of("159742"), "159742.SZ");
        assert_eq!(display_code_of("600519.SH"), "600519.SH");
        assert_eq!(display_code_of("sh.600519"), "600519.SH");
    }
}

/// 板块代码 → sector_kline 存储格式（对齐 Python get_sector_kline）。
/// W262 旧口径：tdx_880xxx 原样保留；其它归 ths_。
/// W572：保持旧口径零回归（生产库仅存 tdx_ 与 ths_ 两类，故等价于 canonical.to_db），
/// 归一逻辑可通过 sector_canonical_key 显式获取。
pub fn sector_kline_code(sector_code: &str) -> String {
    use mystery_core::canonical_code::{CanonicalCode, CodeKind};
    let s = sector_code.trim();
    // 旧口径：tdx_/ths_ 前缀原样保留——与 canonical.to_db 对已知前缀完全一致
    if s.starts_with("ths_") || s.starts_with("tdx_") {
        return s.to_string();
    }
    // 裸 881/884/885/886/887.TI / 数字 → canonical 判定体系后给库内格式
    match CanonicalCode::parse(s, Some(CodeKind::Sector)) {
        Ok(c) => c.to_db(),
        Err(_) => format!("ths_{}", s.split('.').next().unwrap_or(s)),
    }
}

/// 板块代码 → stock_sector_rel 存储格式 885863.TI（对齐 Python _norm_sector_ti）。
/// W572：tdx_880xxx 不含 .TI（通达信成分表用 tdx_ 前缀），保持旧口径原样。
pub fn sector_ti_code(sector_code: &str) -> String {
    use mystery_core::canonical_code::{CanonicalCode, CodeKind};
    let s = sector_code.trim();
    if s.starts_with("tdx_") { return s.to_string(); }
    match CanonicalCode::parse(s, Some(CodeKind::Sector)) {
        Ok(c) => {
            let ti = c.to_ths();
            // 旧行为：已带 .TI 的点号代码原样返回
            if s.contains('.') { s.to_string() } else { ti }
        }
        Err(_) => {
            let s2 = s.strip_prefix("ths_").unwrap_or(s);
            if s2.contains('.') { s2.to_string() } else { format!("{}.TI", s2) }
        }
    }
}

/// W572：板块编码 → 归一键（SECTOR.SH.TDX.880360 / SECTOR.SH.THS.886015）。
pub fn sector_canonical_key(sector_code: &str) -> Option<String> {
    use mystery_core::canonical_code::{canonical_key, CodeKind};
    canonical_key(sector_code, Some(CodeKind::Sector)).ok()
}

impl SqlClient {
    pub fn from_env() -> Self {
        let url = std::env::var("MYSTERY_SQL_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:18610/sql".to_string());
        // 解析 http://host:port/path
        let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://")).unwrap_or(&url);
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/sql"),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse().unwrap_or(80)),
            None => (authority.to_string(), 80),
        };
        let token = std::env::var("MYSTERY_SQL_TOKEN").ok().filter(|s| !s.is_empty());
        SqlClient { host, port, path: path.to_string(), token }
    }

    pub fn enabled(&self) -> bool {
        std::env::var("MYSTERY_SQL_ENABLED").map(|v| v == "1").unwrap_or(false)
    }

    pub fn url_display(&self) -> String {
        format!("http://{}:{}{}", self.host, self.port, self.path)
    }

    fn query_blocking(&self, sql: &str, params: Vec<serde_json::Value>) -> Result<RowSet, String> {
        let body = serde_json::json!({ "op": "execute", "sql": sql, "params": params }).to_string();
        let mut stream = TcpStream::connect((self.host.as_str(), self.port))
            .map_err(|e| format!("connect {}:{}: {}", self.host, self.port, e))?;
        stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
        stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
        let token_line = self.token.as_ref().map(|t| format!("X-SQL-Token: {}\r\n", t)).unwrap_or_default();
        let req = format!(
            "POST {} HTTP/1.1\r\nHost: {}:{}\r\nContent-Type: application/json\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.path, self.host, self.port, token_line, body.len(), body
        );
        stream.write_all(req.as_bytes()).map_err(|e| format!("write: {}", e))?;
        stream.flush().ok();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(|e| format!("read: {}", e))?;
        let text = String::from_utf8_lossy(&raw);
        // 分离 header / body
        let body_start = text.find("\r\n\r\n").ok_or_else(|| "no http header".to_string())? + 4;
        let mut body_str = &text[body_start..];
        // 处理 chunked（sql_server 用标准库，通常返回 Content-Length；保险起见支持 chunked）
        if text[..body_start].to_ascii_lowercase().contains("transfer-encoding: chunked") {
            body_str = decode_chunked(body_str)?;
        }
        let resp: SqlResp = serde_json::from_str(body_str.trim())
            .map_err(|e| format!("json: {} | body={}", e, &body_str[..body_str.len().min(200)]))?;
        if !resp.ok {
            return Err(resp.error.unwrap_or_else(|| "sql failed".to_string()));
        }
        Ok(RowSet { columns: resp.columns, rows: resp.rows, rowcount: resp.rowcount, lastrowid: resp.lastrowid })
    }

    /// W233：同步写执行（评论/观测等原生 CRUD 复用，网关 execute 自身 commit）。
    pub fn exec_blocking(&self, sql: &str, params: Vec<serde_json::Value>) -> Result<RowSet, String> {
        self.query_blocking(sql, params)
    }

    pub async fn query(&self, sql: &str, params: Vec<serde_json::Value>) -> Result<RowSet, String> {
        let c = self.clone();
        let sql = sql.to_string();
        tokio::task::spawn_blocking(move || c.query_blocking(&sql, params))
            .await
            .map_err(|e| format!("join: {}", e))?
    }

    /// 8 只宽基指数（对齐原版 index_analysis.MAJOR_INDEXES，W183/W84 口径）。
    /// 限定 code 白名单，避免误返回全市场股票（历史 bug：曾查出 bj.920xxx 等）。
    pub async fn indices(&self) -> Result<RowSet, String> {
        self.query(
            "SELECT k.code, k.date, k.close FROM stock_kline_data k \
             JOIN (SELECT code, MAX(date) AS md FROM stock_kline_data \
                   WHERE period='daily' AND code IN \
                     ('sh.000001','sz.399001','sz.399006','sh.000300', \
                      'sh.000016','sh.000905','sh.000688','sh.000852') \
                   GROUP BY code) t \
             ON k.code=t.code AND k.date=t.md WHERE k.period='daily' ORDER BY k.code",
            vec![],
        ).await
    }

    pub async fn daily_bars(&self, code: &str, n: usize) -> Result<RowSet, String> {
        self.query(
            "SELECT date, open, high, low, close, volume, turn \
             FROM (SELECT date, open, high, low, close, volume, turn \
                   FROM stock_kline_data WHERE code=? AND period='daily' \
                   ORDER BY date DESC LIMIT ?) ORDER BY date ASC",
            vec![serde_json::json!(code), serde_json::json!(n)],
        ).await
    }

    /// 扫描任务列表（最近 n 次）。
    pub async fn scan_jobs(&self, n: usize) -> Result<RowSet, String> {
        self.query(
            "SELECT id, trade_date, started_at, finished_at, n_ok, n_fail, \
             scan_type, scope, universe_n, duration_sec, wave3_enabled, wave3_mode \
             FROM scan_jobs ORDER BY id DESC LIMIT ?",
            vec![serde_json::json!(n)],
        ).await
    }

    /// 某次扫描的结果（只取展示用标量列 + 信号过滤，避免拉全部 payload_json）。
    /// signal: true_resonance / vap_atr / chip_low。
    pub async fn scan_results(
        &self, job_id: i64, signal: Option<&str>, min_score: f64, n: usize,
    ) -> Result<RowSet, String> {
        let mut sql = String::from(
            "SELECT symbol, trade_date, score, true_resonance, vap_atr_break, chip_low, \
             json_extract(payload_json,'$.name') AS name, \
             json_extract(payload_json,'$.price') AS price, \
             json_extract(payload_json,'$.advice') AS advice, \
             json_extract(payload_json,'$.stage') AS stage, \
             json_extract(payload_json,'$.turnover_20') AS turnover_20 \
             FROM scan_results WHERE job_id=? AND score>=?",
        );
        let mut params = vec![serde_json::json!(job_id), serde_json::json!(min_score)];
        match signal {
            Some("true_resonance") => sql.push_str(" AND true_resonance=1"),
            Some("vap_atr") => sql.push_str(" AND vap_atr_break=1"),
            Some("chip_low") => sql.push_str(" AND chip_low=1"),
            _ => {}
        }
        sql.push_str(" ORDER BY score DESC, symbol ASC LIMIT ?");
        params.push(serde_json::json!(n));
        self.query(&sql, params).await
    }

    /// 某次扫描的完整 payload 列表（P0-2 展示表派生用）：symbol + payload_json。
    /// signal 过滤沿用标量表列，min_score 用 score 列；不拉其它列，减轻通道负担。
    pub async fn scan_payloads(
        &self, job_id: i64, signal: Option<&str>, min_score: f64, n: usize,
    ) -> Result<RowSet, String> {
        let mut sql = String::from(
            "SELECT symbol, payload_json FROM scan_results WHERE job_id=? AND score>=?",
        );
        let mut params = vec![serde_json::json!(job_id), serde_json::json!(min_score)];
        match signal {
            Some("true_resonance") => sql.push_str(" AND true_resonance=1"),
            Some("vap_atr") => sql.push_str(" AND vap_atr_break=1"),
            Some("chip_low") => sql.push_str(" AND chip_low=1"),
            _ => {}
        }
        sql.push_str(" ORDER BY score DESC, symbol ASC LIMIT ?");
        params.push(serde_json::json!(n));
        self.query(&sql, params).await
    }

    /// 单条扫描结果的完整 payload（个股详情用）。
    pub async fn scan_payload(&self, job_id: i64, symbol: &str) -> Result<RowSet, String> {
        self.query(
            "SELECT payload_json FROM scan_results WHERE job_id=? AND symbol=? LIMIT 1",
            vec![serde_json::json!(job_id), serde_json::json!(symbol)],
        ).await
    }
    /// P3：取某 symbol 在最新 job 的完整 payload（个股明细用）。
    pub async fn latest_payload(&self, symbol: &str) -> Result<RowSet, String> {
        self.query(
            "SELECT payload_json, job_id, score FROM scan_results WHERE symbol=? \
             ORDER BY job_id DESC LIMIT 1",
            vec![serde_json::json!(symbol)],
        ).await
    }

    /// 板块清单（启用）。与 Python get_sector_meta 口径一致：返回原始列。
    /// 注意 sector_meta 混合 ths_ / .TI 两种 code，补数由前端按需调用 stats 接口。
    /// W255：附带 has_kline 标志（sector_kline 中是否有该板块 ths_<base> 的 K 线）。
    /// 生产库存在有 meta 但无 K 线的板块（如养殖业/化学制品/特钢等 20 个），
    /// 这些板块无法做技术分析，由上层 handler 统一过滤，避免"能搜到却分析不了"。
    pub async fn sectors(&self) -> Result<RowSet, String> {
        self.query(
            "SELECT m.sector_code, m.sector_name, m.parent_type, m.last_sync_date, m.base_code, \
             CASE WHEN EXISTS(SELECT 1 FROM sector_kline k WHERE k.sector_code = 'ths_' || m.base_code) \
                  THEN 1 ELSE 0 END AS has_kline \
             FROM sector_meta m WHERE m.is_active=1 ORDER BY m.sector_code",
            vec![],
        ).await
    }

    /// W263：网络板块信息层（injoyai_tdx 来源，非 tdx_local 本地文件）。
    /// 板块清单：type 2/3=行业、4/5=概念；带成分数，来源标记固定。
    pub async fn tdx_network_sectors(&self, kind: &str) -> Result<RowSet, String> {
        let where_kind = match kind {
            "industry" => "AND m.type IN (2,3)",
            "concept" => "AND m.type IN (4,5)",
            _ => "",
        };
        // 概念板块：members 表计数；行业板块(m.type 2/3)：按 Ref T码前缀从行业归属表计数
        self.query(
            &format!("SELECT m.code AS sector_code, m.name AS sector_name, m.type, m.ref, m.source, \
             CASE WHEN m.type IN (2,3) AND m.ref LIKE 'T%' THEN \
               (SELECT count(*) FROM tdx_stock_industry i WHERE i.source=m.source AND i.tdx_hy LIKE m.ref || '%') \
             ELSE \
               (SELECT count(*) FROM tdx_sector_members s WHERE s.sector_code=m.code AND s.source=m.source) \
             END AS n_stocks \
             FROM tdx_sector_meta m WHERE m.source='injoyai_tdx' {} ORDER BY m.type, m.code", where_kind),
            vec![],
        ).await
    }

    /// W263：网络板块成分股（880 指数码 -> 成分）。
    pub async fn tdx_network_sector_stocks(&self, sector: &str) -> Result<RowSet, String> {
        // 先取板块元信息(type + Ref)，行业板块 type2/3 的 Ref=T码
        let meta = self.query(
            "SELECT type, ref FROM tdx_sector_meta WHERE code=? AND source='injoyai_tdx'",
            vec![serde_json::json!(sector)],
        ).await?;
        let first = meta.as_items().first().cloned().unwrap_or(serde_json::Value::Null);
        let typ = first.get("type").and_then(|v| v.as_i64()).unwrap_or(0);
        let ref_code = first.get("ref").and_then(|v| v.as_str()).unwrap_or("").to_string();

        // 概念/指数板块：members 表有成分
        let by_members = self.query(
            "SELECT s.stock_code, i.tdx_hy, i.sw_hy FROM tdx_sector_members s \
             LEFT JOIN tdx_stock_industry i ON i.code=s.stock_code AND i.source=s.source \
             WHERE s.sector_code=? AND s.source='injoyai_tdx' ORDER BY s.stock_code",
            vec![serde_json::json!(sector)],
        ).await?;
        if by_members.as_items().len() > 0 || (typ != 2 && typ != 3) {
            return Ok(by_members);
        }
        // 行业板块：按 T码前缀(如 T0101)从行业归属反查（煤炭 880301/T0101 = 32 只）
        if ref_code.starts_with('T') {
            return self.query(
                "SELECT code AS stock_code, tdx_hy, sw_hy FROM tdx_stock_industry \
                 WHERE source='injoyai_tdx' AND tdx_hy LIKE ? ORDER BY code",
                vec![serde_json::json!(format!("{}%", ref_code))],
            ).await;
        }
        Ok(by_members)
    }

    /// W263：网络行业归属（个股 6 位码 -> 通达信 T码/申万 X码）。
    pub async fn tdx_network_stock_industry(&self, code: &str) -> Result<RowSet, String> {
        self.query(
            "SELECT code, market, tdx_hy, sw_hy, source FROM tdx_stock_industry              WHERE code=? AND source='injoyai_tdx'",
            vec![serde_json::json!(code)],
        ).await
    }

    /// P1-b：所有板块最近 65 根 K 线（强度表聚合用，一次查询避免 N+1）。
    pub async fn sector_kline_recent(&self) -> Result<RowSet, String> {
        self.query(
            "SELECT sector_code, trade_date, close, amount FROM sector_kline              WHERE trade_date >= (SELECT DISTINCT trade_date FROM sector_kline              ORDER BY trade_date DESC LIMIT 1 OFFSET 65)              ORDER BY sector_code, trade_date",
            vec![],
        ).await
    }

    /// W262：通达信标准行业板块最近 65 根 K 线（tdx_880xxx，source_type=tdx_api）。
    /// 只取 tdx_ 前缀、排除同花顺 ths_；sector_name 在同步时已写入，直接带出。
    pub async fn industry_kline_recent(&self) -> Result<RowSet, String> {
        self.query(
            "SELECT k.sector_code, k.sector_name, k.trade_date, k.close, k.amount \
             FROM sector_kline k \
             WHERE k.sector_code LIKE 'tdx_%' AND k.source_type='tdx_api' \
               AND k.trade_date >= (SELECT DISTINCT trade_date FROM sector_kline \
                   WHERE sector_code LIKE 'tdx_%' ORDER BY trade_date DESC LIMIT 1 OFFSET 65) \
             ORDER BY k.sector_code, k.trade_date",
            vec![],
        ).await
    }

    /// 板块概览补数：成分股数（rel 表 .TI 格式）+ 板块K线最新日期（ths_ 格式）。
    pub async fn sector_stats(&self, sector_code: &str) -> Result<RowSet, String> {
        let ths = sector_kline_code(sector_code);
        // W539：通达信行业（tdx_880xxx）成分股数走 tdx_industry_member，
        // 同花顺（ths_/880xxx.TI）保持 stock_sector_rel，两体系严格隔离。
        if sector_code.trim().starts_with("tdx_") {
            return self.query(
                "SELECT \
                 (SELECT COUNT(*) FROM tdx_industry_member WHERE sector_code=?) AS n_stocks, \
                 (SELECT MAX(trade_date) FROM sector_kline WHERE sector_code=?) AS last_date",
                vec![serde_json::json!(sector_code.trim()), serde_json::json!(ths)],
            ).await;
        }
        let ti = sector_ti_code(sector_code);
        self.query(
            "SELECT \
             (SELECT COUNT(*) FROM stock_sector_rel WHERE sector_code=?) AS n_stocks, \
             (SELECT MAX(trade_date) FROM sector_kline WHERE sector_code=?) AS last_date",
            vec![serde_json::json!(ti), serde_json::json!(ths)],
        ).await
    }

    /// 板块 K 线（最近 n 根）。自动归一为 ths_ 格式。
    pub async fn sector_bars(&self, sector_code: &str, n: usize) -> Result<RowSet, String> {
        let code = sector_kline_code(sector_code);
        self.query(
            "SELECT trade_date, open, high, low, close, volume, amount \
             FROM (SELECT trade_date, open, high, low, close, volume, amount \
                   FROM sector_kline WHERE sector_code=? \
                   ORDER BY trade_date DESC LIMIT ?) ORDER BY trade_date ASC",
            vec![serde_json::json!(code), serde_json::json!(n)],
        ).await
    }

    /// 板块成分股。自动归一为 .TI 格式。
    pub async fn sector_stocks(&self, sector_code: &str) -> Result<RowSet, String> {
        // W539：通达信行业成分走 tdx_industry_member；股票名仍从 stock_industry_info
        // 按代码 JOIN（两表 stock_code 同为 sz.000001 格式）。
        if sector_code.trim().starts_with("tdx_") {
            return self.query(
                "SELECT r.stock_code, i.code_name \
                 FROM tdx_industry_member r \
                 LEFT JOIN stock_industry_info i ON i.code=r.stock_code \
                 WHERE r.sector_code=? ORDER BY r.stock_code ASC",
                vec![serde_json::json!(sector_code.trim())],
            ).await;
        }
        let code = sector_ti_code(sector_code);
        self.query(
            "SELECT r.stock_code, i.code_name \
             FROM stock_sector_rel r \
             LEFT JOIN stock_industry_info i ON i.code=r.stock_code \
             WHERE r.sector_code=? ORDER BY r.is_primary DESC, r.stock_code ASC",
            vec![serde_json::json!(code)],
        ).await
    }

    /// 自选规则列表（含条件/标的数量）。
    pub async fn watch_rules(&self) -> Result<RowSet, String> {
        self.query(
            "SELECT r.id, r.symbol, r.name, r.logic, r.reason, r.enabled, r.notify, \
             r.last_hit_date, r.hit_count, \
             (SELECT COUNT(*) FROM watch_condition c WHERE c.rule_id=r.id) AS n_cond, \
             (SELECT COUNT(*) FROM watch_rule_target t WHERE t.rule_id=r.id) AS n_target \
             FROM watch_rule r ORDER BY r.id DESC",
            vec![],
        ).await
    }

    /// 单条规则的条件明细。
    pub async fn watch_conditions(&self, rule_id: i64) -> Result<RowSet, String> {
        self.query(
            "SELECT metric, period, n, op, threshold, note \
             FROM watch_condition WHERE rule_id=? ORDER BY sort_no, id",
            vec![serde_json::json!(rule_id)],
        ).await
    }

    /// 单条规则的标的明细。
    pub async fn watch_targets(&self, rule_id: i64) -> Result<RowSet, String> {
        self.query(
            "SELECT symbol, name, sec_type FROM watch_rule_target \
             WHERE rule_id=? ORDER BY sort_no, id",
            vec![serde_json::json!(rule_id)],
        ).await
    }

    /// 个股最新财务（PE/PB/股息率等）。
    pub async fn stock_financial(&self, code: &str) -> Result<RowSet, String> {
        self.query(
            "SELECT report_date, roe, roe_avg, np_margin, gp_margin, eps_ttm, \
             PB, PE, dividend_yield, dividend_per_share \
             FROM stock_financial_data WHERE code=? ORDER BY report_date DESC LIMIT 1",
            vec![serde_json::json!(code)],
        ).await
    }

    /// 个股行业信息。
    pub async fn stock_industry(&self, code: &str) -> Result<RowSet, String> {
        self.query(
            "SELECT code_name, industry, ipo_date, status FROM stock_industry_info \
             WHERE code=? LIMIT 1",
            vec![serde_json::json!(code)],
        ).await
    }

    /// 个股所属板块（主板块优先）。
    pub async fn stock_sectors(&self, code: &str) -> Result<RowSet, String> {
        self.query(
            "SELECT r.sector_code, m.sector_name, r.is_primary \
             FROM stock_sector_rel r \
             LEFT JOIN sector_meta m ON m.sector_code=r.sector_code \
             WHERE r.stock_code=? ORDER BY r.is_primary DESC LIMIT 20",
            vec![serde_json::json!(code)],
        ).await
    }

    /// 个股分钟 MACD 状态（30m/60m）。
    pub async fn macd_states(&self, symbol: &str) -> Result<RowSet, String> {
        self.query(
            "SELECT freq, state, cross, dif, dea, hist, ts FROM macd_state \
             WHERE code=? ORDER BY freq",
            vec![serde_json::json!(symbol)],
        ).await
    }

    // ---- M3c：后台任务台账（读写经同一 SQL-over-HTTP 通道）----

    /// 任务台账列表（对齐 Python bg_task_log.recent）。
    pub async fn scan_tasks(&self, limit: usize) -> Result<RowSet, String> {
        self.query(
            "SELECT id, label, status, done, total, stage, created_at, \
             updated_at, job_id, n_results, error, scan_type \
             FROM bg_task_log ORDER BY created_at DESC, rowid DESC LIMIT ?",
            vec![serde_json::json!(limit)],
        ).await
    }

    /// 台账写入：任务启动（对齐 Python log_start）。
    pub async fn log_task_start(
        &self, task_id: &str, label: &str, scan_type: &str, ts: &str,
    ) -> Result<(), String> {
        self.query(
            "INSERT OR REPLACE INTO bg_task_log \
             (id,label,status,done,total,stage,created_at,updated_at, \
              job_id,n_results,error,scan_type) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)",
            vec![
                serde_json::json!(task_id), serde_json::json!(label),
                serde_json::json!("running"), serde_json::json!(0), serde_json::json!(0),
                serde_json::json!(""), serde_json::json!(ts), serde_json::json!(ts),
                serde_json::Value::Null, serde_json::json!(0),
                serde_json::json!(""), serde_json::json!(scan_type),
            ],
        ).await.map(|_| ())
    }

    /// 台账更新：任务终止（对齐 Python stop_task 的 mark_interrupted）。
    pub async fn mark_task_interrupted(
        &self, task_id: &str, note: &str, ts: &str,
    ) -> Result<u64, String> {
        let rs = self.query(
            "UPDATE bg_task_log SET status='interrupted', \
             error=CASE WHEN error='' OR error IS NULL THEN ? ELSE error END, \
             updated_at=? WHERE id=? AND status='running'",
            vec![serde_json::json!(note), serde_json::json!(ts), serde_json::json!(task_id)],
        ).await?;
        Ok(rs.rowcount.max(0) as u64)
    }

    /// W496：删除一条后台编排台账记录（仅允许非 running，防误删在跑任务）。
    pub async fn delete_task(&self, task_id: &str) -> Result<u64, String> {
        let rs = self.query(
            "DELETE FROM bg_task_log WHERE id=? AND status<>'running'",
            vec![serde_json::json!(task_id)],
        ).await?;
        Ok(rs.rowcount.max(0) as u64)
    }

    /// W496：删除一条历史扫描 job 及其结果（事务由网关 execute 保证）。
    pub async fn delete_scan_job(&self, job_id: i64) -> Result<u64, String> {
        self.query(
            "DELETE FROM scan_results WHERE job_id=?",
            vec![serde_json::json!(job_id)],
        ).await?;
        let rs = self.query(
            "DELETE FROM scan_jobs WHERE id=?",
            vec![serde_json::json!(job_id)],
        ).await?;
        Ok(rs.rowcount.max(0) as u64)
    }

    /// P0-1 首字母搜索：全市场股票代码+名称（stock_industry_info 5589 行）。
    /// 供 /api/stock/search 在 Rust 侧做中文/代码/拼音首字母匹配，零新增依赖。
    pub async fn stock_candidates(&self) -> Result<RowSet, String> {
        self.query(
            "SELECT code, code_name AS name FROM stock_industry_info \
             WHERE code_name IS NOT NULL AND code_name<>'' \
             ORDER BY code ASC",
            vec![],
        ).await
    }
}

/// 本地时间 ISO 秒串，对齐 Python datetime.now().isoformat(timespec='seconds')。
/// 纯 std 实现（无 chrono 依赖），按 GMT+8 输出；tz 偏移可用 MYSTERY_TZ_HOURS 覆盖。
pub fn local_iso_now() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let tz = std::env::var("MYSTERY_TZ_HOURS").ok()
        .and_then(|s| s.parse::<i64>().ok()).unwrap_or(8);
    let local = secs + tz * 3600;
    let days = local.div_euclid(86400);
    let sod = local.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    let (hh, mm, ss) = (sod / 3600, (sod % 3600) / 60, sod % 60);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", y, m, d, hh, mm, ss)
}

/// Howard Hinnant civil_from_days：days since 1970-01-01 → (year, month, day)。
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 生成 8 位 hex task_id（对齐 Python uuid4().hex[:8]，防命令注入）。
/// 读 /dev/urandom，失败时用纳秒时间兜底。
pub fn new_task_id() -> String {
    let mut buf = [0u8; 4];
    if std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut buf)).is_ok()
    {
        format!("{:08x}", u32::from_be_bytes(buf))
    } else {
        use std::time::{SystemTime, UNIX_EPOCH};
        let n = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().subsec_nanos();
        format!("{:08x}", n)
    }
}

/// 极简 chunked 解码。
fn decode_chunked(s: &str) -> Result<&str, String> {
    // 返回第一个完整 body 合并后的借用不现实（需分配），此处 Return owned 不方便；
    // sql_server 用 Content-Length，正常不会走这里。直接原样返回让 serde 尝试。
    // 若确为 chunked，调用方 json 解析会失败并给出明确错误。
    let _ = s;
    Err("chunked response not supported by minimal client".to_string())
}
