//! mystery-server::native_notify —— W534 批次E：scripts/feishu_notify.py 日报飞书通知 Rust 化。
//!
//! 边界：数据源服务本体不动；本模块只读 mystery_cache.db + 输出目录，格式化文本并 POST 飞书 webhook。
//! 口径对齐 feishu_notify.py：
//!   - scan_jobs 优先当日 watchlist，fallback 最新；Top8 + 真三振按 score desc
//!   - 大盘滤网：sh.000001 / sz.399311 各 250 根 daily，anchor_env/market_env 纯函数
//!   - detail_url 含 auth token（复用 auth::make_auth_token）；Excel 静态直链 percent-encode
//!   - webhook 渠道优先级：FEISHU_WEBHOOK_SCAN > ~/.config/.../feishu_webhook_scan > 默认 > 通用
//!   - --error 失败告警；未配置 webhook 打印预览 exit 0；发送失败 exit 1
//!
//! CLI: mystery-server --cli notify [--error TEXT] [--auth-token TOKEN]
//!                     [--market-env-json FILE] [--dump-text] [--json]
//!   --auth-token      : 对拍注入固定 token（生产省略则用 auth::make_auth_token）
//!   --market-env-json : 对拍注入大盘滤网行（生产省略则读 DB 计算）
//!   --dump-text       : 只输出消息文本（不发送），对拍用
//!   --json            : 结构化输出 {ok,sent,text,...}（对齐 Python --json 调试语义）

use crate::auth;
use rusqlite::params;
use serde_json::{json, Value};
use std::path::PathBuf;

// W563: notify base URL fallback -> O3 (report producer + 443 detail/reports host).
// Old O2:18601 is stale after split deploy: O2 has no job report (Excel 404),
// and systemd-run bg process does not inherit shell MYSTERY_WEB_BASE_URL.
const DEFAULT_BASE_URL: &str = "https://o3.zzhappyxiaowu.dpdns.org";
// 注：Python mystery.services.feishu 的 scan 默认 URL 由配置提供；生产由 FEISHU_WEBHOOK_SCAN / 配置文件注入。

fn env_trim(k: &str) -> String {
    std::env::var(k).unwrap_or_default().trim().to_string()
}

fn server_name() -> String {
    let n = env_trim("MYSTERY_SERVER_NAME");
    if !n.is_empty() {
        return n;
    }
    // socket.gethostname()：读 /etc/hostname 或 uname 回退
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

fn db_path() -> PathBuf {
    let p = env_trim("MYSTERY_DB_PATH");
    if !p.is_empty() {
        return PathBuf::from(p);
    }
    PathBuf::from("/home/ubuntu/stock/data/db/mystery_cache.db")
}

fn report_dir() -> PathBuf {
    let p = env_trim("MYSTERY_REPORT_DIR");
    if !p.is_empty() {
        return PathBuf::from(p);
    }
    let p = env_trim("MYSTERY_OUTPUT_DIR");
    if !p.is_empty() {
        return PathBuf::from(p);
    }
    PathBuf::from("/home/ubuntu/stock/output")
}

fn web_base_url() -> String {
    let b = env_trim("MYSTERY_WEB_BASE_URL");
    if b.is_empty() {
        DEFAULT_BASE_URL.to_string()
    } else {
        b.trim_end_matches('/').to_string()
    }
}

fn scan_hook_url() -> String {
    // 对齐 feishu.channel_webhook_url("scan")：
    // 渠道专属 env > 渠道专属文件 > 内置默认 > 通用 env > 通用文件
    let e = env_trim("FEISHU_WEBHOOK_SCAN");
    if !e.is_empty() {
        return e;
    }
    let home = env_trim("HOME");
    let home = if home.is_empty() { "/home/ubuntu".to_string() } else { home };
    for name in ["feishu_webhook_scan", "feishu_webhook"] {
        let p = format!("{}/.config/czsc_mi/{}", home, name);
        if let Ok(v) = std::fs::read_to_string(&p) {
            let t = v.trim().to_string();
            if !t.is_empty() {
                return t;
            }
        }
    }
    // 内置默认（若 Python 侧配置了 scan 默认 URL，以 env/文件为准；此处兜底走通用）
    let g = env_trim("FEISHU_WEBHOOK");
    if !g.is_empty() {
        return g;
    }
    let p = format!("{}/.config/czsc_mi/feishu_webhook", home);
    if let Ok(v) = std::fs::read_to_string(&p) {
        let t = v.trim().to_string();
        if !t.is_empty() {
            return t;
        }
    }
    // 无 webhook：Python 侧 channel_webhook_url 会返回内置默认（非通用），
    // 但 feishu_notify 在 _webhook 为空时走预览分支——这里返回空串触发预览。
    String::new()
}

/// 对齐 urllib.parse.quote(s, safe='')：UTF-8 逐字节 percent-encode。
fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn arg(args: &[&str], key: &str) -> Option<String> {
    args.iter()
        .position(|s| *s == key)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.to_string())
}

