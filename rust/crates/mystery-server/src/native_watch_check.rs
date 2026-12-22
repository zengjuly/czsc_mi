//! mystery-server::native_watch_check —— W237 观测条件手动检测原生化（去 Python fork）。
//!
//! 移植自 `mystery/services/watch_service.py::evaluate_all`（285 行）：
//! 读启用规则 → 逐标的取各周期收盘序列 → mystery_core::watch_eval 求值 →
//! 命中写库（mark_rule_hit）→ 飞书 watch 渠道通知（curl 子进程，零依赖）。
//! 口径逐字段对齐原版：status/条件/观测理由/最近命中 + 摘要 rows 字段。

use crate::data::SqlClient;
use crate::native_data::{sql_now, watch_rule_list};
use mystery_core::watch_eval;
use serde_json::{json, Value};
use std::process::Command;

fn sql(c: &SqlClient, s: &str, p: Vec<Value>) -> Result<crate::data::RowSet, String> {
    c.exec_blocking(s, p)
}

fn today() -> String {
    sql_now()[..10].to_string()
}

fn db_code(symbol: &str) -> String {
    // 原版 db_code_of：600150.SH → sh.600150；000001.SZ → sz.000001
    // W267：指数 sh.000001 / sz.399006 已是库内格式，原样返回（否则会被误转成 sh.sh）。
    let s = symbol.trim();
    if s.contains('.') {
        let (a, b) = s.split_once('.').unwrap();
        let a_low = a.to_ascii_lowercase();
        let b_low = b.to_ascii_lowercase();
        // 前缀在左：sh.000001 → sh.000001（库内格式，原样）
        if matches!(a_low.as_str(), "sh" | "sz" | "bj") && b.chars().all(|c| c.is_ascii_digit()) {
            return format!("{}.{}", a_low, b);
        }
        // 前缀在右：600150.SH → sh.600150
        let p = match b_low.as_str() {
            "sh" => "sh", "sz" => "sz", "bj" => "bj", _ => "sh",
        };
        format!("{}.{}", p, a)
    } else {
        s.to_string()
    }
}

fn minute_code(symbol: &str) -> String {
    // W550 修复：stock_kline_min30 表 code 用带后缀内部格式（600372.SH / 000001.SZ），
    // 与 Python watch_service._minute_df / Min30Repo 写库口径一致。
    // 旧实现返回纯 6 位（600372），与表格式不符——数据其实已同步在库，却查不到，
    // 导致观测条件 30m/60m 一律误报「无K线数据」。
    let s = symbol.trim();
    let low = s.to_ascii_lowercase();
    // 已是标准内部格式（600372.SH / 000001.SZ / 430047.BJ）：原样大写后缀返回。
    if let Some((base, ex)) = s.split_once('.') {
        if base.len() == 6 && base.chars().all(|c| c.is_ascii_digit())
            && matches!(ex.to_ascii_lowercase().as_str(), "sh" | "sz" | "bj") {
            return format!("{}.{}", base, ex.to_ascii_uppercase());
        }
    }
    // sh.600372 / sz.000001（前缀在左）：转 600372.SH。
    if let Some((ex, base)) = low.split_once('.') {
        if matches!(ex, "sh" | "sz" | "bj") && base.len() == 6 && base.chars().all(|c| c.is_ascii_digit()) {
            return format!("{}.{}", base, ex.to_ascii_uppercase());
        }
    }
    // sh600372 / 600372 / 600372.sh 等：提取 6 位数字，按首位判交易所补后缀。
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() == 6 {
        let ex = if low.starts_with("sh") || matches!(digits.chars().next(), Some('5'|'6'|'9')) {
            "SH"
        } else if low.starts_with("bj") || matches!(digits.chars().next(), Some('4'|'8')) {
            "BJ"
        } else {
            "SZ"
        };
        return format!("{}.{}", digits, ex);
    }
    s.to_string()
}

