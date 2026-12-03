//! mystery-server::native_data —— W233 原生数据层。
//! 去掉 Python 桥接脚本，Rust 直接经 SQL-over-HTTP 网关读写真实 SQLite 主库。
//! 业务口径逐字对齐原版 MysteryDB / runtime_settings / watchlist / analyze，
//! 写操作保留表级/文件级 JSON 备份（对齐原版），由 handler 的 write_guard 保护。

use crate::data::{RowSet, SqlClient};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

fn sql(c: &SqlClient, s: &str, p: Vec<Value>) -> Result<RowSet, String> {
    c.exec_blocking(s, p)
}

/// YYYY-MM-DD HH:MM:SS（对齐 Python datetime.now().strftime，GMT+8）。
pub fn sql_now() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let tz = std::env::var("MYSTERY_TZ_HOURS").ok()
        .and_then(|s| s.parse::<i64>().ok()).unwrap_or(8);
    let local = secs + tz * 3600;
    let days = local.div_euclid(86400);
    let sod = local.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, m, d, sod / 3600, (sod % 3600) / 60, sod % 60)
}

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

/// 微秒时间戳后缀（对齐 Python strftime %f 的 6 位微秒语义）。
fn stamp() -> String {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    format!("{}_{:06}", d.as_secs(), d.subsec_micros())
}

/// 表级 JSON 备份：SELECT * → {table:{cols,rows},_meta}，写 <dir>/<prefix>_<stamp>.json。
/// 对齐原版 comment_panel._backup / watch_rules_panel._write_backup 的备份结构。
pub fn backup_table(c: &SqlClient, table: &str, prefix: &str, bkdir: &str, reason: &str) -> Result<String, String> {
    let rs = sql(c, &format!("SELECT * FROM {}", table), vec![])?;
    let doc = json!({
        table: {"cols": rs.columns, "rows": rs.rows},
        "_meta": {"reason": reason, "at": sql_now(), "db": ""}
    });
    if !bkdir.is_empty() {
        std::fs::create_dir_all(bkdir).map_err(|e| format!("mkdir {}: {}", bkdir, e))?;
        let path = format!("{}/{}_{}.json", bkdir.trim_end_matches('/'), prefix, stamp());
        std::fs::write(&path, serde_json::to_string(&doc).map_err(|e| e.to_string())?)
            .map_err(|e| format!("write {}: {}", path, e))?;
        Ok(path)
    } else {
        Ok(String::new())
    }
}

// ===================== 评论 CRUD（对齐原版 watch_repo.py） =====================

pub fn comment_list(c: &SqlClient, symbol: &str) -> Result<Value, String> {
    let rs = sql(c,
        "SELECT id,symbol,content,created_at,updated_at FROM stock_comment WHERE symbol=? ORDER BY id DESC",
        vec![json!(symbol)])?;
    let data: Vec<Value> = rs.rows.iter().map(|r| {
        let g = |i: usize| r.get(i).cloned().unwrap_or(Value::Null);
        json!({"id": g(0), "symbol": g(1), "content": g(2), "created_at": g(3), "updated_at": g(4)})
    }).collect();
    let count = data.len();
    Ok(json!({"ok": true, "data": data, "count": count}))
}

pub fn comment_add(c: &SqlClient, symbol: &str, content: &str, bkdir: &str) -> Result<Value, String> {
    let backup = backup_table(c, "stock_comment", "cmt", bkdir, "comment_added")?;
    let now = sql_now();
    let rs = sql(c,
        "INSERT INTO stock_comment(symbol,content,created_at,updated_at) VALUES(?,?,?,?)",
        vec![json!(symbol), json!(content), json!(&now), json!(&now)])?;
    let id = rs.lastrowid;
    Ok(json!({"ok": true, "data": {"id": id}, "backup": backup}))
}

