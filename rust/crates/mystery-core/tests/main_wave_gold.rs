//! mystery_rules 主升浪展示规则金标对拍（W248）。
//! 逐字段对齐 Python MysteryLogic.main_bull_wave_analysis / main_bull_wave_checklist：
//! 真实 3 股 + 2 合成用例 + 数据不足。

use mystery_core::main_wave as mw;
use serde_json::{json, Value};

const GOLD: &str = include_str!("fixtures/main_wave_gold.json");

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
    let inp = mw::WaveInputs::from_json(&c["series"]);
    let trend = c["industry_trend"].as_bool();
    let a = mw::main_bull_wave_analysis(&inp);
    let k = mw::main_bull_wave_checklist(&inp, trend);
    assert_json_eq(&a, &c["expect_analysis"], &format!("{}.analysis", name));
    assert_json_eq(&k, &c["expect_checklist"], &format!("{}.checklist", name));
}

#[test]
fn gold_real_and_synthetic() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    for (name, c) in gold["cases"].as_object().unwrap() {
        check_case(name, c);
    }
}

#[test]
fn gold_insufficient() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    check_case("insufficient", &gold["insufficient"]);
}

#[test]
fn module_unit_via_json() {
    // 冒烟：常量判定路径与上表一致（真正逐字段对拍在上面两个测试）。
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    let c = &gold["cases"]["600312.SH"];
    let inp = mw::WaveInputs::from_json(&c["series"]);
    let a = mw::main_bull_wave_analysis(&inp);
    assert_eq!(a["主升浪状态"], c["expect_analysis"]["主升浪状态"]);
    assert_eq!(a["持股状态"], json!(true));
}
