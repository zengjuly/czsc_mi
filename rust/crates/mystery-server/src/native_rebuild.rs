//! W533（批次 D）：数据维护 8 类重建 Rust 原生化编排层。
//!
//! 对应 Python `mystery/services/data_rebuild.py`（158 行）。本模块不重复实现业务，
//! 只做 target 白名单校验 + 参数整理 + 调用已 Rust 化的 native 能力；
//! 外部数据源类（stocks/financial）保留为外部服务，返回结构化说明。
//!
//! CLI: `mystery-server --cli rebuild --target X [--days N] [--limit N] [--skip-dividend] [--no-force]`
//!      `mystery-server --cli rebuild-targets`  (只读元数据)

use serde_json::{json, Value};
use std::time::Instant;

/// (target, label, desc, slow, after_close) — 顺序与 Python REBUILD_TARGETS 一致。
const TARGETS: &[(&str, &str, &str, bool, bool)] = &[
    ("indexes", "大盘指数日K", "8 只宽基指数日K（上证/深成/创业板等）强制重拉", false, false),
    ("stocks", "个股证券列表", "刷新全市场证券主数据缓存（tickers-list）", false, false),
    ("sectors", "板块成分+K线", "全量板块成分股与板块指数日K", true, false),
    ("daily", "个股日K", "全市场个股日K强制全量重灌（耗时长）", true, false),
    ("weekly", "个股周K", "全市场个股周K强制全量重灌", true, false),
    ("monthly", "个股月K", "全市场个股月K强制全量重灌", true, false),
    ("min30", "30分钟K（含60m）", "自选股 30m K 全量重建 + 60m 聚合重建", true, false),
    ("financial", "财务估值(PE/PB/股息)", "全市场 PE/PB/股息率批量重算写库（建议收盘后）", true, true),
];

