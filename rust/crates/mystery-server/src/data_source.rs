//! W598 数据源归一：统一分钟行情网关（唯一实现）。
//!
//! 路由表（2026-12-23 探针定稿，见 pre-w598-ds-step0 tag 的探针输出）：
//! - 板块(88x/881xxx/tdx_ 前缀)与指数 → `/api/index?code=sh88xxxx&type=minuteNN`
//! - 个股/ETF → `/api/kline-history?code=6位数字&type=minuteNN`
//! - 主端点拿不到 bar（rc≠0 或空列表）时，自动换另一端点重试一次，
//!   兜住 000xxx.SH 宽基指数 / 999999 等歧义代码；两次都失败才计入失败名单。
//! - 两个端点均支持 minute30/minute60，历史深度 200 根（约 25 个交易日）。
//! - 60m 沿用上层 30m 聚合（W583 触发器保护标准时间点），网关只负责按 typ 取数。
//!
//! 失败原因延续 W598 第6步 {code, reason} 契约，文本面向"数据源不覆盖/网络异常"区分。

use crate::util::{env_trim, py_round};
use serde_json::Value;
use std::process::Command;

/// 分钟 bar（与 native_minute_macd::Bar 同构，接线时映射）。
#[derive(Clone, Debug)]
pub struct MinuteBar {
    pub dt: String,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: Option<f64>,
    pub volume: Option<f64>,
    pub amount: Option<f64>,
}

impl MinuteBar {
    /// fixture 归一格式 {dt, open, high, low, close, volume, amount}。
    pub fn from_fixture(v: &Value) -> Option<MinuteBar> {
        let dt = v.get("dt").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if dt.is_empty() {
            return None;
        }
        let num = |k: &str| v.get(k).and_then(|x| x.as_f64());
        Some(MinuteBar {
            dt,
            open: num("open"),
            high: num("high"),
            low: num("low"),
            close: num("close"),
            volume: num("volume"),
            amount: num("amount"),
        })
    }

    /// tdx-web List 条目：价格 ×1000 需还原；Time 为 ISO 带时区。
    pub fn from_tdx_item(v: &Value) -> Option<MinuteBar> {
        let raw = v.get("Time").and_then(|x| x.as_str()).unwrap_or("");
        if raw.len() < 16 {
            return None;
        }
        let dt = format!("{} {}", &raw[..10], &raw[11..16]);
        let num1000 = |k: &str| {
            v.get(k).and_then(|x| x.as_f64()).map(|x| py_round(x / 1000.0, 4))
        };
        let num = |k: &str| v.get(k).and_then(|x| x.as_f64());
        Some(MinuteBar {
            dt,
            open: num1000("Open"),
            high: num1000("High"),
            low: num1000("Low"),
            close: num1000("Close"),
            volume: num("Volume"),
            amount: num("Amount"),
        })
    }
}

/// 数据端点。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    /// /api/kline-history（个股/ETF，code=6位数字）
    KlineHistory,
    /// /api/index（板块/指数，code=sh88xxxx 小写前缀）
    Index,
}

impl Endpoint {
    pub fn name(self) -> &'static str {
        match self {
            Endpoint::KlineHistory => "kline-history",
            Endpoint::Index => "index",
        }
    }
}

