//! mystery-server::native_tdx —— W240 自选股 3 子命令原生实现。
//! 去 Python 桥接：import-tdx / sync-boards / refresh-board-names 由 Rust 直接
//! 解析通达信 .blk 文件 + 板块名映射，读写 watchlist.json / tdx_boards.json。
//! 口径对齐 mystery.services.watchlist + mystery.adapters.tdx_local（逐字段）。
//!
//! 外部依赖最小化：GBK 解码用 encoding_rs；股票名经 SqlClient::exec_blocking
//! 走已有 SQL-over-HTTP 网关（best-effort，与原版 try/except 降级一致）。

use serde_json::{json, Map, Value};
use std::path::PathBuf;

use crate::native_watchlist::{load_items, write_items};

const DEFAULT_PRIORITY: i64 = 9;

// ---------------------------------------------------------------------------
// 路径 / 目录探测（对齐 tdx_local.resolve_blocknew_dirs）
// ---------------------------------------------------------------------------

fn boards_path() -> PathBuf {
    PathBuf::from(std::env::var("MYSTERY_TDX_BOARDS")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi/data/tdx_boards.json".into()))
}

fn repo_root() -> PathBuf {
    PathBuf::from(std::env::var("MYSTERY_REPO_DIR")
        .unwrap_or_else(|_| "/home/ubuntu/stock/czsc_mi".into()))
}

/// 板块名覆盖映射路径：data/board_display_overrides.json。
fn board_overrides_path() -> PathBuf {
    PathBuf::from(std::env::var("MYSTERY_BOARD_OVERRIDES")
        .unwrap_or_else(|_| repo_root().join("data").join("board_display_overrides.json")
            .to_string_lossy().to_string()))
}

/// 对齐 tdx_local.resolve_blocknew_dirs() 的目录优先级。
fn resolve_blocknew_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if p.is_dir() && !dirs.contains(&p) { dirs.push(p); }
    };
    if let Ok(vip) = std::env::var("TDX_VIPDOC_DIR") {
        if !vip.is_empty() {
            let parent = PathBuf::from(vip.trim_end_matches('/'));
            if let Some(pp) = parent.parent() {
                push(pp.join("T0002").join("blocknew"));
            }
        }
    }
    if let Ok(extra) = std::env::var("TDX_BLOCKNEW_DIR") {
        if !extra.is_empty() { push(PathBuf::from(extra)); }
    }
    for base in ["/mnt/c/new_tdx", "/mnt/new_tdx", "/mnt/tdx", "/mnt/tdx2"] {
        push(PathBuf::from(base).join("T0002").join("blocknew"));
    }
    dirs
}

fn find_blk_file(filename: &str) -> Option<PathBuf> {
    for d in resolve_blocknew_dirs() {
        let fp = d.join(filename);
        if fp.is_file() { return Some(fp); }
    }
    None
}

// ---------------------------------------------------------------------------
// 解码 / 解析（对齐 tdx_local.parse_blk_file / _board_name_of）
// ---------------------------------------------------------------------------

/// GBK/UTF-8/latin-1 依次尝试解码原始字节（对齐原版循环顺序）。
fn decode_bytes(raw: &[u8]) -> String {
    // GBK 优先（原版第一个尝试 gbk）
    let (s, _, _) = encoding_rs::GBK.decode(raw);
    if !s.contains('\u{FFFD}') { return s.into_owned(); }
    let (s, _, _) = encoding_rs::UTF_8.decode(raw);
    if !s.contains('\u{FFFD}') { return s.into_owned(); }
    // latin-1 兜底（永不失败）
    raw.iter().map(|&b| b as char).collect()
}

/// 6 位代码按首字符推断交易所（对齐 tdx_local.get_market）。
fn get_market(code6: &str) -> &'static str {
    if code6.starts_with('6') || code6.starts_with('9') || code6.starts_with('5') { "SH" }
    else if code6.starts_with('0') || code6.starts_with('2') || code6.starts_with('3') { "SZ" }
    else if code6.starts_with('4') || code6.starts_with('8') { "BJ" }
    else { "SH" }
}

