//! W533（批次 D）：配置驱动的 mi_fav 配置同步 Rust 原生化。
//!
//! 对应 Python `mystery/services/mifav_sync.py`（310 行）。
//! 边界：目标是私有 git 仓库（mi_fav），非外部数据源；本模块复刻全部编排逻辑：
//!   ${VAR} 展开 → YAML/JSON 配置解析 → 按 instance 过滤 items →
//!   clone/pull --rebase → 文件比对 → 有差异才 commit+push → 跨进程 flock。
//!
//! CLI: `mystery-server --cli mifav-sync [--config PATH] [--dry-run] [--instance NAME] [--json]`

use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::process::Command;

// flock(2)——零依赖，Linux 原生（对齐 Python fcntl.flock LOCK_EX/LOCK_UN）。
extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}
const LOCK_EX: i32 = 2;
const LOCK_UN: i32 = 8;

// ---------------- 环境变量展开（对齐 _expand / _ENV_RE）----------------
/// 展开单个字符串里的 ${VAR} / ${VAR:-default}。
fn expand_str(s: &str) -> String {
    let mut out = String::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            if let Some(end) = s[i + 2..].find('}') {
                let expr = &s[i + 2..i + 2 + end];
                let val = if let Some(pos) = expr.find(":-") {
                    let name = expr[..pos].trim();
                    let default = &expr[pos + 2..];
                    std::env::var(name).unwrap_or_else(|_| default.to_string())
                } else {
                    std::env::var(expr.trim()).unwrap_or_default()
                };
                out.push_str(&val);
                i = i + 2 + end + 1;
                continue;
            }
        }
        // UTF-8 安全：取一个完整 char
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
fn expand(v: Value) -> Value {
    match v {
        Value::String(s) => Value::String(expand_str(&s)),
        Value::Array(a) => Value::Array(a.into_iter().map(expand).collect()),
        Value::Object(m) => Value::Object(
            m.into_iter().map(|(k, v)| (k, expand(v))).collect(),
        ),
        other => other,
    }
}

// ---------------- 配置解析 ----------------
fn repo_root() -> String {
    std::env::var("CZSC_MI_ROOT").unwrap_or_else(|_| {
        "/home/ubuntu/stock/czsc_mi".to_string()
    })
}

fn parse_scalar(s: &str) -> Value {
    let t = s.trim();
    if t == "true" { return Value::Bool(true); }
    if t == "false" { return Value::Bool(false); }
    if let Ok(n) = t.parse::<i64>() { return json!(n); }
    if let Ok(n) = t.parse::<f64>() { return json!(n); }
    // 去掉成对引号
    let unq = if t.len() >= 2 && ((t.starts_with('"') && t.ends_with('"'))
        || (t.starts_with('\'') && t.ends_with('\''))) {
        &t[1..t.len() - 1]
    } else { t };
    Value::String(unq.to_string())
}

/// 极简 YAML 子集解析（生产配置固定结构：repo 块 + items 数组）。
/// 对拍走 JSON（JSON 是 YAML 1.2 子集，与 Python yaml.safe_load 同构）。
fn parse_yaml_subset(text: &str) -> Result<Value, String> {
    let mut repo = serde_json::Map::new();
    let mut items: Vec<Value> = Vec::new();
    let mut section = "";
    for raw in text.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') { continue; }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 && trimmed.ends_with(':') {
            section = &trimmed[..trimmed.len() - 1];
            continue;
        }
        if section == "repo" && indent >= 2 {
            if let Some(pos) = trimmed.find(':') {
                let k = trimmed[..pos].trim().to_string();
                let v = trimmed[pos + 1..].trim();
                repo.insert(k, parse_scalar(v));
            }
        } else if section == "items" {
            let body = if let Some(rest) = trimmed.strip_prefix("- ") { rest } else { trimmed };
            if let Some(pos) = body.find(':') {
                let k = body[..pos].trim().to_string();
                let v = body[pos + 1..].trim();
                if trimmed.starts_with("- ") || items.is_empty() {
                    let mut obj = serde_json::Map::new();
                    obj.insert(k, parse_scalar(v));
                    items.push(Value::Object(obj));
                } else if let Some(last) = items.last_mut() {
                    if let Value::Object(m) = last { m.insert(k, parse_scalar(v)); }
                }
            }
        }
    }
    Ok(json!({"repo": Value::Object(repo), "items": items}))
}