/// 取某标的某周期的收盘序列（对齐 watch_service._bars）。
/// W267：板块（tdx_880xxx）走 sector_kline 表；指数（sh.000001）与个股共用 stock_kline_data。
fn closes_for(c: &SqlClient, symbol: &str, period: &str) -> Vec<f64> {
    // W267：板块 K 线在 sector_kline（sector_code=tdx_880xxx，trade_date 列），
    // 只有日线；weekly 由日线按周重采样，30m/60m 板块无数据返回空。
    if symbol.trim().to_ascii_lowercase().starts_with("tdx_") {
        if matches!(period, "30m" | "60m") { return Vec::new(); }
        // W537 修复：原 `ORDER BY trade_date ASC LIMIT 400` 取最早 400 根（陈旧价），
        // 对齐 Python load_kline 取最新数据——改为取最近 400 根再升序。
        let daily = match sql(c,
            "SELECT close FROM (SELECT close, trade_date FROM sector_kline \
             WHERE sector_code=? ORDER BY trade_date DESC LIMIT 400) ORDER BY trade_date ASC",
            vec![json!(symbol.trim())]) {
            Ok(rs) => rs.rows.iter().filter_map(|r| r.first().and_then(|v| v.as_f64())
                .or_else(|| r.first().and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()))).collect::<Vec<_>>(),
            Err(_) => Vec::new(),
        };
        if period == "weekly" {
            // sector_kline 无独立周线：按自然周取每周最后交易日收盘（对齐原版 _weekly_from_daily 的 W-FRI 重采样）。
            // W537：先限定最近 400 根日线再分周重采样，避免取到陈旧周。
            let rs = match sql(c,
                "SELECT close FROM (SELECT close, trade_date, \
                 ROW_NUMBER() OVER (PARTITION BY strftime('%Y-%W', trade_date) ORDER BY trade_date DESC) rn \
                 FROM (SELECT close, trade_date FROM sector_kline WHERE sector_code=? \
                       ORDER BY trade_date DESC LIMIT 400)) WHERE rn=1 ORDER BY trade_date ASC",
                vec![json!(symbol.trim())]) {
                Ok(v) => v,
                Err(_) => return Vec::new(),
            };
            return rs.rows.iter().filter_map(|r| r.first().and_then(|v| v.as_f64())
                .or_else(|| r.first().and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()))).collect();
        }
        return daily;
    }
    // W537 修复：原 `ORDER BY ... ASC LIMIT N` 取最早 N 根（陈旧价，如 600415 读到 2.79 而非 12.18），
    // 与 Python `load_kline()`（取全部、用末尾最新值）严重不符，导致 145/783 命中误判。
    // 改为：子查询取最近 N 根（DESC LIMIT），外层按时间升序还原，供 watch_eval 用末尾做判定。
    let sqlstr = match period {
        "30m" | "60m" => {
            // min30 表按 period 聚合出 30m/60m；原版 _minute_df 读 stock_kline_min30
            "SELECT close FROM (SELECT close, dt FROM stock_kline_min30 WHERE code=? AND period=? \
             ORDER BY dt DESC LIMIT 320) ORDER BY dt ASC".to_string()
        }
        "weekly" => {
            "SELECT close FROM (SELECT close, date FROM stock_kline_data WHERE code=? AND period='weekly' \
             ORDER BY date DESC LIMIT 400) ORDER BY date ASC".to_string()
        }
        _ => {
            "SELECT close FROM (SELECT close, date FROM stock_kline_data WHERE code=? AND period='daily' \
             ORDER BY date DESC LIMIT 400) ORDER BY date ASC".to_string()
        }
    };
    let params: Vec<Value> = match period {
        "30m" | "60m" => vec![json!(minute_code(symbol)), json!(period)],
        _ => vec![json!(db_code(symbol))],
    };
    match sql(c, &sqlstr, params) {
        Ok(rs) => rs.rows.iter().filter_map(|r| r.first().and_then(|v| v.as_f64())
            .or_else(|| r.first().and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok()))).collect(),
        Err(_) => Vec::new(),
    }
}

