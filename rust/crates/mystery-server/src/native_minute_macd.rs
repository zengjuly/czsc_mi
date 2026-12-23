//! W580_MA_MODE: 盘中通知支持 Web 配置的 MA5/MA10 口径（原 MACD）
//! W532（批次 C）：czsc_mi 分钟 MACD 监控 Rust 原生化。
//!
//! 边界：外部数据源（tdx-web REST 8080）保留为外部服务；本模块只负责
//! 「取数编排 → 60m 聚合 → 写 SQLite → MACD 状态差分 → 五档通知」，
//! 与 Python `mystery.services.minute_macd` 逐字段同构。
//!
//! CLI: `mystery-server --cli minute-macd <sync|rebuild|rebuild-60m|detect|run> [args]`
//!   --bars-json <file>      : {code: [bar,...]} 分钟 K fixture（已归一，对拍用）
//!   --watchlist-json <file> : [{symbol,name,held,priority},...] 覆盖 watchlist
//!   --names-json <file>     : {code: name} 覆盖股票名称
//!   --ma5w-json <file>      : {code: bool} 站上 5 周均线（对拍用，绕开日K重采样）
//!   --now <str>             : 固定 now（'%Y-%m-%d %H:%M:%S'），对拍用
//!   --symbols a,b,c         : 显式指定代码（否则取 watchlist）
//!   --limit N               : rebuild 重拉根数
//!   --no-first-all/--no-notify/--no-sync : 对齐 Python CLI 开关

use chrono::{Duration, Local, NaiveDateTime};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::process::Command;
use crate::util::{db_path, norm_priority, tier_of, watchlist_path, py_round, env_i64, env_f64};

const MIN_BARS: usize = 40;
const REWRITE_TAIL: usize = 16;
const KEEP_30_DAYS: i64 = 20;
const KEEP_60_DAYS: i64 = 40;

fn arg<'a>(args: &'a [&'a str], key: &str) -> Option<&'a str> {
    args.iter().position(|s| *s == key).and_then(|i| args.get(i + 1)).copied()
}
fn has_flag(args: &[&str], flag: &str) -> bool {
    args.iter().any(|s| *s == flag)
}

/// Python round(x, 4)——banker's rounding，用格式化串贴近。
// W580_MA_MODE: 读取 Web 运行时配置(minute 组)——对齐 Python runtime_settings.minute_cross_options。
// 优先 MYSTERY_MIN30_* 环境变量；否则读 minute_override.json(与 native_config/cfg_meta 同路径)。
// 返回 (mode, fast, slow, deadzone_rel)。
#[derive(Clone, Copy)]
struct MinuteCfg { ma_mode: bool, fast: usize, slow: usize, deadzone_rel: f64, cooldown_min: i64 }

fn minute_override_path() -> std::path::PathBuf {
    if let Ok(v) = std::env::var("MYSTERY_MIN30_OVERRIDE") {
        if !v.trim().is_empty() { return std::path::PathBuf::from(v.trim()); }
    }
    if let Ok(v) = std::env::var("MYSTERY_RUNTIME_OVERRIDE_DIR") {
        if !v.trim().is_empty() { return std::path::PathBuf::from(v.trim()).join("minute_override.json"); }
    }
    std::path::PathBuf::from("/home/ubuntu/stock/czsc_mi/data/minute_override.json")
}

fn minute_cfg() -> MinuteCfg {
    let mut mode = "macd".to_string();
    let mut fast = 5usize;
    let mut slow = 10usize;
    let mut dz = 0.002f64;
    let mut cooldown_min = 120i64;
    // 覆盖层 JSON（键为 env 名，值字符串/数字均可）
    let p = minute_override_path();
    if let Ok(t) = std::fs::read_to_string(&p) {
        if let Ok(v) = serde_json::from_str::<Value>(&t) {
            if let Some(o) = v.as_object() {
                if let Some(x) = o.get("MYSTERY_MIN30_CROSS_MODE").and_then(|x| x.as_str()) {
                    mode = x.to_string();
                }
                if let Some(x) = o.get("MYSTERY_MIN30_MA_FAST") {
                    fast = x.as_str().and_then(|s| s.parse().ok())
                        .or_else(|| x.as_u64().map(|n| n as usize)).unwrap_or(fast);
                }
                if let Some(x) = o.get("MYSTERY_MIN30_MA_SLOW") {
                    slow = x.as_str().and_then(|s| s.parse().ok())
                        .or_else(|| x.as_u64().map(|n| n as usize)).unwrap_or(slow);
                }
                if let Some(x) = o.get("MYSTERY_MIN30_MA_DEADZONE") {
                    dz = x.as_str().and_then(|s| s.parse().ok())
                        .or_else(|| x.as_f64()).unwrap_or(dz);
                }
                if let Some(x) = o.get("MYSTERY_MIN30_NOTIFY_COOLDOWN_MIN") {
                    cooldown_min = x.as_str().and_then(|s| s.parse().ok())
                        .or_else(|| x.as_i64()).unwrap_or(cooldown_min);
                }
            }
        }
    }
    // env 优先
    if let Ok(v) = std::env::var("MYSTERY_MIN30_CROSS_MODE") { if !v.trim().is_empty() { mode = v.trim().to_string(); } }
    if let Ok(v) = std::env::var("MYSTERY_MIN30_MA_FAST") { if let Ok(n) = v.parse() { fast = n; } }
    if let Ok(v) = std::env::var("MYSTERY_MIN30_MA_SLOW") { if let Ok(n) = v.parse() { slow = n; } }
    if let Ok(v) = std::env::var("MYSTERY_MIN30_MA_DEADZONE") { if let Ok(n) = v.parse() { dz = n; } }
    if let Ok(v) = std::env::var("MYSTERY_MIN30_NOTIFY_COOLDOWN_MIN") { if let Ok(n) = v.parse() { cooldown_min = n; } }
    if fast < 1 { fast = 1; }
    if slow < 2 { slow = 2; }
    if fast >= slow { fast = slow - 1; }
    if cooldown_min < 0 { cooldown_min = 0; }
    MinuteCfg { ma_mode: mode.to_lowercase() == "ma", fast, slow,
                deadzone_rel: dz.max(0.0), cooldown_min }
}

// W580_MA_MODE: MA 快慢线交叉，输出结构兼容 macd()（dif=MA快, dea=MA慢, hist=差），
// 对齐 Python mystery.core.macd.ma_cross。
fn ma_cross_rust(closes: &[f64], fast: usize, slow: usize, dz_rel: f64) -> Value {
    let n = closes.len();
    if n < 2 {
        return json!({"dif": null, "dea": null, "hist": null,
                      "state": "未知", "raw_state": "未知", "cross": null, "bars": n});
    }
    let ma_fast = ma(closes, fast);
    let ma_slow = ma(closes, slow);
    let in_zone = |f: f64, s: f64| -> bool {
        if dz_rel <= 0.0 { false } else { (f - s).abs() < dz_rel * s.abs() }
    };
    let f = *ma_fast.last().unwrap();
    let s = *ma_slow.last().unwrap();
    let zone = in_zone(f, s);
    let raw_state = if f > s { "金叉" } else if f < s { "死叉" } else { "粘合" };
    let state = if zone { "粘合" } else { raw_state };
    let mut cross = json!(null);
    if n >= 2 && !zone {
        let (pf, ps) = (ma_fast[n - 2], ma_slow[n - 2]);
        if !in_zone(pf, ps) {
            if pf <= ps && f > s { cross = json!("golden"); }
            else if pf >= ps && f < s { cross = json!("death"); }
        }
    }
    json!({
        "dif": py_round(f, 4), "dea": py_round(s, 4),
        "hist": py_round(f - s, 4),
        "state": state, "raw_state": raw_state, "cross": cross, "bars": n,
    })
}

fn ma(values: &[f64], period: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(values.len());
    for i in 0..values.len() {
        let start = i.saturating_add(1).saturating_sub(period);
        let slice = &values[start..=i];
        out.push(slice.iter().sum::<f64>() / slice.len() as f64);
    }
    out
}


// ---------------- K 线结构 ----------------
#[derive(Clone, Debug)]
struct Bar {
    dt: String,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
    amount: Option<f64>,
}
impl Bar {
    /// W598-DS 第2步：网关 MinuteBar → 本模块 Bar。
    fn from_minute(m: crate::data_source::MinuteBar) -> Bar {
        Bar {
            dt: m.dt,
            open: m.open,
            high: m.high,
            low: m.low,
            close: m.close,
            volume: m.volume,
            amount: m.amount,
        }
    }

    fn from_json(v: &Value) -> Option<Bar> {
        let dt = v.get("dt").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if dt.is_empty() {
            return None;
        }
        Some(Bar {
            dt,
            open: v.get("open").and_then(num_f),
            high: v.get("high").and_then(num_f),
            low: v.get("low").and_then(num_f),
            close: v.get("close").and_then(num_f),
            volume: v.get("volume").and_then(num_f),
            amount: v.get("amount").and_then(num_f),
        })
    }
    fn to_json(&self) -> Value {
        json!({
            "dt": self.dt, "open": self.open, "high": self.high,
            "low": self.low, "close": self.close,
            "volume": self.volume, "amount": self.amount,
        })
    }
}
fn num_f(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

// ---------------- schema / repo ----------------
fn ensure_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS stock_kline_min30 (
            code TEXT NOT NULL, period TEXT NOT NULL, dt TEXT NOT NULL,
            open REAL, high REAL, low REAL, close REAL, volume REAL, amount REAL,
            PRIMARY KEY (code, period, dt));
         CREATE INDEX IF NOT EXISTS idx_min30_period_dt ON stock_kline_min30(period, dt);
         CREATE TABLE IF NOT EXISTS macd_state (
            code TEXT NOT NULL, freq TEXT NOT NULL, state TEXT, cross TEXT,
            dif REAL, dea REAL, hist REAL, ts TEXT, PRIMARY KEY (code, freq));
         CREATE TABLE IF NOT EXISTS macd_notify_cooldown (
            code TEXT NOT NULL, freq TEXT NOT NULL, direction TEXT NOT NULL, last_ts TEXT,
            PRIMARY KEY (code, freq, direction));",
    )
    .map_err(|e| format!("建表失败: {}", e))?;
    // W595：notify_state 保存「上一次死区外已确认状态」，与展示用 state(raw) 分离；
    // 兼容老库按需补列。
    let cols: Vec<String> = conn.prepare("PRAGMA table_info(macd_state)")
        .map_err(|e| format!("读表结构失败: {}", e))?
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| format!("读表结构失败: {}", e))?
        .filter_map(|x| x.ok()).collect();
    if !cols.iter().any(|c| c == "notify_state") {
        conn.execute("ALTER TABLE macd_state ADD COLUMN notify_state TEXT", [])
            .map_err(|e| format!("补 notify_state 列失败: {}", e))?;
    }
    // W583_ROOT: DB级触发器 —— 60m表只接受标准4个时间点。
    // 任何进程(Rust/Python/手工SQL)写入 10:00/11:00/13:30/14:30 的60m行都会被静默丢弃,
    // 从数据层根治"30m时间点混入60m导致MA错乱"的问题, 不依赖应用层自觉。
    conn.execute(
        "CREATE TRIGGER IF NOT EXISTS trg_block_bad_60m
         BEFORE INSERT ON stock_kline_min30
         WHEN NEW.period='60m' AND substr(NEW.dt,12,5) NOT IN ('10:30','11:30','14:00','15:00')
         BEGIN SELECT RAISE(IGNORE); END;",
        [],
    ).map_err(|e| format!("创建60m保护触发器失败: {}", e))?;
    Ok(())
}

