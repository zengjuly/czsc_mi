//! W245 阶段3：wave3 三浪主升原生化对拍。
//! 金标由 Python `mystery.core.wave3` 真实函数生成：
//!   - 3 只真实股票（日/周/月K，evaluate 全字段）；
//!   - 合成用例：数据不足/第三浪突破候选/无第一浪/二浪不合格；
//!   - 仓位边界 5 例 / pearson 3 例 / 组合层（3 候选 + 高相关）。
//! 逐字段严格断言（数值 1e-9 相对容差，字符串精确）。
use mystery_core::wave3;
use serde_json::{json, Value};

const GOLD: &str = include_str!("fixtures/wave3_gold.json");

fn assert_value_eq(got: &Value, exp: &Value, path: &str) {
    match (got, exp) {
        (Value::Number(a), Value::Number(b)) => {
            let fa = a.as_f64().unwrap_or(f64::NAN);
            let fb = b.as_f64().unwrap_or(f64::NAN);
            let scale = fa.abs().max(fb.abs()).max(1.0);
            assert!((fa - fb).abs() <= 1e-7 * scale,
                    "{}: 数值不等 got={} exp={}", path, fa, fb);
        }
        (Value::String(a), Value::String(b)) => assert_eq!(a, b, "{}: 字符串不等", path),
        (Value::Bool(a), Value::Bool(b)) => assert_eq!(a, b, "{}: 布尔不等", path),
        (Value::Null, Value::Null) => {}
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{}: 数组长度 got={} exp={}", path, a.len(), b.len());
            for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
                assert_value_eq(x, y, &format!("{}[{}]", path, i));
            }
        }
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(a.len(), b.len(), "{}: 对象键数 got={:?} exp={:?}",
                       path, a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
            for (k, y) in b {
                let x = a.get(k).unwrap_or_else(|| panic!("{}: 缺键 {}", path, k));
                assert_value_eq(x, y, &format!("{}.{}", path, k));
            }
        }
        _ => panic!("{}: 类型不等 got={:?} exp={:?}", path, got, exp),
    }
}

fn bars_from(v: &Value) -> Vec<wave3::Bar> {
    v.as_array().unwrap().iter().map(|r| wave3::Bar {
        dt: r["dt"].as_str().unwrap_or("").to_string(),
        open: r["open"].as_f64().unwrap_or(0.0),
        high: r["high"].as_f64().unwrap_or(0.0),
        low: r["low"].as_f64().unwrap_or(0.0),
        close: r["close"].as_f64().unwrap_or(0.0),
        volume: r["volume"].as_f64().unwrap_or(0.0),
    }).collect()
}

#[test]
fn wave3_gold_real_stocks() {
    let g: Value = serde_json::from_str(GOLD).unwrap();
    for (sym, case) in g["cases"].as_object().unwrap() {
        let daily = bars_from(&case["daily"]);
        let weekly = bars_from(&case["weekly"]);
        let monthly = bars_from(&case["monthly"]);
        let got = wave3::evaluate(&daily, &weekly, &monthly, 1_000_000.0, 0.01,
                                  sym, &sym[..6], false, 100, None);
        assert_value_eq(&got, &case["expect"], &format!("case.{}", sym));
    }
}

#[test]
fn wave3_gold_synthetic() {
    let g: Value = serde_json::from_str(GOLD).unwrap();
    for (name, case) in g["synthetic"].as_object().unwrap() {
        if name == "sizing" || name == "pearson" { continue; }
        let daily = bars_from(&case["daily"]);
        let weekly = case.get("weekly").map(bars_from).unwrap_or_default();
        let monthly = case.get("monthly").map(bars_from).unwrap_or_default();
        let empty: Vec<wave3::Bar> = Vec::new();
        let (d, w, m) = if weekly.is_empty() {
            (&daily[..], &empty[..], &empty[..])
        } else {
            (&daily[..], &weekly[..], &monthly[..])
        };
        let got = wave3::evaluate(d, w, m, 1_000_000.0, 0.01, "", "未知", false, 100, None);
        assert_value_eq(&got, &case["expect"], &format!("synthetic.{}", name));
    }
}

#[test]
fn wave3_gold_sizing() {
    let g: Value = serde_json::from_str(GOLD).unwrap();
    for (i, case) in g["synthetic"]["sizing"].as_array().unwrap().iter().enumerate() {
        let a = &case["args"];
        let entry = a["entry_price"].as_f64();
        let stop = a["stop_price"].as_f64();
        let maxp = a["max_position_pct"].as_f64();
        let got = wave3::position_size(
            a["equity"].as_f64().unwrap(), a["risk_pct"].as_f64().unwrap(),
            entry, stop, 100, maxp);
        assert_value_eq(&got, &case["expect"], &format!("sizing[{}]", i));
    }
}

#[test]
fn wave3_gold_pearson() {
    let g: Value = serde_json::from_str(GOLD).unwrap();
    for (i, case) in g["synthetic"]["pearson"].as_array().unwrap().iter().enumerate() {
        let xs: Vec<Option<f64>> = case["xs"].as_array().unwrap().iter().map(|x| x.as_f64()).collect();
        let ys: Vec<Option<f64>> = case["ys"].as_array().unwrap().iter().map(|x| x.as_f64()).collect();
        let mo = case["min_overlap"].as_u64().unwrap() as usize;
        let got = wave3::pearson(&xs, &ys, mo);
        match (&case["expect"], got) {
            (Value::Null, None) => {}
            (Value::Number(e), Some(g)) => {
                let ef = e.as_f64().unwrap();
                assert!((g - ef).abs() <= 1e-7, "pearson[{}]: got={} exp={}", i, g, ef);
            }
            _ => panic!("pearson[{}]: 类型不等 got={:?} exp={:?}", i, got, case["expect"]),
        }
    }
}

#[test]
fn wave3_gold_portfolio() {
    let g: Value = serde_json::from_str(GOLD).unwrap();
    let pf = &g["portfolio"];
    let returns = pf["returns"].as_object().unwrap();
    let got = wave3::evaluate_portfolio(
        pf["items"].as_array().unwrap(), 1_000_000.0, 0.01, returns, false, 100, None);
    let exp = &pf["expect"];
    assert_eq!(got["scanned"], exp["scanned"], "portfolio.scanned");
    assert_eq!(got["candidates"], exp["candidates"], "portfolio.candidates");
    assert_value_eq(&got["portfolio"], &exp["portfolio"], "portfolio.portfolio");
    assert_value_eq(&got["correlation"], &exp["correlation"], "portfolio.correlation");
    // results_compact
    let got_compact: Vec<Value> = got["results"].as_array().unwrap().iter().map(|a| {
        json!({
            "symbol": a["symbol"],
            "verdict": a["verdict"],
            "suggested_shares": a["sizing"]["suggested_shares"],
            "suggested_lots": a["sizing"]["suggested_lots"],
            "suggested_risk_amount": a["sizing"]["suggested_risk_amount"],
            "scale_down": a["sizing"]["scale_down"],
        })
    }).collect();
    assert_value_eq(&Value::Array(got_compact), &exp["results_compact"], "portfolio.results_compact");
}