/// W592：读取完整日线 OHLCV + 换手率（升序），供妖股/首板观测条件求值。
fn daily_bars_for(c: &SqlClient, symbol: &str) -> Vec<mystery_core::yaogu::DailyBar> {
    let q = "SELECT date, open, high, low, close, volume, turn FROM \
             (SELECT date, open, high, low, close, volume, turn FROM stock_kline_data \
              WHERE code=? AND period='daily' ORDER BY date DESC LIMIT 400) ORDER BY date ASC";
    match sql(c, q, vec![json!(db_code(symbol))]) {
        Ok(rs) => rs.rows.iter().map(|r| mystery_core::yaogu::DailyBar {
            date: rs.str_at(r, "date").unwrap_or_default(),
            open: rs.f64_at(r, "open").unwrap_or(0.0),
            high: rs.f64_at(r, "high").unwrap_or(0.0),
            low: rs.f64_at(r, "low").unwrap_or(0.0),
            close: rs.f64_at(r, "close").unwrap_or(0.0),
            volume: rs.f64_at(r, "volume").unwrap_or(0.0),
            turn: rs.f64_at(r, "turn").unwrap_or(0.0),
        }).collect(),
        Err(_) => Vec::new(),
    }
}

/// W592：读取最新流通股本（股）；float_share_snapshot.thscode 为 600000.SH 格式。
fn float_shares_for(c: &SqlClient, symbol: &str) -> Option<f64> {
    let disp = crate::data::display_code_of(symbol);
    let rs = sql(c,
        "SELECT float_shares FROM float_share_snapshot WHERE thscode=? AND float_shares>0 \
         ORDER BY as_of DESC LIMIT 1",
        vec![json!(disp)]).ok()?;
    rs.rows.first().and_then(|r| rs.f64_at(r, "float_shares"))
}

/// 展开规则标的完整记录（对齐 Python watch_service._target_records）。
/// W509 修复：动态作用域从 watchlist.json 实时解析，与展示层 `/api/watch/resolve`
/// 共用 native_data::watchlist_items / board_symbols_map；不再查询并不存在的
/// SQL `watchlist` 表（O3 库中只有 watch_rule/watch_condition/watch_rule_target），
/// 否则动态规则展开为空、检测摘要里一条标的都不出现。
fn expand_target_records(
    rule: &Value,
    items: &[Value],
    board_map: &std::collections::HashMap<String, Vec<String>>,
) -> Vec<Value> {
    let mut raw: Vec<Value> = rule.get("targets").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    // 兼容旧规则：无 target 行时用 rule.symbol 兜底（对齐 Python _target_records）。
    if raw.is_empty() {
        let sym = rule.get("symbol").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !sym.is_empty() && sym != "MULTI" {
            raw.push(json!({"symbol": sym, "name": "", "sec_type": "stock"}));
        }
    }

    // W511：board 分支原把 name 写死为空串，飞书通知/Web 列表只能 fallback 到规则名
    // （例如「000400.SZ 20日均线 60m金叉 30死叉」）。按 symbol 从 watchlist 反查真实名称。
    let name_by_symbol: std::collections::HashMap<&str, &str> = items.iter()
        .filter_map(|it| {
            let s = it.get("symbol")?.as_str()?;
            let n = it.get("name")?.as_str()?;
            if s.is_empty() || n.is_empty() { None } else { Some((s, n)) }
        })
        .collect();

    let mut out: Vec<Value> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for t in raw {
        let sym = t.get("symbol").and_then(|v| v.as_str()).unwrap_or("").trim();
        if sym.is_empty() { continue; }
        let sec = t.get("sec_type").and_then(|v| v.as_str()).unwrap_or("stock");
        if sec == "all" || sym == "ALL_WATCHLIST" {
            // 全部自选股（动态）：实时取当前 watchlist，名称取自选股条目名称。
            for it in items {
                let s = match it.get("symbol").and_then(|v| v.as_str()) {
                    Some(s) if !s.is_empty() => s,
                    _ => continue,
                };
                if seen.contains(s) { continue; }
                seen.insert(s.to_string());
                out.push(json!({
                    "symbol": s,
                    "name": it.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                    "sec_type": "stock",
                }));
            }
        } else if sec == "board" || sym.starts_with("BOARD_DIR") {
            // 子目录（动态）：优先 tdx_boards 快照，缺失时 board 字段反查（native_data 已兜底）。
            let bn = t.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if let Some(syms) = board_map.get(bn) {
                for s in syms {
                    if s.is_empty() || seen.contains(s.as_str()) { continue; }
                    seen.insert(s.clone());
                    out.push(json!({
                        "symbol": s,
                        "name": name_by_symbol.get(s.as_str()).copied().unwrap_or(""),
                        "sec_type": "stock",
                    }));
                }
            }
        } else if sym != "MULTI" && !seen.contains(sym) {
            seen.insert(sym.to_string());
            let declared = t.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let nm = if declared.is_empty() {
                name_by_symbol.get(sym).copied().unwrap_or("")
            } else { declared };
            out.push(json!({
                "symbol": sym,
                "name": nm,
                "sec_type": sec,
            }));
        }
    }
    out
}