fn load_config(path_opt: Option<&str>) -> Result<Value, String> {
    let p = match path_opt {
        Some(x) => x.to_string(),
        None => std::env::var("MI_FAV_SYNC_CONFIG")
            .unwrap_or_else(|_| format!("{}/config/mifav_sync.yaml", repo_root())),
    };
    let text = std::fs::read_to_string(&p).map_err(|e| format!("读取配置 {} 失败: {}", p, e))?;
    let raw = if text.trim_start().starts_with('{') || text.trim_start().starts_with('[') {
        serde_json::from_str(&text).map_err(|e| format!("解析 JSON 配置失败: {}", e))?
    } else {
        parse_yaml_subset(&text)?
    };
    Ok(expand(raw))
}

// ---------------- 纯函数（对齐 resolve_items / _same_file / _auth_url）----------------
fn resolve_items(cfg: &Value, instance: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let items = cfg.get("items").and_then(|v| v.as_array());
    let empty = Vec::new();
    for it in items.unwrap_or(&empty) {
        if let Some(only) = it.get("only") {
            let skip = match only {
                Value::Array(a) => !a.iter().any(|x| x.as_str() == Some(instance)),
                Value::String(s) => s != instance,
                _ => false,
            };
            if skip { continue; }
        }
        let src = it.get("src").and_then(|v| v.as_str()).unwrap_or("");
        let dst = it.get("dst").and_then(|v| v.as_str()).unwrap_or("");
        if src.is_empty() || dst.is_empty() { continue; }
        out.push(json!({
            "src": src, "dst": dst,
            "optional": it.get("optional").and_then(|v| v.as_bool()).unwrap_or(false),
        }));
    }
    out
}

