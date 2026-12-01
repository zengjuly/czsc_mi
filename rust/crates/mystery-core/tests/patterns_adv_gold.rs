//! patterns_adv 高信噪比形态金标对拍（W251 / scan_market 阶段4第1批）。
//! 逐字段对齐 Python detect_bullish_engulfing / detect_gap / detect_low_ground_volume：
//! 真实 3 股 + 6 合成用例（吞没/突破缺口/噪声缺口/低位地量/数据不足）。

use mystery_core::patterns_adv as pa;
use serde_json::Value;

const GOLD: &str = include_str!("fixtures/patterns_adv_gold.json");

/// 递归比较，浮点用 1e-6 容差，其余严格（含键集合一致）。
fn assert_json_eq(got: &Value, exp: &Value, path: &str) {
    match (got, exp) {
        (Value::Number(a), Value::Number(b)) => {
            let (x, y) = (a.as_f64().unwrap_or(f64::NAN), b.as_f64().unwrap_or(f64::NAN));
            assert!((x - y).abs() <= 1e-6, "{}: number got {} != exp {}", path, x, y);
        }
        (Value::String(a), Value::String(b)) => assert_eq!(a, b, "{}: string mismatch", path),
        (Value::Bool(a), Value::Bool(b)) => assert_eq!(a, b, "{}: bool mismatch", path),
        (Value::Null, Value::Null) => {}
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{}: array len {} != {}", path, a.len(), b.len());
            for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
                assert_json_eq(x, y, &format!("{}[{}]", path, i));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(a.len(), b.len(), "{}: object keys {} vs {} (got {:?} exp {:?})",
                       path, a.len(), b.len(),
                       a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
            for (k, v) in a {
                let ev = b.get(k).unwrap_or_else(|| panic!("{}: missing key {}", path, k));
                assert_json_eq(v, ev, &format!("{}.{}", path, k));
            }
        }
        _ => panic!("{}: type mismatch got {:?} exp {:?}", path, got, exp),
    }
}

#[test]
fn gold_real_and_synthetic() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    for (name, c) in gold["cases"].as_object().unwrap() {
        let bars = pa::bars_from_json(&c["bars"]);
        assert_json_eq(&pa::detect_bullish_engulfing(&bars), &c["expect_engulf"],
                       &format!("{}.engulf", name));
        assert_json_eq(&pa::detect_gap(&bars), &c["expect_gap"],
                       &format!("{}.gap", name));
        assert_json_eq(&pa::detect_low_ground_volume(&bars), &c["expect_lowvol"],
                       &format!("{}.lowvol", name));
    }
}