fn target_records(c: &SqlClient, rule: &Value) -> Vec<Value> {
    let items = crate::native_data::watchlist_items();
    let board_map = crate::native_data::board_symbols_map(c);
    expand_target_records(rule, &items, &board_map)
}

fn feishu_watch_url() -> String {
    if let Ok(v) = std::env::var("FEISHU_WEBHOOK_WATCH") { if !v.trim().is_empty() { return v.trim().to_string(); } }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/ubuntu".into());
    let p = format!("{}/.config/czsc_mi/feishu_webhook_watch", home);
    if let Ok(s) = std::fs::read_to_string(&p) { if !s.trim().is_empty() { return s.trim().to_string(); } }
    "https://open.feishu.cn/open-apis/bot/v2/hook/1a921454-1b90-477b-974e-77db484cea0e".to_string()
}

/// W512：把逐标的命中记录渲染为飞书 post 表格行（纯函数便于契约测试）。
/// 每个命中标的一行：代码｜名称｜带图标条件结果。图标语义 ✅站上/金叉 ❌跌破/死叉 ⚪不成立。
fn watch_table_lines(rule_name: &str, logic: &str, hit_rows: &[(String, String, String)], reason: &str) -> Vec<Value> {
    let mut lines: Vec<Value> = Vec::new();
    lines.push(json!([{"tag":"text","text":format!("📌 观测条件成立｜{}", rule_name)}]));
    lines.push(json!([{"tag":"text","text":format!("命中标的（{}）　逻辑：{}", hit_rows.len(), logic)}]));
    lines.push(json!([
        {"tag":"text","text":"代码"},
        {"tag":"text","text":"名称"},
        {"tag":"text","text":"条件结果"}
    ]));
    for (sym, name, marked) in hit_rows {
        lines.push(json!([
            {"tag":"text","text":sym.clone()},
            {"tag":"text","text":name.clone()},
            {"tag":"text","text":marked.clone()}
        ]));
    }
    lines.push(json!([{"tag":"text","text":format!("观测理由：{}", reason)}]));
    lines
}

/// W512：飞书 post 富文本表格消息，每个命中标的一行。
fn send_watch_table(rule_name: &str, logic: &str, hit_rows: &[(String, String, String)], reason: &str) -> bool {
    let lines = watch_table_lines(rule_name, logic, hit_rows, reason);
    let payload = json!({
        "msg_type": "post",
        "content": {"post": {"zh_cn": {
            "title": "观测提醒",
            "content": lines
        }}}
    }).to_string();
    let out = Command::new("curl")
        .arg("-s").arg("-m").arg("8")
        .arg("-H").arg("Content-Type: application/json")
        .arg("-X").arg("POST").arg("-d").arg(&payload)
        .arg(feishu_watch_url()).output();
    match out {
        Ok(o) => {
            let body = String::from_utf8_lossy(&o.stdout);
            body.contains("Success") || body.contains("\"code\":0") || body.contains("\"code\": 0")
        }
        Err(_) => false,
    }
}

/// 规则级通知开关：SQL 层返回整数 1/0，Python/手写规则可能是 bool，两者都要认。
/// W510：原实现只认 `as_bool()`，导致 `notify=1` 的规则永远不发飞书。
fn rule_notify_enabled(rule: &Value) -> bool {
    let v = rule.get("notify");
    v.and_then(|x| x.as_bool()).unwrap_or(false)
        || v.and_then(|x| x.as_i64()).unwrap_or(0) == 1
}