fn same_file(a: &str, b: &str) -> bool {
    match (std::fs::read(a), std::fs::read(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn auth_url(url: &str, token: &str) -> String {
    if token.is_empty() || !url.starts_with("https://") { return url.to_string(); }
    url.replacen("https://", &format!("https://x-access-token:{}@", token), 1)
}

fn read_token(cfg: &Value) -> String {
    let tf = cfg.get("repo").and_then(|v| v.get("token_file"))
        .and_then(|v| v.as_str()).unwrap_or("");
    if tf.is_empty() { return String::new(); }
    let expanded = if tf.starts_with('~') {
        let home = std::env::var("HOME").unwrap_or_default();
        format!("{}{}", home, &tf[1..])
    } else { tf.to_string() };
    std::fs::read_to_string(expanded).unwrap_or_default().trim().to_string()
}

fn run_git(dir: &str, args: &[&str]) -> (i32, String) {
    match Command::new("git").arg("-C").arg(dir).args(args).output() {
        Ok(o) => {
            let mut s = String::from_utf8_lossy(&o.stdout).to_string();
            s.push_str(&String::from_utf8_lossy(&o.stderr));
            (o.status.code().unwrap_or(-1), s.trim().to_string())
        }
        Err(e) => (-1, e.to_string()),
    }
}

fn ensure_clone(cfg: &Value, token: &str, log: &mut Vec<String>) -> (bool, String) {
    let repo = cfg.get("repo");
    let d = repo.and_then(|v| v.get("dir")).and_then(|v| v.as_str()).unwrap_or("");
    let url = repo.and_then(|v| v.get("url")).and_then(|v| v.as_str()).unwrap_or("");
    if Path::new(&format!("{}/.git", d)).is_dir() {
        return (true, "exists".to_string());
    }
    if let Some(parent) = Path::new(d).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let auth = auth_url(url, token);
    let out = Command::new("git")
        .arg("clone").arg("-q").arg(&auth).arg(d)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output();
    let out = match out { Ok(o) => o, Err(_) => return (false, "clone failed".to_string()) };
    if !out.status.success() {
        return (false, String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    // remote 改回无 token 的干净 URL，明文不落 .git/config
    run_git(d, &["remote", "set-url", "origin", url]);
    log.push(format!("已 clone 仓库到 {}", d));
    (true, "cloned".to_string())
}

// ---------------- flock ----------------
struct SyncLock {
    fh: Option<File>,
}
impl SyncLock {
    fn new(instance: &str) -> SyncLock {
        let inst = if instance.is_empty() { "default" } else { instance };
        let path = format!("/tmp/mifav_sync_{}.lock", inst);
        let fh = OpenOptions::new().create(true).append(true).open(&path).ok();
        if let Some(f) = &fh {
            unsafe { flock(f.as_raw_fd(), LOCK_EX); }
        }
        SyncLock { fh }
    }
}
impl Drop for SyncLock {
    fn drop(&mut self) {
        if let Some(f) = &self.fh {
            unsafe { flock(f.as_raw_fd(), LOCK_UN); }
        }
    }
}

// ---------------- 主流程（对齐 sync_to_repo）----------------
fn sync_to_repo(cfg: &Value, dry_run: bool, instance: Option<&str>) -> Value {
    let inst = instance.map(|s| s.to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("MI_FAV_INSTANCE").ok().filter(|s| !s.is_empty()))
        .or_else(|| cfg.get("instance").and_then(|v| v.as_str()).map(|s| s.to_string()))
        .unwrap_or_default();
    let mut log: Vec<String> = Vec::new();
    if inst.is_empty() {
        return json!({"ok": false, "status": "error", "changed": [], "log": log,
            "error": "MI_FAV_INSTANCE 未设置（请在 .stockrc export）"});
    }
    let repo = cfg.get("repo");
    let d = repo.and_then(|v| v.get("dir")).and_then(|v| v.as_str()).unwrap_or("");
    let url = repo.and_then(|v| v.get("url")).and_then(|v| v.as_str()).unwrap_or("");
    let branch = repo.and_then(|v| v.get("branch")).and_then(|v| v.as_str()).unwrap_or("main");
    if d.is_empty() || url.is_empty() {
        return json!({"ok": false, "status": "error", "changed": [], "log": log,
            "error": "repo.dir / repo.url 未配置"});
    }
    let items = resolve_items(cfg, &inst);
    let token = read_token(cfg);
    let auth = auth_url(url, &token);
    log.push(format!("[{}] 同步清单 {} 项 -> {}", inst, items.len(), url));

    let (ok, msg) = ensure_clone(cfg, &token, &mut log);
    if !ok {
        return json!({"ok": false, "status": "error", "changed": [], "log": log,
            "error": format!("clone 失败: {}", msg)});
    }
    // 清残留：checkout 已跟踪 + clean 未跟踪
    run_git(d, &["checkout", "--", "."]);
    run_git(d, &["clean", "-fd"]);
    // pull --rebase
    let pull_auth = format!("url.{}.insteadOf={}", auth, url);
    let (rc, out) = run_git(d, &["-c", &pull_auth, "pull", "--rebase", "origin", branch]);
    if rc != 0 {
        return json!({"ok": false, "status": "error", "changed": [], "log": log,
            "error": format!("pull --rebase 失败: {}", &out[..out.len().min(300)])});
    }

    let mut changed: Vec<String> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for it in &items {
        let src = it.get("src").and_then(|v| v.as_str()).unwrap_or("");
        let optional = it.get("optional").and_then(|v| v.as_bool()).unwrap_or(false);
        if !Path::new(src).is_file() {
            if optional {
                log.push(format!("跳过(不存在/可选): {}", src));
                continue;
            }
            missing.push(src.to_string());
            continue;
        }
        let dst_path = Path::new(d).join(it.get("dst").and_then(|v| v.as_str()).unwrap_or(""));
        let dst = dst_path.to_string_lossy().to_string();
        if same_file(src, &dst) { continue; }
        if dry_run {
            changed.push(it.get("dst").and_then(|v| v.as_str()).unwrap_or("").to_string());
            log.push(format!("[dry-run] 将变更: {}", it.get("dst").and_then(|v| v.as_str()).unwrap_or("")));
            continue;
        }
        if let Some(parent) = dst_path.parent() { let _ = std::fs::create_dir_all(parent); }
        let _ = std::fs::copy(src, &dst);
        changed.push(it.get("dst").and_then(|v| v.as_str()).unwrap_or("").to_string());
        log.push(format!("变更: {}", it.get("dst").and_then(|v| v.as_str()).unwrap_or("")));
    }

    if !missing.is_empty() {
        // 对齐 Python str(list) 的单引号 repr：['a', 'b']
        let py_list = format!("[{}]", missing.iter()
            .map(|x| format!("'{}'", x)).collect::<Vec<_>>().join(", "));
        return json!({"ok": false, "status": "error", "changed": changed, "log": log,
            "error": format!("必需源文件缺失: {}", py_list)});
    }
    if dry_run {
        log.push(format!("dry-run：{} 项待同步，未写仓库", changed.len()));
        return json!({"ok": true, "status": "dry_run", "changed": changed, "log": log});
    }
    if changed.is_empty() {
        log.push("无变化，跳过提交".to_string());
        return json!({"ok": true, "status": "no_change", "changed": [], "log": log});
    }

    // 只提交本次变更的 dst
    let mut add_args = vec!["add", "--"];
    for c in &changed { add_args.push(c); }
    run_git(d, &add_args);
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let msg_commit = format!("chore(mifav): {} 同步本机配置 ({} 项) {}", inst, changed.len(), ts);
    let (rc, out) = run_git(d, &[
        "-c", "user.name=mi-fav-bot", "-c", "user.email=bot@local",
        "commit", "-m", &msg_commit,
    ]);
    if rc != 0 {
        if out.contains("nothing to commit") {
            log.push("无实际差异，跳过提交".to_string());
            return json!({"ok": true, "status": "no_change", "changed": [], "log": log});
        }
        return json!({"ok": false, "status": "error", "changed": changed, "log": log,
            "error": format!("commit 失败: {}", &out[..out.len().min(300)])});
    }
    let mut push_err = String::new();
    for _ in 0..3 {
        let (rc, out) = run_git(d, &["push", &auth, branch]);
        if rc == 0 {
            log.push(format!("已提交并推送: {}", msg_commit));
            return json!({"ok": true, "status": "pushed", "changed": changed, "log": log});
        }
        push_err = out.chars().take(300).collect();
        log.push("push 第 N 次失败，pull --rebase 后重试".to_string());
        run_git(d, &["-c", &pull_auth, "pull", "--rebase", "origin", branch]);
    }
    json!({"ok": false, "status": "error", "changed": changed, "log": log,
        "error": format!("push 失败: {}", push_err)})
}

// ---------------- CLI 分发 ----------------
pub fn run(args: &[&str]) -> Option<Result<Value, String>> {
    if args.first() != Some(&"mifav-sync") { return None; }
    let config = arg(args, "--config");
    let dry_run = args.iter().any(|s| *s == "--dry-run");
    let instance = arg(args, "--instance");
    let cfg = match load_config(config) {
        Ok(c) => c,
        Err(e) => return Some(Err(e)),
    };
    let inst = instance.unwrap_or("").to_string();
    let json_mode = args.iter().any(|s| *s == "--json");
    let _lock = SyncLock::new(&inst);
    let result = sync_to_repo(&cfg, dry_run, instance);
    let ok = result.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    // --json：无论成功失败都输出结构化结果（对齐 Python --json 调试语义）；
    // 非 --json：失败走 stderr + exit 1（cron 语义）。
    if json_mode {
        return Some(Ok(result));
    }
    if !ok {
        return Some(Err(result.get("error").and_then(|v| v.as_str())
            .unwrap_or("mifav-sync 失败").to_string()));
    }
    Some(Ok(result))
}

fn arg<'a>(args: &'a [&'a str], key: &str) -> Option<&'a str> {
    args.iter().position(|s| *s == key).and_then(|i| args.get(i + 1)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_expand_var() {
        std::env::set_var("TEST_MIFAV_VAR", "hello");
        assert_eq!(expand_str("${TEST_MIFAV_VAR}"), "hello");
        assert_eq!(expand_str("x-${TEST_MIFAV_VAR}-y"), "x-hello-y");
        assert_eq!(expand_str("${TEST_MIFAV_MISSING:-def}"), "def");
        assert_eq!(expand_str("${TEST_MIFAV_MISSING}"), "");
    }
    #[test]
    fn test_resolve_items_only_and_empty() {
        let cfg = json!({"items": [
            {"src":"a","dst":"o3/a","only":["o3"]},
            {"src":"b","dst":"o3/b","only":["o1"]},
            {"src":"","dst":"o3/c"},
            {"src":"d","dst":"o3/d","optional":true},
        ]});
        let r = resolve_items(&cfg, "o3");
        assert_eq!(r.len(), 2);
        assert_eq!(r[0]["dst"], "o3/a");
        assert_eq!(r[1]["optional"], true);
    }
    #[test]
    fn test_auth_url() {
        assert_eq!(auth_url("https://github.com/x.git", "tok"),
            "https://x-access-token:tok@github.com/x.git");
        assert_eq!(auth_url("/tmp/local.git", "tok"), "/tmp/local.git");
        assert_eq!(auth_url("https://x", ""), "https://x");
    }
    #[test]
    fn test_parse_yaml_subset() {
        let text = "# comment\nrepo:\n  url: https://x\n  dir: ${D}\n  branch: main\nitems:\n  - src: ${S}\n    dst: o3/a\n    optional: true\n";
        let v = parse_yaml_subset(text).unwrap();
        assert_eq!(v["repo"]["url"], "https://x");
        assert_eq!(v["repo"]["branch"], "main");
        assert_eq!(v["items"][0]["dst"], "o3/a");
        assert_eq!(v["items"][0]["optional"], true);
    }
    #[test]
    fn test_same_file() {
        let dir = std::env::temp_dir().join("mifav_same_test");
        let _ = std::fs::create_dir_all(&dir);
        let a = dir.join("a.txt"); let b = dir.join("b.txt");
        std::fs::write(&a, b"abc").unwrap();
        std::fs::write(&b, b"abc").unwrap();
        assert!(same_file(a.to_str().unwrap(), b.to_str().unwrap()));
        std::fs::write(&b, b"abd").unwrap();
        assert!(!same_file(a.to_str().unwrap(), b.to_str().unwrap()));
    }
}