/// 解析 .blk → 内部代码列表（600519.SH / 000001.SZ / xxxxxx.BJ），去重保序。
fn parse_blk_file(path: &PathBuf) -> Vec<String> {
    let raw = match std::fs::read(path) { Ok(b) => b, Err(_) => return vec![] };
    let text = decode_bytes(&raw);
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let token = line.trim().trim_matches('"').trim_matches('\'').trim();
        if token.is_empty() { continue; }
        let digits: String = token.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() == 7 && matches!(digits.as_bytes()[0], b'0' | b'1' | b'2') {
            let exch = match digits.as_bytes()[0] { b'1' => "SH", b'0' => "SZ", _ => "BJ" };
            out.push(format!("{}.{}", &digits[1..], exch));
        } else if digits.len() == 6 {
            out.push(format!("{}.{}", digits, get_market(&digits)));
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.into_iter().filter(|c| seen.insert(c.clone())).collect()
}

/// 解析 blocknew.cfg / blockname.txt 的「板块代码 → 展示名」映射。
fn parse_block_display_map(dirs: &[PathBuf]) -> Map<String, Value> {
    let mut m: Map<String, Value> = Map::new();
    for d in dirs {
        // blockname.txt：每行 "CODE NAME"
        let bn = d.join("blockname.txt");
        if let Ok(text) = std::fs::read(&bn) {
            let text = decode_bytes(&text);
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() { continue; }
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 2 {
                    m.insert(parts[0].to_ascii_uppercase(), json!(parts[1]));
                } else {
                    m.insert(parts[0].to_ascii_uppercase(), json!(parts[0]));
                }
            }
        }
        // blocknew.cfg：\x00 分隔的 (展示名, 代码) 对
        let cfg = d.join("blocknew.cfg");
        if let Ok(raw) = std::fs::read(&cfg) {
            let text = decode_bytes(&raw);
            let toks: Vec<&str> = text.split('\0').filter(|t| !t.trim().is_empty()).collect();
            let mut i = 0;
            while i + 1 < toks.len() {
                let name = toks[i];
                let code = toks[i + 1];
                if !code.is_empty() {
                    m.insert(code.to_ascii_uppercase(), json!(name));
                }
                i += 2;
            }
        }
    }
    m
}

/// 读取外部覆盖映射（data/board_display_overrides.json，key 大写）。
fn load_board_overrides() -> Map<String, Value> {
    let p = board_overrides_path();
    if let Ok(text) = std::fs::read_to_string(&p) {
        if let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&text) {
            return obj.into_iter()
                .map(|(k, v)| (k.to_ascii_uppercase(), v)).collect();
        }
    }
    Map::new()
}

/// 从文件名推导板块展示名。优先级：zxg特例 → 外部覆盖 → cfg映射 → GBK还原。
fn board_name_of(filename: &str, _dirs: &[PathBuf],
                 overrides: &Map<String, Value>, dmap: &Map<String, Value>) -> String {
    let stem = PathBuf::from(filename).file_stem()
        .and_then(|s| s.to_str()).unwrap_or(filename).to_string();
    if stem == "zxg" { return "自选股".to_string(); }
    let up = stem.to_ascii_uppercase();
    if let Some(v) = overrides.get(&up).and_then(|x| x.as_str()) { return v.to_string(); }
    if let Some(v) = dmap.get(&up).and_then(|x| x.as_str()) { return v.to_string(); }
    stem
}

/// 枚举所有 .blk 文件（跨目录，同板块名取首个），返回 (绝对路径, 展示名, 文件名)。
/// W569：列出全部可用通达信板块展示名（供前端同步板块勾选列表）。
pub fn available_board_names() -> Vec<String> {
    let dirs = resolve_blocknew_dirs();
    list_blk_files(&dirs).into_iter().map(|(_, name, _)| name).collect()
}

fn list_blk_files(dirs: &[PathBuf]) -> Vec<(PathBuf, String, String)> {
    let overrides = load_board_overrides();
    let dmap = parse_block_display_map(dirs);
    let mut out: Vec<(PathBuf, String, String)> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for d in dirs {
        let mut names: Vec<String> = match std::fs::read_dir(d) {
            Ok(rd) => rd.filter_map(|e| e.ok().and_then(|e| e.file_name().into_string().ok())).collect(),
            Err(_) => continue,
        };
        names.sort();
        for fnm in names {
            if !fnm.to_ascii_lowercase().ends_with(".blk") { continue; }
            let bname = board_name_of(&fnm, dirs, &overrides, &dmap);
            if seen.contains(&bname) { continue; }
            seen.insert(bname.clone());
            out.push((d.join(&fnm), bname, fnm));
        }
    }
    out
}