/// 执行全部启用规则的检测。notify=true 时发飞书。返回与原版 evaluate_all 一致的摘要。
/// 核心评估：对齐 Python `watch_service.evaluate_all`。
/// - symbol_filter：仅评估指定标的（对齐 Python symbols 参数，规则任一 target 命中即纳入）
/// - periods：W164 周期分频——只评估含这些周期条件的规则；AND 规则需周期齐备，OR 只要一个命中。
///   空切片表示评估全部（对齐 Python periods=None）。
/// 返回 (rows, notified)。
fn evaluate_impl(c: &SqlClient, notify: bool, symbol_filter: Option<&str>,
                 periods: &[&str]) -> Result<(Vec<Value>, i64), String> {
    let tdy = today();
    let all = watch_rule_list(c)?;
    let rules: Vec<Value> = all.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut rows: Vec<Value> = Vec::new();
    let mut notified = 0i64;
    let pset: std::collections::HashSet<&str> = periods.iter().copied().collect();

    for rule in rules.into_iter().filter(|r| r.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false)
        || r.get("enabled").and_then(|v| v.as_i64()).unwrap_or(0) == 1) {
        let all_conds = rule.get("conditions").and_then(|v| v.as_array()).cloned().unwrap_or_default();

        // W164 周期过滤：Python 语义
        let conds = if pset.is_empty() {
            all_conds
        } else {
            let rule_periods: std::collections::HashSet<&str> = all_conds.iter()
                .map(|cd| cd.get("period").and_then(|v| v.as_str()).unwrap_or("daily")).collect();
            let due: Vec<Value> = all_conds.iter()
                .filter(|cd| pset.contains(cd.get("period").and_then(|v| v.as_str()).unwrap_or("daily")))
                .cloned().collect();
            if due.is_empty() { continue; }   // 本规则不含本次要检测的周期
            let logic = rule.get("logic").and_then(|v| v.as_str()).unwrap_or("AND").to_uppercase();
            if logic != "OR" && !rule_periods.is_subset(&pset) {
                continue;  // AND 规则需全部周期齐备才评估，避免半成品误判
            }
            due
        };
        if conds.is_empty() { continue; }

        let trecords = target_records(c, &rule);
        let mut targets: Vec<String> = trecords.iter()
            .filter_map(|t| t.get("symbol").and_then(|v| v.as_str()).map(|s| s.to_string()))
            .collect();
        // symbol 过滤：命中规则的任一 target 即纳入；再把 targets 收敛到指定标的。
        let rule_in_scope = match symbol_filter {
            None => true,
            Some(sf) => rule.get("symbol").and_then(|v| v.as_str()) == Some(sf)
                || targets.iter().any(|t| t == sf),
        };
        if !rule_in_scope { continue; }
        if let Some(sf) = symbol_filter {
            let filt: Vec<String> = targets.iter().filter(|t| *t == sf).cloned().collect();
            if !filt.is_empty() { targets = filt; }
        }
        // 名称来自展开后的完整记录：动态「全部自选股」用真实自选股名，静态标的用规则行名。
        let mut name_map = std::collections::HashMap::new();
        for t in &trecords {
            if let (Some(s), Some(n)) = (t.get("symbol").and_then(|v| v.as_str()), t.get("name").and_then(|v| v.as_str())) {
                name_map.insert(s.to_string(), n.to_string());
            }
        }
        // W592：仅当规则含妖股/首板观测指标时才加载完整日K与流通股本，其余规则零开销。
        let need_yaogu = conds.iter().any(|cd| cd.get("metric").and_then(|v| v.as_str())
            .map(|m| mystery_core::yaogu::is_yaogu_metric(m)).unwrap_or(false));
        // W512：每个命中标的保留自己的带图标条件摘要（代码/名称/条件三列）。
        let mut hit_rows: Vec<(String, String, String)> = Vec::new();
        for sym in &targets {
            let mut bp = std::collections::BTreeMap::new();
            let mut used_periods: Vec<String> = Vec::new();
            for cd in &conds {
                let p = cd.get("period").and_then(|v| v.as_str()).unwrap_or("daily").to_string();
                if !used_periods.contains(&p) { used_periods.push(p.clone()); }
            }
            for p in used_periods {
                let cl = closes_for(c, sym, &p);
                bp.insert(p, cl);
            }
            let mut one = rule.clone();
            one["symbol"] = json!(sym);
            if !pset.is_empty() { one["conditions"] = json!(conds); }
            let res = if need_yaogu {
                let bars = daily_bars_for(c, sym);
                let shares = float_shares_for(c, sym);
                let cx = watch_eval::WatchCtx { daily: &bars, float_shares: shares, symbol: sym };
                watch_eval::evaluate_rule_full(&one, &bp, Some(&cx))
            } else {
                watch_eval::evaluate_rule(&one, &bp)
            };
            let hit = res.get("hit").and_then(|v| v.as_bool()).unwrap_or(false);
            let nm = name_map.get(sym).filter(|s| !s.is_empty()).cloned().unwrap_or_else(||
                rule.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string());
            let last_hit = rule.get("last_hit_date").and_then(|x| x.as_str()).unwrap_or("");
            let last_hit_v = if last_hit.is_empty() { json!("—") } else { json!(last_hit) };
            rows.push(json!({
                "id": rule.get("id").cloned().unwrap_or(Value::Null),
                "symbol": sym, "name": nm, "logic": rule.get("logic").cloned().unwrap_or(json!("AND")),
                "hit": hit,
                "status": if hit { "✅ 成立" } else { "— 未成立" },
                "条件": res.get("summary").cloned().unwrap_or(json!("")),
                "观测理由": rule.get("reason").cloned().unwrap_or(json!("")),
                "最近命中": last_hit_v,
            }));
            if hit {
                hit_rows.push((sym.clone(), nm.clone(), watch_eval::marked_summary(&res)));
            }
        }
        if !hit_rows.is_empty() {
            let rid = rule.get("id").and_then(|v| v.as_i64()).unwrap_or(0);
            let first_of_day = rule.get("last_hit_date").and_then(|v| v.as_str()).unwrap_or("") != tdy;
            let _ = sql(c,
                "UPDATE watch_rule SET last_hit_date=?,hit_count=hit_count+1,updated_at=? WHERE id=?",
                vec![json!(tdy), json!(sql_now()), json!(rid)]);
            if notify && rule_notify_enabled(&rule) && first_of_day {
                let rule_name = rule.get("name").and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| rid.to_string());
                let reason = rule.get("reason").and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty()).unwrap_or("（未填写）");
                let logic = rule.get("logic").and_then(|v| v.as_str()).unwrap_or("AND");
                if send_watch_table(&rule_name, logic, &hit_rows, reason) { notified += 1; }
            }
        }
    }
    Ok((rows, notified))
}

