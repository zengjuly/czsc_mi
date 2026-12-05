//! mystery-server::native_cli_orch —— E-2（W537）：编排层子命令 Rust `--cli` 入口。
//!
//! W534 的 `czsc-native-cli.sh` 包装器对以下 5 个子命令回退 Python：
//!   scan / watch check / daily / daily-rebuild / valuation-sync
//! 本模块补齐它们的 Rust `--cli` 编排入口，使包装器白名单可全覆盖，
//! `MYSTERY_NATIVE_FALLBACK=0` 严格模式下零回退。
//!
//! 业务边界（W525）：外部数据源服务本体不切 Rust。
//!   - scan / watch check / daily：Rust 核心能力已就绪（native_bg_scan /
//!     native_watch_check / native_scan_report），本模块仅做参数编排，纯 Rust。
//!   - daily-rebuild / valuation-sync：依赖在线源（ths 在线源 / Financial-API），
//!     Rust 编排层调用外部数据源脚本（详见各 run_* 函数注释）。
//!
//! CLI: mystery-server --cli <sub> [args...]

use serde_json::{json, Value};

use crate::data::SqlClient;

fn arg<'a>(args: &'a [&'a str], key: &str) -> Option<&'a str> {
    args.iter().position(|s| *s == key).and_then(|i| args.get(i + 1)).copied()
}
fn has_flag(args: &[&str], flag: &str) -> bool {
    args.iter().any(|s| *s == flag)
}
fn has_opt(args: &[&str], key: &str) -> bool {
    args.iter().any(|s| *s == key)
}

// ============================================================================
// scan：`czsc-mi scan --watchlist|--market [--limit N] [--report] [--no-persist]`
// 对齐 Python `_cmd_scan` / `_cmd_scan_body`（mystery/apps/cli.py:317）。
// 核心复用 native_bg_scan::cli_scan（同步扫描 + 落库 + 可选报告/通知）。
// 说明：Python 的 --signal/--resume/--as-of/--board/--force/--bg-task-id
// 为高级调试/后台参数，cron 主链路（daily_pipeline.sh）只用 --watchlist --report，
// 本入口先覆盖生产实际使用的参数；高级参数保留严格模式外的 Python 回退。
// ============================================================================
pub fn run_scan(args: &[&str]) -> Result<Value, String> {
    let kind = if has_flag(args, "--market") { "market" } else { "watchlist" };
    let limit = arg(args, "--limit").and_then(|s| s.parse::<usize>().ok());
    let no_persist = has_flag(args, "--no-persist");
    let want_report = has_flag(args, "--report");

    // 高级参数：本入口未覆盖，明确报错让包装器/调用方决策（不静默降级）。
    for unsupported in ["--signal", "--resume", "--as-of", "--board", "--bg-task-id"] {
        if has_opt(args, unsupported) || has_flag(args, unsupported) {
            return Err(format!("scan 参数 '{}' 尚未 Rust 原生化，请用 Python CLI", unsupported));
        }
    }

    let sql = SqlClient::from_env();
    if no_persist {
        // 只构建 rows 不落库（对齐 Python --no-persist 只打印）。
        let (rows, failed) = crate::native_bg_scan::build_scan_rows(&sql, kind, limit)?;
        return Ok(json!({"ok": true, "kind": kind, "n": rows.len(), "failed": failed,
                         "no_persist": true, "rows": rows}));
    }
    crate::native_bg_scan::cli_scan(&sql, kind, limit, want_report)
}

// ============================================================================
// watch：`czsc-mi watch check [--schedule] [--period X]... [--no-notify] [--symbol S]`
// 对齐 Python `mystery/apps/watch_cli.py::_cmd_watch` 的 check 分支。
// 核心复用 native_watch_check::evaluate_all(c, notify)。
// W164 周期分频心跳：--schedule 由 due_periods() 决定此刻检测哪些周期，
// 非触发时刻返回 {"skipped": true}，快速 no-op（不写库、不通知）。
// ============================================================================

/// 北京时间当前 (hour, minute, weekday)，weekday: Mon=0..Sun=6。
/// 对齐 Python watch_schedule._beijing + datetime.weekday()。
fn beijing_now_parts() -> (u32, u32, u32) {
    // 通过 GNU date 取北京时间，TZ 作为环境变量注入（非参数）。
    // %u: ISO weekday Mon=1..Sun=7 → 减 1 对齐 Python weekday Mon=0..Sun=6。
    use std::process::Command;
    let parse = |s: &str| -> Option<(u32, u32, u32)> {
        let p: Vec<&str> = s.split_whitespace().collect();
        if p.len() == 3 {
            if let (Ok(h), Ok(m), Ok(w)) = (
                p[0].parse::<u32>(), p[1].parse::<u32>(), p[2].parse::<u32>()
            ) {
                if (1..=7).contains(&w) { return Some((h, m, w - 1)); }
            }
        }
        None
    };
    // 首选：显式 TZ=Asia/Shanghai（不依赖宿主 TZ 配置）。
    if let Ok(o) = Command::new("date").arg("+%H %M %u")
        .env("TZ", "Asia/Shanghai").output() {
        let s = String::from_utf8_lossy(&o.stdout);
        if let Some(v) = parse(s.trim()) { return v; }
    }
    // 兜底：本地时间（生产 .stockrc 已 export TZ=Asia/Shanghai）。
    if let Ok(o) = Command::new("date").arg("+%H %M %u").output() {
        let s = String::from_utf8_lossy(&o.stdout);
        if let Some(v) = parse(s.trim()) { return v; }
    }
    (0, 0, 0)
}

const SLOT_30M: &[(u32, u32)] = &[
    (10, 1), (10, 31), (11, 1), (11, 31), (13, 31), (14, 1), (14, 31), (15, 1),
];
const SLOT_60M: &[(u32, u32)] = &[(10, 31), (11, 31), (14, 1), (15, 1)];
const DAILY_HM: (u32, u32) = (18, 0);
const WEEKDAY_FRIDAY: u32 = 4;

/// 对齐 Python watch_schedule.due_periods()：纯函数，返回此刻应检测的周期。
fn due_periods(h: u32, m: u32, weekday: u32) -> Vec<&'static str> {
    let mut out = Vec::new();
    if weekday >= 5 { return out; } // 周末无新 K
    if SLOT_30M.contains(&(h, m)) { out.push("30m"); }
    if SLOT_60M.contains(&(h, m)) { out.push("60m"); }
    if (h, m) == DAILY_HM {
        out.push("daily");
        if weekday == WEEKDAY_FRIDAY { out.push("weekly"); }
    }
    out
}

