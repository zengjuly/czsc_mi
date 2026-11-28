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
    error: Option<String>,
}

#[derive(Debug, Serialize, Clone)]
pub struct RowSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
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
        Ok(RowSet { columns: resp.columns, rows: resp.rows })
    }

    pub async fn query(&self, sql: &str, params: Vec<serde_json::Value>) -> Result<RowSet, String> {
        let c = self.clone();
        let sql = sql.to_string();
        tokio::task::spawn_blocking(move || c.query_blocking(&sql, params))
            .await
            .map_err(|e| format!("join: {}", e))?
    }

    pub async fn indices(&self) -> Result<RowSet, String> {
        self.query(
            "SELECT k.code, k.date, k.close FROM stock_kline_data k \
             JOIN (SELECT code, MAX(date) AS md FROM stock_kline_data \
                   WHERE period='daily' GROUP BY code) t \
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
}

/// 极简 chunked 解码。
fn decode_chunked(s: &str) -> Result<&str, String> {
    // 返回第一个完整 body 合并后的借用不现实（需分配），此处 Return owned 不方便；
    // sql_server 用 Content-Length，正常不会走这里。直接原样返回让 serde 尝试。
    // 若确为 chunked，调用方 json 解析会失败并给出明确错误。
    let _ = s;
    Err("chunked response not supported by minimal client".to_string())
}