/// W583_SELFHEAL: 运行前自愈 —— 清除历史残留的非标准60m行。
/// 60m标准时间点固定为 10:30/11:30/14:00/15:00, 其余必为脏数据。
/// 任何 action 在计算MA/发通知之前都会先调用, 保证通知永远基于干净数据。
fn self_heal_60m(conn: &Connection) -> usize {
    conn.execute(
        "DELETE FROM stock_kline_min30
         WHERE period='60m'
           AND substr(dt,12,5) NOT IN ('10:30','11:30','14:00','15:00')",
        [],
    ).unwrap_or(0)
}

/// W583_DOCTOR: 分钟数据健康自检(只读), 一键巡检60m污染/完整性/新鲜度/触发器。
fn doctor(conn: &Connection, healed60: usize) -> Result<Value, String> {
    let q = |sql: &str| -> Result<i64, String> {
        conn.query_row(sql, [], |r| r.get(0)).map_err(|e| format!("doctor查询失败: {}", e))
    };
    let polluted = q("SELECT COUNT(*) FROM stock_kline_min30 WHERE period='60m' AND substr(dt,12,5) NOT IN ('10:30','11:30','14:00','15:00')")?;
    let over4 = q("SELECT COUNT(*) FROM (SELECT code, substr(dt,1,10) d, COUNT(*) c FROM stock_kline_min30 WHERE period='60m' GROUP BY code,d HAVING c>4)")?;
    let codes30 = q("SELECT COUNT(DISTINCT code) FROM stock_kline_min30 WHERE period='30m'")?;
    let codes60 = q("SELECT COUNT(DISTINCT code) FROM stock_kline_min30 WHERE period='60m'")?;
    let trigger = q("SELECT COUNT(*) FROM sqlite_master WHERE type='trigger' AND name='trg_block_bad_60m'")?;
    let max30: Option<String> = conn.query_row("SELECT MAX(dt) FROM stock_kline_min30 WHERE period='30m'", [], |r| r.get(0)).ok();
    let max60: Option<String> = conn.query_row("SELECT MAX(dt) FROM stock_kline_min30 WHERE period='60m'", [], |r| r.get(0)).ok();
    Ok(json!({
        "healthy": polluted == 0 && over4 == 0 && trigger > 0,
        "healed60_this_run": healed60,
        "polluted_60m_rows": polluted,
        "days_with_over4_60m": over4,
        "codes_30m": codes30,
        "codes_60m": codes60,
        "latest_30m": max30,
        "latest_60m": max60,
        "guard_trigger": trigger > 0,
    }))
}

fn upsert_bars(conn: &mut Connection, code: &str, bars: &[Bar], period: &str) -> Result<usize, String> {
    if bars.is_empty() {
        return Ok(0);
    }
    // W582_GUARD: 60m 只接受标准4个时间点(10:30/11:30/14:00/15:00)。
    // 历史曾把30m的8个时间点误写进60m表, 污染 MA 计算。这里双重防御:
    //   1) 过滤掉非标准时间点的 bar;
    //   2) 写入前清理该 code 60m 中残留的非标准时间点行。
    const MIN60_TIMES: [&str; 4] = ["10:30", "11:30", "14:00", "15:00"];
    let bars: Vec<&Bar> = if period == "60m" {
        bars.iter().filter(|b| {
            let t: String = b.dt.chars().skip(11).take(5).collect();
            MIN60_TIMES.contains(&t.as_str())
        }).collect()
    } else {
        bars.iter().collect()
    };
    if bars.is_empty() {
        return Ok(0);
    }
    let tx = conn.transaction().map_err(|e| format!("事务失败: {}", e))?;
    if period == "60m" {
        tx.execute(
            "DELETE FROM stock_kline_min30 WHERE code=? AND period='60m'
             AND substr(dt,12,5) NOT IN ('10:30','11:30','14:00','15:00')",
            params![code],
        ).map_err(|e| format!("清理60m污染失败: {}", e))?;
    }
    let mut n = 0;
    for b in bars {
        n += tx.execute(
            "INSERT OR REPLACE INTO stock_kline_min30
             (code,period,dt,open,high,low,close,volume,amount) VALUES (?,?,?,?,?,?,?,?,?)",
            params![code, period, b.dt, b.open, b.high, b.low, b.close, b.volume, b.amount],
        ).map_err(|e| format!("写 K 线失败: {}", e))?;
    }
    tx.commit().map_err(|e| format!("提交失败: {}", e))?;
    Ok(n)
}

