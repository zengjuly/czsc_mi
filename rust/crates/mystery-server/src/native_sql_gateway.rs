//! W521：SQL-over-HTTP 网关（Rust 原生，替代 scripts/sql_server.py）。
//!
//! 对齐 Python sql_server.py 的全部行为：
//! - GET /health | /sql/health → {ok, db, token_required}
//! - POST /sql | /sql/ → op=execute/executemany/executescript
//! - X-SQL-Token 鉴权（TOKEN 为空则不鉴权）
//! - gzip（Accept-Encoding 含 gzip 且结果 >= 2048 字节，compresslevel=1）
//! - pandas 列类型兼容（SQLite 原生类型直接返回）
//! - 错误格式：{ok:false, error:"TypeName: msg[:500]"} code=400

use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, StatusCode},
    response::Response,
    routing::{get, post},
    Router,
};
use flate2::write::GzEncoder;
use flate2::Compression;
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection};
use serde_json::{json, Value};
use std::io::Write;
use std::sync::Arc;

#[derive(Clone)]
pub struct GatewayState {
    pub db_path: String,
    pub token: String,
    pub max_rows: usize,
}

fn now_db() -> String {
    // 仅用于日志，无需精确
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 把 JSON 值转成 SQLite 绑定值（对齐 Python sqlite3 的参数绑定）。
fn json_to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                SqlValue::Integer(i)
            } else if let Some(f) = n.as_f64() {
                SqlValue::Real(f)
            } else {
                SqlValue::Null
            }
        }
        Value::String(s) => SqlValue::Text(s.clone()),
        // 数组/对象：Python sqlite3 会报错，此处转文本避免 panic
        _ => SqlValue::Text(v.to_string()),
    }
}

/// 把 SQLite 值转成 JSON（对齐 Python json.dumps default 处理 bytes → utf8 replace）。
fn sql_to_json(v: &SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => json!(i),
        SqlValue::Real(f) => json!(f),
        SqlValue::Text(s) => json!(s),
        SqlValue::Blob(b) => json!(String::from_utf8_lossy(b).into_owned()),
    }
}

/// 构造响应体，含 gzip 协商（对齐 _send）。
fn build_response(headers: &HeaderMap, obj: &Value, code: StatusCode) -> Response {
    let data = serde_json::to_vec(obj).unwrap_or_else(|_| b"{}".to_vec());
    let accept = headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let (body, zipped) = if accept.contains("gzip") && data.len() >= 2048 {
        let mut enc = GzEncoder::new(Vec::new(), Compression::new(1));
        let _ = enc.write_all(&data);
        (enc.finish().unwrap_or(data), true)
    } else {
        (data, false)
    };
    let body_len = body.len();
    let mut resp = Response::new(axum::body::Body::from(body));
    *resp.status_mut() = code;
    resp.headers_mut().insert(
        header::CONTENT_TYPE,
        "application/json; charset=utf-8".parse().unwrap(),
    );
    if zipped {
        resp.headers_mut().insert(header::CONTENT_ENCODING, "gzip".parse().unwrap());
    }
    resp.headers_mut().insert(
        header::CONTENT_LENGTH,
        body_len.to_string().parse().unwrap(),
    );
    resp
}

fn ok(headers: &HeaderMap, obj: Value) -> Response {
    build_response(headers, &obj, StatusCode::OK)
}
fn err(headers: &HeaderMap, msg: String, code: StatusCode) -> Response {
    build_response(headers, &json!({"ok": false, "error": msg}), code)
}

