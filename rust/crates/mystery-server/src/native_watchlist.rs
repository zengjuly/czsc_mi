//! mystery-server::native_watchlist —— W233 自选股管理原生实现（核心 JSON CRUD）。
//! 去 Python 桥接：overview/add/remove/hold/export/import 由 Rust 直接读写 watchlist.json，
//! 口径对齐 mystery.services.watchlist。写盘后复刻 mifav_autosync 触发（指纹+state+后台）。
//! sync-boards/import-tdx/refresh-board-names 依赖外部数据源，仍走原版桥接。

use serde_json::{json, Map, Value};
use std::path::PathBuf;

const SOURCES: [&str; 3] = ["tdx_local", "manual", "scan"];
const DEFAULT_PRIORITY: i64 = 9;

fn wl_path() -> PathBuf {
    PathBuf::from(std::env::var("MYSTERY_WATCHLIST")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/watchlist.json".into()))
}

/// W240：暴露给 native_tdx 做写前备份。
pub fn watchlist_path_for_backup() -> PathBuf { wl_path() }
fn boards_path() -> PathBuf {
    PathBuf::from(std::env::var("MYSTERY_TDX_BOARDS")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/tdx_boards.json".into()))
}
fn today() -> String {
    // 复用 native_data 的 sql_now 前 10 位即 YYYY-MM-DD
    crate::native_data::sql_now()[..10].to_string()
}

fn norm_priority(v: &Value) -> i64 {
    let n = match v {
        Value::Number(x) => x.as_i64().unwrap_or(9),
        Value::String(s) => s.parse().unwrap_or(9),
        _ => 9,
    };
    if matches!(n, 1|2|3|9) { n } else { 9 }
}

/// normalize_symbol：sh600519/600519.SH/SH600519/sh.600519/600519/bj920002 → 600519.SH。
/// W267：标的类型判定（对齐前端 detect_kind）。板块 tdx_880xxx / 881xxx / 884xxx；
/// 指数 sh.000xxx / sh.300xxx / sz.399xxx（保留小写前缀点分格式，与 K 线表一致）。
pub fn symbol_kind(sym: &str) -> &'static str {
    let s = sym.trim();
    let low = s.to_ascii_lowercase();
    if low.starts_with("tdx_") { return "sector"; }
    let base = low.split('.').next().unwrap_or("");
    if base.len() == 6 && base.chars().all(|c| c.is_ascii_digit())
        && (base.starts_with("881") || base.starts_with("884")) { return "sector"; }
    // W549：ETF 段（深 15xxxx / 沪 51xxxx、56xxxx、58xxxx）识别为 etf，
    // 供自选股 sec_type 与观测条件标的分类使用（港股指数跟踪 ETF 即走此段）。
    let pure: String = low.chars().filter(|c| c.is_ascii_digit()).collect();
    if pure.len() == 6 && (pure.starts_with("15") || pure.starts_with("51")
        || pure.starts_with("56") || pure.starts_with("58")) { return "etf"; }
    if low.starts_with("sh.0") || low.starts_with("sh.3") || low.starts_with("sz.39") {
        return "index";
    }
    "stock"
}

/// W560：读通达信代码表生成的「纯6位代码→交易所」缓存（权威，覆盖债券/基金/指数段）。
/// 由 scripts/gen_market_cache.py 生成；缺失/损坏时返回空 map，回退到首数字猜测规则。
fn market_exchange_map() -> std::collections::HashMap<String, String> {
    let p = std::env::var("MYSTERY_MARKET_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| wl_path().with_file_name("market_cache.json"));
    std::fs::read_to_string(&p).ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn normalize_symbol(s: &str) -> Result<String, String> {
    let s = s.trim();
    let up = s.to_ascii_uppercase();
    let low = s.to_ascii_lowercase();
    // W267：通达信板块指数代码 tdx_880xxx（与 sector_kline.sector_code 一致）。
    // 板块不是 6 位 A 股，保留 tdx_ 前缀，绝不转成 NNNNNN.SH。
    if low.starts_with("tdx_") {
        let digits = &low[4..];
        if digits.len() == 6 && digits.chars().all(|c| c.is_ascii_digit()) {
            return Ok(format!("tdx_{}", digits));
        }
    }
    // W267：指数保留 sh.000001 / sz.399006 原始格式（K 线表即此格式），
    // 避免被下面的 A 股规则转成 000001.SH 而与检测 db_code 口径脱节。
    if symbol_kind(s) == "index" {
        let parts: Vec<&str> = s.split('.').collect();
        if parts.len() == 2 && parts[0].len() == 2 && parts[1].len() == 6
            && parts[1].chars().all(|c| c.is_ascii_digit()) {
            return Ok(format!("{}.{}", parts[0].to_ascii_lowercase(), parts[1]));
        }
    }
    // 内部格式 600519.SH
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() == 2 && parts[0].len() == 6 && parts[0].chars().all(|c| c.is_ascii_digit()) {
        let e = parts[1].to_ascii_uppercase();
        if matches!(e.as_str(), "SH"|"SZ"|"BJ") { return Ok(format!("{}.{}", parts[0], e)); }
    }
    // W257：兼容前端详情页/扫描跳转常用的内部格式 sz.000690 / sh.600519。
    // 旧版只认 000690.SZ / sh600519 / 纯 6 位，前端传 sz.000690 时 400 空 body。
    if parts.len() == 2 && parts[1].len() == 6 && parts[1].chars().all(|c| c.is_ascii_digit()) {
        let e = parts[0].to_ascii_uppercase();
        if matches!(e.as_str(), "SH"|"SZ"|"BJ") { return Ok(format!("{}.{}", parts[1], e)); }
    }
    // sh600519 / SH600519
    if up.len() == 8 {
        let (p, d) = up.split_at(2);
        if matches!(p, "SH"|"SZ"|"BJ") && d.chars().all(|c| c.is_ascii_digit()) {
            return Ok(format!("{}.{}", d, p));
        }
    }
    // 纯 6 位
    let digits = if s.len() == 6 && s.chars().all(|c| c.is_ascii_digit()) {
        s.to_string()
    } else { return Err(format!("无法识别股票代码: {}", s)); };
    if digits.starts_with("400") || digits.starts_with("410") || digits.starts_with("420") {
        return Err(format!("老三板代码需带前缀: {}", s));
    }
    // W560：通达信 .blk 纯代码导入时，优先用通达信官方代码表判市场（覆盖沪市债券/基金/指数段），
    // 修正「首数字 5/6/9→SH，其余→SZ」股票规则把 16/03/000 段误判为 .SZ 的问题。
    // 缓存未命中（同码歧义/老代码）时回退原规则，保证兼容。
    let exch = if let Some(ex) = market_exchange_map().get(&digits).cloned() {
        ex
    } else if digits.starts_with("43") || digits.starts_with("83")
        || digits.starts_with("87") || digits.starts_with("92") {
        "BJ".to_string()
    } else if matches!(digits.chars().next(), Some('5'|'6'|'9')) {
        "SH".to_string()
    } else { "SZ".to_string() };
    Ok(format!("{}.{}", digits, exch))
}

pub fn load_items() -> Vec<Value> {
    let p = wl_path();
    let text = match std::fs::read_to_string(&p) { Ok(t) => t, Err(_) => return vec![] };
    let data: Value = match serde_json::from_str(&text) { Ok(v) => v, Err(_) => return vec![] };
    let arr = match data.as_array() { Some(a) => a, None => return vec![] };
    let mut out = Vec::new();
    for it in arr {
        let sym = match it.get("symbol").and_then(|x| x.as_str()) { Some(s) => s, None => continue };
        let norm = normalize_symbol(sym).unwrap_or_else(|_| sym.to_string());
        let src = it.get("source").and_then(|x| x.as_str()).unwrap_or("manual");
        let src = if SOURCES.contains(&src) { src } else { "manual" };
        let board = it.get("board").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        // W267：sec_type 优先读存储值，缺失时按 symbol 前缀推断（板块/指数/个股）。
        let sec_type = it.get("sec_type").and_then(|x| x.as_str())
            .filter(|t| matches!(*t, "stock"|"index"|"sector"|"etf"))
            .unwrap_or_else(|| symbol_kind(&norm)).to_string();
        out.push(json!({
            "symbol": norm,
            "name": it.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            "source": src,
            "source_file": it.get("source_file").and_then(|x| x.as_str()).unwrap_or(""),
            "board": board,
            "added_at": it.get("added_at").and_then(|x| x.as_str()).unwrap_or(""),
            "held": it.get("held").and_then(|x| x.as_bool()).unwrap_or(false),
            "priority": norm_priority(it.get("priority").unwrap_or(&json!(9))),
            "sec_type": sec_type,
        }));
    }
    out
}

/// 写 watchlist.json（indent=1，对齐原版 json.dump indent=1）+ mifav 触发。
pub fn write_items(items: &[Value], bkdir: &str) -> Result<(), String> {
    let p = wl_path();
    if let Some(parent) = p.parent() { std::fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
    // 备份
    if !bkdir.is_empty() && p.is_file() {
        let _ = std::fs::create_dir_all(bkdir);
        let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let dst = PathBuf::from(bkdir).join(format!("W219_{}_{:06}_{}", d.as_secs(), d.subsec_micros(),
            p.file_name().and_then(|x| x.to_str()).unwrap_or("watchlist.json")));
        let _ = std::fs::copy(&p, &dst);
    }
    let text = serde_json::to_string_pretty(items).map_err(|e| e.to_string())?;
    std::fs::write(&p, &text).map_err(|e| format!("写 watchlist: {}", e))?;
    maybe_trigger_mifav(&p);
    Ok(())
}

/// 复刻 mifav_autosync.maybe_trigger（best-effort，异常隔离）。
fn maybe_trigger_mifav(wl: &PathBuf) {
    let _ = (|| -> Result<(), String> {
        let repo = PathBuf::from(std::env::var("MYSTERY_REPO_DIR")
            .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi".into()));
        // 定位 .stockrc（含 MI_FAV_INSTANCE）
        let mut cands = vec![
            repo.join("..").join(".stockrc"),
            repo.join("..").join("..").join(".stockrc"),
            repo.join(".stockrc"),
            PathBuf::from("/home/ubuntu/.stockrc"),
        ];
        if let Ok(e) = std::env::var("MI_FAV_STOCKRC") { if !e.trim().is_empty() { cands.insert(0, PathBuf::from(e.trim())); } }
        let mut stockrc = String::new();
        for c in cands {
            if let Ok(t) = std::fs::read_to_string(&c) {
                if t.contains("MI_FAV_INSTANCE") { stockrc = c.to_string_lossy().to_string(); break; }
            }
        }
        if stockrc.is_empty() { return Ok(()); }
        let rc = std::fs::read_to_string(&stockrc).unwrap_or_default();
        let rc_get = |key: &str| -> Option<String> {
            rc.lines().find_map(|l| {
                let t = l.trim().trim_start_matches("export ").trim_start();
                if t.starts_with(&format!("{}=", key)) {
                    Some(t.splitn(2, '=').nth(1).unwrap_or("").trim().trim_matches('"').to_string())
                } else { None }
            })
        };
        // autosync enabled?（默认开）
        let enabled = std::env::var("MI_FAV_AUTOSYNC").ok().filter(|s| !s.is_empty())
            .or_else(|| rc_get("MI_FAV_AUTOSYNC"))
            .unwrap_or_else(|| "1".into());
        if matches!(enabled.trim().to_ascii_lowercase().as_str(), "0"|"false"|"no"|"off"|"disabled") { return Ok(()); }
        // instance
        let inst = std::env::var("MI_FAV_INSTANCE").ok().filter(|s| !s.trim().is_empty())
            .or_else(|| rc_get("MI_FAV_INSTANCE"))
            .unwrap_or_default();
        if inst.is_empty() { return Ok(()); }
        // fingerprint (sha1 crate 已在依赖；原版用 sha256，但 state 只需自洽比较，用 sha1 亦可——
        // 为避免与原版 state 混用，state 文件名保持同名、hash 值算法不同会导致多触发一次同步，无害)
        let bytes = std::fs::read(wl).map_err(|e| e.to_string())?;
        use sha1::{Digest, Sha1};
        let mut h = Sha1::new(); h.update(&bytes);
        let fp = format!("{:x}", h.finalize());
        let state = wl.parent().unwrap_or(&repo).join(".mifav_autosync_state.json");
        let prev = std::fs::read_to_string(&state).ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("hash").and_then(|x| x.as_str().map(|s| s.to_string()))).unwrap_or_default();
        if prev == fp { return Ok(()); }
        // 触发后台 mifav-sync
        let log = repo.join("data").join("logs").join("mifav_autosync.log");
        let _ = std::fs::create_dir_all(log.parent().unwrap());
        let py = std::env::var("MYSTERY_VENV_PYTHON")
            .unwrap_or_else(|_| "/home/ubuntu/stock/venv/bin/python".into());
        let script = format!(
            "set -a; source {}; set +a; cd {}; exec {} -m mystery.apps.cli mifav-sync --reason watchlist_changed",
            shell_quote(&stockrc), shell_quote(&repo.to_string_lossy()), shell_quote(&py));
        use std::process::{Command, Stdio};
        let lf = std::fs::OpenOptions::new().create(true).append(true).open(&log).ok();
        let mut cmd = Command::new("/bin/bash");
        cmd.arg("-c").arg(&script).stdin(Stdio::null());
        if let Some(f) = lf { cmd.stdout(f.try_clone().unwrap()).stderr(f); }
        else { cmd.stdout(Stdio::null()).stderr(Stdio::null()); }
        let _ = cmd.spawn();
        let _ = std::fs::write(&state, json!({"hash":fp,"at":crate::native_data::sql_now(),"instance":inst,"reason":"watchlist_changed"}).to_string());
        Ok(())
    })();
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn overview() -> Value {
    let items = load_items();
    let held = items.iter().filter(|it| it.get("held").and_then(|x| x.as_bool()).unwrap_or(false)).count();
    // synced boards
    let mut synced: Vec<String> = Vec::new();
    let mut board_counts: Map<String, Value> = Map::new();
    if let Ok(t) = std::fs::read_to_string(boards_path()) {
        if let Ok(b) = serde_json::from_str::<Value>(&t) {
            if let Some(obj) = b.get("boards").and_then(|x| x.as_object()) {
                for (name, v) in obj {
                    synced.push(name.clone());
                    let n = v.get("codes").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                    board_counts.insert(name.clone(), json!(n));
                }
            }
        }
    }
    json!({
        "ok": true,
        "data": {
            "watchlist_total": items.len(),
            "held_total": held,
            "synced_boards": synced,
            "board_counts": board_counts,
            // W569：填充可用通达信板块名，供前端「同步板块」勾选（空选择已被后端拒绝）
            "available_tdx_boards": crate::native_tdx::available_board_names(),
        },
        "backup": [], "error": "",
    })
}

pub fn export(fmt: &str) -> Result<Value, String> {
    let items = load_items();
    let fmt = fmt.to_ascii_lowercase();
    let text = match fmt.as_str() {
        "json" | "jsonl" => json_export(&items),
        "csv" => {
            let mut lines = vec!["代码,名称,来源,来源文件,板块,持仓,优先级,加入日期".to_string()];
            for it in &items {
                let board = it.get("board").and_then(|x| x.as_array())
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join("|")).unwrap_or_default();
                let row = csv_escape(&[
                    it.get("symbol").and_then(|x|x.as_str()).unwrap_or("").to_string(),
                    it.get("name").and_then(|x|x.as_str()).unwrap_or("").to_string(),
                    it.get("source").and_then(|x|x.as_str()).unwrap_or("").to_string(),
                    it.get("source_file").and_then(|x|x.as_str()).unwrap_or("").to_string(),
                    board,
                    if it.get("held").and_then(|x|x.as_bool()).unwrap_or(false) {"是".into()} else {"".into()},
                    it.get("priority").map(|x|x.to_string()).unwrap_or_default(),
                    it.get("added_at").and_then(|x|x.as_str()).unwrap_or("").to_string(),
                ]);
                lines.push(row);
            }
            lines.join("\r\n") + "\r\n"
        }
        "txt" | "codes" => items.iter().map(|it| it.get("symbol").and_then(|x|x.as_str()).unwrap_or("")).collect::<Vec<_>>().join("\n") + if items.is_empty(){""}else{"\n"},
        "ths" => items.iter().map(|it| {
            let sym = it.get("symbol").and_then(|x|x.as_str()).unwrap_or("");
            let digits = sym.split('.').next().unwrap_or("");
            let nm = it.get("name").and_then(|x|x.as_str()).unwrap_or("").trim();
            format!("{} {}", digits, nm).trim_end().to_string()
        }).collect::<Vec<_>>().join("\n") + if items.is_empty(){""}else{"\n"},
        "tdx" => {
            let m = [("SH","1"),("SZ","0"),("BJ","2")];
            let lines: Vec<String> = items.iter().map(|it| {
                let sym = it.get("symbol").and_then(|x|x.as_str()).unwrap_or("");
                let (digits, exch) = sym.split_once('.').unwrap_or((sym,"SH"));
                let flag = m.iter().find(|(k,_)| *k==exch.to_ascii_uppercase()).map(|x|x.1).unwrap_or("1");
                format!("{}{}", flag, digits)
            }).collect();
            lines.join("\n") + if lines.is_empty(){""}else{"\n"}
        }
        _ => return Err(format!("不支持的导出格式: {}", fmt)),
    };
    Ok(json!({"ok":true,"data":{"fmt":fmt,"text":text,"chars":text.chars().count()},"backup":[],"error":""}))
}

/// Python json.dumps(ensure_ascii=False, indent=1) 风格的递归序列化。
fn py_json(v: &Value, level: usize) -> String {
    let pad = " ".repeat(level);
    let pad1 = " ".repeat(level + 1);
    match v {
        Value::Object(m) => {
            if m.is_empty() { return "{}".into(); }
            let mut lines = vec!["{".to_string()];
            let n = m.len();
            for (i, (k, val)) in m.iter().enumerate() {
                let comma = if i + 1 < n { "," } else { "" };
                lines.push(format!("{}\"{}\": {}{}", pad1, k, py_json(val, level + 1), comma));
            }
            lines.push(format!("{}}}", pad));
            lines.join("\n")
        }
        Value::Array(a) => {
            if a.is_empty() { return "[]".into(); }
            let mut lines = vec!["[".to_string()];
            let n = a.len();
            for (i, val) in a.iter().enumerate() {
                let comma = if i + 1 < n { "," } else { "" };
                lines.push(format!("{}{}{}", pad1, py_json(val, level + 1), comma));
            }
            lines.push(format!("{}]", pad));
            lines.join("\n")
        }
        Value::String(st) => serde_json::to_string(st).unwrap_or_else(|_| "\"\"".into()),
        _ => serde_json::to_string(v).unwrap_or_else(|_| "null".into()),
    }
}

/// 原版 json 导出：json.dumps(items, ensure_ascii=False, indent=1)，字段顺序固定。
fn json_export(items: &[Value]) -> String {
    let keys = ["symbol","name","source","source_file","board","added_at","held","priority"];
    if items.is_empty() { return "[]".to_string(); }
    let pad1 = " ";
    let mut lines = vec!["[".to_string()];
    for (i, it) in items.iter().enumerate() {
        lines.push(" {".to_string());
        for (j, k) in keys.iter().enumerate() {
            let v = it.get(*k).cloned().unwrap_or(Value::Null);
            // 嵌套值用 indent=1 递归（level=2，因为外层数组{在 level1）
            let comma = if j + 1 < keys.len() { "," } else { "" };
            lines.push(format!("{} \"{}\": {}{}", pad1, k, py_json(&v, 2), comma));
        }
        lines.push(if i + 1 < items.len() { " },".to_string() } else { " }".to_string() });
    }
    lines.push("]".to_string());
    lines.join("\n")
}

fn csv_escape(cols: &[String]) -> String {
    cols.iter().map(|c| {
        if c.contains(',') || c.contains('"') || c.contains('\n') {
            format!("\"{}\"", c.replace('"', "\"\""))
        } else { c.clone() }
    }).collect::<Vec<_>>().join(",")
}

pub fn add(code: &str, name: &str, source: &str, bkdir: &str) -> Result<Value, String> {
    let mut items = load_items();
    let sym = normalize_symbol(code)?;
    let exists = items.iter().any(|it| it.get("symbol").and_then(|x|x.as_str())==Some(&sym));
    if !exists {
        let src = if SOURCES.contains(&source) { source } else { "manual" };
        let sec_type = symbol_kind(&sym);
        items.push(json!({"symbol":sym,"name":name,"source":src,"source_file":"","board":[],
            "added_at":today(),"held":false,"priority":DEFAULT_PRIORITY,"sec_type":sec_type}));
        write_items(&items, bkdir)?;
    }
    Ok(json!({"ok":true,"data":{"total":items.len(),"symbol":sym},"backup":[],"error":""}))
}

pub fn remove(code: &str, bkdir: &str) -> Result<Value, String> {
    let mut items = load_items();
    let sym = normalize_symbol(code).unwrap_or_else(|_| code.to_string());
    let before = items.len();
    items.retain(|it| it.get("symbol").and_then(|x|x.as_str())!=Some(&sym));
    if items.len() != before { write_items(&items, bkdir)?; }
    Ok(json!({"ok":true,"data":{"total":items.len(),"symbol":sym},"backup":[],"error":""}))
}

/// W557：批量移出自选——一次 load/retain/write，只备份一次；codes 为 JSON 数组字符串。
pub fn remove_batch(codes_json: &str, bkdir: &str) -> Result<Value, String> {
    let codes: Vec<String> = serde_json::from_str(codes_json).map_err(|e| format!("bad codes: {}", e))?;
    let mut targets = std::collections::HashSet::new();
    for c in &codes {
        if let Ok(s) = normalize_symbol(c) { targets.insert(s); }
    }
    let mut items = load_items();
    let before = items.len();
    items.retain(|it| {
        let sym = it.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
        !targets.contains(sym)
    });
    let removed = before.saturating_sub(items.len());
    if removed > 0 { write_items(&items, bkdir)?; }
    Ok(json!({"ok":true,"data":{"total":items.len(),"removed":removed,
        "requested":codes.len(),"symbols":codes},"backup":[],"error":""}))
}

pub fn hold(codes: &[String], on: bool, bkdir: &str) -> Result<Value, String> {
    let mut targets = std::collections::HashSet::new();
    for c in codes { if let Ok(s) = normalize_symbol(c) { targets.insert(s); } }
    let mut items = load_items();
    let mut n = 0;
    let have: std::collections::HashSet<String> = items.iter().filter_map(|it| it.get("symbol").and_then(|x|x.as_str()).map(|s|s.to_string())).collect();
    for it in items.iter_mut() {
        let sym = it.get("symbol").and_then(|x|x.as_str()).unwrap_or("");
        if targets.contains(sym) && it.get("held").and_then(|x|x.as_bool()).unwrap_or(false)!=on {
            it["held"] = json!(on); n += 1;
        }
    }
    for sym in &targets {
        if !have.contains(sym) {
            items.push(json!({"symbol":sym,"name":"","source":"manual","source_file":"","board":[],
                "added_at":today(),"held":on,"priority":DEFAULT_PRIORITY}));
            n += 1;
        }
    }
    if n > 0 { write_items(&items, bkdir)?; }
    Ok(json!({"ok":true,"data":{"changed":n,"held":on,"codes":codes},"backup":[],"error":""}))
}

/// W516：原生设置自选股优先级（1/2/3/9），对齐原版 CLI `watchlist priority`。
/// 直接读写 watchlist.json（写前备份 + mifav 触发由 write_items 完成），不拉 Python。
pub fn set_priority_rust(priority: i64, codes: &[String]) -> Result<Value, String> {
    if !matches!(priority, 1 | 2 | 3 | 9) {
        return Err("级别仅接受 1/2/3/9".into());
    }
    if codes.is_empty() { return Err("代码列表不能为空".into()); }
    let mut targets = std::collections::HashSet::new();
    for c in codes {
        if c.is_empty() || c.len() > 24 || !c.chars().all(|ch| ch.is_ascii_alphanumeric() || ".-".contains(ch)) {
            return Err(format!("非法代码: {}", c));
        }
        if let Ok(sym) = normalize_symbol(c) { targets.insert(sym); }
    }
    let mut items = load_items();
    let mut n = 0usize;
    for it in items.iter_mut() {
        let sym = it.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
        if targets.contains(sym) {
            let cur = norm_priority(it.get("priority").unwrap_or(&json!(9)));
            if cur != priority { it["priority"] = json!(priority); n += 1; }
        }
    }
    let bkdir = boards_path().parent().and_then(|p| p.to_str()).unwrap_or("/home/ubuntu/stock/czsc_mi/data").to_string();
    if n > 0 { write_items(&items, &bkdir)?; }
    Ok(json!({"ok":true,"data":{"priority":priority,"changed":n,"codes":codes},"backup":[],"error":""}))
}

/// W253：批量修改选中股票的子目录（board 数组），对齐原版 board=List[str] 语义。
/// mode: add（追加去重）/ remove（移出）/ replace（替换为给定集合，传空即清空）。
/// 仅修改已存在的股票，不存在的代码跳过（避免误加自选）；写前备份 + mifav 触发由 write_items 完成。
pub fn set_board(codes: &[String], boards: &[String], mode: &str, bkdir: &str) -> Result<Value, String> {
    if codes.is_empty() { return Err("代码列表不能为空".into()); }
    if !matches!(mode, "add" | "remove" | "replace") {
        return Err("mode 仅接受 add/remove/replace".into());
    }
    let want: Vec<String> = boards.iter().map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty()).collect();
    if mode == "add" && want.is_empty() { return Err("目录名不能为空".into()); }
    for b in &want {
        if b.len() > 64 || b.chars().any(|c| c.is_control() || c == '|' || c == ',') {
            return Err(format!("非法目录名: {}", b));
        }
    }
    let mut targets = std::collections::HashSet::new();
    for c in codes { if let Ok(s) = normalize_symbol(c) { targets.insert(s); } }
    let mut items = load_items();
    let mut n = 0;
    let mut touched: Vec<String> = Vec::new();
    for it in items.iter_mut() {
        let sym = it.get("symbol").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if !targets.contains(&sym) { continue; }
        let mut cur: Vec<String> = it.get("board").and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect())
            .unwrap_or_default();
        let before = cur.clone();
        match mode {
            "add" => { for b in &want { if !cur.contains(b) { cur.push(b.clone()); } } }
            "remove" => { cur.retain(|x| !want.contains(x)); }
            "replace" => { cur = want.clone(); }
            _ => {}
        }
        if cur != before {
            it["board"] = json!(cur);
            n += 1;
            touched.push(sym);
        }
    }
    if n > 0 { write_items(&items, bkdir)?; }
    Ok(json!({"ok":true,"data":{"changed":n,"mode":mode,"boards":want,"codes":touched},"backup":[],"error":""}))
}

/// 简单文本导入解析（txt/csv/json），对齐原版 normalization + 去重。
fn parse_incoming(text: &str, fmt: &str) -> Vec<Value> {
    let mut incoming: Vec<Value> = Vec::new();
    match fmt {
        "json" => {
            let raw: Value = match serde_json::from_str(text) { Ok(v)=>v, Err(_)=>return vec![] };
            let arr = raw.as_array().cloned()
                .or_else(|| raw.get("items").and_then(|x|x.as_array()).cloned())
                .or_else(|| raw.get("watchlist").and_then(|x|x.as_array()).cloned()).unwrap_or_default();
            for it in arr {
                if let Some(s) = it.as_str() { incoming.push(json!({"symbol":s,"name":"","source":"manual"})); }
                else if it.is_object() { incoming.push(it); }
            }
        }
        "csv" => {
            let lines: Vec<&str> = text.lines().collect();
            let header: Vec<&str> = lines.first().map(|l| l.split(',').map(|x|x.trim()).collect()).unwrap_or_default();
            let code_i = header.iter().position(|h| matches!(*h,"代码"|"code"|"symbol")).unwrap_or(0);
            let name_i = header.iter().position(|h| matches!(*h,"名称"|"name"));
            let has_header = header.first().map(|h| !looks_like_code(h)).unwrap_or(false);
            let body = if has_header { &lines[1..] } else { &lines[..] };
            for l in body {
                let cols: Vec<&str> = l.split(',').map(|x|x.trim()).collect();
                if let Some(code) = cols.get(code_i).filter(|x| !x.is_empty()) {
                    let name = name_i.and_then(|i| cols.get(i)).copied().unwrap_or("");
                    incoming.push(json!({"symbol":code,"name":name,"source":"manual"}));
                }
            }
        }
        _ => { // txt/ths/tdx/ebk：按空白/逗号/分号切 token；兼容 6 位纯代码与 7 位通达信市场前缀
            for tok in text.split(|c: char| c.is_whitespace() || c==',' || c==';') {
                if tok.is_empty() { continue; }
                let digits: String = tok.chars().filter(|c| c.is_ascii_digit()).collect();
                // 通达信 .blk/.ebk 7 位：首位为市场标志(1沪/0深/2北)，后 6 位为代码。
                // 对齐 native_tdx::parse_blk_file 口径；混排进 txt/tdx 时同样生效，
                // 避免把 1601997 截成 160199 导致市场/代码全错。
                if digits.len() == 7 && matches!(digits.as_bytes()[0], b'0' | b'1' | b'2') {
                    let exch = match digits.as_bytes()[0] { b'1' => "SH", b'0' => "SZ", _ => "BJ" };
                    incoming.push(json!({"symbol": format!("{}.{}", &digits[1..], exch), "name":"", "source":"manual"}));
                } else if digits.len() >= 6 {
                    incoming.push(json!({"symbol": &digits[..6], "name":"", "source":"manual"}));
                } else { incoming.push(json!({"symbol":tok,"name":"","source":"manual"})); }
            }
        }
    }
    // normalize + 去重
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for d in incoming {
        let s = d.get("symbol").and_then(|x|x.as_str()).unwrap_or("");
        let sym = match normalize_symbol(s) { Ok(x)=>x, Err(_)=>continue };
        if seen.contains(&sym) { continue; }
        seen.insert(sym.clone());
        let src = d.get("source").and_then(|x|x.as_str()).unwrap_or("manual");
        let src = if SOURCES.contains(&src) {src} else {"manual"};
        // W508：对齐 Python import_watchlist 的 normalize 口径——
        // added_at 输入有值则保留（str(...))，无值才用 today()；
        // board 仅当输入为数组时保留，否则 []；held/source_file 从输入保留。
        let added_at = match d.get("added_at") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => today(),
        };
        let board = d.get("board").filter(|x| x.is_array()).cloned().unwrap_or_else(|| json!([]));
        let held = d.get("held").and_then(|x| x.as_bool()).unwrap_or(false);
        let source_file = d.get("source_file").and_then(|x| x.as_str()).unwrap_or("");
        out.push(json!({"symbol":sym,"name":d.get("name").and_then(|x|x.as_str()).unwrap_or(""),
            "source":src,"source_file":source_file,"board":board,"added_at":added_at,
            "held":held,"priority":norm_priority(d.get("priority").unwrap_or(&json!(9)))}));
    }
    out
}

fn looks_like_code(s: &str) -> bool {
    let s = s.trim().to_ascii_lowercase();
    let s = s.strip_prefix("sh").or_else(|| s.strip_prefix("sz")).unwrap_or(&s);
    let s = s.trim_end_matches(".sh").trim_end_matches(".sz");
    s.len()==6 && s.chars().all(|c| c.is_ascii_digit())
}

pub fn import_wl(text: &str, fmt: &str, mode: &str, bkdir: &str, names_b64: &str) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(json!({"ok":true,"data":{"added":0,"skipped":0,"total":load_items().len(),"mode":mode,"fmt":fmt,"symbols":[]},"backup":[],"error":""}));
    }
    let fmt = if fmt=="auto" {
        if text.starts_with('[')||text.starts_with('{') {"json"}
        else if !text.contains('\n') && text.contains(',') {"csv"} else {"txt"}
    } else { fmt };
    let incoming = parse_incoming(text, fmt);
    let before = load_items();
    let existing: std::collections::HashSet<String> = before.iter().filter_map(|it| it.get("symbol").and_then(|x|x.as_str()).map(|s|s.to_string())).collect();
    // W558：导入常只带代码（TXT/CSV无名称列/通达信），按 symbol→name 映射回填空名称，
    // 对齐 W544 单只加入的兜底口径，避免 watchlist.json 落库空 name 导致列表不显示名称。
    let names: std::collections::HashMap<String, String> = if names_b64.is_empty() {
        std::collections::HashMap::new()
    } else {
        let raw = base64::decode(names_b64).unwrap_or_default();
        String::from_utf8(raw).ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    };
    // W559：读全量名称缓存（纯数字代码→名称，含 A股/基金/债券/通达信证券表）。
    // 由外部源脚本 backfill_watchlist_names.py 生成；Rust 只读文件，无网络依赖。
    // 缓存缺失/损坏时静默降级到上面的 A股 names 映射，不阻断导入。
    let name_cache: std::collections::HashMap<String, String> = {
        let p = std::env::var("MYSTERY_NAME_CACHE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| wl_path().with_file_name("name_cache.json"));
        std::fs::read_to_string(&p).ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    };
    let mut incoming = incoming;
    for d in incoming.iter_mut() {
        let nm = d.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
        if nm.is_empty() {
            let sym = d.get("symbol").and_then(|x| x.as_str()).unwrap_or("");
            // 优先 A股 symbol→name（W558），再退全量缓存的纯数字代码→name（W559）。
            let filled = names.get(sym).cloned()
                .or_else(|| sym.split('.').next().and_then(|digits| name_cache.get(digits).cloned()));
            if let Some(v) = filled {
                if !v.is_empty() { d["name"] = json!(v); }
            }
        }
    }
    let mut added_syms = Vec::new();
    let mut final_items = if mode=="replace" { Vec::new() } else { before.clone() };
    if mode=="replace" {
        final_items = incoming.clone();
        added_syms = incoming.iter().filter_map(|x|x.get("symbol").and_then(|s|s.as_str()).map(|s|s.to_string())).collect();
    } else {
        for d in &incoming {
            let sym = d.get("symbol").and_then(|x|x.as_str()).unwrap_or("");
            if existing.contains(sym) { continue; }
            final_items.push(d.clone()); added_syms.push(sym.to_string());
        }
    }
    write_items(&final_items, bkdir)?;
    let skipped = incoming.len().saturating_sub(added_syms.len());
    Ok(json!({"ok":true,"data":{"added":added_syms.len(),"skipped":skipped,"total":final_items.len(),
        "mode":mode,"fmt":fmt,"symbols":added_syms},"backup":[],"error":""}))
}