/// 6 位纯数字。
pub fn six_digits(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// 路由判定：tdx_/ths_ 前缀或 88 开头 → index 端点；其余 → kline-history。
pub fn route_for_code(code: &str) -> Endpoint {
    let digits = six_digits(code);
    if code.starts_with("tdx_")
        || code.starts_with("ths_")
        || digits.starts_with("88")
    {
        Endpoint::Index
    } else {
        Endpoint::KlineHistory
    }
}

/// index 端点请求代码：881105.SH → sh881105。显式后缀优先，无后缀按数字段推断。
pub fn idx_code(code: &str) -> String {
    let digits = six_digits(code);
    let exch = if let Some(i) = code.rfind('.') {
        code[i + 1..].to_ascii_lowercase()
    } else if digits.starts_with("88") || matches!(digits.chars().next(), Some('6') | Some('9') | Some('5')) {
        "sh".to_string()
    } else {
        "sz".to_string()
    };
    format!("{}{}", exch, digits)
}

/// tdx-web 基址：MYSTERY_TDX_WEB_URL 可配，缺省本机 8080；自动补 /api。
pub fn base_url() -> String {
    let raw = {
        let v = env_trim("MYSTERY_TDX_WEB_URL");
        if v.is_empty() {
            "http://localhost:8080".to_string()
        } else {
            v
        }
    };
    let trimmed = raw.trim_end_matches('/').to_string();
    if trimmed.ends_with("/api") {
        trimmed
    } else {
        format!("{}/api", trimmed)
    }
}

/// curl GET → JSON（传输层失败重试 1 次）。
fn http_get_json(url: &str) -> Result<Value, String> {
    let mut last_err = String::new();
    for _ in 0..2 {
        match Command::new("curl").arg("-s").arg("-m").arg("15").arg(url).output() {
            Ok(o) => {
                let body = String::from_utf8_lossy(&o.stdout).to_string();
                match serde_json::from_str::<Value>(&body) {
                    Ok(p) => return Ok(p),
                    Err(e) => {
                        last_err = format!(
                            "响应解析失败: {} | {}",
                            e,
                            body.chars().take(80).collect::<String>()
                        )
                    }
                }
            }
            Err(e) => last_err = format!("curl 失败: {}", e),
        }
    }
    Err(last_err)
}

/// 单端点取数：URL 构造 + 响应归一。
fn fetch_one(code: &str, typ: &str, limit: usize, ep: Endpoint) -> (Vec<MinuteBar>, Option<String>) {
    let url = match ep {
        Endpoint::KlineHistory => format!(
            "{}/kline-history?code={}&type={}&limit={}",
            base_url(),
            six_digits(code),
            typ,
            limit
        ),
        Endpoint::Index => format!(
            "{}/index?code={}&type={}&limit={}",
            base_url(),
            idx_code(code),
            typ,
            limit
        ),
    };
    match http_get_json(&url) {
        Ok(p) => parse_payload(&p),
        Err(e) => (Vec::new(), Some(e)),
    }
}

/// 响应归一：rc≠0 → 失败原因；List 缺失/为空 → 失败原因（触发上层 fallback）。
pub fn parse_payload(p: &Value) -> (Vec<MinuteBar>, Option<String>) {
    let rc = p.get("code").and_then(|x| x.as_f64()).unwrap_or(-1.0);
    if rc != 0.0 {
        let msg = p.get("message").and_then(|x| x.as_str()).unwrap_or("");
        return (
            Vec::new(),
            Some(format!("接口 rc={}: {}", rc, msg)),
        );
    }
    let list = p
        .get("data")
        .and_then(|d| d.get("List"))
        .and_then(|v| v.as_array());
    match list {
        None => (Vec::new(), Some("响应无 List 字段".to_string())),
        Some(lst) => {
            let bars: Vec<MinuteBar> = lst.iter().filter_map(MinuteBar::from_tdx_item).collect();
            if bars.is_empty() {
                (Vec::new(), Some("数据源返回空分钟列表".to_string()))
            } else {
                (bars, None)
            }
        }
    }
}

/// 统一入口：按品种路由取分钟 bar，主端点无 bar 时换端点兜底一次。
/// 返回 (bars, 失败原因)；成功时原因 None。
pub fn fetch_minute_bars(
    code: &str,
    typ: &str,
    limit: usize,
) -> (Vec<MinuteBar>, Option<String>) {
    let primary = route_for_code(code);
    let (bars, err1) = fetch_one(code, typ, limit, primary);
    if !bars.is_empty() {
        return (bars, None);
    }
    let other = match primary {
        Endpoint::KlineHistory => Endpoint::Index,
        Endpoint::Index => Endpoint::KlineHistory,
    };
    let (bars2, err2) = fetch_one(code, typ, limit, other);
    if !bars2.is_empty() {
        return (bars2, None);
    }
    (
        Vec::new(),
        Some(format!(
            "两端点均无分钟数据 [{}: {}] [{}: {}]",
            primary.name(),
            err1.unwrap_or_else(|| "ok".into()),
            other.name(),
            err2.unwrap_or_else(|| "ok".into())
        )),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_route_for_code() {
        assert_eq!(route_for_code("881105.SH"), Endpoint::Index);
        assert_eq!(route_for_code("880418.SH"), Endpoint::Index);
        assert_eq!(route_for_code("tdx_880418"), Endpoint::Index);
        assert_eq!(route_for_code("ths_301599"), Endpoint::Index);
        assert_eq!(route_for_code("600519.SH"), Endpoint::KlineHistory);
        assert_eq!(route_for_code("513130.SH"), Endpoint::KlineHistory);
        assert_eq!(route_for_code("300750.SZ"), Endpoint::KlineHistory);
    }

    #[test]
    fn test_idx_code() {
        assert_eq!(idx_code("881105.SH"), "sh881105");
        assert_eq!(idx_code("399967.SZ"), "sz399967");
        assert_eq!(idx_code("999999.SH"), "sh999999");
        assert_eq!(idx_code("tdx_880418"), "sh880418"); // 无后缀 88 开头 → sh
        assert_eq!(idx_code("880418"), "sh880418");
    }

    #[test]
    fn test_base_url_default_and_override() {
        // 缺省
        std::env::remove_var("MYSTERY_TDX_WEB_URL");
        assert_eq!(base_url(), "http://localhost:8080/api");
        // 带 /api 与不带都归一
        std::env::set_var("MYSTERY_TDX_WEB_URL", "http://127.0.0.1:8080");
        assert_eq!(base_url(), "http://127.0.0.1:8080/api");
        std::env::set_var("MYSTERY_TDX_WEB_URL", "http://127.0.0.1:8080/api/");
        assert_eq!(base_url(), "http://127.0.0.1:8080/api");
        std::env::remove_var("MYSTERY_TDX_WEB_URL");
    }

    #[test]
    fn test_parse_payload_tdx_item() {
        let p = json!({"code": 0, "message": "success", "data": {"Count": 1, "List": [
            {"Last": 0, "Open": 765740, "High": 766640, "Low": 764810, "Close": 765450,
             "Volume": 12165600, "Amount": 1216592896000.0, "Time": "2026-12-23T14:00:00+08:00",
             "UpCount": 20, "DownCount": 83}
        ]}});
        let (bars, err) = parse_payload(&p);
        assert!(err.is_none());
        assert_eq!(bars.len(), 1);
        let b = &bars[0];
        assert_eq!(b.dt, "2026-12-23 14:00");
        assert_eq!(b.open, Some(765.74));
        assert_eq!(b.close, Some(765.45));
        assert_eq!(b.volume, Some(12165600.0));
        assert_eq!(b.amount, Some(1216592896000.0));
    }

    #[test]
    fn test_parse_payload_failures() {
        let (bars, err) = parse_payload(&json!({"code": -1, "message": "股票代码长度错误"}));
        assert!(bars.is_empty());
        assert!(err.unwrap().contains("rc=-1"));

        let (bars, err) = parse_payload(&json!({"code": 0, "message": "success", "data": {"Count": 0, "List": []}}));
        assert!(bars.is_empty());
        assert_eq!(err.unwrap(), "数据源返回空分钟列表");

        let (bars, err) = parse_payload(&json!({"code": 0, "message": "success", "data": {}}));
        assert!(bars.is_empty());
        assert_eq!(err.unwrap(), "响应无 List 字段");
    }

    #[test]
    fn test_minute_bar_from_fixture() {
        let b = MinuteBar::from_fixture(&json!({
            "dt": "2026-12-23 14:00", "open": 10.0, "high": 10.5, "low": 9.8,
            "close": 10.2, "volume": 123.0, "amount": 456.0
        }))
        .unwrap();
        assert_eq!(b.dt, "2026-12-23 14:00");
        assert_eq!(b.close, Some(10.2));
        assert!(MinuteBar::from_fixture(&json!({"open": 1.0})).is_none());
    }
}
