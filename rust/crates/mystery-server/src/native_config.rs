//! mystery-server::native_config —— W233 配置覆盖层原生实现。
//! 去 Python 桥接，Rust 直接读写 override JSON，口径对齐 runtime_settings/analyze。
//! 字段元数据由部署资源 cfg_meta.json 单一来源驱动（从原版一次导出，零偏差）。

use serde_json::{json, Map, Value};
use std::path::PathBuf;

const GROUPS: [&str; 8] = ["resonance", "wave3", "candle", "sector", "yearline", "chan", "minute", "yearline_filter"];

fn meta_path() -> PathBuf {
    let p = std::env::var("MYSTERY_CFG_META")
        .unwrap_or_else(|_| "/home/ubuntu/czsc_rust_dev/rust/crates/mystery-server/cfg_meta.json".into());
    PathBuf::from(p)
}

pub fn load_meta() -> Result<Value, String> {
    let p = meta_path();
    let t = std::fs::read_to_string(&p).map_err(|e| format!("读 cfg_meta {}: {}", p.display(), e))?;
    serde_json::from_str(&t).map_err(|e| format!("解析 cfg_meta: {}", e))
}

fn override_dir(meta: &Value) -> PathBuf {
    std::env::var("MYSTERY_RUNTIME_OVERRIDE_DIR").ok().filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(meta.get("override_dir").and_then(|x| x.as_str()).unwrap_or("/home/ubuntu/stock/czsc_mi/data")))
}

fn override_path(meta: &Value, group: &str) -> PathBuf {
    // 组特定 env 优先级（对齐 resolve_override_path 的各 *_OVERRIDE env）
    let env_key = format!("MYSTERY_{}_OVERRIDE", group.to_ascii_uppercase());
    // resonance 原版 env 名是 MYSTERY_RESONANCE_OVERRIDE；wave3 是 MYSTERY_SCAN_WAVE3_OVERRIDE（特例）
    let env_key = if group == "wave3" { "MYSTERY_SCAN_WAVE3_OVERRIDE".to_string() } else { env_key };
    if let Some(v) = std::env::var(&env_key).ok().filter(|s| !s.trim().is_empty()) {
        return PathBuf::from(v.trim());
    }
    let name = meta["groups"][group]["override"].as_str().unwrap_or("");
    override_dir(meta).join(name)
}

fn read_override(path: &PathBuf, allowed: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    if !path.exists() || path.is_dir() { return out; }
    let t = match std::fs::read_to_string(path) { Ok(t) => t, Err(_) => return out };
    let v: Value = match serde_json::from_str(&t) { Ok(v) => v, Err(_) => return out };
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            if allowed.contains_key(k) && !val.is_null() {
                out.insert(k.clone(), val.clone());
            }
        }
    }
    out
}

/// display = defaults (clean) ← override ← env。resonance 键为 opt_key，其他组为 env_key。
fn display_for_group(meta: &Value, group: &str) -> (Map<String, Value>, bool) {
    let gm = &meta["groups"][group];
    let defaults = gm["defaults"].as_object().cloned().unwrap_or_default();
    let env_map = gm["env_map"].as_object().cloned().unwrap_or_default();
    // allowed keys = env_map 的 key（对 resonance 是 env 名，需同时接受 opt 值键）
    // 实际 override 文件的 key：resonance=opt_key(map的value)，其他=env_key(map的key)
    let allowed: Map<String, Value> = if group == "resonance" {
        env_map.values().filter_map(|v| v.as_str()).map(|k| (k.to_string(), json!(1))).collect()
    } else {
        env_map.keys().map(|k| (k.clone(), json!(1))).collect()
    };
    let mut out: Map<String, Value> = defaults.iter()
        .filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect();
    let ov = read_override(&override_path(meta, group), &allowed);
    for (k, v) in ov { out.insert(k, v); }
    // env 最高优先（此处 Rust 进程无相关 env，但保留逻辑以对齐）
    for (ek, target) in &env_map {
        let key = target.as_str().unwrap_or(ek);
        if let Some(v) = std::env::var(ek).ok().filter(|s| !s.trim().is_empty()) {
            out.insert(key.to_string(), json!(v.trim()));
        }
    }
    let exists = override_path(meta, group).is_file();
    (out, exists)
}

fn clean_map(m: Map<String, Value>) -> Map<String, Value> {
    m.into_iter().filter(|(_, v)| !v.is_null()).collect()
}

