//! W244 阶段3：candlestick 形态识别对拍。
//! 金标由 Python `mystery.core.candlestick_patterns.detect_combo_patterns` 真实函数生成：
//!   - 3 只真实股票日 K / 周 K（截断 120 根，已验证与完整 1200 根结果一致）；
//!   - 14 个合成用例全覆盖检测器。
//! 逐字段严格断言（数值容差 1e-9，字符串精确），证明 Rust 移植逐字对齐 Python 现跑口径。
use mystery_core::candlestick::{detect_combo_patterns, Bar};

const GOLD: &str = include_str!("fixtures/candlestick_gold.json");

/// 递归比较 Value；数值用 1e-9 相对容差，其余精确。
fn assert_value_eq(got: &serde_json::Value, exp: &serde_json::Value, path: &str) {
    match (got, exp) {
        (serde_json::Value::Number(a), serde_json::Value::Number(b)) => {
            let fa = a.as_f64().unwrap_or(f64::NAN);
            let fb = b.as_f64().unwrap_or(f64::NAN);
            let scale = fa.abs().max(fb.abs()).max(1.0);
            assert!((fa - fb).abs() <= 1e-9 * scale,
                    "{}: 数值不等 got={} exp={}", path, fa, fb);
        }
        (serde_json::Value::String(a), serde_json::Value::String(b)) => {
            assert_eq!(a, b, "{}: 字符串不等", path);
        }
        (serde_json::Value::Bool(a), serde_json::Value::Bool(b)) => {
            assert_eq!(a, b, "{}: 布尔不等", path);
        }
        (serde_json::Value::Null, serde_json::Value::Null) => {}
        (serde_json::Value::Array(a), serde_json::Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{}: 数组长度不等 got={} exp={}", path, a.len(), b.len());
            for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
                assert_value_eq(x, y, &format!("{}[{}]", path, i));
            }
        }
        (serde_json::Value::Object(a), serde_json::Value::Object(b)) => {
            assert_eq!(a.len(), b.len(), "{}: 对象键数不等 got={:?} exp={:?}",
                       path, a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
            for (k, y) in b {
                let x = a.get(k).unwrap_or_else(|| panic!("{}: 缺键 {}", path, k));
                assert_value_eq(x, y, &format!("{}.{}", path, k));
            }
        }
        _ => panic!("{}: 类型不等 got={:?} exp={:?}", path, got, exp),
    }
}

fn bars_from(v: &serde_json::Value) -> Vec<Bar> {
    v.as_array().unwrap().iter().map(|r| Bar {
        open: r["open"].as_f64().unwrap(),
        high: r["high"].as_f64().unwrap(),
        low: r["low"].as_f64().unwrap(),
        close: r["close"].as_f64().unwrap(),
        volume: r["volume"].as_f64().unwrap(),
        date: r["date"].as_str().unwrap().to_string(),
    }).collect()
}

#[test]
fn candlestick_gold_real_stocks() {
    let g: serde_json::Value = serde_json::from_str(GOLD).unwrap();
    for (sym, case) in g["cases"].as_object().unwrap() {
        // 日K：enabled=None（全部），lookback=60, per=2（Python 默认）
        let daily = bars_from(&case["daily_bars"]);
        let got = detect_combo_patterns(&daily, "daily", None, 60, 2);
        assert_value_eq(&got, &case["daily_expect"], &format!("{}.daily", sym));

        // 周K
        let weekly = bars_from(&case["weekly_bars"]);
        let got = detect_combo_patterns(&weekly, "weekly", None, 60, 2);
        assert_value_eq(&got, &case["weekly_expect"], &format!("{}.weekly", sym));
    }
}

#[test]
fn candlestick_gold_synthetic_all_detectors() {
    let g: serde_json::Value = serde_json::from_str(GOLD).unwrap();
    for (name, case) in g["synthetic"].as_object().unwrap() {
        let bars = bars_from(&case["bars"]);
        let enabled = vec![name.clone()];
        let got = detect_combo_patterns(&bars, "daily", Some(&enabled), 60, 2);
        assert_value_eq(&got, &case["expect"], &format!("synthetic.{}", name));
    }
}
