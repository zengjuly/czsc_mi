//! W242 阶段2 对拍：生产编排入口 analyze_bars 与 W241 金标（Python 现跑口径）逐字段对齐。
//! 证明「裸K线 → 评分结果」已固化为可复用 API，而非散落在测试里的编排逻辑。
use mystery_core::native_analyze::{analyze_bars, AnalyzeInput, DailyBar, IndexSeries};

const FIXTURE: &str = include_str!("fixtures/w241_gold.json");

#[test]
fn native_analyze_matches_python_live_gold() {
    let fx: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    let bars = &fx["bars"];
    let idx = &fx["idx"];
    let gold = &fx["gold"];
    let idx_close: Vec<f64> = idx.as_array().unwrap().iter()
        .map(|r| r["close"].as_f64().unwrap_or(0.0)).collect();
    let idx_vol: Vec<f64> = idx.as_array().unwrap().iter()
        .map(|r| r["volume"].as_f64().unwrap_or(0.0)).collect();

    let mut fails = Vec::new();
    for sym in ["600312.SH", "300436.SZ", "920839.BJ"] {
        let arr = bars[sym].as_array().unwrap();
        let daily: Vec<DailyBar> = arr.iter().map(|r| DailyBar {
            date: r["date"].as_str().unwrap_or("").to_string(),
            close: r["close"].as_f64().unwrap_or(0.0),
            high: r["high"].as_f64().unwrap_or(0.0),
            low: r["low"].as_f64().unwrap_or(0.0),
            volume: r["volume"].as_f64().unwrap_or(0.0),
            amount: r["amount"].as_f64().unwrap_or(0.0),
            turnover: r["turn"].as_f64().unwrap_or(0.0),
        }).collect();

        let r = analyze_bars(&AnalyzeInput {
            bars: daily,
            index: IndexSeries { close: idx_close.clone(), volume: idx_vol.clone() },
            industry_score: 0.0,
            industry_up: None,
        });

        let gs = gold[sym]["score"].as_f64().unwrap_or(0.0);
        let gres = gold[sym]["res"].as_f64().unwrap_or(0.0);
        let gy = gold[sym]["year"].as_bool().unwrap_or(false);
        let gmw = gold[sym]["mw"].as_bool().unwrap_or(false);
        println!("{}: analyze_bars score={} res={} trend={} year={} mw={} | gold score={} res={}",
            sym, r.final_score, r.resonance.score, r.market.trend, r.basic_passed, r.main_wave,
            gs, gres);
        let checks = [
            ("score", r.final_score, gs),
            ("res", r.resonance.score, gres),
            ("year", if r.basic_passed {1.0} else {0.0}, if gy {1.0} else {0.0}),
            ("mw", if r.main_wave {1.0} else {0.0}, if gmw {1.0} else {0.0}),
        ];
        for (name, got, exp) in checks {
            if (got - exp).abs() > 1e-6 {
                fails.push(format!("{}/{}: got={} exp={}", sym, name, got, exp));
            }
        }
    }
    assert!(fails.is_empty(), "analyze_bars 对拍失败:\n{}", fails.join("\n"));
}