/// best-effort 查股票名（失败降级空串）。
/// W569 修复：生产库无 stock_meta 表，名称在 stock_industry_info.code_name，
/// code 为 sh.600519 格式（与 db_code 入参一致），实测 600519 → 贵州茅台。
fn get_stock_name(sql: &crate::data::SqlClient, db_code: &str) -> String {
    let rs = match sql.exec_blocking(
        "SELECT code_name FROM stock_industry_info WHERE code=? LIMIT 1",
        vec![json!(db_code)],
    ) { Ok(r) => r, Err(_) => return String::new() };
    let nm = rs.rows.first()
        .and_then(|r| r.first())
        .and_then(|v| v.as_str())
        .unwrap_or("").to_string();
    if !nm.is_empty() { return nm; }
    // 兜底：带后缀 code 查不到时，用纯 6 位数字再试一次（对齐 W558 名称回填口径）。
    let digits = db_code.split('.').next().unwrap_or(db_code);
    let name = match sql.exec_blocking(
        "SELECT code_name FROM stock_industry_info WHERE code LIKE ? LIMIT 1",
        vec![json!(format!("%{}", digits))],
    ) {
        Ok(r) => r.rows.first().and_then(|row| row.first()).and_then(|v| v.as_str()).unwrap_or("").to_string(),
        Err(_) => String::new(),
    };
    if !name.is_empty() { return name; }
    // W572-fix：通达信自选股文件(zxg.blk)里的板块码(880xxx/881xxx)不在 stock_industry_info，
    // 名称在 name_cache.json（纯数字 key）。与 native_watchlist::import_wl 口径一致，
    // 避免通达信导入的板块落库「未知」。
    lookup_name_cache(db_code)
}