fn has_flag(args: &[&str], key: &str) -> bool {
    args.iter().any(|s| *s == key)
}

// ---------------- 大盘滤网（复刻 core/market_env.py + analyze.market_env_line） ----------------

const ANCHORS: &[(&str, &str)] = &[("上证指数", "sh.000001"), ("国证1000", "sz.399311")];

fn ma(closes: &[f64], n: usize) -> Option<f64> {
    if closes.len() < n {
        return None;
    }
    let s: f64 = closes[closes.len() - n..].iter().sum();
    Some(s / n as f64)
}

/// Python round(x, 2) —— 用格式化到 2 位再解析，避免二进制浮点末位差。
fn py_round2(x: f64) -> f64 {
    let s = format!("{:.2}", x);
    s.parse::<f64>().unwrap_or(x)
}

fn anchor_env(name: &str, code: &str, closes: &[f64], date: &str) -> Value {
    let mut out = json!({
        "name": name, "code": code, "close": Value::Null,
        "ma250": Value::Null, "above": Value::Null, "aligned": Value::Null,
        "chg_20d": Value::Null, "date": date,
    });
    if closes.len() < 250 {
        return out;
    }
    let c = *closes.last().unwrap();
    let (ma5, ma20, ma60, ma250) = (ma(closes, 5), ma(closes, 20), ma(closes, 60), ma(closes, 250));
    if ma5.is_none() || ma20.is_none() || ma60.is_none() || ma250.is_none() {
        return out;
    }
    let (ma5, ma20, ma60, ma250) = (ma5.unwrap(), ma20.unwrap(), ma60.unwrap(), ma250.unwrap());
    out["close"] = json!(py_round2(c));
    out["ma250"] = json!(py_round2(ma250));
    out["above"] = json!(c > ma250);
    out["aligned"] = json!(ma5 > ma20 && ma20 > ma60 && ma60 > ma250);
    out["chg_20d"] = json!(py_round2((c / closes[closes.len() - 21] - 1.0) * 100.0));
    out
}

fn market_env(anchors: &[Value]) -> Value {
    let got: Vec<&Value> = anchors
        .iter()
        .filter(|a| !a.get("above").map(|v| v.is_null()).unwrap_or(true))
        .collect();
    let verdict = if got.len() < anchors.len() || got.is_empty() {
        "大盘未知"
    } else if got.iter().all(|a| {
        a["above"].as_bool().unwrap_or(false) && a["aligned"].as_bool().unwrap_or(false)
    }) {
        "多头（全部站上年线+均线多头排列）"
    } else if got.iter().any(|a| !a["above"].as_bool().unwrap_or(false)) {
        "警示（有指数破年线）"
    } else {
        "震荡（上年线但未全部多头排列）"
    };
    json!({"verdict": verdict, "anchors": anchors})
}