pub fn comment_update(c: &SqlClient, id: i64, content: &str, bkdir: &str) -> Result<Value, String> {
    let backup = backup_table(c, "stock_comment", "cmt", bkdir, "comment_updated")?;
    let now = sql_now();
    let rs = sql(c, "UPDATE stock_comment SET content=?,updated_at=? WHERE id=?",
        vec![json!(content), json!(&now), json!(id)])?;
    Ok(json!({"ok": true, "data": {"id": id, "updated": rs.rowcount > 0}, "backup": backup}))
}

pub fn comment_delete(c: &SqlClient, id: i64, bkdir: &str) -> Result<Value, String> {
    let backup = backup_table(c, "stock_comment", "cmt", bkdir, "comment_deleted")?;
    let rs = sql(c, "DELETE FROM stock_comment WHERE id=?", vec![json!(id)])?;
    Ok(json!({"ok": true, "data": {"id": id, "deleted": rs.rowcount > 0}, "backup": backup}))
}

/// 评论分派：对齐 comment_panel.py 子命令协议。
pub fn run_comment(c: &SqlClient, args: &[&str]) -> Result<Value, String> {
    if args.is_empty() { return Err("missing subcommand".into()); }
    match args[0] {
        "list" if args.len() >= 2 => comment_list(c, args[1]),
        "add" if args.len() >= 4 => {
            let content = String::from_utf8(base64::decode(args[2]).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            comment_add(c, args[1], &content, args[3])
        }
        "update" if args.len() >= 4 => {
            let id: i64 = args[1].parse().map_err(|e| format!("bad id: {}", e))?;
            let content = String::from_utf8(base64::decode(args[2]).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            comment_update(c, id, &content, args[3])
        }
        "delete" if args.len() >= 3 => {
            let id: i64 = args[1].parse().map_err(|e| format!("bad id: {}", e))?;
            comment_delete(c, id, args[2])
        }
        other => Err(format!("unknown cmd: {}", other)),
    }
}

// ===================== 观测规则 CRUD（对齐原版 watch_repo.py，W220/W226） =====================

/// 规则完整结构（对齐 list_rules：规则行 + conditions + targets + 动态作用域标注）。
fn rule_full(c: &SqlClient, r: &[serde_json::Value]) -> Value {
    let g = |i: usize| r.get(i).cloned().unwrap_or(Value::Null);
    let rid = g(0).as_i64().unwrap_or(0);
    // conditions
    let cnd = sql(c,
        "SELECT id,metric,period,n,op,threshold,note FROM watch_condition WHERE rule_id=? ORDER BY sort_no,id",
        vec![json!(rid)]).map(|rs| rs.rows.iter().map(|x| {
            let h = |i: usize| x.get(i).cloned().unwrap_or(Value::Null);
            json!({"id":h(0),"metric":h(1),"period":h(2),"n":h(3),"op":h(4),"threshold":h(5),"note":h(6)})
        }).collect::<Vec<Value>>()).unwrap_or_default();
    // targets（兼容旧规则无 target 行时用 symbol 兜底）
    let tgt_rs = sql(c,
        "SELECT symbol,name,sec_type FROM watch_rule_target WHERE rule_id=? ORDER BY sort_no,id",
        vec![json!(rid)]);
    let mut tgts: Vec<Value> = match tgt_rs {
        Ok(rs) => rs.rows.iter().map(|x| {
            let h = |i: usize| x.get(i).cloned().unwrap_or(Value::Null);
            json!({"symbol":h(0),"name":h(1),"sec_type":h(2)})
        }).collect(),
        Err(_) => Vec::new(),
    };
    if tgts.is_empty() {
        let sym = g(1).as_str().unwrap_or("").to_string();
        if !sym.is_empty() { tgts.push(json!({"symbol":sym,"name":"","sec_type":"stock"})); }
    }
    json!({
        "id": g(0), "symbol": g(1), "name": g(2), "logic": g(3), "reason": g(4),
        "enabled": g(5), "notify": g(6), "last_hit_date": g(7), "hit_count": g(8),
        "created_at": g(9), "updated_at": g(10),
        "conditions": cnd, "targets": tgts,
        "n_cond": 0, "n_target": 0, "dynamic_scopes": [],
    })
}

/// 为规则标注动态作用域（对齐 watch_rules_panel._annotate_dynamic）。
/// 动态标的：sec_type=all 或 symbol=ALL_WATCHLIST → 全部自选股；
/// sec_type=board 或 symbol 以 BOARD_DIR 开头 → 子目录。
fn annotate_dynamic(c: &SqlClient, rules: &mut Vec<Value>) {
    let all_syms: Vec<String> = watch_symbols(c);
    let board_map = board_symbols_map(c);
    for r in rules.iter_mut() {
        let n_cond = r.get("conditions").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
        let n_target = r.get("targets").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
        r["n_cond"] = json!(n_cond);
        r["n_target"] = json!(n_target);
        let mut scopes: Vec<Value> = Vec::new();
        if let Some(tgts) = r.get("targets").and_then(|x| x.as_array()) {
            for t in tgts {
                let sym = t.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
                let sec = t.get("sec_type").and_then(|x| x.as_str()).unwrap_or("stock");
                if sec == "all" || sym == "ALL_WATCHLIST" {
                    let syms = &all_syms;
                    let preview: Vec<&String> = syms.iter().take(20).collect();
                    scopes.push(json!({"kind":"all","label":"全部自选股","resolved":syms.len(),"symbols":preview}));
                } else if sec == "board" || sym.starts_with("BOARD_DIR") {
                    let bn = t.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    let syms = board_map.get(bn).cloned().unwrap_or_default();
                    let preview: Vec<&String> = syms.iter().take(20).collect();
                    scopes.push(json!({"kind":"board","label":bn,"resolved":syms.len(),"symbols":preview}));
                }
            }
        }
        r["dynamic_scopes"] = json!(scopes);
    }
}

/// 读 watchlist.json 的全部 symbol（对齐 watchlist.load_watchlist_items）。
fn watch_symbols(_c: &SqlClient) -> Vec<String> {
    let p = std::env::var("MYSTERY_WATCHLIST")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/watchlist.json".into());
    let text = match std::fs::read_to_string(&p) { Ok(t) => t, Err(_) => return Vec::new() };
    let data: Value = match serde_json::from_str(&text) { Ok(v) => v, Err(_) => return Vec::new() };
    let arr = data.as_array().or_else(|| data.get("items").and_then(|x| x.as_array()));
    let mut out = Vec::new();
    if let Some(a) = arr {
        for it in a {
            if let Some(s) = it.get("symbol").and_then(|x| x.as_str()) {
                if !s.is_empty() { out.push(s.to_string()); }
            }
        }
    }
    out
}

/// W266：从 watchlist 条目数组按 board 字段反查 {板块名: [成分symbol]}。
/// O3 无 tdx_boards.json 快照时，board 字段是子目录的真实来源（对齐 W226 Python
/// watch_service._board_symbols 的兜底语义）。抽成纯函数便于单测。
fn boards_from_items(arr: &[Value]) -> std::collections::HashMap<String, Vec<String>> {
    let mut out: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for it in arr {
        let sym = match it.get("symbol").and_then(|x| x.as_str()) {
            Some(s) => s.to_string(), None => continue,
        };
        let boards = match it.get("board").and_then(|x| x.as_array()) {
            Some(b) => b, None => continue,
        };
        for b in boards {
            if let Some(name) = b.as_str() {
                if !name.is_empty() {
                    out.entry(name.to_string()).or_default().push(sym.clone());
                }
            }
        }
    }
    out
}

/// W266：读 watchlist.json，按 board 字段反查子目录成分。
fn boards_from_watchlist() -> std::collections::HashMap<String, Vec<String>> {
    let p = std::env::var("MYSTERY_WATCHLIST")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/watchlist.json".into());
    let text = match std::fs::read_to_string(&p) { Ok(t) => t, Err(_) => return Default::default() };
    let data: Value = match serde_json::from_str(&text) { Ok(v) => v, Err(_) => return Default::default() };
    match data.as_array() {
        Some(a) => boards_from_items(a),
        None => Default::default(),
    }
}

/// 读 tdx_boards.json → {板块名: [成分symbol]}（对齐 watchlist.codes_of_board 快照路径）。
/// W266 修复：快照缺失或目录成分为空时，回退到 watchlist.json 的 board 字段反查，
/// 补齐 W233 原生重构时漏掉的 W226 兜底（否则 O3 子目录 chips/动态作用域为空）。
fn board_symbols_map(_c: &SqlClient) -> std::collections::HashMap<String, Vec<String>> {
    let mut out: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    let p = std::env::var("MYSTERY_TDX_BOARDS")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/tdx_boards.json".into());
    if let Ok(text) = std::fs::read_to_string(&p) {
        if let Ok(data) = serde_json::from_str::<Value>(&text) {
            // 兼容 {board: [codes]} 或 {board: {"codes":[..]}} 或 {board:{"stocks":[..]}}
            if let Some(obj) = data.as_object() {
                for (name, v) in obj {
                    let codes = if let Some(a) = v.as_array() {
                        a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect::<Vec<_>>()
                    } else if let Some(a) = v.get("codes").and_then(|x| x.as_array()) {
                        a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect::<Vec<_>>()
                    } else if let Some(a) = v.get("stocks").and_then(|x| x.as_array()) {
                        a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect::<Vec<_>>()
                    } else { Vec::new() };
                    out.insert(name.clone(), codes);
                }
            }
        }
    }
    // W266 兜底：快照里成分为空的目录，用 watchlist.json 的 board 字段补齐。
    for (name, syms) in boards_from_watchlist() {
        let e = out.entry(name).or_insert_with(Vec::new);
        if e.is_empty() { *e = syms; }
    }
    out
}

fn normalize_targets(targets: Option<&Vec<Value>>, symbol: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(ts) = targets {
        for t in ts {
            let s = t.get("symbol").and_then(|x| x.as_str()).unwrap_or("").trim();
            if s.is_empty() || seen.contains(s) { continue; }
            seen.insert(s.to_string());
            let sec = t.get("sec_type").and_then(|x| x.as_str()).unwrap_or("stock");
            let sec = if sec.is_empty() { "stock" } else { sec };
            out.push(json!({
                "symbol": s,
                "name": t.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                "sec_type": sec,
            }));
        }
    }
    if out.is_empty() && !symbol.is_empty() {
        out.push(json!({"symbol":symbol,"name":"","sec_type":"stock"}));
    }
    out
}

fn save_targets(c: &SqlClient, rid: i64, targets: &[Value]) -> Result<(), String> {
    sql(c, "DELETE FROM watch_rule_target WHERE rule_id=?", vec![json!(rid)])?;
    for (i, t) in targets.iter().enumerate() {
        sql(c,
            "INSERT OR REPLACE INTO watch_rule_target(rule_id,symbol,name,sec_type,sort_no) VALUES(?,?,?,?,?)",
            vec![json!(rid),
                 json!(t.get("symbol").and_then(|x| x.as_str()).unwrap_or("")),
                 json!(t.get("name").and_then(|x| x.as_str()).unwrap_or("")),
                 json!(t.get("sec_type").and_then(|x| x.as_str()).unwrap_or("stock")),
                 json!(i)])?;
    }
    Ok(())
}

pub fn watch_rule_list(c: &SqlClient) -> Result<Value, String> {
    let rs = sql(c,
        "SELECT id,symbol,name,logic,reason,enabled,notify,last_hit_date,hit_count,created_at,updated_at FROM watch_rule WHERE 1=1 ORDER BY id DESC",
        vec![])?;
    let mut rules: Vec<Value> = rs.rows.iter().map(|r| rule_full(c, r)).collect();
    annotate_dynamic(c, &mut rules);
    let count = rules.len();
    Ok(json!({"ok":true,"data":rules,"count":count}))
}

pub fn watch_rule_detail(c: &SqlClient, rid: i64) -> Result<Value, String> {
    let rs = sql(c,
        "SELECT id,symbol,name,logic,reason,enabled,notify,last_hit_date,hit_count,created_at,updated_at FROM watch_rule WHERE id=?",
        vec![json!(rid)])?;
    let mut rules: Vec<Value> = rs.rows.iter().map(|r| rule_full(c, r)).collect();
    annotate_dynamic(c, &mut rules);
    let one = rules.into_iter().next().unwrap_or(json!({}));
    Ok(json!({"ok":true,"data":one}))
}

pub fn watch_rule_add(c: &SqlClient, payload: &Value, bkdir: &str) -> Result<Value, String> {
    let backup = backup_table_multi(c, &["watch_rule","watch_condition","watch_rule_target"], "wr", bkdir, "watch_rule_added")?;
    let symbol = payload.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
    let tgts = normalize_targets(payload.get("targets").and_then(|x| x.as_array()), symbol);
    let head = if tgts.len() == 1 { tgts[0].get("symbol").and_then(|x| x.as_str()).unwrap_or("").to_string() } else { "MULTI".into() };
    let logic = { let v = payload.get("logic").and_then(|x| x.as_str()).unwrap_or("AND").to_ascii_uppercase(); if v=="AND"||v=="OR" {v} else {"AND".into()} };
    let now = sql_now();
    let rs = sql(c,
        "INSERT INTO watch_rule(symbol,name,logic,reason,enabled,notify,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?)",
        vec![json!(head), json!(payload.get("name").and_then(|x| x.as_str()).unwrap_or("")),
             json!(logic), json!(payload.get("reason").and_then(|x| x.as_str()).unwrap_or("")),
             json!(if payload.get("enabled").and_then(|x| x.as_bool()).unwrap_or(true) {1} else {0}),
             json!(if payload.get("notify").and_then(|x| x.as_bool()).unwrap_or(true) {1} else {0}),
             json!(&now), json!(&now)])?;
    let rid = rs.lastrowid;
    save_targets(c, rid, &tgts)?;
    if let Some(conds) = payload.get("conditions").and_then(|x| x.as_array()) {
        for (i, cd) in conds.iter().enumerate() {
            let thr = cd.get("threshold").and_then(|x| if x.is_null() {None} else {x.as_f64()});
            sql(c,
                "INSERT INTO watch_condition(rule_id,metric,period,n,op,threshold,note,sort_no) VALUES(?,?,?,?,?,?,?,?)",
                vec![json!(rid), json!(cd.get("metric").and_then(|x| x.as_str()).unwrap_or("ma")),
                     json!(cd.get("period").and_then(|x| x.as_str()).unwrap_or("daily")),
                     json!(cd.get("n").and_then(|x| x.as_i64()).unwrap_or(0)),
                     json!(cd.get("op").and_then(|x| x.as_str()).unwrap_or("above")),
                     match thr { Some(v)=>json!(v), None=>Value::Null },
                     json!(cd.get("note").and_then(|x| x.as_str()).unwrap_or("")), json!(i)])?;
        }
    }
    Ok(json!({"ok":true,"data":{"id":rid},"backup":backup}))
}

pub fn watch_rule_update(c: &SqlClient, rid: i64, payload: &Value, bkdir: &str) -> Result<Value, String> {
    let backup = backup_table_multi(c, &["watch_rule","watch_condition","watch_rule_target"], "wr", bkdir, "watch_rule_updated")?;
    let now = sql_now();
    // 主字段
    let mut sets: Vec<String> = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    for (k, allowed) in [("symbol",1),("name",1),("reason",1)] {
        if let Some(v) = payload.get(k) { if allowed==1 { sets.push(format!("{}=?",k)); params.push(v.clone()); } }
    }
    if let Some(v) = payload.get("logic") {
        let u = v.as_str().unwrap_or("AND").to_ascii_uppercase();
        sets.push("logic=?".into()); params.push(json!(if u=="AND"||u=="OR" {u} else {"AND".into()}));
    }
    for k in ["enabled","notify"] {
        if let Some(v) = payload.get(k) { sets.push(format!("{}=?",k)); params.push(json!(if v.as_bool().unwrap_or(false){1}else{0})); }
    }
    if !sets.is_empty() {
        sets.push("updated_at=?".into()); params.push(json!(&now)); params.push(json!(rid));
        sql(c, &format!("UPDATE watch_rule SET {} WHERE id=?", sets.join(",")), params)?;
    }
    if let Some(ts) = payload.get("targets").and_then(|x| x.as_array()) {
        let sym = payload.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
        let tgts = normalize_targets(Some(ts), sym);
        save_targets(c, rid, &tgts)?;
        let head = if tgts.len()==1 { tgts[0].get("symbol").and_then(|x| x.as_str()).unwrap_or("").to_string() } else {"MULTI".into()};
        sql(c, "UPDATE watch_rule SET symbol=?,updated_at=? WHERE id=?", vec![json!(head),json!(&now),json!(rid)])?;
    }
    if let Some(conds) = payload.get("conditions").and_then(|x| x.as_array()) {
        sql(c, "DELETE FROM watch_condition WHERE rule_id=?", vec![json!(rid)])?;
        for (i, cd) in conds.iter().enumerate() {
            let thr = cd.get("threshold").and_then(|x| if x.is_null() {None} else {x.as_f64()});
            sql(c,
                "INSERT INTO watch_condition(rule_id,metric,period,n,op,threshold,note,sort_no) VALUES(?,?,?,?,?,?,?,?)",
                vec![json!(rid), json!(cd.get("metric").and_then(|x| x.as_str()).unwrap_or("ma")),
                     json!(cd.get("period").and_then(|x| x.as_str()).unwrap_or("daily")),
                     json!(cd.get("n").and_then(|x| x.as_i64()).unwrap_or(0)),
                     json!(cd.get("op").and_then(|x| x.as_str()).unwrap_or("above")),
                     match thr { Some(v)=>json!(v), None=>Value::Null },
                     json!(cd.get("note").and_then(|x| x.as_str()).unwrap_or("")), json!(i)])?;
        }
        sql(c, "UPDATE watch_rule SET updated_at=? WHERE id=?", vec![json!(&now),json!(rid)])?;
    }
    Ok(json!({"ok":true,"data":{"id":rid,"updated":true},"backup":backup}))
}

pub fn watch_rule_delete(c: &SqlClient, rid: i64, bkdir: &str) -> Result<Value, String> {
    let backup = backup_table_multi(c, &["watch_rule","watch_condition","watch_rule_target"], "wr", bkdir, "watch_rule_deleted")?;
    sql(c, "DELETE FROM watch_condition WHERE rule_id=?", vec![json!(rid)])?;
    let _ = sql(c, "DELETE FROM watch_rule_target WHERE rule_id=?", vec![json!(rid)]);
    let rs = sql(c, "DELETE FROM watch_rule WHERE id=?", vec![json!(rid)])?;
    Ok(json!({"ok":true,"data":{"id":rid,"deleted":rs.rowcount>0},"backup":backup}))
}

fn backup_table_multi(c: &SqlClient, tables: &[&str], prefix: &str, bkdir: &str, reason: &str) -> Result<String, String> {
    let mut doc = serde_json::Map::new();
    for t in tables {
        let rs = sql(c, &format!("SELECT * FROM {}", t), vec![])?;
        doc.insert((*t).into(), json!({"cols":rs.columns,"rows":rs.rows}));
    }
    doc.insert("_meta".into(), json!({"reason":reason,"at":sql_now(),"db":""}));
    if !bkdir.is_empty() {
        std::fs::create_dir_all(bkdir).map_err(|e| format!("mkdir {}: {}", bkdir, e))?;
        let path = format!("{}/{}_{}.json", bkdir.trim_end_matches('/'), prefix, stamp());
        std::fs::write(&path, serde_json::to_string(&Value::Object(doc)).map_err(|e| e.to_string())?)
            .map_err(|e| format!("write {}: {}", path, e))?;
        Ok(path)
    } else { Ok(String::new()) }
}

pub fn watch_rule_resolve(c: &SqlClient, kind: &str, name: &str) -> Result<Value, String> {
    match kind {
        "all" => {
            let syms = watch_symbols(c);
            let preview: Vec<&String> = syms.iter().take(20).collect();
            Ok(json!({"ok":true,"data":{"kind":"all","count":syms.len(),"symbols":preview}}))
        }
        "boards" => {
            let bm = board_symbols_map(c);
            let boards: Vec<Value> = bm.iter().map(|(n,s)| json!({"name":n,"count":s.len()})).collect();
            Ok(json!({"ok":true,"data":{"kind":"boards","boards":boards}}))
        }
        "board" => {
            let bm = board_symbols_map(c);
            let syms = bm.get(name).cloned().unwrap_or_default();
            let preview: Vec<&String> = syms.iter().take(20).collect();
            Ok(json!({"ok":true,"data":{"kind":"board","name":name,"count":syms.len(),"symbols":preview}}))
        }
        other => Err(format!("unknown kind: {}", other)),
    }
}

/// 观测规则分派：check 子命令依赖 K线计算内核+evaluate_all，保留策略见 handler。
pub fn run_watch_rules(c: &SqlClient, args: &[&str]) -> Result<Value, String> {
    if args.is_empty() { return Err("missing subcommand".into()); }
    match args[0] {
        "list" => watch_rule_list(c),
        "detail" if args.len()>=2 => {
            let rid: i64 = args[1].parse().map_err(|e| format!("bad id: {}",e))?;
            watch_rule_detail(c, rid)
        }
        "resolve" if args.len()>=3 => watch_rule_resolve(c, args[1], args[2]),
        "resolve" if args.len()==2 => watch_rule_resolve(c, args[1], ""),
        "add" if args.len()>=3 => {
            let raw = base64::decode(args[1]).map_err(|e| e.to_string())?;
            let p: Value = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
            watch_rule_add(c, &p, args[2])
        }
        "update" if args.len()>=4 => {
            let rid: i64 = args[1].parse().map_err(|e| format!("bad id: {}",e))?;
            let raw = base64::decode(args[2]).map_err(|e| e.to_string())?;
            let p: Value = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
            watch_rule_update(c, rid, &p, args[3])
        }
        "delete" if args.len()>=3 => {
            let rid: i64 = args[1].parse().map_err(|e| format!("bad id: {}",e))?;
            watch_rule_delete(c, rid, args[2])
        }
        other => Err(format!("unknown cmd: {}", other)),
    }
}

#[cfg(test)]
mod w266_tests {
    use super::*;

    #[test]
    fn w266_boards_from_items_groups_by_board() {
        let items = vec![
            json!({"symbol": "600872.SH", "board": ["关注", "核心"]}),
            json!({"symbol": "000001.SZ", "board": ["关注"]}),
            json!({"symbol": "300750.SZ", "board": []}),
            json!({"name": "no symbol", "board": ["关注"]}),
        ];
        let m = boards_from_items(&items);
        assert_eq!(m.get("关注").unwrap().len(), 2, "关注应有2只");
        assert_eq!(m.get("核心").unwrap(), &vec!["600872.SH".to_string()], "核心应1只");
        assert!(!m.contains_key(""), "空目录名应被忽略");
        assert_eq!(m.len(), 2, "空board条目不应产生目录");
    }

    #[test]
    fn w266_boards_from_items_empty_input() {
        let m = boards_from_items(&[]);
        assert!(m.is_empty(), "空输入应返回空映射");
    }

    #[test]
    fn w266_boards_from_items_board_as_non_array() {
        // board 字段为字符串（非数组）时忽略，不 panic
        let items = vec![json!({"symbol": "600872.SH", "board": "关注"})];
        let m = boards_from_items(&items);
        assert!(m.is_empty(), "非数组 board 应被忽略");
    }
}