/// W572-fix：从 name_cache.json 按纯数字代码查名称（板块码兜底）。
/// db_code 可为库内格式 sh.881105 / 展示格式 881105.SH / 纯数字 881105。
fn lookup_name_cache(db_code: &str) -> String {
    let cache_path = std::env::var("MYSTERY_NAME_CACHE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| crate::native_watchlist::watchlist_path_for_backup().with_file_name("name_cache.json"));
    if let Ok(text) = std::fs::read_to_string(&cache_path) {
        if let Ok(cache) = serde_json::from_str::<std::collections::HashMap<String, String>>(&text) {
            let digits: String = db_code.chars().filter(|c| c.is_ascii_digit()).collect();
            if let Some(v) = cache.get(&digits).or_else(|| cache.get(&digits.chars().take(6).collect::<String>())) {
                if !v.is_empty() { return v.clone(); }
            }
        }
    }
    String::new()
}

/// 内部标准格式 600519.SH → 库内 sh.600519（复用 data::db_code_of）。
fn db_code(sym: &str) -> String { crate::data::db_code_of(sym) }

fn today() -> String { crate::native_data::sql_now()[..10].to_string() }

/// W240：对齐原版 _load_items() —— watchlist.json 不存在时初始化默认 6 只
/// （_default_items），否则 sync-boards 的 added/removed 差集口径会偏。
/// 仅 tdx 子命令入口调用，不改 W233 核心 CRUD 的 load_items 行为。
fn ensure_watchlist() {
    let p = crate::native_watchlist::watchlist_path_for_backup();
    if p.exists() { return; }
    // 原版 _DEFAULT_STOCKS 经 normalize_symbol 后的内部格式（对拍确认）。
    let defaults = ["600519.SH", "000001.SZ", "600150.SH", "600036.SH", "000858.SZ", "300750.SZ"];
    let items: Vec<Value> = defaults.iter().map(|sym| json!({
        "symbol": sym, "name": "", "source": "manual", "source_file": "",
        "board": [], "added_at": today(), "held": false, "priority": DEFAULT_PRIORITY,
    })).collect();
    if let Some(parent) = p.parent() { let _ = std::fs::create_dir_all(parent); }
    let _ = std::fs::write(&p, serde_json::to_string_pretty(&items).unwrap_or_default());
}

fn backup(bkdir: &str) -> Vec<String> {
    let mut saved = Vec::new();
    if bkdir.is_empty() { return saved; }
    let _ = std::fs::create_dir_all(bkdir);
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let ts = format!("{}-{:06}", d.as_secs(), d.subsec_micros());
    for p in [crate::native_watchlist::watchlist_path_for_backup(), boards_path()] {
        if p.is_file() {
            let name = p.file_name().and_then(|x| x.to_str()).unwrap_or("data.json");
            let dst = PathBuf::from(bkdir).join(format!("W219_{}_{}", ts, name));
            if std::fs::copy(&p, &dst).is_ok() { saved.push(dst.to_string_lossy().to_string()); }
        }
    }
    saved
}

// ---------------------------------------------------------------------------
// 子命令实现（对齐 watchlist_panel.do_* 输出结构）
// ---------------------------------------------------------------------------

fn out(ok: bool, data: Value, backup: Vec<String>, error: &str) -> Value {
    json!({"ok": ok, "data": data, "backup": backup, "error": error})
}

/// import_from_tdx：从 zxg.blk 合并不覆盖导入。
pub fn import_tdx(bkdir: &str) -> Value {
    let bk = backup(bkdir);
    ensure_watchlist(); // 对齐原版 _load_items() 缺省初始化
    // 定位 zxg.blk：config tdx.blocknew（若有）→ find_blk_file
    let mut path: Option<PathBuf> = None;
    if let Ok(cfg_txt) = std::fs::read_to_string(repo_root().join("config").join("config.yaml")) {
        // 轻量提取 blocknew: 路径（避免引入 yaml 依赖）
        for line in cfg_txt.lines() {
            let t = line.trim();
            if let Some(v) = t.strip_prefix("blocknew:") {
                let v = v.trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    let p = if v.ends_with(".blk") { PathBuf::from(v) } else { PathBuf::from(v).join("zxg.blk") };
                    if p.is_file() { path = Some(p); break; }
                }
            }
        }
    }
    if path.is_none() { path = find_blk_file("zxg.blk"); }
    let path = match path {
        Some(p) => p,
        None => return out(false, json!({"result":{"imported":0,"skipped":0,"path":""}}), bk, "未找到通达信 zxg.blk"),
    };
    let codes = parse_blk_file(&path);
    let mut items = load_items();
    let existing: std::collections::HashSet<String> = items.iter()
        .filter_map(|it| it.get("symbol").and_then(|x| x.as_str()).map(|s| s.to_string())).collect();
    let sql = crate::data::SqlClient::from_env();
    // 原版 get_name 是 best-effort，仅在构造成功时查
    let name_ok = sql.enabled();
    let total = codes.len();
    let mut imported = 0usize;
    for sym in &codes {
        if existing.contains(sym) { continue; }
        let nm = if name_ok { get_stock_name(&sql, &db_code(sym)) } else { String::new() };
        let nm = if nm.is_empty() { "未知".to_string() } else { nm };
        items.push(json!({
            "symbol": sym, "name": nm, "source":"tdx_local",
            "source_file": path.file_name().and_then(|x|x.to_str()).unwrap_or(""),
            "added_at": today(), "held": false, "priority": DEFAULT_PRIORITY,
        }));
        imported += 1;
    }
    if imported > 0 {
        if let Err(e) = write_items(&items, bkdir) {
            return out(false, json!({"result":{"imported":imported,"skipped":total-imported,"path":path.to_string_lossy()}}), bk, &e);
        }
    }
    let skipped = total.saturating_sub(imported);
    out(true, json!({"result":{"imported":imported,"skipped":skipped,"path":path.to_string_lossy()}}), bk, "")
}

