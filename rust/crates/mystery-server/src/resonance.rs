//! mystery-server::resonance —— 六门闩展示推导 + W193/W99 筛选（P1-a）。
//!
//! 对齐原版 `mystery/apps/reports/resonance_diag.py`：
//! row_gates / all_but_market / only_market_mismatch。
//! 纯函数、只读 payload.mystery.resonance 已有字段，不重算评分/信号、不改判。

use serde_json::Value;

fn obj<'a>(v: &'a Value, k: &str) -> &'a Value {
    static NULL: Value = Value::Null;
    v.get(k).unwrap_or(&NULL)
}

fn bool_or_none(v: &Value) -> Option<bool> {
    v.as_bool()
}

/// 共振 dict：payload.mystery.resonance（缺 → 空）。
fn resonance_of(d: &Value) -> &Value {
    obj(obj(d, "mystery"), "resonance")
}

/// 六门闩：score_ok / capital_active / market_up / industry_up / stock_strict / market_not_high。
/// None = 数据缺失（unknown），绝不把 unknown 当 False 凑数。
pub fn row_gates(d: &Value) -> [Option<bool>; 6] {
    let r = resonance_of(d);
    if !r.is_object() {
        return [None; 6];
    }
    let kj = obj(r, "共振口径");
    let thr = obj(kj, "真三振阈值").as_f64();
    let score = obj(r, "共振评分").as_f64();
    let score_ok = match (score, thr) {
        (Some(s), Some(t)) => Some(s >= t),
        _ => None,
    };
    let capital_active = bool_or_none(obj(r, "资金活跃"));
    let market_up = bool_or_none(obj(r, "大盘趋势"));
    let industry_up = bool_or_none(obj(r, "行业趋势"));
    let stock_strict = bool_or_none(obj(r, "个股严格腿"));
    // W95/①：soft/off 时高位门闩恒 True（展示层同步放宽口径）
    let gate = kj.get("高位风控").and_then(|v| v.as_str()).unwrap_or("hard").trim().to_ascii_lowercase();
    let relaxed = gate == "soft" || gate == "off";
    let market_not_high = if relaxed {
        Some(true)
    } else {
        match obj(r, "大盘位置").as_str() {
            Some(pos) => Some(pos != "高位"),
            None => None,
        }
    };
    [score_ok, capital_active, market_up, industry_up, stock_strict, market_not_high]
}

/// W193：除大盘外四门闩全满足（评分+资金+行业+个股严格腿），含真三振；剔除指数行。
pub fn all_but_market(d: &Value) -> bool {
    if obj(d, "is_index").as_bool() == Some(true) { return false; }
    let g = row_gates(d);
    g[0] == Some(true) && g[1] == Some(true) && g[3] == Some(true) && g[4] == Some(true)
}

/// W99：仅大盘不匹配（个股严格腿✓ + 行业✓ + (大盘向上✗ 或 大盘非高位✗)）；剔除指数行。
pub fn only_market_mismatch(d: &Value) -> bool {
    if obj(d, "is_index").as_bool() == Some(true) { return false; }
    let g = row_gates(d);
    let stock_ok = g[4] == Some(true);
    let industry_ok = g[3] == Some(true);
    let market_bad = g[2] == Some(false) || g[5] == Some(false);
    stock_ok && industry_ok && market_bad
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gates_basic() {
        let d = json!({"mystery": {"resonance": {
            "共振评分": 83.0, "共振口径": {"真三振阈值": 80.0, "高位风控": "off"},
            "资金活跃": false, "大盘趋势": true, "行业趋势": true,
            "个股严格腿": true, "大盘位置": "高位"
        }}});
        let g = row_gates(&d);
        assert_eq!(g[0], Some(true));   // score_ok
        assert_eq!(g[1], Some(false));  // capital_active
        assert_eq!(g[5], Some(true));   // 高位风控 off → 非高位门闩恒 True（即使大盘位置高位）
        assert!(!all_but_market(&d));   // 资金活跃=False
        assert!(!only_market_mismatch(&d)); // 大盘向上=True 且非高位=True → 无大盘否决
    }

    #[test]
    fn all_but_market_true() {
        let d = json!({"mystery": {"resonance": {
            "共振评分": 90.0, "共振口径": {"真三振阈值": 80.0, "高位风控": "hard"},
            "资金活跃": true, "大盘趋势": false, "行业趋势": true,
            "个股严格腿": true, "大盘位置": "高位"
        }}});
        assert!(all_but_market(&d));    // 四门闩全过，大盘两门闩不参与
        assert!(only_market_mismatch(&d)); // 大盘趋势False + 非高位False → 仅大盘不匹配
    }
}