fn load_bars(conn: &Connection, code: &str, period: &str) -> Vec<Bar> {
    let mut stmt = match conn.prepare(
        "SELECT dt,open,high,low,close,volume,amount FROM stock_kline_min30
         WHERE code=? AND period=? ORDER BY dt",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map(params![code, period], |r| {
        Ok(Bar {
            dt: r.get(0)?,
            open: r.get(1)?, high: r.get(2)?, low: r.get(3)?, close: r.get(4)?,
            volume: r.get(5)?, amount: r.get(6)?,
        })
    });
    match rows {
        Ok(rs) => rs.filter_map(|x| x.ok()).collect(),
        Err(_) => Vec::new(),
    }
}

fn prune(conn: &Connection, period: &str, days: i64) -> Result<usize, String> {
    if days <= 0 {
        return Ok(0);
    }
    let latest: Option<String> = conn
        .query_row(
            "SELECT MAX(dt) FROM stock_kline_min30 WHERE period=?",
            params![period],
            |r| r.get(0),
        )
        .unwrap_or(None);
    let latest = match latest {
        Some(x) => x,
        None => return Ok(0),
    };
    // Python cutoff = (latest - days).strftime('%Y-%m-%d %H:%M')，含时分。
    let dt = NaiveDateTime::parse_from_str(&latest[..16], "%Y-%m-%d %H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(&latest[..16].replace('T', " "), "%Y-%m-%d %H:%M"))
        .unwrap_or_else(|_| Local::now().naive_local());
    let cutoff = (dt - Duration::days(days)).format("%Y-%m-%d %H:%M").to_string();
    conn.execute(
        "DELETE FROM stock_kline_min30 WHERE period=? AND dt < ?",
        params![period, cutoff],
    ).map_err(|e| format!("裁剪失败: {}", e))
}

fn get_state(conn: &Connection, code: &str, freq: &str) -> Option<Value> {
    conn.query_row(
        "SELECT state,cross,dif,dea,hist,ts,notify_state FROM macd_state WHERE code=? AND freq=?",
        params![code, freq],
        |r| {
            Ok(json!({
                "state": r.get::<_, Option<String>>(0)?,
                "cross": r.get::<_, Option<String>>(1)?,
                "dif": r.get::<_, Option<f64>>(2)?,
                "dea": r.get::<_, Option<f64>>(3)?,
                "hist": r.get::<_, Option<f64>>(4)?,
                "ts": r.get::<_, Option<String>>(5)?,
                "notify_state": r.get::<_, Option<String>>(6)?,
            }))
        },
    ).ok()
}

fn put_state(conn: &Connection, code: &str, freq: &str, s: &Value, ts: &str) -> Result<(), String> {
    let state = s.get("state").and_then(|v| v.as_str());
    let cross = s.get("cross").and_then(|v| v.as_str());
    let dif = s.get("dif").and_then(num_f);
    let dea = s.get("dea").and_then(num_f);
    let hist = s.get("hist").and_then(num_f);
    let notify_state = s.get("notify_state").and_then(|v| v.as_str());
    // W595：先插后更，未显式提供 notify_state 时保留旧值。
    // 杜绝 rebuild / 指数分钟同步等辅助写入冲掉通知差分基准。
    conn.execute(
        "INSERT OR IGNORE INTO macd_state (code,freq,state,cross,dif,dea,hist,ts,notify_state)
         VALUES (?,?,?,?,?,?,?,?,?)",
        params![code, freq, state, cross, dif, dea, hist, ts, notify_state],
    ).map_err(|e| format!("写状态失败: {}", e))?;
    conn.execute(
        "UPDATE macd_state SET state=?,cross=?,dif=?,dea=?,hist=?,ts=?,
         notify_state=COALESCE(?,notify_state) WHERE code=? AND freq=?",
        params![state, cross, dif, dea, hist, ts, notify_state, code, freq],
    ).map_err(|e| format!("写状态失败: {}", e))?;
    Ok(())
}

/// W595：同 (code,freq,to) 冷却窗口（分钟）。返回 true 表示应抑制重复通知。
fn in_cooldown(conn: &Connection, code: &str, freq: &str, to: &str,
               ts: &str, cooldown_min: i64) -> bool {
    if cooldown_min <= 0 { return false; }
    let last: Option<String> = conn.query_row(
        "SELECT last_ts FROM macd_notify_cooldown WHERE code=? AND freq=? AND direction=?",
        params![code, freq, to], |r| r.get(0)).ok();
    let Some(last) = last else { return false; };
    let parse = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").ok();
    match (parse(&last), parse(ts)) {
        (Some(a), Some(b)) => (b - a).num_minutes() < cooldown_min,
        _ => false,
    }
}

fn touch_cooldown(conn: &Connection, code: &str, freq: &str, to: &str, ts: &str) {
    let _ = conn.execute(
        "INSERT OR REPLACE INTO macd_notify_cooldown (code,freq,direction,last_ts) VALUES (?,?,?,?)",
        params![code, freq, to, ts],
    );
}

fn states_count(conn: &Connection) -> i64 {
    conn.query_row("SELECT COUNT(*) FROM macd_state", [], |r| r.get(0)).unwrap_or(0)
}

// ---------------- 60m 聚合 + 未收盘剔除 ----------------
/// 对齐 ms.aggregate_60min：按日期分组（保持首次出现顺序），天内按 dt 排序，每2根合并。
fn aggregate_60min(bars: &[Bar]) -> Vec<Bar> {
    let mut order: Vec<String> = Vec::new();
    let mut by_day: std::collections::BTreeMap<String, Vec<Bar>> = std::collections::BTreeMap::new();
    for b in bars {
        let day = b.dt.get(..10).unwrap_or("").to_string();
        if !by_day.contains_key(&day) {
            order.push(day.clone());
        }
        by_day.entry(day).or_default().push(b.clone());
    }
    let mut out = Vec::new();
    for day in order {
        let mut day_bars = by_day.remove(&day).unwrap_or_default();
        day_bars.sort_by(|a, b| a.dt.cmp(&b.dt));
        let mut i = 0;
        while i < day_bars.len() {
            let chunk = &day_bars[i..std::cmp::min(i + 2, day_bars.len())];
            let closes: Vec<f64> = chunk.iter().filter_map(|c| c.close).collect();
            if closes.is_empty() {
                i += 2;
                continue;
            }
            let highs: Vec<f64> = chunk.iter().filter_map(|c| c.high).collect();
            let lows: Vec<f64> = chunk.iter().filter_map(|c| c.low).collect();
            out.push(Bar {
                dt: chunk.last().unwrap().dt.clone(),
                open: chunk.first().and_then(|c| c.open),
                high: highs.into_iter().fold(None, |a, x| Some(a.map_or(x, |m| m.max(x)))),
                low: lows.into_iter().fold(None, |a, x| Some(a.map_or(x, |m| m.min(x)))),
                close: Some(*closes.last().unwrap()),
                volume: Some(chunk.iter().map(|c| c.volume.unwrap_or(0.0)).sum()),
                amount: Some(chunk.iter().map(|c| c.amount.unwrap_or(0.0)).sum()),
            });
            i += 2;
        }
    }
    out
}

/// 对齐 _drop_unclosed_bar：从尾部剔除 dt 时刻 > now 的 bar。
fn drop_unclosed(bars: Vec<Bar>, now: &NaiveDateTime) -> Vec<Bar> {
    let mut out = bars;
    while let Some(last) = out.last() {
        let s: String = last.dt.chars().take(16).collect();
        match NaiveDateTime::parse_from_str(&s, "%Y-%m-%d %H:%M") {
            Ok(dt) if &dt > now => { out.pop(); }
            _ => break,
        }
    }
    out
}

// ---------------- MACD 算法 ----------------
fn ema(values: &[f64], period: usize) -> Vec<f64> {
    if values.is_empty() {
        return Vec::new();
    }
    let alpha = 2.0 / (period as f64 + 1.0);
    let mut out = vec![values[0]];
    for &v in &values[1..] {
        let prev = *out.last().unwrap();
        out.push(v * alpha + prev * (1.0 - alpha));
    }
    out
}

fn in_deadzone(dif: f64, dea: f64, abs_min: f64, rel: f64) -> bool {
    if abs_min <= 0.0 && rel <= 0.0 {
        return false;
    }
    let thr = abs_min.max(rel * dif.abs().max(dea.abs()));
    (dif - dea).abs() < thr
}

/// 对齐 macd()：返回 dif/dea/hist/state/raw_state/cross/bars。
fn macd(closes: &[f64], da: f64, dr: f64) -> Value {
    let n = closes.len();
    if n < 2 {
        return json!({
            "dif": null, "dea": null, "hist": null,
            "state": "未知", "raw_state": "未知", "cross": null, "bars": n,
        });
    }
    let ef = ema(closes, 12);
    let es = ema(closes, 26);
    let dif_list: Vec<f64> = ef.iter().zip(&es).map(|(f, s)| f - s).collect();
    let dea_list = ema(&dif_list, 9);
    let dif = *dif_list.last().unwrap();
    let dea = *dea_list.last().unwrap();
    let hist = (dif - dea) * 2.0;
    let zone = in_deadzone(dif, dea, da, dr);
    let raw_state = if dif > dea { "金叉" } else if dif < dea { "死叉" } else { "粘合" };
    let state = if zone { "粘合" } else { raw_state };
    let mut cross = Value::Null;
    if !zone {
        let (pd, pe) = (dif_list[n - 2], dea_list[n - 2]);
        if !in_deadzone(pd, pe, da, dr) {
            if pd <= pe && dif > dea { cross = json!("golden"); }
            else if pd >= pe && dif < dea { cross = json!("death"); }
        }
    }
    json!({
        "dif": py_round(dif, 4), "dea": py_round(dea, 4), "hist": py_round(hist, 4),
        "state": state, "raw_state": raw_state, "cross": cross, "bars": n,
    })
}

// ---------------- watchlist / 名称 / 5周均线 ----------------
struct WatchInfo {
    code: String,
    name: String,
    held: bool,
    priority: i64,
    above_5w: bool,
}


fn load_json_file(path: &str) -> Result<Value, String> {
    let s = std::fs::read_to_string(path).map_err(|e| format!("读取 {} 失败: {}", path, e))?;
    serde_json::from_str(&s).map_err(|e| format!("解析 {} 失败: {}", path, e))
}

fn load_watch(args: &[&str]) -> Vec<WatchInfo> {
    // fixture 覆盖
    if let Some(f) = arg(args, "--watchlist-json") {
        if let Ok(v) = load_json_file(f) {
            let arr = v.as_array().cloned().unwrap_or_default();
            let mut out = Vec::new();
            for it in arr {
                let code = it.get("symbol").and_then(|x| x.as_str()).unwrap_or("").to_string();
                if code.is_empty() { continue; }
                out.push(WatchInfo {
                    code,
                    name: it.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    held: it.get("held").and_then(|x| x.as_bool()).unwrap_or(false),
                    priority: norm_priority(it.get("priority").unwrap_or(&json!(9))),
                    above_5w: false,
                });
            }
            return out;
        }
    }
    // 默认读 watchlist.json
    let p = watchlist_path();
    let text = match std::fs::read_to_string(&p) { Ok(t) => t, Err(_) => return Vec::new() };
    let data: Value = match serde_json::from_str(&text) { Ok(d) => d, Err(_) => return Vec::new() };
    let empty: Vec<Value> = Vec::new();
    let arr = if let Some(a) = data.as_array() { a }
              else { data.get("items").and_then(|x| x.as_array()).unwrap_or(&empty) };
    arr.iter().filter_map(|it| {
        let code = it.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
        if code.is_empty() { return None; }
        Some(WatchInfo {
            code: code.to_string(),
            name: it.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            held: it.get("held").and_then(|x| x.as_bool()).unwrap_or(false),
            priority: norm_priority(it.get("priority").unwrap_or(&json!(9))),
            above_5w: false,
        })
    }).collect()
}

fn name_of(conn: &Connection, code: &str, fallback: &str) -> String {
    // 优先查库 stock_industry_info.code_name（对齐 MysteryDB.get_stock_name）
    for sql in [
        "SELECT code_name FROM stock_industry_info WHERE code=?",
        "SELECT name FROM stock_industry_info WHERE code=?",
    ] {
        if let Ok(v) = conn.query_row(sql, params![code], |r| r.get::<_, String>(0)) {
            if !v.is_empty() { return v; }
        }
    }
    fallback.to_string()
}

fn load_names_map(args: &[&str]) -> Map<String, Value> {
    if let Some(f) = arg(args, "--names-json") {
        if let Ok(Value::Object(m)) = load_json_file(f) { return m; }
    }
    Map::new()
}
fn load_ma5w_map(args: &[&str]) -> Map<String, Value> {
    if let Some(f) = arg(args, "--ma5w-json") {
        if let Ok(Value::Object(m)) = load_json_file(f) { return m; }
    }
    Map::new()
}

// ---------------- 取数（fixture / tdx-web 外部源）----------------
/// fixture: {code: [bar,...]}（已归一）；生产：data_source 网关（W598-DS）。
fn fetch_bars(code: &str, fixture: &Option<Map<String, Value>>, limit: Option<usize>) -> Vec<Bar> {
    fetch_bars_ex(code, fixture, limit).0
}

/// W598 第6步：带失败原因的取数——rebuild/sync 结果输出 failed 名单，
/// 便于区分"数据源不覆盖该品种（板块/指数）"与"瞬时网络失败"。
fn fetch_bars_ex(code: &str, fixture: &Option<Map<String, Value>>, limit: Option<usize>)
    -> (Vec<Bar>, Option<String>)
{
    if let Some(m) = fixture {
        if let Some(arr) = m.get(code).and_then(|v| v.as_array()) {
            let mut bars: Vec<Bar> = arr.iter().filter_map(Bar::from_json).collect();
            if let Some(n) = limit {
                if bars.len() > n { bars = bars.split_off(bars.len() - n); }
            }
            return (bars, None);
        }
        return (Vec::new(), Some("fixture 无该代码".to_string()));
    }
    // W598-DS 第2步：生产取数统一走 data_source 网关
    // （品种路由 + 端点 fallback + ×1000 还原 + 失败原因），本模块不再内联 HTTP。
    let (bars, err) = crate::data_source::fetch_minute_bars(code, "minute30", limit.unwrap_or(200));
    let bars = bars.into_iter().map(Bar::from_minute).collect();
    (bars, err)
}

fn load_bars_fixture(args: &[&str]) -> Option<Map<String, Value>> {
    arg(args, "--bars-json").and_then(|f| load_json_file(f).ok()).and_then(|v| match v {
        Value::Object(m) => Some(m),
        _ => None,
    })
}

fn codes_from_args(args: &[&str]) -> Option<Vec<String>> {
    arg(args, "--symbols").map(|s| {
        s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
    })
}

fn now_from_args(args: &[&str]) -> NaiveDateTime {
    if let Some(s) = arg(args, "--now") {
        let t = s.trim().to_string();
        if let Ok(dt) = NaiveDateTime::parse_from_str(&t, "%Y-%m-%d %H:%M:%S") { return dt; }
        let t2 = format!("{}:00", t.trim_end_matches(':'));
        if let Ok(dt) = NaiveDateTime::parse_from_str(&t2, "%Y-%m-%d %H:%M:%S") { return dt; }
    }
    Local::now().naive_local()
}
fn now_str(args: &[&str]) -> String {
    arg(args, "--now").map(|s| {
        let t = s.trim().to_string();
        if t.len() == 16 { format!("{}:00", t) } else { t }
    }).unwrap_or_else(|| Local::now().format("%Y-%m-%d %H:%M:%S").to_string())
}

// ---------------- action: sync / rebuild / rebuild-60m ----------------
fn sync_watchlist(conn: &mut Connection, args: &[&str], codes: &[String]) -> Result<Value, String> {
    let fixture = load_bars_fixture(args);
    let mut ok = 0;
    let mut fail = 0;
    let mut written = 0usize;
    let mut failed: Vec<Value> = Vec::new();
    for code in codes {
        let (bars, reason) = fetch_bars_ex(code, &fixture, None);
        if bars.is_empty() {
            fail += 1;
            failed.push(json!({"code": code, "reason": reason.unwrap_or_default()}));
            continue;
        }
        let tail30: Vec<Bar> = if bars.len() > REWRITE_TAIL {
            bars[bars.len() - REWRITE_TAIL..].to_vec()
        } else { bars.clone() };
        written += upsert_bars(conn, code, &tail30, "30m")?;
        let bars60 = aggregate_60min(&bars);
        if !bars60.is_empty() {
            written += upsert_bars(conn, code, &bars60, "60m")?;
        }
        ok += 1;
    }
    let pruned30 = prune(conn, "30m", env_i64("MYSTERY_MIN30_KEEP_DAYS", KEEP_30_DAYS))?;
    let pruned60 = prune(conn, "60m", env_i64("MYSTERY_MIN60_KEEP_DAYS", KEEP_60_DAYS))?;
    Ok(json!({
        "codes_total": codes.len(), "ok": ok, "fail": fail,
        "failed": failed, "bars_written": written, "bars_pruned": pruned30 + pruned60,
        "elapsed_s": 0.0, "workers": workers(codes.len()),
    }))
}

fn rebuild_history(conn: &mut Connection, args: &[&str], codes: &[String]) -> Result<Value, String> {
    let fixture = load_bars_fixture(args);
    let limit = arg(args, "--limit").and_then(|s| s.parse().ok());
    let mut ok = 0;
    let mut fail = 0;
    let mut written = 0usize;
    let mut failed: Vec<Value> = Vec::new();
    for code in codes {
        let (bars, reason) = fetch_bars_ex(code, &fixture, limit);
        if bars.is_empty() {
            fail += 1;
            failed.push(json!({"code": code, "reason": reason.unwrap_or_default()}));
            continue;
        }
        written += upsert_bars(conn, code, &bars, "30m")?;
        let bars60 = aggregate_60min(&bars);
        if !bars60.is_empty() {
            written += upsert_bars(conn, code, &bars60, "60m")?;
        }
        ok += 1;
    }
    Ok(json!({
        "codes_total": codes.len(), "ok": ok, "fail": fail,
        "failed": failed, "bars_written": written, "elapsed_s": 0.0, "rebuild": true,
    }))
}

fn rebuild_60m(conn: &mut Connection, codes: &[String]) -> Result<Value, String> {
    let mut ok = 0;
    let mut fail = 0;
    let mut written = 0usize;
    for code in codes {
        let bars30 = load_bars(conn, code, "30m");
        conn.execute(
            "DELETE FROM stock_kline_min30 WHERE code=? AND period='60m'",
            params![code],
        ).map_err(|e| format!("清 60m 失败: {}", e))?;
        if !bars30.is_empty() {
            let agg = aggregate_60min(&bars30);
            if !agg.is_empty() {
                written += upsert_bars(conn, code, &agg, "60m")?;
            }
        }
        ok += 1;
    }
    let _ = &mut fail;
    Ok(json!({
        "codes_total": codes.len(), "ok": ok, "fail": fail,
        "bars_written": written, "elapsed_s": 0.0, "rebuild_60m": true,
    }))
}

fn workers(n: usize) -> usize {
    let w = env_i64("MYSTERY_MIN30_WORKERS", 8).max(1) as usize;
    std::cmp::max(1, std::cmp::min(w, n.max(1)))
}

// ---------------- action: detect / run ----------------
fn analyze_one(conn: &Connection, code: &str, now: &NaiveDateTime, da: f64, dr: f64, cfg: &MinuteCfg) -> Value {
    let mut out = Map::new();
    for period in ["30m", "60m"] {
        let bars = drop_unclosed(load_bars(conn, code, period), now);
        if bars.len() < MIN_BARS { continue; }
        let closes: Vec<f64> = bars.iter().filter_map(|b| b.close).collect();
        // W580_MA_MODE: 按 Web 配置选口径（ma=MA快/慢线交叉; macd=原DIF/DEA）
        let r = if cfg.ma_mode {
            ma_cross_rust(&closes, cfg.fast, cfg.slow, cfg.deadzone_rel)
        } else {
            macd(&closes, da, dr)
        };
        out.insert(period.to_string(), json!({
            "dif": r.get("dif"), "dea": r.get("dea"), "hist": r.get("hist"),
            "state": r.get("state"), "raw_state": r.get("raw_state"),
            "cross": r.get("cross"), "bars": r.get("bars"),
            "ma_mode": cfg.ma_mode, "fast": cfg.fast, "slow": cfg.slow,
        }));
    }
    Value::Object(out)
}

fn detect_crosses(conn: &mut Connection, args: &[&str], watch: &[WatchInfo]) -> Result<Value, String> {
    let first_run = states_count(conn) == 0;
    let now_dt = now_from_args(args);
    let ts = now_str(args);
    let da = env_f64("MYSTERY_MACD_DEADZONE_ABS", 0.01);
    let dr = env_f64("MYSTERY_MACD_DEADZONE_REL", 0.02);
    let cfg = minute_cfg();  // W580_MA_MODE: 每轮读一次 Web 配置
    let first_all = !has_flag(args, "--no-first-all");
    let names = load_names_map(args);
    let ma5w = load_ma5w_map(args);

    let mut events: Vec<Value> = Vec::new();
    for w in watch {
        let states = analyze_one(conn, &w.code, &now_dt, da, dr, &cfg);
        let obj = match states.as_object() { Some(o) => o, None => continue };
        for (freq, summ) in obj {
            let freq = freq.as_str();
            let raw = summ.get("raw_state").and_then(|v| v.as_str())
                .or_else(|| summ.get("state").and_then(|v| v.as_str())).unwrap_or("");
            let cur = summ.get("state").and_then(|v| v.as_str()).unwrap_or("");
            let prev = get_state(conn, &w.code, freq);
            let prev_state = prev.as_ref().and_then(|p| p.get("state"))
                .and_then(|v| v.as_str()).unwrap_or("").to_string();
            // W595：通知差分基于「上一次死区外已确认状态」notify_state，
            // 展示仍写 state=raw；粘合期 raw 提前翻转不再污染通知差分。
            let prev_notify = prev.as_ref()
                .and_then(|p| p.get("notify_state").and_then(|v| v.as_str()))
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| prev_state.clone());
            let mut notify_state = prev_notify.clone();
            if matches!(cur, "金叉" | "死叉") && matches!(raw, "金叉" | "死叉") {
                notify_state = raw.to_string();
                let fire = match &prev {
                    None => first_all,
                    Some(_) => prev_notify != raw,
                };
                if fire && !in_cooldown(conn, &w.code, freq, raw, &ts, cfg.cooldown_min) {
                    let name = names.get(&w.code).and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| name_of(conn, &w.code, &w.name));
                    events.push(json!({
                        "code": w.code, "name": name, "freq": freq,
                        "from": if prev.is_none() { json!("首次") } else { json!(prev_notify) },
                        "to": raw,
                        "dif": summ.get("dif"), "dea": summ.get("dea"),
                        "hist": summ.get("hist"), "ts": ts,
                        "ma_mode": summ.get("ma_mode"), "fast": summ.get("fast"),
                        "slow": summ.get("slow"),
                    }));
                    touch_cooldown(conn, &w.code, freq, raw, &ts);
                }
            }
            // 状态表每轮写 state=raw（供展示）+ notify_state（供差分）
            let mut to_store = summ.clone();
            to_store["state"] = json!(raw);
            to_store["notify_state"] = json!(notify_state);
            put_state(conn, &w.code, freq, &to_store, &ts)?;
        }
    }
    // annotate：held / priority / tier / above_5w（仅金叉事件算 5w）
    for e in &mut events {
        let code = e.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let wi = watch.iter().find(|w| w.code == code);
        let held = wi.map(|w| w.held).unwrap_or(false);
        let priority = wi.map(|w| w.priority).unwrap_or(9);
        let above = e.get("to").and_then(|v| v.as_str()) == Some("金叉")
            && ma5w.get(&code).and_then(|v| v.as_bool()).unwrap_or(false);
        e["held"] = json!(held);
        e["priority"] = json!(priority);
        e["tier"] = json!(tier_of(held, priority));
        e["above_5w"] = json!(above);
    }
    Ok(json!({
        "events": events, "first_run": first_run,
        "detail": {}, "codes": watch.len(),
    }))
}