pub fn overview(meta: &Value) -> Value {
    let mut data = Map::new();
    for g in GROUPS {
        let gm = &meta["groups"][g];
        let (disp, exists) = display_for_group(meta, g);
        let (defaults, _) = display_for_group_defaults(meta, g);
        data.insert(g.into(), json!({
            "display": clean_map(disp),
            "defaults": defaults,
            "exists": exists,
            "fields": gm["fields"].clone(),
        }));
    }
    json!({"ok": true, "data": data, "error": ""})
}

fn display_for_group_defaults(meta: &Value, group: &str) -> (Map<String, Value>, bool) {
    let gm = &meta["groups"][group];
    let defaults = gm["defaults"].as_object().cloned().unwrap_or_default();
    let clean: Map<String, Value> = defaults.iter().filter(|(_, v)| !v.is_null()).map(|(k,v)|(k.clone(),v.clone())).collect();
    (clean, false)
}

fn backup_file(group: &str, path: &PathBuf, bkdir: &str) -> Result<String, String> {
    if !path.is_file() { return Ok(String::new()); }
    if bkdir.is_empty() { return Ok(String::new()); }
    std::fs::create_dir_all(bkdir).map_err(|e| format!("mkdir {}: {}", bkdir, e))?;
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let name = format!("{}_{}_{:06}.json", group, d.as_secs(), d.subsec_micros());
    let dst = PathBuf::from(bkdir).join(name);
    std::fs::copy(path, &dst).map_err(|e| format!("备份失败: {}", e))?;
    Ok(dst.to_string_lossy().to_string())
}

/// save：只存已知键，跳过 None/空串（wave3 的 "0" 保留）；原子写 indent=2 sort_keys。
pub fn save(meta: &Value, group: &str, opts: &Value, bkdir: &str) -> Result<Value, String> {
    if !GROUPS.contains(&group) { return Err(format!("未知 group: {}", group)); }
    let obj = match opts.as_object() { Some(o) => o, None => return Err("opts 必须是对象".into()) };
    let gm = &meta["groups"][group];
    let env_map = gm["env_map"].as_object().cloned().unwrap_or_default();
    // 允许的写入键：resonance=opt_key(value)，其他=env_key(key)
    let allowed: std::collections::HashSet<String> = if group == "resonance" {
        env_map.values().filter_map(|v| v.as_str().map(|s| s.to_string())).collect()
    } else {
        env_map.keys().cloned().collect()
    };
    let path = override_path(meta, group);
    let backup = backup_file(group, &path, bkdir)?;
    let mut clean = Map::new();
    for (k, v) in obj {
        if !allowed.contains(k) { continue; }
        if v.is_null() { continue; }
        if let Some(s) = v.as_str() { if s.is_empty() { continue; } }
        clean.insert(k.clone(), v.clone());
    }
    // 原子写：排序 key，indent=2（对齐 json.dumps sort_keys=True, indent=2）
    let mut sorted: Vec<_> = clean.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let sm: Map<String, Value> = sorted.into_iter().collect();
    let text = serde_json::to_string_pretty(&Value::Object(sm)).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &text).map_err(|e| format!("写 tmp: {}", e))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("replace: {}", e))?;
    let saved_keys: Vec<String> = { let mut k: Vec<String> = obj.keys().filter(|x| allowed.contains(*x)).cloned().collect(); k.sort(); k };
    Ok(json!({"ok": true, "data": {"group": group, "backup": backup, "saved_keys": saved_keys}, "error": ""}))
}

pub fn reset(meta: &Value, group: &str, bkdir: &str) -> Result<Value, String> {
    if !GROUPS.contains(&group) { return Err(format!("未知 group: {}", group)); }
    let path = override_path(meta, group);
    let backup = backup_file(group, &path, bkdir)?;
    if path.is_file() { std::fs::remove_file(&path).map_err(|e| format!("删除失败: {}", e))?; }
    Ok(json!({"ok": true, "data": {"group": group, "backup": backup}, "error": ""}))
}

pub fn run_config(meta: &Value, args: &[&str]) -> Result<Value, String> {
    if args.is_empty() { return Err("missing cmd".into()); }
    match args[0] {
        "overview" => Ok(overview(meta)),
        "save" if args.len() >= 4 => {
            let o: Value = serde_json::from_str(args[2]).map_err(|e| format!("bad opts: {}", e))?;
            save(meta, args[1], &o, args[3])
        }
        "reset" if args.len() >= 3 => reset(meta, args[1], args[2]),
        other => Err(format!("unknown cmd: {}", other)),
    }
}