fn market_env_line(env: &Value) -> String {
    let mut parts = vec![env.get("verdict").and_then(|v| v.as_str()).unwrap_or("大盘未知").to_string()];
    if let Some(anchors) = env.get("anchors").and_then(|v| v.as_array()) {
        for a in anchors {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if a.get("close").map(|v| v.is_null()).unwrap_or(true) {
                parts.push(format!("{}=缺数据", name));
                continue;
            }
            let close = a["close"].as_f64().unwrap_or(0.0);
            let tag = if a["above"].as_bool().unwrap_or(false) { "站年线" } else { "破年线" };
            let arr = if a["aligned"].as_bool().unwrap_or(false) { "多头排列" } else { "非多头" };
            let chg = a["chg_20d"].as_f64().unwrap_or(0.0);
            // Python f"{close:.0f}" / f"{chg:+.1f}" —— Rust 同语义
            parts.push(format!("{}{:.0}({}/{},20日{:+.1}%)", name, close, tag, arr, chg));
        }
    }
    format!("[大盘滤网] {}", parts.join("；"))
}

fn calc_market_env_line(conn: &rusqlite::Connection) -> Option<String> {
    let mut anchors = Vec::new();
    for (name, db_code) in ANCHORS {
        let mut stmt = conn
            .prepare("SELECT close, date FROM stock_kline_data WHERE code=? AND period='daily' ORDER BY date ASC")
            .ok()?;
        let rows: Vec<(f64, String)> = stmt
            .query_map(params![db_code], |r| Ok((r.get::<_, f64>(0)?, r.get::<_, String>(1)?)))
            .ok()?
            .filter_map(|r| r.ok())
            .collect();
        let closes: Vec<f64> = rows.iter().map(|(c, _)| *c).collect();
        let date = rows.last().map(|(_, d)| d.clone()).unwrap_or_default();
        anchors.push(anchor_env(name, db_code, &closes, &date));
    }
    Some(market_env_line(&market_env(&anchors)))
}

// ---------------- 消息构造 ----------------

/// Python str(float) 口径：整数值带 .0（65.0 → "65.0"），其余按最短表示。
fn py_float_str(v: f64) -> String {
    if v.fract() == 0.0 && v.is_finite() {
        format!("{:.1}", v)
    } else {
        format!("{}", v)
    }
}

fn payload_name(payload_json: Option<&str>) -> String {
    let Some(s) = payload_json else { return String::new() };
    match serde_json::from_str::<Value>(s) {
        Ok(v) => v.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string(),
        Err(_) => String::new(),
    }
}

fn today_local(conn: &rusqlite::Connection) -> String {
    conn.query_row("SELECT date('now','localtime')", [], |r| r.get::<_, String>(0))
        .unwrap_or_default()
}

fn detail_url(job_id: i64, token: &str) -> String {
    let mut q = format!("scan_job={}", job_id);
    if !token.is_empty() {
        q.push_str(&format!("&at={}", url_encode(token)));
    }
    format!("{}/?{}", web_base_url(), q)
}

fn find_latest_daily_excel(dir: &PathBuf) -> String {
    let Ok(rd) = std::fs::read_dir(dir) else { return String::new() };
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for e in rd.flatten() {
        let p = e.path();
        let Some(n) = p.file_name().and_then(|s| s.to_str()) else { continue };
        if !n.starts_with("每日股票分析报告_") || !n.ends_with(".xlsx") || n.contains("回放") {
            continue;
        }
        let mt = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        if best.as_ref().map(|(t, _)| mt > *t).unwrap_or(true) {
            best = Some((mt, p));
        }
    }
    best.map(|(_, p)| p.to_string_lossy().to_string()).unwrap_or_default()
}