/// 飞书通知：curl 子进程（零外部依赖），对齐 native_watch_check 模板。
fn send_notification(text: &str, ma_mode: bool) -> bool {
    if text.is_empty() { return false; }
    let tag = if ma_mode { "均线MA" } else { "MACD" };
    let prefix = format!("[CZSC-MI {} · O3]\n", tag);
    let body = format!("【O3】{}{}", prefix, text);
    let payload = json!({"msg_type": "text", "content": {"text": body}}).to_string();
    let url = crate::feishu::channel_webhook_url("macd", crate::feishu::HOOK_DEFAULT_MACD);
    crate::feishu::post_json(&url, &payload, 8)
}

/// 对齐 format_notification：五档 + 档内细分 + 🔥强势；首次两段式。
pub fn format_notification(events: &[Value], first_run: bool, max_lines: usize) -> String {
    if events.is_empty() { return String::new(); }
    let mut lines: Vec<String> = Vec::new();
    // W580_TITLE_DYNAMIC: 标题随口径（取首条事件 ma_mode）
    let any_ma = events.first().and_then(|e| e.get("ma_mode")).and_then(|v| v.as_bool()).unwrap_or(false);
    if first_run {
        let t = if any_ma { "【均线监控·首次基线】自选股当前金叉/死叉状态（MA口径，后续仅报变更）" }
                else { "【MACD监控·首次基线】自选股当前金叉/死叉状态（后续仅报变更）" };
        lines.push(t.to_string());
    } else {
        let t = if any_ma { "【均线金叉/死叉变更·MA口径】" } else { "【MACD金叉/死叉变更】" };
        lines.push(t.to_string());
    }
    lines.push(format!("时间 {}　共 {} 条", &now_str(&[])[..16], events.len()));

    let mut shown = 0usize;
    fn section(lines: &mut Vec<String>, group: &[&Value], label: &str,
               shown: &mut usize, max_lines: usize, first: bool) {
        if group.is_empty() { return; }
        lines.push(format!("\n{}（{} 条）：", label, group.len()));
        let mut n = 0;
        for e in group {
            if *shown >= max_lines {
                lines.push(format!("  … 本类另有 {} 条未展开", group.len() - n));
                break;
            }
            let name = e.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let tag = if name.is_empty() { String::new() } else { format!("{} ", name) };
            let fr_v = e.get("from").and_then(|v| v.as_str()).unwrap_or("");
            let fr = if fr_v.is_empty() || fr_v == "首次" { String::new() }
                     else { format!("（原{}）", fr_v) };
            let ma_mode = e.get("ma_mode").and_then(|v| v.as_bool()).unwrap_or(false);
            let fast = e.get("fast").and_then(|v| v.as_u64()).unwrap_or(5);
            let slow = e.get("slow").and_then(|v| v.as_u64()).unwrap_or(10);
            let v1 = e.get("dif").map(fmt_num).unwrap_or_default();
            let v2 = e.get("dea").map(fmt_num).unwrap_or_default();
            let (l1, l2) = if ma_mode {
                (format!("MA{}", fast), format!("MA{}", slow))
            } else { ("DIF".to_string(), "DEA".to_string()) };
            let freq = e.get("freq").and_then(|v| v.as_str()).unwrap_or("");
            let code = e.get("code").and_then(|v| v.as_str()).unwrap_or("");
            let strong = if !first && e.get("above_5w").and_then(|v| v.as_bool()).unwrap_or(false)
                && e.get("to").and_then(|v| v.as_str()) == Some("金叉")
                && freq == "60m" { " 🔥强势" } else { "" };
            lines.push(format!("  · {}{} {} {}={} {}={}{}{}",
                tag, code, freq, l1, v1, l2, v2, fr, strong));
            *shown += 1;
            n += 1;
        }
        lines.push(format!("  （本类展示 {}/{} 条）", n, group.len()));
    }

    if first_run {
        let golden: Vec<&Value> = events.iter().filter(|e| e.get("to").and_then(|v| v.as_str()) == Some("金叉")).collect();
        let death: Vec<&Value> = events.iter().filter(|e| e.get("to").and_then(|v| v.as_str()) == Some("死叉")).collect();
        section(&mut lines, &golden, "🟢 金叉", &mut shown, max_lines, true);
        section(&mut lines, &death, "🔴 死叉", &mut shown, max_lines, true);
        return lines.join("\n");
    }

    let tiers = [
        ("held", "⭐ 持仓股（最高优先级）"),
        ("P1", "🔴 优先级1"),
        ("P2", "🟠 优先级2"),
        ("P3", "🟡 优先级3"),
        ("P9", "⚪ 默认（优先级9）"),
    ];
    for (key, label) in tiers {
        let bucket: Vec<&Value> = events.iter().filter(|e| e_tier(e) == key).collect();
        if bucket.is_empty() { continue; }
        lines.push(format!("\n━━ {}（共 {} 条）━━", label, bucket.len()));
        let death: Vec<&Value> = bucket.iter().copied().filter(|e| e.get("to").and_then(|v| v.as_str()) == Some("死叉")).collect();
        let g60: Vec<&Value> = bucket.iter().copied().filter(|e| {
            e.get("to").and_then(|v| v.as_str()) == Some("金叉") && e.get("freq").and_then(|v| v.as_str()) == Some("60m")
        }).collect();
        let g30: Vec<&Value> = bucket.iter().copied().filter(|e| {
            e.get("to").and_then(|v| v.as_str()) == Some("金叉") && e.get("freq").and_then(|v| v.as_str()) == Some("30m")
        }).collect();
        section(&mut lines, &death, "🔴 死叉", &mut shown, max_lines, false);
        section(&mut lines, &g60, "🟢 60分钟金叉", &mut shown, max_lines, false);
        section(&mut lines, &g30, "🟢 30分钟金叉", &mut shown, max_lines, false);
    }
    lines.join("\n")
}
fn e_tier(e: &Value) -> &'static str {
    if let Some(t) = e.get("tier").and_then(|v| v.as_str()) {
        if matches!(t, "held" | "P1" | "P2" | "P3" | "P9") {
            return match t { "held" => "held", "P1" => "P1", "P2" => "P2", "P3" => "P3", _ => "P9" };
        }
    }
    if e.get("held").and_then(|v| v.as_bool()).unwrap_or(false) { return "held"; }
    match e.get("priority").and_then(|v| v.as_i64()).unwrap_or(9) {
        1 => "P1", 2 => "P2", 3 => "P3", _ => "P9",
    }
}
fn fmt_num(v: &Value) -> String {
    match v {
        Value::Null => "None".to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}

/// W596：仅更新指定代码的 macd_state（供外部数据源同步脚本调用），
/// 不检测翻转、不发通知、不写冷却表；state=raw 供展示，notify_state 保留差分基准。
fn state_update(conn: &mut Connection, args: &[&str], codes: &[String]) -> Result<Value, String> {
    let ts = now_str(args);
    let now_dt = now_from_args(args);
    let da = env_f64("MYSTERY_MACD_DEADZONE_ABS", 0.01);
    let dr = env_f64("MYSTERY_MACD_DEADZONE_REL", 0.02);
    let cfg = minute_cfg();
    let mut updated = 0usize;
    for code in codes {
        let states = analyze_one(conn, code, &now_dt, da, dr, &cfg);
        let Some(obj) = states.as_object() else { continue };
        for (freq, summ) in obj {
            let raw = summ.get("raw_state").and_then(|v| v.as_str())
                .or_else(|| summ.get("state").and_then(|v| v.as_str())).unwrap_or("");
            let cur = summ.get("state").and_then(|v| v.as_str()).unwrap_or("");
            let prev = get_state(conn, code, freq);
            let prev_notify = prev.as_ref()
                .and_then(|p| p.get("notify_state").and_then(|v| v.as_str()))
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .or_else(|| prev.as_ref().and_then(|p| p.get("state").and_then(|v| v.as_str())).map(|s| s.to_string()))
                .unwrap_or_default();
            let notify_state = if matches!(cur, "金叉" | "死叉") && matches!(raw, "金叉" | "死叉") {
                raw.to_string()
            } else { prev_notify };
            let mut to_store = summ.clone();
            to_store["state"] = json!(raw);
            to_store["notify_state"] = json!(notify_state);
            put_state(conn, code, freq, &to_store, &ts)?;
            updated += 1;
        }
    }
    Ok(json!({"ok": true, "codes": codes.len(), "updated": updated}))
}

// ---------------- minute-sync（W598-DS 第4步：收编 rust/scripts/sync_index_min30.py）----------------
/// 指数/ETF/板块 30m 定时同步的唯一实现（原 Python 脚本语义对齐）：
/// 网关取数 → 升序去重 → 30m 全量 upsert → 本地聚合 60m 全量 upsert → 进程内 state-update。
/// 目标清单与原脚本 DEFAULT_TARGETS 一致（8 指数 + 3 ETF + 5 板块，共 16 只）；
/// 路由由 data_source 网关按代码自动判定，无需 kind 映射。
const MINUTE_SYNC_TARGETS: [(&str, &str); 16] = [
    ("000001.SH", "上证指数"),
    ("399001.SZ", "深证成指"),
    ("399006.SZ", "创业板指"),
    ("000300.SH", "沪深300"),
    ("000016.SH", "上证50"),
    ("000905.SH", "中证500"),
    ("000688.SH", "科创50"),
    ("000852.SH", "中证1000"),
    ("513130.SH", "恒生科技ETF"),
    ("159742.SZ", "恒生科技ETF(官方)"),
    ("159920.SZ", "恒生ETF"),
    ("881105.SH", "农林牧渔"),
    ("881252.SH", "医药商业"),
    ("881290.SH", "航海装备"),
    ("881314.SH", "机器人"),
    ("881459.SH", "电力"),
];

fn minute_sync(conn: &mut Connection, args: &[&str]) -> Result<Value, String> {
    let dry = has_flag(args, "--dry-run");
    let limit: usize = arg(args, "--limit")
        .and_then(|s| s.trim().parse().ok())
        .or_else(|| std::env::var("MYSTERY_MIN30_BAR_LIMIT").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(200);
    let targets: Vec<String> = codes_from_args(args).unwrap_or_else(|| {
        MINUTE_SYNC_TARGETS.iter().map(|(c, _)| c.to_string()).collect()
    });
    let name_of = |code: &str| -> &'static str {
        MINUTE_SYNC_TARGETS
            .iter()
            .find(|(c, _)| *c == code)
            .map(|(_, n)| *n)
            .unwrap_or("")
    };
    let mut results: Vec<Value> = Vec::new();
    let mut ok_codes: Vec<String> = Vec::new();
    for code in &targets {
        let (mut bars, err) = crate::data_source::fetch_minute_bars(code, "minute30", limit);
        if bars.is_empty() {
            results.push(json!({"code": code, "ok": false, "error": err.unwrap_or_else(|| "无分钟数据".into())}));
            continue;
        }
        let mut bars: Vec<Bar> = bars.into_iter().map(Bar::from_minute).collect();
        // 防御性升序 + dt 去重（对齐原脚本 fetch_bars 语义）
        bars.sort_by(|a, b| a.dt.cmp(&b.dt));
        let mut seen = std::collections::HashSet::new();
        bars.retain(|b| seen.insert(b.dt.clone()));
        let latest = bars.last().map(|b| b.dt.clone()).unwrap_or_default();
        if dry {
            results.push(json!({"code": code, "ok": true, "bars30": bars.len(), "latest": latest, "dry_run": true}));
            continue;
        }
        let n30 = upsert_bars(conn, code, &bars, "30m")?;
        let b60 = aggregate_60min(&bars);
        let n60 = if b60.is_empty() { 0 } else { upsert_bars(conn, code, &b60, "60m")? };
        ok_codes.push(code.clone());
        results.push(json!({
            "code": code, "name": name_of(code), "ok": true,
            "bars30": bars.len(), "wrote30": n30, "bars60": b60.len(), "wrote60": n60,
            "latest": latest,
        }));
    }
    // W596：macd_state 唯一写入者 —— 进程内直调 state-update（不发通知、不写冷却）。
    let su = if dry {
        json!({"ok": true, "updated": 0, "dry_run": true})
    } else {
        state_update(conn, &[], &ok_codes)?
    };
    let all_ok = results.iter().all(|r| r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false))
        && su.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    Ok(json!({
        "ok": all_ok,
        "targets": targets.len(),
        "synced_at": Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        "state_update": su,
        "results": results,
    }))
}