/// Web handler 用（保持原返回结构，零回归）。
pub fn evaluate_all(c: &SqlClient, notify: bool) -> Result<Value, String> {
    let (rows, notified) = evaluate_impl(c, notify, None, &[])?;
    Ok(json!({"ok": true, "data": {"n_rules": rows.len(), "notified": notified, "rows": rows}}))
}

/// CLI `--cli watch check` 用：返回 Python `watch_service.evaluate_all` 同构结构
/// `{"rows": [...], "notified": N}`，支持 symbol/periods 过滤（W164）。
pub fn evaluate_all_filtered(c: &SqlClient, notify: bool, symbol: Option<&str>,
                             periods: &[&str]) -> Result<Value, String> {
    let (rows, notified) = evaluate_impl(c, notify, symbol, periods)?;
    Ok(json!({"rows": rows, "notified": notified}))
}

#[cfg(test)]
mod w267_tests {
    use super::*;

    #[test]
    fn w267_db_code_both_prefix_positions() {
        // 前缀在右（A 股内部格式）
        assert_eq!(db_code("600150.SH"), "sh.600150");
        assert_eq!(db_code("000001.SZ"), "sz.000001");
        assert_eq!(db_code("430047.BJ"), "bj.430047");
        // 前缀在左（指数库内格式）：W267 修复点
        assert_eq!(db_code("sh.000001"), "sh.000001");
        assert_eq!(db_code("sz.399006"), "sz.399006");
        assert_eq!(db_code("sh.000300"), "sh.000300");
    }