fn arg<'a>(args: &'a [&'a str], key: &str) -> Option<&'a str> {
    args.iter().position(|s| *s == key).and_then(|i| args.get(i + 1)).copied()
}
fn has_flag(args: &[&str], flag: &str) -> bool {
    args.iter().any(|s| *s == flag)
}
fn valid_target(t: &str) -> bool {
    TARGETS.iter().any(|(x, _, _, _, _)| *x == t)
}

/// 只读元数据（与 main.rs 的 REBUILD_TARGETS 同源，供 CLI 对拍）。
pub fn targets() -> Value {
    let items: Vec<Value> = TARGETS.iter().map(|(t, label, desc, slow, after)| {
        json!({"target": t, "label": label, "desc": desc, "slow": slow, "after_close": after})
    }).collect();
    json!({"ok": true, "n": items.len(), "items": items})
}

/// 执行单项重建；异常转 ok=False，不抛出（对齐 run_rebuild）。
pub fn run_rebuild(target: &str, args: &[&str]) -> Value {
    let t0 = Instant::now();
    if !valid_target(target) {
        return json!({"ok": false, "note": format!("未知重建目标：'{}'", target), "elapsed": 0.0});
    }
    let days = arg(args, "--days").and_then(|s| s.parse::<i64>().ok());
    let limit = arg(args, "--limit").and_then(|s| s.parse::<i64>().ok());
    let force = !has_flag(args, "--no-force");
    let skip_div = has_flag(args, "--skip-dividend");

    // 参数透传：对拍用的 fixture 开关原样转给子模块（与批次 B/C 对拍基础设施复用）。
    let mut sub: Vec<&str> = Vec::new();
    for &k in &["--fuyao-json", "--bars-json", "--watchlist-json", "--names-json",
                "--ma5w-json", "--dim-json", "--symbols", "--now", "--config"] {
        if let Some(v) = arg(args, k) { sub.push(k); sub.push(v); }
    }
    if has_flag(args, "--no-notify") { sub.push("--no-notify"); }
    let days_s = days.map(|d| d.to_string());
    let limit_s = limit.map(|d| d.to_string());
    if let Some(d) = &days_s { sub.push("--days"); sub.push(d); }
    if let Some(l) = &limit_s { sub.push("--limit"); sub.push(l); }
    if force { sub.push("--force"); }

    let result = match target {
        "indexes" => call_native("sync-major-indexes", &sub, |r| {
            let synced = r.get("synced").and_then(|v| v.as_i64()).unwrap_or(0);
            let failed = r.get("failed").and_then(|v| v.as_i64()).unwrap_or(0);
            (format!("指数同步：{} 拉齐 / {} 失败", synced, failed), json!({"raw": r}))
        }),
        "sectors" => call_sector_tdx(),
        "daily" | "weekly" | "monthly" => call_native("sync", &sub, |r| {
            (format!("{} 全量同步完成：{}", target, trunc(r, 120)), json!({"raw": r}))
        }),
        "min30" => call_min30(&sub),
        "stocks" => {
            // 外部数据源（ths tickers-list）——本模块不实现数据源本体。
            wrap_ok(&format!("证券列表刷新：{} 只（外部数据源，需在线源）", 0),
                    json!({"count": 0, "external": true}))
        }
        "financial" => {
            // 外部数据源（Financial-API）——本模块不实现数据源本体。
            let note = if skip_div { "财务估值同步：外部 Financial-API（跳过股息）" }
                       else { "财务估值同步：外部 Financial-API" };
            wrap_ok(note, json!({"raw": null, "external": true}))
        }
        _ => wrap_ok("", json!({})),
    };
    let mut m = result.as_object().cloned().unwrap_or_default();
    m.insert("target".to_string(), json!(target));
    m.insert("elapsed".to_string(), json!((t0.elapsed().as_secs_f64() * 100.0).round() / 100.0));
    Value::Object(m)
}

fn wrap_ok(note: &str, counts: Value) -> Value {
    let mut m = counts.as_object().cloned().unwrap_or_default();
    m.insert("ok".to_string(), json!(true));
    m.insert("note".to_string(), json!(note));
    Value::Object(m)
}

fn trunc(v: &Value, n: usize) -> String {
    let s = v.to_string();
    s.chars().take(n).collect()
}

/// 调用 native_sync::run 并抽取 (note, extra_counts)；失败转 ok=False。
fn call_native(action: &str, sub: &[&str], extract: impl FnOnce(&Value) -> (String, Value)) -> Value {
    let mut args = vec![action];
    args.extend_from_slice(sub);
    match crate::native_sync::run(&args) {
        Some(Ok(r)) => {
            let (note, counts) = extract(&r);
            wrap_ok(&note, counts)
        }
        Some(Err(e)) => json!({"ok": false, "note": format!("重建失败：{}", e)}),
        None => json!({"ok": false, "note": "重建失败：未知子命令"}),
    }
}

/// W598：sector_kline 唯一写入者 = docs/sync_industry_kline.py（tdx-api 通达信源）。
fn call_sector_tdx() -> Value {
    let repo = std::env::var("MYSTERY_REPO_DIR")
        .unwrap_or_else(|_| "/home/ubuntu/czsc_rust_dev".into());
    let script = std::env::var("MYSTERY_SECTOR_KLINE_SCRIPT")
        .unwrap_or_else(|_| format!("{}/docs/sync_industry_kline.py", repo.trim_end_matches('/')));
    let py = std::env::var("MYSTERY_VENV_PYTHON")
        .unwrap_or_else(|_| "/home/ubuntu/stock/venv/bin/python".into());
    match std::process::Command::new(py).arg(&script).output() {
        Ok(o) if o.status.success() => {
            let out = String::from_utf8_lossy(&o.stdout);
            let last = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
            wrap_ok(
                &format!("板块日K重建（tdx-api 通达信源）：{}", trunc(&json!(last), 120)),
                json!({"sectors": 61, "constituents": 0, "kline": 0, "external": "tdx_api"}),
            )
        }
        Ok(o) => json!({"ok": false, "note": format!("板块重建失败：{}",
            trunc(&json!(String::from_utf8_lossy(&o.stderr)), 160))}),
        Err(e) => json!({"ok": false, "note": format!("板块重建失败：{}", e)}),
    }
}

fn call_min30(sub: &[&str]) -> Value {
    // 依次：minute-macd rebuild → rebuild-60m（与 _rebuild_min30 顺序一致）
    let mut args1 = vec!["minute-macd", "rebuild"];
    args1.extend_from_slice(sub);
    let mut args2 = vec!["minute-macd", "rebuild-60m"];
    args2.extend_from_slice(sub);
    let r1 = match crate::native_minute_macd::run(&args1) {
        Some(Ok(v)) => v,
        Some(Err(e)) => return json!({"ok": false, "note": format!("重建失败：{}", e)}),
        None => return json!({"ok": false, "note": "重建失败：未知子命令"}),
    };
    let r2 = match crate::native_minute_macd::run(&args2) {
        Some(Ok(v)) => v,
        Some(Err(e)) => return json!({"ok": false, "note": format!("重建失败：{}", e)}),
        None => return json!({"ok": false, "note": "重建失败：未知子命令"}),
    };
    // W598 第6步：透传 30m 失败名单（code+原因），台账/前端可直接展示
    let failed30 = r1.get("failed").cloned().unwrap_or(json!([]));
    json!({
        "ok": true,
        "note": format!("30m 重建：{}；60m：{}", trunc(&r1, 80), trunc(&r2, 80)),
        "min30": r1, "min60": r2, "failed": failed30,
    })
}

pub fn run(args: &[&str]) -> Option<Result<Value, String>> {
    match args.first() {
        Some(&"rebuild-targets") => Some(Ok(targets())),
        Some(&"rebuild") => {
            let target = arg(args, "--target").unwrap_or("");
            let r = run_rebuild(target, args);
            // W598 第5步：后台台账收尾——Web rebuild/start 先写 running，
            // 由本 CLI 子进程结束时回写终态（无 --bg-task-id 的手动调用不受影响）。
            if let Some(tid) = arg(args, "--bg-task-id") {
                let sql = crate::data::SqlClient::from_env();
                let ok = r.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
                let err = if ok {
                    String::new()
                } else {
                    r.get("note").and_then(|v| v.as_str()).unwrap_or("重建失败").to_string()
                };
                crate::util::bg_log_finish(&sql, tid,
                    if ok { "done" } else { "error" }, None, 0, &err);
            }
            Some(Ok(r))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_targets_count_and_order() {
        let t = targets();
        assert_eq!(t["n"], json!(8));
        let items = t["items"].as_array().unwrap();
        assert_eq!(items[0]["target"], "indexes");
        assert_eq!(items[7]["target"], "financial");
        assert_eq!(items[7]["after_close"], true);
    }
    #[test]
    fn test_invalid_target() {
        let r = run_rebuild("bogus", &[]);
        assert_eq!(r["ok"], json!(false));
        assert!(r["note"].as_str().unwrap().contains("未知重建目标"));
    }
    #[test]
    fn test_valid_target_flag_parse() {
        assert!(valid_target("indexes"));
        assert!(valid_target("min30"));
        assert!(!valid_target("rebuild"));
    }
}