async fn health_handler(
    State(st): State<Arc<GatewayState>>,
    headers: HeaderMap,
) -> Response {
    let db = std::path::Path::new(&st.db_path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    ok(&headers, json!({
        "ok": true, "db": db, "token_required": !st.token.is_empty()
    }))
}

#[derive(serde::Deserialize)]
struct SqlRequest {
    #[serde(default = "default_op")]
    op: String,
    #[serde(default)]
    sql: String,
    #[serde(default)]
    params: Vec<Value>,
}
fn default_op() -> String { "execute".to_string() }

async fn sql_handler(
    State(st): State<Arc<GatewayState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // 鉴权（对齐 _authorized：TOKEN 为空则不鉴权）
    if !st.token.is_empty() {
        let provided = headers.get("x-sql-token").and_then(|v| v.to_str().ok()).unwrap_or("");
        if provided != st.token {
            return err(&headers, "unauthorized".to_string(), StatusCode::UNAUTHORIZED);
        }
    }

    let req: SqlRequest = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(e) => return err(&headers, format!("JSONDecodeError: {}", truncate(&e.to_string())), StatusCode::BAD_REQUEST),
    };

    let conn = match Connection::open(&st.db_path) {
        Ok(c) => c,
        Err(e) => return err(&headers, format!("OperationalError: {}", truncate(&e.to_string())), StatusCode::BAD_REQUEST),
    };

    let result: Result<Value, String> = (|| {
        match req.op.as_str() {
            "executescript" => {
                conn.execute_batch(&req.sql)
                    .map_err(|e| format!("{}: {}", error_name(&e), truncate(&e.to_string())))?;
                Ok(json!({"ok": true}))
            }
            "executemany" => {
                let mut count = 0usize;
                for p in &req.params {
                    let tuple = match p {
                        Value::Array(a) => a.iter().map(json_to_sql).collect::<Vec<_>>(),
                        _ => vec![json_to_sql(p)],
                    };
                    conn.execute(&req.sql, params_from_iter(tuple.iter()))
                        .map_err(|e| format!("{}: {}", error_name(&e), truncate(&e.to_string())))?;
                    count += 1;
                }
                Ok(json!({"ok": true, "rowcount": count as i64}))
            }
            "execute" => {
                let tuple = req.params.iter().map(json_to_sql).collect::<Vec<_>>();
                let mut stmt = conn.prepare(&req.sql)
                    .map_err(|e| format!("{}: {}", error_name(&e), truncate(&e.to_string())))?;
                // 列描述：仅在 SELECT 时 description 非空
                let col_names: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
                let mut rows_json: Vec<Value> = Vec::new();
                if !col_names.is_empty() {
                    let mut rows = stmt.query(params_from_iter(tuple.iter()))
                        .map_err(|e| format!("{}: {}", error_name(&e), truncate(&e.to_string())))?;
                    while let Some(row) = rows.next()
                        .map_err(|e| format!("{}: {}", error_name(&e), truncate(&e.to_string())))? {
                        if rows_json.len() >= st.max_rows { break; }
                        let mut r = Vec::with_capacity(col_names.len());
                        for i in 0..col_names.len() {
                            let v: SqlValue = row.get(i).unwrap_or(SqlValue::Null);
                            r.push(sql_to_json(&v));
                        }
                        rows_json.push(Value::Array(r));
                    }
                } else {
                    // 非 SELECT：执行并返回 rowcount
                    stmt.execute(params_from_iter(tuple.iter()))
                        .map_err(|e| format!("{}: {}", error_name(&e), truncate(&e.to_string())))?;
                }
                let rowcount: i64 = if col_names.is_empty() {
                    conn.total_changes() as i64 // 近似：Python cur.rowcount 对 DML
                } else {
                    -1 // Python cur.rowcount 对 SELECT 为 -1
                };
                let lastrowid = conn.last_insert_rowid();
                Ok(json!({
                    "ok": true,
                    "columns": col_names,
                    "rows": rows_json,
                    "rowcount": rowcount,
                    "lastrowid": lastrowid,
                }))
            }
            other => Err(format!("unknown op: {}", other)),
        }
    })();

    match result {
        Ok(v) => ok(&headers, v),
        Err(e) => err(&headers, e, StatusCode::BAD_REQUEST),
    }
}

fn truncate(s: &str) -> String {
    let s = s.replace('\n', " ");
    if s.len() > 500 { s[..500].to_string() } else { s }
}

fn error_name(e: &rusqlite::Error) -> &'static str {
    match e {
        rusqlite::Error::SqliteFailure(_, _) => "sqlite3.OperationalError",
        rusqlite::Error::InvalidQuery => "sqlite3.OperationalError",
        _ => "Error",
    }
}

/// 启动 SQL 网关（阻塞，供 --sql-gateway 子命令调用）。
pub async fn run_gateway(db_path: String, token: String, port: u16, bind: String, max_rows: usize) {
    let st = Arc::new(GatewayState { db_path, token, max_rows });
    let app = Router::new()
        .route("/health", get(health_handler))
        .route("/sql/health", get(health_handler))
        .route("/sql", post(sql_handler))
        .route("/sql/", post(sql_handler))
        .with_state(st);
    let addr: std::net::SocketAddr = format!("{}:{}", bind, port).parse()
        .unwrap_or_else(|_| format!("127.0.0.1:{}", port).parse().unwrap());
    eprintln!("[sql-gateway] listening on {} db={} (native-rust) at {}", addr,
        std::env::var("MYSTERY_DB_PATH").unwrap_or_default(), now_db());
    let listener = tokio::net::TcpListener::bind(addr).await
        .expect("[sql-gateway] bind failed");
    axum::serve(listener, app).await.expect("[sql-gateway] serve failed");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_json_to_sql() {
        assert!(matches!(json_to_sql(&Value::Null), SqlValue::Null));
        assert!(matches!(json_to_sql(&json!(42)), SqlValue::Integer(42)));
        assert!(matches!(json_to_sql(&json!(1.5)), SqlValue::Real(1.5)));
        assert!(matches!(json_to_sql(&json!("abc")), SqlValue::Text(_)));
        assert!(matches!(json_to_sql(&json!(true)), SqlValue::Integer(1)));
    }

    #[test]
    fn test_sql_to_json_blob() {
        let v = sql_to_json(&SqlValue::Blob(b"hello".to_vec()));
        assert_eq!(v, json!("hello"));
    }

    #[test]
    fn test_execute_select_and_dml() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t (id INTEGER, name TEXT); INSERT INTO t VALUES (1,'a'),(2,'b');").unwrap();
        // SELECT
        let mut stmt = conn.prepare("SELECT id, name FROM t ORDER BY id").unwrap();
        let cols: Vec<String> = stmt.column_names().map(|s| s.to_string()).collect();
        assert_eq!(cols, vec!["id", "name"]);
        drop(stmt);
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        // DML
        let n = conn.execute("INSERT INTO t VALUES (?, ?)", params_from_iter([SqlValue::Integer(3), SqlValue::Text("c".into())].iter())).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn test_truncate() {
        let s = "x".repeat(600);
        assert_eq!(truncate(&s).len(), 500);
    }
}