/// sync_tdx_boards：从多个 .blk 同步板块。boards=None 同步全部。
pub fn sync_boards(boards: Option<&[String]>, force: bool, dry: bool, bkdir: &str) -> Value {
    let bk = if dry { vec![] } else { backup(bkdir) };
    ensure_watchlist(); // 对齐原版 _load_items() 缺省初始化（dry 亦会读）
    let dirs = resolve_blocknew_dirs();
    let files = list_blk_files(&dirs);
    // all_boards: {name -> (file, codes)}
    let mut all: Vec<(String, String, Vec<String>)> = Vec::new();
    for (fp, name, fnm) in &files {
        all.push((name.clone(), fnm.clone(), parse_blk_file(fp)));
    }
    // 选板块
    let chosen: Vec<(String, String, Vec<String>)> = match boards {
        Some(sel) if !sel.is_empty() => all.into_iter().filter(|(n, _, _)| sel.contains(n)).collect(),
        _ => all,
    };
    // W569：未显式选择任何板块且未勾选「同步全部」时，拒绝全量同步。
    // 原逻辑 boards=None 会同步全部 234 个板块、把 1500+ 只成分股灌入自选股，
    // 前端无勾选入口时点一次「同步板块」即误触发。此处改为安全默认。
    let no_selection = boards.map(|b| b.is_empty()).unwrap_or(true);
    if no_selection && !force {
        return out(false, json!({
            "synced_at": today(),
            "source_dir": dirs.first().map(|p|p.to_string_lossy().to_string()).unwrap_or_default(),
            "boards": {}, "total": 0, "selected": boards.is_some(), "force_full": force,
            "watchlist_added": 0, "watchlist_removed": 0,
            "hint": "未选择任何板块：请在列表中勾选要同步的板块（可多选）；如确需同步全部，请显式勾选「同步全部板块」。",
        }), bk, "未选择任何板块，已取消同步（自选股未改动）");
    }
    if chosen.is_empty() {
        return out(true, json!({
            "synced_at": today(), "source_dir": dirs.first().map(|p|p.to_string_lossy().to_string()).unwrap_or_default(),
            "boards": {}, "total": 0, "selected": boards.is_some(), "force_full": force,
            "watchlist_added": 0, "watchlist_removed": 0,
        }), bk, "");
    }
    // union + sym_boards（用 std HashMap，serde_json::Map 无 entry API）
    let mut union: Vec<String> = Vec::new();
    let mut sym_boards: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    let mut boards_meta: Map<String, Value> = Map::new();   // 返回值：{file, n}
    let mut dry_boards: Map<String, Value> = Map::new();    // dry 返回值：{file, n}
    let mut snap_boards: Map<String, Value> = Map::new();   // 快照：{file, codes}（对齐原版 snap）
    for (name, file, codes) in &chosen {
        for c in codes {
            if !union.contains(c) { union.push(c.clone()); }
            sym_boards.entry(c.clone()).or_insert_with(Vec::new).push(name.clone());
        }
        boards_meta.insert(name.clone(), json!({"file": file, "n": codes.len()}));
        dry_boards.insert(name.clone(), json!({"file": file, "n": codes.len()}));
        snap_boards.insert(name.clone(), json!({"file": file, "codes": codes}));
    }
    union.sort();
    let source_dir = dirs.first().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let mut items = load_items();
    let non_tdx: Vec<Value> = items.iter().filter(|it| it.get("source").and_then(|x|x.as_str()) != Some("tdx_local")).cloned().collect();
    let existing_tdx: Vec<Value> = items.iter().filter(|it| it.get("source").and_then(|x|x.as_str()) == Some("tdx_local")).cloned().collect();
    let non_tdx_syms: std::collections::HashSet<String> = non_tdx.iter()
        .filter_map(|it| it.get("symbol").and_then(|x|x.as_str()).map(|s|s.to_string())).collect();
    let sql = crate::data::SqlClient::from_env();
    let name_ok = sql.enabled();
    let make_tdx = |sym: &str| -> Value {
        let nm = if name_ok { get_stock_name(&sql, &db_code(sym)) } else { String::new() };
        let nm = if nm.is_empty() { "未知".to_string() } else { nm };
        let bvec = sym_boards.get(sym).cloned().unwrap_or_default();
        let barr: Vec<Value> = bvec.iter().map(|x| json!(x)).collect();
        json!({"symbol":sym,"name":nm,"source":"tdx_local",
            "source_file":"","board":barr,"added_at":today(),"held":false,"priority":DEFAULT_PRIORITY})
    };
    let (merged, added, removed) = if force {
        let mut new_tdx: Vec<Value> = union.iter().filter(|s| !non_tdx_syms.contains(*s)).map(|s| make_tdx(s)).collect();
        let mut m = non_tdx.clone();
        m.append(&mut new_tdx);
        let old_tdx_syms: std::collections::HashSet<String> = existing_tdx.iter()
            .filter_map(|it| it.get("symbol").and_then(|x|x.as_str()).map(|s|s.to_string())).collect();
        let rem = old_tdx_syms.iter().filter(|s| !union.contains(s)).count();
        (m, union.iter().filter(|s| !non_tdx_syms.contains(*s)).count(), rem)
    } else {
        let mut kept: Vec<Value> = Vec::new();
        for mut it in existing_tdx.clone() {
            let sym = it.get("symbol").and_then(|x|x.as_str()).unwrap_or("").to_string();
            if union.contains(&sym) {
                let bvec = sym_boards.get(&sym).cloned().unwrap_or_default();
                let barr: Vec<Value> = bvec.iter().map(|x| json!(x)).collect();
                it["board"] = json!(barr);
                kept.push(it);
            }
        }
        let kept_syms: std::collections::HashSet<String> = kept.iter()
            .filter_map(|it| it.get("symbol").and_then(|x|x.as_str()).map(|s|s.to_string())).collect();
        let rem = existing_tdx.iter().filter(|it| {
            let s = it.get("symbol").and_then(|x|x.as_str()).unwrap_or("");
            !union.contains(&s.to_string())
        }).count();
        let new_syms: Vec<&String> = union.iter().filter(|s| !kept_syms.contains(*s) && !non_tdx_syms.contains(*s)).collect();
        let mut new_tdx: Vec<Value> = new_syms.iter().map(|s| make_tdx(s)).collect();
        let mut m = non_tdx.clone();
        m.append(&mut kept);
        m.append(&mut new_tdx);
        (m, new_syms.len(), rem)
    };
    let snap = json!({
        "synced_at": today(), "source_dir": source_dir, "selected": boards.is_some(),
        "boards": snap_boards,
    });
    if dry {
        return out(true, json!({
            "dry_run": true, "source_dir": source_dir, "boards": dry_boards,
            "total": union.len(), "selected": boards.is_some(), "force_full": force,
            "watchlist_added": added, "watchlist_removed": removed, "snapshot_boards": chosen.len(),
        }), bk, "");
    }
    if let Some(parent) = boards_path().parent() { let _ = std::fs::create_dir_all(parent); }
    if let Err(e) = std::fs::write(boards_path(), serde_json::to_string_pretty(&snap).unwrap_or_default()) {
        return out(false, json!({}), bk, &format!("写板块快照: {}", e));
    }
    if let Err(e) = write_items(&merged, bkdir) {
        return out(false, json!({}), bk, &e);
    }
    out(true, json!({
        "synced_at": today(), "source_dir": source_dir, "boards": boards_meta,
        "total": union.len(), "selected": boards.is_some(), "force_full": force,
        "watchlist_added": added, "watchlist_removed": removed,
    }), bk, "")
}