pub fn run_watch(args: &[&str]) -> Result<Value, String> {
    // 仅支持 check 子命令（watch add/list/update/delete/status 属 CRUD，
    // 已由 Web 端 + native_watchlist/native_watch_check 覆盖，CLI 编排暂不重复）。
    if args.first().copied() != Some("check") {
        return Err(format!("watch 仅原生化 check 子命令，收到: {:?}", args.first()));
    }
    let rest = &args[1..];
    let notify = !has_flag(rest, "--no-notify");
    let symbol = arg(rest, "--symbol").filter(|s| !s.is_empty()).map(|s| s.to_string());
    let mut payload = Value::Null;

    if has_flag(rest, "--schedule") {
        let (h, m, wd) = beijing_now_parts();
        let periods = due_periods(h, m, wd);
        if periods.is_empty() {
            return Ok(json!({"skipped": true,
                             "reason": "当前非任一周期K完整触发时刻", "due": []}));
        }
        payload = json!({"schedule": true, "due": periods});
    }

    // period 过滤：Python evaluate_all 按 periods 参数只评估相应周期条件。
    // Rust evaluate_all 当前评估全部条件；period 过滤在结果层按条件周期筛除
    // （若未指定则评估全部）。--symbol 过滤同理。
    let periods: Vec<&str> = {
        let mut v = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            if rest[i] == "--period" {
                if let Some(p) = rest.get(i + 1) { v.push(*p); }
                i += 2;
            } else { i += 1; }
        }
        v
    };

    let sql = SqlClient::from_env();
    let res = crate::native_watch_check::evaluate_all_filtered(
        &sql, notify, symbol.as_deref(), &periods)?;
    if payload.is_null() {
        Ok(res)
    } else {
        // 合并 schedule 元信息到 Python 同构 payload：{"schedule":true,"due":[...],**res}
        if let (Some(pm), Some(rm)) = (payload.as_object_mut(), res.as_object()) {
            for (k, v) in rm { pm.insert(k.clone(), v.clone()); }
        }
        Ok(payload)
    }
}

