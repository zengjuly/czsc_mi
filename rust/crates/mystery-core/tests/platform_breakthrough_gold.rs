//! platform_breakthrough 平台突破+多周期箱体金标对拍（W250 / scan_market 阶段3收尾）。
//! 逐字段对齐 Python MysteryLogic.platform_breakthrough_analysis + _analyze_cycle_box：
//! 真实 3 股 + 无周期 + 4 合成用例。

use mystery_core::platform_breakthrough as pb;
use serde_json::{json, Value};

const GOLD: &str = include_str!("fixtures/platform_breakthrough_gold.json");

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

fn check_case(name: &str, c: &Value) {
    let series = &c["series"];
    let code = c["code"].as_str().unwrap_or("");
    let weekly = if c["weekly"].is_null() { None } else { Some(&c["weekly"]) };
    let monthly = if c["monthly"].is_null() { None } else { Some(&c["monthly"]) };
    let got = pb::platform_breakthrough_analysis(series, code, weekly, monthly);
    assert_json_eq(&got, &c["expect"], &format!("{}.platform", name));
}

#[test]
fn gold_real_and_synthetic() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    for (name, c) in gold["cases"].as_object().unwrap() {
        check_case(name, c);
    }
}

#[test]
fn module_unit_cycle_box() {
    // 独立箱体：数据不足走未知；完整箱体位置判定（冒烟，真正的逐字段对拍在上面）。
    let high = vec![Some(11.0); 20];
    let low = vec![Some(9.0); 20];
    let mut close = vec![Some(10.0); 20];
    close[19] = Some(12.0);
    let r = pb::analyze_cycle_box(&high, &low, &close, "周线", 20, None, None);
    assert_eq!(r["位置"], json!("上沿上方"));
    assert_eq!(r["上沿"], json!(11.0));
}