/// refresh_board_names：仅重读板块展示名重命名，不动成员。
pub fn refresh_board_names(bkdir: &str) -> Value {
    let bk = backup(bkdir);
    // 注意：原版 refresh_board_names 在 snap 为空时提前返回，_load_items 仅在有 snap 时调用；
    // 此处不预先 ensure_watchlist，保持"未同步过时直接返回"的口径。
    let snap: Value = match std::fs::read_to_string(boards_path()).ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        Some(v) => v,
        None => return out(false, json!({"reason":"尚未同步过板块（先 sync-boards）","refreshed":0}), bk, "刷新失败"),
    };
    let old_boards = match snap.get("boards").and_then(|x| x.as_object()) {
        Some(o) if !o.is_empty() => o,
        _ => return out(false, json!({"reason":"尚未同步过板块（先 sync-boards）","refreshed":0}), bk, "刷新失败"),
    };
    let dirs = resolve_blocknew_dirs();
    let overrides = load_board_overrides();
    let dmap = parse_block_display_map(&dirs);
    let mut new_boards: Map<String, Value> = Map::new();
    let mut rename: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (old_name, b) in old_boards {
        let file = b.get("file").and_then(|x| x.as_str()).unwrap_or("");
        let new_name = if file.is_empty() { old_name.clone() } else { board_name_of(file, &dirs, &overrides, &dmap) };
        rename.insert(old_name.clone(), new_name.clone());
        let codes = b.get("codes").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        if let Some(existing) = new_boards.get_mut(&new_name) {
            if let Some(arr) = existing.get_mut("codes").and_then(|x| x.as_array_mut()) {
                for c in &codes { if !arr.contains(c) { arr.push(c.clone()); } }
                arr.sort_by(|a, b| a.as_str().unwrap_or("").cmp(b.as_str().unwrap_or("")));
            }
        } else {
            new_boards.insert(new_name, json!({"file":file,"codes":codes}));
        }
    }
    let mut new_snap = snap.clone();
    new_snap["boards"] = json!(new_boards);
    new_snap["refreshed_at"] = json!(today());
    if let Err(e) = std::fs::write(boards_path(), serde_json::to_string_pretty(&new_snap).unwrap_or_default()) {
        return out(false, json!({}), bk, &format!("写板块快照: {}", e));
    }
    ensure_watchlist(); // 对齐原版 _load_items()（有 snap 分支）
    let mut items = load_items();
    let mut renamed = 0usize;
    for it in items.iter_mut() {
        if it.get("source").and_then(|x|x.as_str()) != Some("tdx_local") { continue; }
        let boards = it.get("board").and_then(|x|x.as_array()).cloned().unwrap_or_default();
        let new_list: Vec<Value> = boards.iter().map(|x| {
            let s = x.as_str().unwrap_or("");
            json!(rename.get(s).cloned().unwrap_or_else(|| s.to_string()))
        }).collect();
        if new_list != boards { it["board"] = json!(new_list); renamed += 1; }
    }
    if renamed > 0 { let _ = write_items(&items, bkdir); }
    out(true, json!({"ok":true,"refreshed":new_boards.len(),"renamed_watchlist":renamed,"refreshed_at":today()}), bk, "")
}