/// W584/W575: 优先返回本次 job 的扫描报告(扫描报告_jobN_*.xlsx),
/// 找不到再回退最新日报(每日股票分析报告_*.xlsx, 可能停在旧日期)。
fn find_job_or_latest_excel(dir: &PathBuf, job_id: i64) -> String {
    if job_id > 0 {
        let prefix = format!("扫描报告_job{}_", job_id);
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
            for e in rd.flatten() {
                let p = e.path();
                let Some(n) = p.file_name().and_then(|s| s.to_str()) else { continue };
                if !n.starts_with(&prefix) || !n.ends_with(".xlsx") { continue; }
                let mt = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                if best.as_ref().map(|(t, _)| mt > *t).unwrap_or(true) {
                    best = Some((mt, p));
                }
            }
            if let Some((_, p)) = best {
                return p.to_string_lossy().to_string();
            }
        }
    }
    find_latest_daily_excel(dir)
}

fn report_url(file: &str) -> String {
    if file.is_empty() {
        return String::new();
    }
    let name = std::path::Path::new(file)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(file);
    format!("{}/reports/{}", web_base_url(), url_encode(name))
}

fn now_stamp() -> String {
    // Python datetime.now():%Y-%m-%d %H:%M —— 本地时间，无秒
    // 用 date 命令获取（避免 chrono 依赖，格式确定）
    let out = std::process::Command::new("date").arg("+%Y-%m-%d %H:%M").output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => String::new(),
    }
}

/// W588：读取年线滤网评分规则模式（与评分路径同源：env > czsc_mi/data 覆盖层）。
fn yearline_filter_mode() -> String {
    if let Ok(v) = std::env::var("MYSTERY_YLFILTER_MODE") {
        if !v.trim().is_empty() { return v.trim().to_string(); }
    }
    for p in [
        "/home/ubuntu/stock/czsc_mi/data/yearline_filter_override.json",
        "/home/ubuntu/stock/mystery-runtime/data/yearline_filter_override.json",
    ] {
        if let Ok(t) = std::fs::read_to_string(p) {
            if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&t) {
                if let Some(mode) = m.get("MYSTERY_YLFILTER_MODE").and_then(|v| v.as_str()) {
                    return mode.to_string();
                }
            }
        }
    }
    "hard".to_string() // 默认一刀切
}

/// W588：通知里的年线滤网规则一行 + distance 模式扣分概况（从 Top payload 提取）。
fn yearline_filter_notify_line(top: &[(String, Option<f64>, Option<String>)]) -> String {
    let mode = yearline_filter_mode();
    match mode.as_str() {
        "distance" => {
            // Top8 中带扣分字段的样本，算平均扣分
            let mut ds: Vec<f64> = Vec::new();
            for (_, _, payload) in top {
                if let Some(p) = payload.as_deref() {
                    if let Ok(v) = serde_json::from_str::<Value>(p) {
                        if let Some(d) = v.get("mystery").and_then(|m| m.get("signal"))
                            .and_then(|s| s.get("年线滤网扣分")).and_then(|x| x.as_f64()) {
                            ds.push(d);
                        }
                    }
                }
            }
            if ds.is_empty() {
                "🚧 年线滤网：距离扣分模式（扣分明细见个股详情/扫描表）".to_string()
            } else {
                let avg = ds.iter().sum::<f64>() / ds.len() as f64;
                format!("🚧 年线滤网：距离扣分模式 · Top{} 平均扣分 {:.1} 分（明细见个股详情/扫描表）",
                        ds.len(), avg)
            }
        }
        "off" => "🚧 年线滤网：关闭（不参与评分）".to_string(),
        _ => "🚧 年线滤网：一刀切（一票否决）".to_string(),
    }
}

