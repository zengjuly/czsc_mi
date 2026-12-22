//! W598：飞书通知唯一出口 —— 渠道 webhook 解析 + curl POST 发送。
//!
//! 统一 native_notify / native_scan_report / native_minute_macd / native_watch_check
//! 四处重复的 webhook 优先级解析与响应判定，各调用方只保留消息模板与文案。

use serde_json::json;

pub const HOOK_DEFAULT_SCAN: &str =
    "https://open.feishu.cn/open-apis/bot/v2/hook/63b6ae47-72ca-4f08-9d4c-6c40e0260a0f";
pub const HOOK_DEFAULT_MACD: &str =
    "https://open.feishu.cn/open-apis/bot/v2/hook/86b27f77-20b6-4706-ae48-a97ecd7d5901";
pub const HOOK_DEFAULT_WATCH: &str =
    "https://open.feishu.cn/open-apis/bot/v2/hook/1a921454-1b90-477b-974e-77db484cea0e";

fn home_dir() -> String {
    std::env::var("HOME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/home/ubuntu".to_string())
}

fn read_trim(path: &str) -> Option<String> {
    let v = std::fs::read_to_string(path).ok()?;
    let t = v.trim().to_string();
    if t.is_empty() { None } else { Some(t) }
}

fn env_trim(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 渠道 webhook 解析，保留各渠道原有优先级：
/// - scan : FEISHU_WEBHOOK_SCAN > feishu_webhook_scan > feishu_webhook(通用文件)
///          > FEISHU_WEBHOOK > feishu_webhook > fallback（预览模式传 ""）
/// - macd : FEISHU_WEBHOOK_MACD > feishu_webhook_macd > HOOK_DEFAULT_MACD
/// - watch: FEISHU_WEBHOOK_WATCH > feishu_webhook_watch > HOOK_DEFAULT_WATCH
pub fn channel_webhook_url(channel: &str, fallback: &str) -> String {
    let cfg = format!("{}/.config/czsc_mi", home_dir());
    match channel {
        "scan" => {
            if let Some(v) = env_trim("FEISHU_WEBHOOK_SCAN") { return v; }
            for name in ["feishu_webhook_scan", "feishu_webhook"] {
                if let Some(v) = read_trim(&format!("{}/{}", cfg, name)) { return v; }
            }
            if let Some(v) = env_trim("FEISHU_WEBHOOK") { return v; }
            if let Some(v) = read_trim(&format!("{}/feishu_webhook", cfg)) { return v; }
            fallback.to_string()
        }
        "macd" => {
            if let Some(v) = env_trim("FEISHU_WEBHOOK_MACD") { return v; }
            if let Some(v) = read_trim(&format!("{}/feishu_webhook_macd", cfg)) { return v; }
            HOOK_DEFAULT_MACD.to_string()
        }
        "watch" => {
            if let Some(v) = env_trim("FEISHU_WEBHOOK_WATCH") { return v; }
            if let Some(v) = read_trim(&format!("{}/feishu_webhook_watch", cfg)) { return v; }
            HOOK_DEFAULT_WATCH.to_string()
        }
        _ => fallback.to_string(),
    }
}

/// 飞书响应成功判定（兼容 Success 与 "code":0 两种返回）。
pub fn is_ok_body(body: &str) -> bool {
    body.contains("Success") || body.contains("\"code\":0") || body.contains("\"code\": 0")
}

/// curl POST JSON（零外部 crate 依赖）；返回是否发送成功。
pub fn post_json(url: &str, payload: &str, timeout_secs: u32) -> bool {
    if url.is_empty() { return false; }
    match std::process::Command::new("curl")
        .arg("-s").arg("-m").arg(timeout_secs.to_string())
        .arg("-H").arg("Content-Type: application/json")
        .arg("-X").arg("POST").arg("-d").arg(payload)
        .arg(url)
        .output()
    {
        Ok(o) => is_ok_body(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => false,
    }
}

/// 发送 text 类型消息。
pub fn post_text(url: &str, text: &str, timeout_secs: u32) -> bool {
    let payload = json!({"msg_type": "text", "content": {"text": text}}).to_string();
    post_json(url, &payload, timeout_secs)
}

/// 对齐 urllib.parse.quote(s, safe=""): UTF-8 逐字节 percent-encode。
pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_matches_python() {
        assert_eq!(url_encode("abc-_.~"), "abc-_.~");
        assert_eq!(url_encode("扫描 报告.xlsx"), "%E6%89%AB%E6%8F%8F%20%E6%8A%A5%E5%91%8A.xlsx");
    }

    #[test]
    fn ok_body_variants() {
        assert!(is_ok_body("{\"Success\":true}"));
        assert!(is_ok_body("{\"code\":0,\"msg\":\"success\"}"));
        assert!(is_ok_body("{\"code\": 0}"));
        assert!(!is_ok_body("{\"code\":19021}"));
    }

    #[test]
    fn channel_defaults_are_distinct() {
        assert_ne!(HOOK_DEFAULT_SCAN, HOOK_DEFAULT_MACD);
        assert_ne!(HOOK_DEFAULT_MACD, HOOK_DEFAULT_WATCH);
        assert_eq!(post_json("", "{}", 1), false);
    }
}