/// 分派入口（由 native_watchlist::run_watchlist 调用）。None = 非本模块命令。
pub fn run_tdx(args: &[&str]) -> Option<Result<Value, String>> {
    if args.is_empty() { return None; }
    match args[0] {
        "import-tdx" if args.len() >= 2 => Some(Ok(import_tdx(args[1]))),
        "sync-boards" if args.len() >= 5 => {
            let boards: Option<Vec<String>> = match args[1] {
                "null" | "" => None,
                _ => match serde_json::from_str(args[1]) { Ok(v) => Some(v), Err(e) => return Some(Err(format!("bad boards: {}", e))) },
            };
            Some(Ok(sync_boards(boards.as_deref(), args[2] == "true", args[3] == "true", args[4])))
        }
        "refresh-board-names" if args.len() >= 2 => Some(Ok(refresh_board_names(args[1]))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_blk_7digit_and_6digit() {
        // 用一个临时 blk 文件验证解析（7位带市场标志 + 6位推断 + 去重）
        let p = std::env::temp_dir().join("w240_test.blk");
        std::fs::write(&p, "1600519\n0000001\n0300750\n600519\n").unwrap();
        let codes = parse_blk_file(&p);
        // 7位: 1→SH, 0→SZ；6位按 get_market 推断(600519→SH)
        assert_eq!(codes, vec!["600519.SH", "000001.SZ", "300750.SZ"]);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn board_name_special_zxg() {
        let e = board_name_of("zxg.blk", &[], &Map::new(), &Map::new());
        assert_eq!(e, "自选股");
    }

    #[test]
    fn get_market_rules() {
        assert_eq!(get_market("600519"), "SH");
        assert_eq!(get_market("000001"), "SZ");
        assert_eq!(get_market("830001"), "BJ");
    }

    /// 端到端闭环：临时 blocknew + watchlist + boards，验证 sync(dry)→sync(real)→refresh。
    /// 单测试函数内串行设 env，避免与其它读 env 的逻辑并发（其它测试不读 env）。
    #[test]
    fn sync_and_refresh_closed_loop() {
        let _guard = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let base = std::env::temp_dir().join("w240_tdx_closedloop");
        let _ = std::fs::remove_dir_all(&base);
        let bn = base.join("blocknew");
        std::fs::create_dir_all(&bn).unwrap();
        // zxg.blk: 平安银行 + 贵州茅台
        std::fs::write(bn.join("zxg.blk"), "0000001\n1600519\n").unwrap();
        // blocknew.cfg: 代号 ZXG → 展示名「自选股」（\x00 分隔对）
        std::fs::write(bn.join("blocknew.cfg"), b"\xe8\x87\xaa\xe9\x80\x89\xe8\x82\xa1\x00ZXG\x00").unwrap();
        let wl = base.join("watchlist.json");
        let boards = base.join("tdx_boards.json");
        std::env::set_var("TDX_BLOCKNEW_DIR", &bn);
        std::env::set_var("MYSTERY_WATCHLIST", &wl);
        std::env::set_var("MYSTERY_TDX_BOARDS", &boards);
        std::env::set_var("MYSTERY_BOARD_OVERRIDES", base.join("overrides.json"));
        std::env::set_var("MYSTERY_SQL_ENABLED", "0"); // 不查名字，用"未知"

        // 1) dry-run：不写板块快照，但 ensure_watchlist 会初始化默认6只
        //    zxg.blk 的 0000001/1600519 与默认6只(000001.SZ/600519.SH)重合 → added=0（与原版对拍一致）
        //    W569：显式选「自选股」板块（空选已被安全拒绝，不再默认全量）
        let sel = ["自选股".to_string()];
        let dry = sync_boards(Some(&sel), false, true, "");
        assert_eq!(dry["ok"], true);
        assert_eq!(dry["data"]["dry_run"], true);
        assert_eq!(dry["data"]["total"], 2);
        assert_eq!(dry["data"]["watchlist_added"], 0);
        assert!(!boards.exists(), "dry-run 不应写板块快照");
        assert!(wl.exists(), "ensure_watchlist 应初始化默认6只");

        // 1b) W569：空选择应被安全拒绝（不再导入全部板块成分股）
        let no_sel = sync_boards(None, false, true, "");
        assert_eq!(no_sel["ok"], false, "空选择必须被拒绝");
        assert_eq!(no_sel["data"]["total"], 0);

        // 2) 真实同步
        let syn = sync_boards(Some(&sel), false, false, "");
        assert_eq!(syn["ok"], true);
        assert_eq!(syn["data"]["total"], 2);
        assert_eq!(syn["data"]["watchlist_added"], 0);
        assert!(boards.exists(), "同步后应写板块快照");
        let snap: Value = serde_json::from_str(&std::fs::read_to_string(&boards).unwrap()).unwrap();
        assert!(snap["boards"].as_object().unwrap().contains_key("自选股"));

        // 3) 刷新板块名（幂等）
        let refv = refresh_board_names("");
        assert_eq!(refv["ok"], true);
        assert_eq!(refv["data"]["refreshed"], 1);

        // 清理 env + 临时目录
        for k in ["TDX_BLOCKNEW_DIR", "MYSTERY_WATCHLIST", "MYSTERY_TDX_BOARDS", "MYSTERY_BOARD_OVERRIDES", "MYSTERY_SQL_ENABLED"] {
            std::env::remove_var(k);
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod w572_name_cache_tests {
    use super::*;

    #[test]
    fn w572_sector_code_resolves_from_name_cache() {
        // 生产 name_cache.json 里 880418=传媒娱乐 / 881105=农林牧渔（纯数字 key）
        for (code, expect) in [("sh.880418", "传媒娱乐"), ("sh.881105", "农林牧渔"),
                               ("880418.SH", "传媒娱乐"), ("881105.SH", "农林牧渔"),
                               ("880418", "传媒娱乐")] {
            let got = lookup_name_cache(code);
            assert_eq!(got, expect, "code={} got={}", code, got);
        }
    }
}