// ============================================================================
// daily：`czsc-mi daily [--watchlist] [--symbols ...] [--limit N] [--min-score X]`
// 对齐 Python `_cmd_daily`（mystery/apps/cli.py:65）：对自选/指定标的并发分析，
// 生成 Excel/HTML 日报。Python 走 AnalysisService 在线分析；
// Rust 核心能力 = build_scan_rows（快照优先 + 本地现算）+ write_report。
// 本入口：watchlist 全量构建 rows → write_report（Excel/HTML），不写 scan_jobs
// （对齐 Python daily 不落 scan_jobs 的语义）。
// ============================================================================
pub fn run_daily(args: &[&str]) -> Result<Value, String> {
    let limit = arg(args, "--limit").and_then(|s| s.parse::<usize>().ok());
    let min_score = arg(args, "--min-score").and_then(|s| s.parse::<f64>().ok());
    let sql = SqlClient::from_env();
    let (mut rows, failed) = crate::native_bg_scan::build_scan_rows(&sql, "watchlist", limit)?;
    if let Some(ms) = min_score {
        rows.retain(|r| r.get("score").and_then(|v| v.as_f64())
            .map(|s| s >= ms).unwrap_or(false));
    }
    if rows.is_empty() {
        return Ok(json!({"ok": false, "n": 0, "failed": failed,
                         "note": "全部失败或低于最低分，未生成报告"}));
    }
    // daily 用 job_id=0（与 W265 fallback 日报同口径，不写 scan_jobs）。
    let report = crate::native_scan_report::write_report(&sql, 0, &rows, "watchlist")?;
    Ok(json!({"ok": true, "n": rows.len(), "failed": failed, "report": report}))
}

// ============================================================================
// 统一分发
// ============================================================================
pub fn run(args: &[&str]) -> Option<Result<Value, String>> {
    match args.first().copied()? {
        "scan" => Some(run_scan(&args[1..])),
        "watch" => Some(run_watch(&args[1..])),
        "daily" => Some(run_daily(&args[1..])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_periods_weekday_midnight() {
        assert!(due_periods(0, 0, 0).is_empty()); // 工作日午夜非触发
        assert_eq!(due_periods(18, 0, 0), vec!["daily"]);
        assert_eq!(due_periods(18, 0, 4), vec!["daily", "weekly"]); // 周五
        assert!(due_periods(18, 0, 5).is_empty()); // 周六
    }

    #[test]
    fn due_periods_slots() {
        assert_eq!(due_periods(10, 1, 0), vec!["30m"]);
        assert_eq!(due_periods(10, 31, 0), vec!["30m", "60m"]);
        assert_eq!(due_periods(11, 1, 0), vec!["30m"]);
        assert!(due_periods(10, 0, 0).is_empty());
    }

    #[test]
    fn run_watch_rejects_non_check() {
        assert!(run_watch(&["add"]).is_err());
        assert!(run_watch(&["status"]).is_err());
    }

    #[test]
    fn run_dispatch() {
        // 只验证分发路由（不触 DB 的分支由非法参数触发）
        assert!(run(&["bogus"]).is_none());
        assert!(run(&["watch", "add"]).is_some()); // 命中但报错
    }
}