    #[test]
    fn w267_minute_code_both_prefix_positions() {
        // W550：库内格式为带后缀（600150.SH），须与 Python Min30Repo 写库口径一致。
        assert_eq!(minute_code("600150.SH"), "600150.SH");
        assert_eq!(minute_code("sh.600150"), "600150.SH");
        assert_eq!(minute_code("sh600519"), "600519.SH");
        assert_eq!(minute_code("600372"), "600372.SH");
        // 指数段（sh.000001）分钟K表无数据，但格式仍应正确转换。
        assert_eq!(minute_code("sh.000001"), "000001.SH");
        assert_eq!(minute_code("000001.SZ"), "000001.SZ");
        assert_eq!(minute_code("002385.SZ"), "002385.SZ");
        assert_eq!(minute_code("430047.BJ"), "430047.BJ");
    }

    #[test]
    fn w550_minute_code_matches_stock_kline_min30_format() {
        // 这 4 只在观测条件通知里误报「无K线数据」的标的，数据实际已在库（带后缀格式）。
        for sym in ["600372.SH", "002385.SZ", "002129.SZ", "603533.SH"] {
            assert_eq!(minute_code(sym), sym, "{} should keep suffixed format", sym);
        }
    }
}

#[cfg(test)]
mod w509_tests {
    use super::*;

    #[test]
    fn w509_dynamic_all_expands_from_watchlist_items() {
        let rule = json!({
            "symbol": "ALL_WATCHLIST",
            "targets": [{"symbol": "ALL_WATCHLIST", "name": "全部自选股", "sec_type": "all"}]
        });
        let items = vec![
            json!({"symbol": "600872.SH", "name": "中炬高新"}),
            json!({"symbol": "sh.000001", "name": "上证指数"}),
            json!({"symbol": "", "name": "空符号"}),
        ];
        let board_map = std::collections::HashMap::<String, Vec<String>>::new();
        let recs = expand_target_records(&rule, &items, &board_map);
        let syms: Vec<&str> = recs.iter()
            .filter_map(|t| t.get("symbol").and_then(|v| v.as_str())).collect();
        assert_eq!(syms, vec!["600872.SH", "sh.000001"]);
        assert_eq!(recs[0].get("name").and_then(|v| v.as_str()), Some("中炬高新"));
        assert_eq!(recs[1].get("name").and_then(|v| v.as_str()), Some("上证指数"));
        assert!(recs.iter().all(|t| t.get("sec_type").and_then(|v| v.as_str()) == Some("stock")));
    }

    #[test]
    fn w509_dynamic_board_expands_from_board_map() {
        let rule = json!({
            "symbol": "BOARD_DIR",
            "targets": [{"symbol": "BOARD_DIR", "name": "持仓", "sec_type": "board"}]
        });
        let items: Vec<Value> = Vec::new();
        let mut board_map = std::collections::HashMap::<String, Vec<String>>::new();
        board_map.insert("持仓".to_string(), vec!["000400.SZ".into(), "600150.SH".into()]);
        let recs = expand_target_records(&rule, &items, &board_map);
        let syms: Vec<&str> = recs.iter()
            .filter_map(|t| t.get("symbol").and_then(|v| v.as_str())).collect();
        assert_eq!(syms, vec!["000400.SZ", "600150.SH"]);
    }

    #[test]
    fn w509_static_targets_dedup_and_legacy_symbol_fallback() {
        let rule = json!({
            "symbol": "MULTI",
            "targets": [
                {"symbol": "600150.SH", "name": "中国船舶", "sec_type": "stock"},
                {"symbol": "600150.SH", "name": "中国船舶", "sec_type": "stock"},
                {"symbol": "MULTI", "name": "占位", "sec_type": "stock"}
            ]
        });
        let items: Vec<Value> = Vec::new();
        let board_map = std::collections::HashMap::<String, Vec<String>>::new();
        let recs = expand_target_records(&rule, &items, &board_map);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].get("symbol").and_then(|v| v.as_str()), Some("600150.SH"));

        let legacy = json!({"symbol": "sh600150", "targets": []});
        let recs = expand_target_records(&legacy, &items, &board_map);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].get("symbol").and_then(|v| v.as_str()), Some("sh600150"));
    }
}

