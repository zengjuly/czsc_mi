//! W501：wave3 组合引擎编排层对拍（按扫描池重算）。
//! 金标由生产 Python `mystery.services.wave3_scan.attach_wave3_to_results`
//! 真实函数生成，两份：
//!   - sector_gold：17 只板块池（candidates=0，scale_down=1）——验证空候选回填
//!   - candidates_gold：16 只真实候选池（15 候选，scale_down=0.7089）——验证多候选缩放
//! 逐字段严格断言（数值 1e-7 相对容差，字符串/布尔精确）。
use mystery_core::wave3;
use serde_json::{json, Value};

const SECTOR_GOLD: &str = include_str!("fixtures/w501_wave3_sector_gold.json");
const CAND_GOLD: &str = include_str!("fixtures/w501_wave3_candidates_gold.json");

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
            // 金标对象逐键比对（允许 got 有金标没有的键，但金标的键必须全在 got）
            for (k, y) in b {
                let x = a.get(k).unwrap_or_else(|| panic!("{}: 缺键 {}", path, k));
                assert_value_eq(x, y, &format!("{}.{}", path, k));
            }
        }
        _ => panic!("{}: 类型不等 got={:?} exp={:?}", path, got, exp),
    }
}

fn run_gold(raw: &str, tag: &str) {
    let g: Value = serde_json::from_str(raw).unwrap();
    let equity = g["equity"].as_f64().unwrap_or(1_000_000.0);
    let risk_pct = g["risk_pct"].as_f64().unwrap_or(0.01);
    let exp = &g["expect"];
    // rows：只喂 symbol/name/daily（编排层内部 resample 周/月）
    let rows: Vec<Value> = g["items"].as_array().unwrap().iter().map(|it| json!({
        "symbol": it["symbol"], "name": it["name"], "daily": it["daily"],
    })).collect();
    // pool_meta：从金标 summary 取编排元数据键
    let es = &exp["summary"];
    let pool_meta = json!({
        "enabled": es["enabled"], "strict": es["strict"],
        "requested": es["requested"], "loaded": es["loaded"],
        "failed": es["failed"], "auto_limited": es["auto_limited"],
        "cap_reason": es["cap_reason"], "cap": es["cap"],
        "pool_size": es["pool_size"],
    });
    let got = wave3::evaluate_portfolio_from_rows(&rows, equity, risk_pct, false, &pool_meta);
    assert_value_eq(&got["summary"], &exp["summary"], &format!("{}.summary", tag));
    assert_value_eq(&got["compacts"], &exp["compacts"], &format!("{}.compacts", tag));
    println!("{} OK: summary.scanned={} candidates={} portfolio_risk={} scale_down={}",
             tag, got["summary"]["scanned"], got["summary"]["candidates"],
             got["summary"]["portfolio_risk"], got["summary"]["scale_down"]);
}

#[test]
fn w501_sector_pool_gold() {
    run_gold(SECTOR_GOLD, "sector");
}

#[test]
fn w501_candidates_pool_gold() {
    run_gold(CAND_GOLD, "candidates");
}

#[test]
fn w501_compact_field_shape() {
    // compact 必含 17 字段（Python _wave3_compact 口径）
    let a = json!({
        "verdict": "候选", "verdict_reason": "ok",
        "positions": {"位置摘要": "月线高位/周线高位/日线高位", "共振": "三周期同向向上",
            "趋势允许": true, "月线": {"位置": "高位"}, "周线": {"位置": "高位"}, "日线": {"位置": "高位"}},
        "wave": {"phase": "第三浪主升", "entry_price": 10.0, "stop_price": 9.0},
        "sizing": {"suggested_lots": 10, "suggested_shares": 1000,
            "suggested_risk_amount": 1000.0, "scale_down": 0.5},
        "rules": {"hard_pass": 7, "hard_total": 7, "rule_quality": 100.0, "failed_hard": []},
        "workflow": {"stage": 9, "stage_name": "跟随趋势持有"},
    });
    let c = wave3::compact(&a);
    let keys = ["verdict", "phase", "position", "resonance", "trend_ok", "zone",
                "stage", "stage_name", "hard", "quality", "failed_hard", "entry",
                "stop", "lots", "shares", "risk_amount", "scale_down", "reason"];
    for k in keys { assert!(c.get(k).is_some(), "compact 缺字段 {}", k); }
    assert_eq!(c["hard"], "7/7");
}