pub fn build_ok_message(
    conn: &rusqlite::Connection,
    token_override: Option<&str>,
    market_env_override: Option<&str>,
    xlsx_override: Option<&str>,
) -> String {
    // W41：优先当日 watchlist job，fallback 最新
    let today = today_local(conn);
    let job: Option<(i64, String, i64, i64)> = conn
        .query_row(
            "SELECT id, trade_date, n_ok, n_fail FROM scan_jobs \
             WHERE scan_type='watchlist' AND trade_date=date('now','localtime') \
             ORDER BY id DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .ok()
        .or_else(|| {
            conn.query_row(
                "SELECT id, trade_date, n_ok, n_fail FROM scan_jobs ORDER BY id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .ok()
        });

    let Some((job_id, trade_date, n_ok, n_fail)) = job else {
        return "⚠️ 定时任务完成，但库中无 scan_jobs 记录（扫描未写库？）".to_string();
    };

    // Top8 + 真三振
    let mut stmt = conn
        .prepare(
            "SELECT symbol, score, payload_json FROM scan_results \
             WHERE job_id=? ORDER BY COALESCE(score,-1) DESC LIMIT 8",
        )
        .unwrap();
    let top: Vec<(String, Option<f64>, Option<String>)> = stmt
        .query_map(params![job_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap()
        .filter_map(|r| r.ok())
        .collect();

    let mut stmt = conn
        .prepare(
            "SELECT symbol, score, payload_json FROM scan_results \
             WHERE job_id=? AND true_resonance=1 ORDER BY COALESCE(score,-1) DESC",
        )
        .unwrap();
    let tr: Vec<(String, Option<f64>, Option<String>)> = stmt
        .query_map(params![job_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap()
        .filter_map(|r| r.ok())
        .collect();

    let mut lines = vec![
        format!("📊 Mistery 趋势交易日报 {}", trade_date),
        format!("✅ 扫描 {} 只（失败 {}）", n_ok, n_fail),
        yearline_filter_notify_line(&top),
    ];

    // 大盘滤网（绕开在线源：对拍注入 or DB 计算）
    let env_line = market_env_override
        .map(|s| s.to_string())
        .or_else(|| calc_market_env_line(conn));
    if let Some(l) = env_line {
        lines.push(l);
    }

    if !top.is_empty() {
        lines.push("🏆 评分 Top 8：".to_string());
        for (i, (sym, score, payload)) in top.iter().enumerate() {
            let nm = payload_name(payload.as_deref());
            let s = score.map(py_float_str).unwrap_or_else(|| "None".into());
            lines.push(format!("  {}. {} {} 分={}", i + 1, sym, nm, s));
        }
    }
    if !tr.is_empty() {
        lines.push(format!("🔔 真三振 {} 只：", tr.len()));
        for (sym, score, payload) in &tr {
            let nm = payload_name(payload.as_deref());
            let s = score.map(py_float_str).unwrap_or_else(|| "None".into());
            lines.push(format!("  · {} {} 分={}", sym, nm, s));
        }
    }

    // 管线状态（当天才显示）
    let sp = report_dir().join("pipeline_status.json");
    if let Ok(s) = std::fs::read_to_string(&sp) {
        if let Ok(st) = serde_json::from_str::<Value>(&s) {
            if st.get("date").and_then(|v| v.as_str()) == Some(today.as_str()) {
                let steps = [
                    ("板块K线", st.get("sector_kline_sync").and_then(|v| v.as_str()).unwrap_or("")),
                    ("股本", st.get("shares_refresh").and_then(|v| v.as_str()).unwrap_or("")),
                    ("换手", st.get("turnover_derive").and_then(|v| v.as_str()).unwrap_or("")),
                ];
                let bad: Vec<&str> = steps.iter().filter(|(_, v)| *v != "ok").map(|(n, _)| *n).collect();
                if bad.is_empty() {
                    lines.push("🧾 管线状态：全部 ok".to_string());
                } else {
                    lines.push(format!("🧾 ⚠️DEGRADED 管线降级：{} 未成功（信号慎用）", bad.join("、")));
                }
            }
        }
    }

    // 报告链接 + Excel 下载
    let token = token_override.map(|s| s.to_string()).unwrap_or_else(auth::make_auth_token);
    lines.push(format!("🔗 报告详情: {}", detail_url(job_id, &token)));
    let daily = if let Some(x) = xlsx_override.filter(|s| !s.is_empty()) {
        x.to_string()
    } else {
        find_job_or_latest_excel(&report_dir(), job_id)
    };
    let link = report_url(&daily);
    if !link.is_empty() {
        lines.push(format!("📥 Excel 报告下载: {}", link));
    }

    lines.join("\n")
}

fn send_text(text: &str) -> bool {
    let url = scan_hook_url();
    if url.is_empty() {
        println!("未配置 scan 飞书 webhook（FEISHU_WEBHOOK_SCAN 或 ~/.config/czsc_mi/feishu_webhook_scan），跳过发送");
        println!("---- 消息预览 ----");
        println!("【{}】{}", server_name(), text);
        println!("------------------");
        return false;
    }
    let tagged = format!("【{}】{}", server_name(), text);
    let payload = json!({"msg_type": "text", "content": {"text": tagged}}).to_string();
    let out = std::process::Command::new("curl")
        .arg("-s").arg("-m").arg("15")
        .arg("-H").arg("Content-Type: application/json")
        .arg("-X").arg("POST").arg("-d").arg(&payload)
        .arg(&url)
        .output();
    match out {
        Ok(o) => {
            let body = String::from_utf8_lossy(&o.stdout);
            let ok = body.contains("Success") || body.contains("\"code\":0") || body.contains("\"code\": 0");
            println!("飞书发送: {} {}", if ok { "✅" } else { "❌" }, &body[..body.len().min(200)]);
            ok
        }
        Err(e) => {
            println!("飞书发送异常: {}", e);
            false
        }
    }
}

/// W584: 供扫描完成通知复用 —— 打开本地DB生成完整日报正文(大盘滤网+Top8+真三振+管线+链接)。
/// xlsx 为本次 job 的扫描报告路径, 用于覆盖 Excel 链接为当天正确报告。
pub fn full_summary_text(xlsx: &str) -> String {
    let p = db_path();
    let Ok(conn) = rusqlite::Connection::open(&p) else {
        return String::new();
    };
    build_ok_message(&conn, None, None, Some(xlsx))
}

pub fn run(args: &[&str]) -> Option<Result<Value, String>> {
    if args.first() != Some(&"notify") {
        return None;
    }
    let json_mode = has_flag(args, "--json");
    let dump_text = has_flag(args, "--dump-text");
    let error_text = arg(args, "--error").unwrap_or_default();
    let token_override = arg(args, "--auth-token");
    let me_override = arg(args, "--market-env-json").and_then(|p| std::fs::read_to_string(p).ok());

    // W41：显式配置 DB 路径但不存在 → exit 1（对齐 Python）
    if let Ok(p) = std::env::var("MYSTERY_DB_PATH") {
        if !p.trim().is_empty() && !PathBuf::from(&p).exists() {
            let msg = format!("❌ MYSTERY_DB_PATH 指向的库不存在: {}", p);
            if json_mode {
                return Some(Ok(json!({"ok": false, "error": msg, "sent": false})));
            }
            return Some(Err(msg));
        }
    }

    let text = if !error_text.is_empty() {
        // Python: f"❌ Mistery 日报任务失败（{now:%Y-%m-%d %H:%M}）\n{error[:1500]}"
        let err = &error_text[..error_text.len().min(1500)];
        format!("❌ Mistery 日报任务失败（{}）\n{}", now_stamp(), err)
    } else {
        let p = db_path();
        let Ok(conn) = rusqlite::Connection::open(&p) else {
            let msg = format!("无法打开数据库: {}", p.display());
            if json_mode {
                return Some(Ok(json!({"ok": false, "error": msg, "sent": false})));
            }
            return Some(Err(msg));
        };
        build_ok_message(&conn, token_override.as_deref(), me_override.as_deref(), None)
    };

    if dump_text {
        return Some(Ok(json!({"ok": true, "text": text, "dump": true})));
    }

    // 未配置 webhook → 预览 + exit 0（Python 语义）
    if scan_hook_url().is_empty() {
        println!("未配置飞书 webhook，跳过发送（消息预览）：");
        println!("{}", text);
        return Some(Ok(if json_mode {
            json!({"ok": true, "sent": false, "skipped": true, "text": text})
        } else {
            json!({"ok": true, "sent": false, "skipped": true})
        }));
    }

    let ok = send_text(&text);
    if json_mode {
        Some(Ok(json!({"ok": ok, "sent": ok, "text": text})))
    } else if ok {
        Some(Ok(json!({"ok": true, "sent": true})))
    } else {
        Some(Err("飞书发送失败".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_url_encode() {
        assert_eq!(url_encode("abc-_.~"), "abc-_.~");
        assert_eq!(url_encode("扫描 报告.xlsx"), "%E6%89%AB%E6%8F%8F%20%E6%8A%A5%E5%91%8A.xlsx");
    }

    #[test]
    fn test_anchor_env_insufficient() {
        let e = anchor_env("上证指数", "sh.000001", &[1.0, 2.0], "2026-12-05");
        assert!(e["close"].is_null());
        assert!(e["above"].is_null());
    }

    #[test]
    fn test_anchor_env_full() {
        // 构造 251 根递增收line：站年线 + 多头排列 + 20日涨幅 > 0
        let closes: Vec<f64> = (1..=251).map(|i| i as f64).collect();
        let e = anchor_env("上证指数", "sh.000001", &closes, "2026-12-05");
        assert_eq!(e["close"], json!(251.0));
        assert_eq!(e["above"], json!(true));
        assert_eq!(e["aligned"], json!(true));
        assert_eq!(e["date"], json!("2026-12-05"));
    }

    #[test]
    fn test_market_env_all_bull() {
        let closes: Vec<f64> = (1..=251).map(|i| i as f64).collect();
        let a = anchor_env("上证指数", "sh.000001", &closes, "");
        let b = anchor_env("国证1000", "sz.399311", &closes, "");
        let env = market_env(&[a, b]);
        assert_eq!(env["verdict"], json!("多头（全部站上年线+均线多头排列）"));
        assert!(market_env_line(&env).starts_with("[大盘滤网] 多头"));
    }

    #[test]
    fn test_market_env_missing() {
        let a = anchor_env("上证指数", "sh.000001", &[1.0], "");
        let b = anchor_env("国证1000", "sz.399311", &[1.0], "");
        let env = market_env(&[a, b]);
        assert_eq!(env["verdict"], json!("大盘未知"));
        assert!(market_env_line(&env).contains("缺数据"));
    }

    #[test]
    fn test_detail_url_with_token() {
        let u = detail_url(42, "a.b.c");
        assert!(u.contains("scan_job=42"));
        assert!(u.contains("&at=a.b.c"));
    }

    #[test]
    fn test_py_float_str() {
        assert_eq!(py_float_str(65.0), "65.0");
        assert_eq!(py_float_str(88.5), "88.5");
        assert_eq!(py_float_str(11.0), "11.0");
    }

    #[test]
    fn test_payload_name() {
        assert_eq!(payload_name(Some(r#"{"name":"贵州茅台"}"#)), "贵州茅台");
        assert_eq!(payload_name(Some("bad json")), "");
        assert_eq!(payload_name(None), "");
    }

    #[test]
    fn test_report_url_encode() {
        let u = report_url("/tmp/每日股票分析报告_20261205.xlsx");
        assert!(u.contains("%E6%AF%8F%E6%97%A5"));
        assert!(u.ends_with(".xlsx"));
    }
}