// ---------------- 分发 ----------------
pub fn run(args: &[&str]) -> Option<Result<Value, String>> {
    if args.first() != Some(&"minute-macd") { return None; }
    Some(run_minute_macd(&args[1..]))
}

fn run_minute_macd(args: &[&str]) -> Result<Value, String> {
    let action = args.first().copied().unwrap_or("run");
    let watch = load_watch(args);
    let codes: Vec<String> = codes_from_args(args).unwrap_or_else(|| watch.iter().map(|w| w.code.clone()).collect());
    let path = db_path();
    let mut conn = Connection::open(&path).map_err(|e| format!("打开 DB 失败: {}", e))?;
    ensure_schema(&conn)?;
    // W583_SELFHEAL: 任何计算/通知前先自愈, 保证 MA 永远基于干净60m数据
    let healed60 = self_heal_60m(&conn);

    match action {
        // 内部调试：从 --events-json 读事件，格式化为飞书文本（对拍用，不发送）。
        "format-notify" => {
            let f = arg(args, "--events-json").ok_or("format-notify 需要 --events-json <file>")?;
            let v = load_json_file(f)?;
            let arr = v.as_array().cloned().unwrap_or_default();
            let first = has_flag(args, "--first");
            Ok(json!({"text": format_notification(&arr, first, 60)}))
        }
        "doctor" => doctor(&conn, healed60),
        "state-update" => state_update(&mut conn, args, &codes),
        "minute-sync" => minute_sync(&mut conn, args), // W598-DS 第4步
        "sync" => sync_watchlist(&mut conn, args, &codes),
        "rebuild" => rebuild_history(&mut conn, args, &codes),
        "rebuild-60m" => rebuild_60m(&mut conn, &codes),
        "detect" => {
            let det = detect_crosses(&mut conn, args, &watch)?;
            let events = det.get("events").cloned().unwrap_or(json!([]));
            let arr = events.as_array().cloned().unwrap_or_default();
            let mut out = json!({
                "first_run": det.get("first_run"),
                "event_count": arr.len(),
                "events": events,
                "healed_60m": healed60,
            });
            let notified = if !arr.is_empty() && !has_flag(args, "--no-notify") {
                let text = format_notification(&arr, det.get("first_run").and_then(|v| v.as_bool()).unwrap_or(false), 60);
                send_notification(&text, minute_cfg().ma_mode)
            } else { false };
            out["notified"] = json!(notified);
            Ok(out)
        }
        "run" | _ => {
            let mut result = Map::new();
            if !has_flag(args, "--no-sync") {
                result.insert("sync".to_string(), sync_watchlist(&mut conn, args, &codes)?);
            }
            let det = detect_crosses(&mut conn, args, &watch)?;
            let events = det.get("events").cloned().unwrap_or(json!([]));
            let arr = events.as_array().cloned().unwrap_or_default();
            result.insert("first_run".to_string(), det.get("first_run").cloned().unwrap_or(json!(false)));
            result.insert("events".to_string(), events);
            result.insert("event_count".to_string(), json!(arr.len()));
            result.insert("healed_60m".to_string(), json!(healed60));
            let notified = if !arr.is_empty() && !has_flag(args, "--no-notify") {
                let text = format_notification(&arr, det.get("first_run").and_then(|v| v.as_bool()).unwrap_or(false), 60);
                send_notification(&text, minute_cfg().ma_mode)
            } else { false };
            result.insert("notified".to_string(), json!(notified));
            Ok(Value::Object(result))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ema_seed() {
        let r = ema(&[10.0, 20.0, 30.0], 2);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0], 10.0);
        assert!((r[1] - 16.6667).abs() < 1e-3);
        assert!((r[2] - 25.5556).abs() < 1e-3);
    }
    #[test]
    fn test_macd_states() {
        let r = macd(&[1.0; 50], 0.01, 0.02);
        assert_eq!(r["bars"], json!(50));
        assert_eq!(r["state"], json!("粘合"));
        assert_eq!(r["raw_state"], json!("粘合"));
    }
    #[test]
    fn test_macd_golden() {
        let mut closes = vec![10.0; 40];
        for i in 0..20 { closes.push(10.0 + i as f64 * 0.5); }
        let r = macd(&closes, 0.0, 0.0);
        assert_eq!(r["raw_state"], json!("金叉"));
    }
    #[test]
    fn test_deadzone() {
        assert!(in_deadzone(1.0001, 1.0, 0.01, 0.02));
        assert!(!in_deadzone(1.05, 1.0, 0.01, 0.02));
    }
    #[test]
    fn test_aggregate_60min() {
        let mk = |dt: &str, c: f64, v: f64| Bar {
            dt: dt.to_string(), open: Some(c), high: Some(c), low: Some(c),
            close: Some(c), volume: Some(v), amount: Some(v),
        };
        let bars = vec![
            mk("2026-11-19 09:30", 10.0, 100.0), mk("2026-11-19 10:00", 11.0, 200.0),
            mk("2026-11-19 10:30", 12.0, 300.0), mk("2026-11-19 11:00", 13.0, 400.0),
        ];
        let agg = aggregate_60min(&bars);
        assert_eq!(agg.len(), 2);
        assert_eq!(agg[0].dt, "2026-11-19 10:00");
        assert_eq!(agg[0].close, Some(11.0));
        assert_eq!(agg[0].volume, Some(300.0));
        assert_eq!(agg[1].dt, "2026-11-19 11:00");
    }
    #[test]
    fn test_drop_unclosed() {
        let mk = |dt: &str| Bar { dt: dt.to_string(), open: None, high: None, low: None,
            close: Some(1.0), volume: None, amount: None };
        let bars = vec![mk("2026-11-19 10:00"), mk("2026-11-19 10:30"), mk("2026-11-19 11:00")];
        let now = NaiveDateTime::parse_from_str("2026-11-19 10:30:00", "%Y-%m-%d %H:%M:%S").unwrap();
        let out = drop_unclosed(bars, &now);
        assert_eq!(out.len(), 2);
        assert_eq!(out.last().unwrap().dt, "2026-11-19 10:30");
    }
    #[test]
    fn test_tier_of() {
        assert_eq!(tier_of(true, 9), "held");
        assert_eq!(tier_of(false, 1), "P1");
        assert_eq!(tier_of(false, 2), "P2");
        assert_eq!(tier_of(false, 7), "P9");
    }
    #[test]
    fn test_format_notification_tiers() {
        let ev = json!([{
            "code": "600519.SH", "name": "贵州茅台", "freq": "60m",
            "from": "死叉", "to": "金叉", "dif": 0.1, "dea": 0.05,
            "held": true, "priority": 9, "tier": "held", "above_5w": true,
        }]);
        let arr = ev.as_array().unwrap();
        let text = format_notification(arr, false, 60);
        assert!(text.contains("【MACD金叉/死叉变更】"));
        assert!(text.contains("⭐ 持仓股"));
        assert!(text.contains("🟢 60分钟金叉"));
        assert!(text.contains("🔥强势"));
        assert!(text.contains("（原死叉）"));
    }
    #[test]
    fn test_notify_state_and_cooldown_helpers() {
        let conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        put_state(&conn, "159742.SZ", "30m",
                  &json!({"state":"死叉","cross":"死叉","notify_state":"金叉"}),
                  "2026-12-22 14:31:40").unwrap();
        let st = get_state(&conn, "159742.SZ", "30m").unwrap();
        assert_eq!(st["state"], json!("死叉"));
        assert_eq!(st["notify_state"], json!("金叉"));
        // 辅助写入未带 notify_state → 必须保留
        put_state(&conn, "159742.SZ", "30m", &json!({"state":"粘合"}), "2026-12-22 14:35:00").unwrap();
        assert_eq!(get_state(&conn, "159742.SZ", "30m").unwrap()["notify_state"], json!("金叉"));
        assert!(!in_cooldown(&conn, "159742.SZ", "30m", "死叉", "2026-12-22 14:31:40", 120));
        touch_cooldown(&conn, "159742.SZ", "30m", "死叉", "2026-12-22 14:31:40");
        assert!(in_cooldown(&conn, "159742.SZ", "30m", "死叉", "2026-12-22 15:01:00", 120));
        assert!(!in_cooldown(&conn, "159742.SZ", "30m", "死叉", "2026-12-22 16:32:00", 120));
        assert!(!in_cooldown(&conn, "159742.SZ", "30m", "金叉", "2026-12-22 15:01:00", 120));
    }

    #[test]
    fn test_state_update_writes_raw_and_notify_state() {
        let mut conn = Connection::open_in_memory().unwrap();
        ensure_schema(&conn).unwrap();
        let mut v = 10.0;
        for d in 1..=40 {
            for slot in 0..2 {
                v += if (d + slot) % 7 < 3 { 0.3 } else { -0.2 };
                let day = format!("2026-11-{:02}", d);
                let hh = if slot == 0 { "10:30" } else { "11:30" };
                let dt = format!("{} {}", day, hh);
                conn.execute(
                    "INSERT OR REPLACE INTO stock_kline_min30 (code,period,dt,close) VALUES (?,?,?,?)",
                    params!["159742.SZ", "30m", dt, v],
                ).unwrap();
            }
        }
        let r = state_update(&mut conn, &["--now", "2026-12-22 15:00:00"], &["159742.SZ".to_string()]).unwrap();
        assert_eq!(r["ok"], json!(true));
        assert!(r["updated"].as_u64().unwrap() >= 1);
        let st = get_state(&conn, "159742.SZ", "30m").unwrap();
        assert!(st["notify_state"].as_str().unwrap().len() > 0);
        assert_eq!(st["ts"], json!("2026-12-22 15:00:00"));
    }

    #[test]
    fn test_py_round() {
        assert_eq!(py_round(1.23445, 4), 1.2345);
        assert_eq!(py_round(1.0, 4), 1.0);
    }
}