#[cfg(test)]
mod w510_tests {
    use super::*;

    #[test]
    fn w510_notify_flag_accepts_sql_int_and_json_bool() {
        assert!(rule_notify_enabled(&json!({"notify": 1})));
        assert!(rule_notify_enabled(&json!({"notify": true})));
        assert!(!rule_notify_enabled(&json!({"notify": 0})));
        assert!(!rule_notify_enabled(&json!({"notify": false})));
        assert!(!rule_notify_enabled(&json!({})));
    }
}

#[cfg(test)]
mod w511_tests {
    use super::*;

    #[test]
    fn w511_board_expansion_keeps_real_stock_name() {
        let items = vec![json!({
            "symbol": "000400.SZ", "name": "许继电气", "board": ["持仓"]
        })];
        let mut board_map = std::collections::HashMap::new();
        board_map.insert("持仓".to_string(), vec!["000400.SZ".to_string()]);
        let rule = json!({"targets": [{
            "symbol": "BOARD_DIR_持仓", "name": "持仓", "sec_type": "board"
        }]});
        let recs = expand_target_records(&rule, &items, &board_map);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].get("symbol").and_then(|v| v.as_str()), Some("000400.SZ"));
        assert_eq!(recs[0].get("name").and_then(|v| v.as_str()), Some("许继电气"));
    }

    #[test]
    fn w511_static_empty_name_falls_back_to_watchlist() {
        let items = vec![json!({"symbol": "600150.SH", "name": "中国船舶"})];
        let board_map = std::collections::HashMap::<String, Vec<String>>::new();
        let rule = json!({"targets": [{
            "symbol": "600150.SH", "name": "", "sec_type": "stock"
        }]});
        let recs = expand_target_records(&rule, &items, &board_map);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].get("name").and_then(|v| v.as_str()), Some("中国船舶"));
    }

    #[test]
    fn w511_board_unknown_symbol_keeps_empty_name() {
        let items: Vec<Value> = Vec::new();
        let mut board_map = std::collections::HashMap::new();
        board_map.insert("持仓".to_string(), vec!["999999.SZ".to_string()]);
        let rule = json!({"targets": [{
            "symbol": "BOARD_DIR_持仓", "name": "持仓", "sec_type": "board"
        }]});
        let recs = expand_target_records(&rule, &items, &board_map);
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].get("name").and_then(|v| v.as_str()), Some(""));
    }
}

#[cfg(test)]
mod w512_tests {
    use super::*;

    #[test]
    fn w512_table_lines_each_hit_one_row() {
        let rows = vec![
            ("000400.SZ".to_string(), "许继电气".to_string(), "✅站上MA20 ｜ ⚪死叉".to_string()),
            ("002945.SZ".to_string(), "华林证券".to_string(), "❌跌破MA5".to_string()),
        ];
        let lines = watch_table_lines("20日均线 60m金叉 30死叉", "OR", &rows, "生命线20线");
        assert_eq!(lines.len(), 6); // 标题 + 数量 + 表头 + 2 行 + 理由 = 6
        let head = lines[2].as_array().unwrap();
        assert_eq!(head.len(), 3);
        assert_eq!(head[0]["text"], "代码");
        let r0 = lines[3].as_array().unwrap();
        assert_eq!(r0[0]["text"], "000400.SZ");
        assert_eq!(r0[1]["text"], "许继电气");
        assert_eq!(r0[2]["text"], "✅站上MA20 ｜ ⚪死叉");
        let r1 = lines[4].as_array().unwrap();
        assert_eq!(r1[0]["text"], "002945.SZ");
        let reason = lines[5].as_array().unwrap();
        assert_eq!(reason[0]["text"], "观测理由：生命线20线");
    }

    #[test]
    fn w512_table_lines_empty_hits_still_has_header() {
        let lines = watch_table_lines("规则X", "AND", &[], "无");
        assert_eq!(lines.len(), 4); // 标题 + 数量 + 表头 + 理由
        assert_eq!(lines[1][0]["text"], "命中标的（0）　逻辑：AND");
    }
}