/// 分派；None 表示需回退原版桥接（外部数据源依赖）。
pub fn run_watchlist(args: &[&str]) -> Result<Option<Value>, String> {
    if args.is_empty() { return Err("missing subcommand".into()); }
    match args[0] {
        "overview" => Ok(Some(overview())),
        "export" if args.len()>=2 => export(args[1]).map(Some),
        "add" if args.len()>=5 => add(args[1], args[2], args[3], args[4]).map(Some),
        "remove" if args.len()>=3 => remove(args[1], args[2]).map(Some),
        "remove-batch" if args.len()>=3 => remove_batch(args[1], args[2]).map(Some),
        "hold" if args.len()>=4 => {
            let codes: Vec<String> = serde_json::from_str(args[1]).map_err(|e| format!("bad codes: {}",e))?;
            hold(&codes, args[2]=="on", args[3]).map(Some)
        }
        "board" if args.len()>=5 => {
            let codes: Vec<String> = serde_json::from_str(args[1]).map_err(|e| format!("bad codes: {}",e))?;
            let boards: Vec<String> = serde_json::from_str(args[2]).map_err(|e| format!("bad boards: {}",e))?;
            set_board(&codes, &boards, args[3], args[4]).map(Some)
        }
        "priority" if args.len()>=3 => {
            let codes: Vec<String> = serde_json::from_str(args[1]).map_err(|e| format!("bad codes: {}",e))?;
            let prio: i64 = args[2].parse().map_err(|e| format!("bad priority: {}",e))?;
            set_priority_rust(prio, &codes).map(Some)
        }
        "import" if args.len()>=6 => {
            let raw = base64::decode(args[3]).map_err(|e| e.to_string())?;
            let text = String::from_utf8(raw).map_err(|e| e.to_string())?;
            import_wl(&text, args[1], args[2], args[4], args[5]).map(Some)
        }
        // W240：通达信 .blk 3 子命令原生化（去 Python 桥接）。
        "sync-boards" | "import-tdx" | "refresh-board-names" => {
            match crate::native_tdx::run_tdx(args) {
                Some(r) => r.map(Some),
                None => Ok(None),
            }
        }
        other => Err(format!("unknown cmd: {}", other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// W253：在隔离的临时 watchlist 上验证 board 的 add/remove/replace/去重/跳过缺失。
    /// 串行单测：重定向 MYSTERY_WATCHLIST + MYSTERY_REPO_DIR，避免触发真实 mifav 同步。
    #[test]
    fn set_board_matches_original_semantics() {
        let _guard = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("mystery_wl_board_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let wl = dir.join("watchlist.json");
        let repo = dir.join("empty_repo");
        let _ = std::fs::create_dir_all(&repo);
        std::env::set_var("MYSTERY_WATCHLIST", &wl);
        std::env::set_var("MYSTERY_REPO_DIR", &repo);
        let bk = dir.join("bk");
        let bks = bk.to_string_lossy().to_string();

        // 初始两条：一条已有一个目录，一条无目录
        let seed = json!([
            {"symbol":"600519.SH","name":"","source":"manual","source_file":"",
             "board":["核心"],"added_at":"2026-01-01","held":true,"priority":9},
            {"symbol":"000001.SZ","name":"","source":"manual","source_file":"",
             "board":[],"added_at":"2026-01-01","held":false,"priority":9}
        ]);
        std::fs::write(&wl, serde_json::to_string(&seed).unwrap()).unwrap();

        fn boards_of(it: &Value) -> Vec<String> {
            it.get("board").and_then(|x| x.as_array()).unwrap()
                .iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect()
        }

        // add：追加 + 去重
        let r = set_board(&["600519.SH".into()], &["关注".into(), "核心".into()], "add", &bks).unwrap();
        assert_eq!(r["data"]["changed"], 1);
        let items = load_items();
        assert_eq!(boards_of(&items[0]), vec!["核心".to_string(), "关注".to_string()]);

        // add 同一目录不重复写
        let r = set_board(&["600519.SH".into()], &["关注".into()], "add", &bks).unwrap();
        assert_eq!(r["data"]["changed"], 0);

        // remove：移出一个目录
        let r = set_board(&["600519.SH".into()], &["核心".into()], "remove", &bks).unwrap();
        assert_eq!(r["data"]["changed"], 1);
        assert_eq!(boards_of(&load_items()[0]), vec!["关注".to_string()]);

        // replace：精确替换
        let r = set_board(&["000001.SZ".into()], &["电力".into(), "研究".into()], "replace", &bks).unwrap();
        assert_eq!(r["data"]["changed"], 1);
        assert_eq!(boards_of(&load_items()[1]), vec!["电力".to_string(), "研究".to_string()]);

        // replace 空数组 = 清空
        let r = set_board(&["000001.SZ".into()], &[], "replace", &bks).unwrap();
        assert_eq!(r["data"]["changed"], 1);
        assert!(boards_of(&load_items()[1]).is_empty());

        // 不存在的代码跳过（不误加自选）
        let before_n = load_items().len();
        let r = set_board(&["999999.SZ".into()], &["X".into()], "add", &bks).unwrap();
        assert_eq!(r["data"]["changed"], 0);
        assert_eq!(load_items().len(), before_n);

        // 非法目录名（含逗号）被拒
        assert!(set_board(&["600519.SH".into()], &["a,b".into()], "add", &bks).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// W257：前端详情页/扫描跳转传内部格式 sz.000690，需与 000690.SZ 归一到同一 symbol。
    #[test]
    fn normalize_symbol_accepts_exchange_dot_internal_format() {
        let cases = [
            ("sz.000690", "000690.SZ"),
            ("sh.600519", "600519.SH"),
            ("SZ.000690", "000690.SZ"),
            ("bj.430047", "430047.BJ"),
            ("000690.SZ", "000690.SZ"),
            ("sh600519", "600519.SH"),
            ("600519", "600519.SH"),
        ];
        for (inp, want) in cases {
            assert_eq!(normalize_symbol(inp).unwrap(), want, "input={}", inp);
        }
        assert!(normalize_symbol("abc.000690").is_err());
    }

    /// W267：板块 tdx_880xxx 与指数 sh.000001 保留原格式，不误转 A 股。
    #[test]
    fn w267_normalize_and_kind_for_sector_index() {
        let cases = [
            ("tdx_880330", "tdx_880330", "sector"),
            ("TDX_880330", "tdx_880330", "sector"),
            ("sh.000001", "sh.000001", "index"),
            ("sz.399006", "sz.399006", "index"),
            ("sh.000300", "sh.000300", "index"),
            // 个股不受影响
            ("000690.SZ", "000690.SZ", "stock"),
            ("600519.SH", "600519.SH", "stock"),
        ];
        for (inp, want_sym, want_kind) in cases {
            assert_eq!(normalize_symbol(inp).unwrap(), want_sym, "normalize input={}", inp);
            assert_eq!(symbol_kind(want_sym), want_kind, "kind input={}", inp);
        }
        // 板块代码不会被转成 A 股格式
        assert!(normalize_symbol("tdx_880330").unwrap().starts_with("tdx_"));
        // 平安银行 000001.SZ 仍是个股（后缀 SZ，不与上证指数 sh.000001 混）
        assert_eq!(symbol_kind("000001.SZ"), "stock");
    }

    /// 通达信 .ebk/.blk 7 位市场前缀（首位 1沪/0深/2北）+ 6 位混排导入。
    #[test]
    fn parse_incoming_ebk_7digit_market_prefix() {
        let out = parse_incoming("1601997\n0300676\n1600111\n600519\n", "tdx");
        let syms: Vec<&str> = out.iter().map(|x| x["symbol"].as_str().unwrap()).collect();
        // 7位: 首位1→SH、0→SZ；后6位为代码；6位保持原推断
        assert_eq!(syms, vec!["601997.SH", "300676.SZ", "600111.SH", "600519.SH"]);
    }

    /// 7 位首位非市场标志（如 9 开头的其它含义）时不误当市场前缀，按前 6 位处理。
    #[test]
    fn parse_incoming_7digit_nonmarket_fallback() {
        let out = parse_incoming("9000519", "txt");
        let syms: Vec<&str> = out.iter().map(|x| x["symbol"].as_str().unwrap()).collect();
        assert_eq!(syms, vec!["900051.SH"]);
    }
}
