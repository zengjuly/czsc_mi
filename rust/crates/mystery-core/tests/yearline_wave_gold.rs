//! yearline_wave 250 日线主升浪金标对拍（W246）。
//! 逐字段对齐 Python mystery.core.yearline_wave.evaluate/compact：
//! 真实 3 股 + 13 参数覆盖 + 6 合成用例 + 数据不足 + compact。

use mystery_core::yearline_wave as yw;
use serde_json::{json, Value};

const GOLD: &str = include_str!("fixtures/yearline_wave_gold.json");

/// 递归比较，浮点用 1e-6 容差，其余严格。
fn assert_json_eq(got: &Value, exp: &Value, path: &str) {
    match (got, exp) {
        (Value::Number(a), Value::Number(b)) => {
            let (x, y) = (a.as_f64().unwrap_or(f64::NAN), b.as_f64().unwrap_or(f64::NAN));
            assert!((x - y).abs() <= 1e-6,
                    "{}: number got {} != exp {}", path, x, y);
        }
        (Value::String(a), Value::String(b)) => {
            assert_eq!(a, b, "{}: string mismatch", path);
        }
        (Value::Bool(a), Value::Bool(b)) => {
            assert_eq!(a, b, "{}: bool mismatch", path);
        }
        (Value::Null, Value::Null) => {}
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{}: array len {} != {}", path, a.len(), b.len());
            for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
                assert_json_eq(x, y, &format!("{}[{}]", path, i));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            // 键集合一致
            assert_eq!(a.len(), b.len(), "{}: object keys {} != {}", path, a.len(), b.len());
            for (k, v) in a {
                let ev = b.get(k).unwrap_or_else(|| panic!("{}: missing key {}", path, k));
                assert_json_eq(v, ev, &format!("{}.{}", path, k));
            }
        }
        _ => panic!("{}: type mismatch got {:?} exp {:?}", path, got, exp),
    }
}

fn eval_case(c: &Value) -> Value {
    let bars = &c["bars"];
    let params = c.get("params").cloned().unwrap_or(json!({}));
    let context = c.get("context").cloned().unwrap_or(json!({}));
    let params = if params.is_null() { None } else { Some(&params) };
    let context = if context.is_null() { None } else { Some(&context) };
    yw::evaluate(bars, params, context)
}

#[test]
fn gold_real_stocks() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    for (sym, c) in gold["cases"].as_object().unwrap() {
        let got = eval_case(c);
        assert_json_eq(&got, &c["expect"], &format!("cases.{}", sym));
    }
}

#[test]
fn gold_overrides() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    // overrides 复用 base_sym 的 bars
    let base = &gold["cases"]["600312.SH"]["bars"];
    let base_ctx = &gold["cases"]["600312.SH"]["context"];
    for (name, c) in gold["overrides"].as_object().unwrap() {
        let params = &c["params"];
        let got = yw::evaluate(base, Some(params), Some(base_ctx));
        assert_json_eq(&got, &c["expect"], &format!("overrides.{}", name));
    }
}

#[test]
fn gold_synthetic() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    for (name, c) in gold["synthetic"].as_object().unwrap() {
        let got = eval_case(c);
        assert_json_eq(&got, &c["expect"], &format!("synthetic.{}", name));
    }
}

#[test]
fn gold_insufficient() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    let got = eval_case(&gold["insufficient"]);
    assert_json_eq(&got, &gold["insufficient"]["expect"], "insufficient");
}

#[test]
fn gold_compact() {
    let gold: Value = serde_json::from_str(GOLD).unwrap();
    for (sym, exp) in gold["compact"].as_object().unwrap() {
        let a = &gold["cases"][sym]["expect"];
        let got = yw::compact(a);
        assert_json_eq(&got, exp, &format!("compact.{}", sym));
    }
}
