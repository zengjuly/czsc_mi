//! M2b 金标对拍：Rust scoring::evaluate 逐字段对齐 Python 真实评分链输出。
//! 基准由 gen_score_gold.py 调用 MysteryLogic/resonance/scorer 生成。
use mystery_core::scoring::{evaluate, ScoreInputs};

const FIXTURES: &[&str] = &[
    include_str!("fixtures/score_sh600519.json"),
    include_str!("fixtures/score_sz000001.json"),
    include_str!("fixtures/score_sh600150.json"),
];

fn arr_f64(v: &serde_json::Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()
}
fn arr_opt(v: &serde_json::Value) -> Vec<Option<f64>> {
    v.as_array().unwrap().iter().map(|x| x.as_f64()).collect()
}

fn close(a: Option<f64>, b: Option<f64>, tol: f64) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => (x - y).abs() <= tol,
        _ => false,
    }
}

#[test]
fn score_chain_matches_python_gold() {
    let mut errors: Vec<String> = Vec::new();
    for raw in FIXTURES {
        let g: serde_json::Value = serde_json::from_str(raw).unwrap();
        let sym = g["symbol"].as_str().unwrap();
        let inp = &g["inputs"];
        let expect = &g["expect"];

        let inputs = ScoreInputs {
            close: arr_f64(&inp["close"]),
            volume: arr_f64(&inp["volume"]),
            amount: arr_f64(&inp["amount"]),
            turnover: arr_f64(&inp["turnover"]),
            ma5: arr_opt(&inp["MA5"]),
            ma10: arr_opt(&inp["MA10"]),
            ma20: arr_opt(&inp["MA20"]),
            ma60: arr_opt(&inp["MA60"]),
            ma250: arr_opt(&inp["MA250"]),
            arrangement: arr_opt(&inp["arrangement"]),
            index_close: arr_f64(&inp["index_close"]),
            weekly_close: arr_f64(&inp["weekly_close"]),
            industry_score: inp["industry_score"].as_f64().unwrap(),
            industry_up: inp["industry_up"].as_bool(),
        };
        let r = evaluate(&inputs);

        // 布尔/枚举字段严格比对
        let chk = |name: &str, got: bool, exp: bool, errors: &mut Vec<String>| {
            if got != exp { errors.push(format!("{sym}/{name}: got={got} exp={exp}")); }
        };
        chk("basic_passed", r.basic_passed, expect["basic_passed"].as_bool().unwrap(), &mut errors);
        chk("basic.close>MA250", r.basic.close_gt_ma250, expect["basic_checks"]["收盘价>MA250"].as_bool().unwrap(), &mut errors);
        chk("basic.close>MA60", r.basic.close_gt_ma60, expect["basic_checks"]["收盘价>MA60"].as_bool().unwrap(), &mut errors);
        chk("basic.ma_bull", r.basic.ma_bull, expect["basic_checks"]["均线多头排列"].as_bool().unwrap(), &mut errors);
        chk("basic.ma5>MA250", r.basic.ma5_gt_ma250, expect["basic_checks"]["MA5>MA250"].as_bool().unwrap(), &mut errors);
        chk("basic.ma10>MA250", r.basic.ma10_gt_ma250, expect["basic_checks"]["MA10>MA250"].as_bool().unwrap(), &mut errors);
        chk("basic.ma20>MA250", r.basic.ma20_gt_ma250, expect["basic_checks"]["MA20>MA250"].as_bool().unwrap(), &mut errors);
        chk("basic.ma60>MA250", r.basic.ma60_gt_ma250, expect["basic_checks"]["MA60>MA250"].as_bool().unwrap(), &mut errors);
        chk("capital.active", r.capital.active, expect["capital_active"].as_bool().unwrap(), &mut errors);
        chk("week_anchor", r.week_anchor, expect["week_anchor"].as_bool().unwrap(), &mut errors);
        chk("po5_fan5", r.po5_fan5, expect["po5_fan5"].as_bool().unwrap(), &mut errors);
        chk("main_wave", r.main_wave, expect["main_wave"].as_bool().unwrap(), &mut errors);
        chk("res_true", r.resonance.is_true, expect["res_true"].as_bool().unwrap(), &mut errors);
        chk("res_三级", r.resonance.third_resonance, expect["res_三级"].as_bool().unwrap(), &mut errors);
        chk("res_个股严格腿", r.resonance.strict_stock, expect["res_个股严格腿"].as_bool().unwrap(), &mut errors);
        chk("signal_year", r.basic_passed, expect["signal_year"].as_bool().unwrap(), &mut errors);

        // 字符串字段
        let chkstr = |name: &str, got: &str, exp: &str, errors: &mut Vec<String>| {
            if got != exp { errors.push(format!("{sym}/{name}: got={got} exp={exp}")); }
        };
        chkstr("market_trend", &r.market.trend, expect["market_trend"].as_str().unwrap(), &mut errors);
        chkstr("market_position", &r.market.position, expect["market_position"].as_str().unwrap(), &mut errors);
        chkstr("res_level", &r.resonance.level, expect["res_level"].as_str().unwrap(), &mut errors);

        // 数值字段
        let chkval = |name: &str, got: Option<f64>, exp: Option<f64>, tol: f64, errors: &mut Vec<String>| {
            if !close(got, exp, tol) {
                errors.push(format!("{sym}/{name}: got={got:?} exp={exp:?}"));
            }
        };
        chkval("capital.score", Some(r.capital.score as f64), expect["capital_score"].as_f64(), 1e-9, &mut errors);
        chkval("capital.volume_ratio", Some(r.capital.volume_ratio), expect["capital_volume_ratio"].as_f64(), 1e-9, &mut errors);
        chkval("market.chg20", Some(r.market.chg20), expect["market_chg20"].as_f64(), 1e-9, &mut errors);
        chkval("market.strength", Some(r.market.strength), expect["market_strength"].as_f64(), 1e-6, &mut errors);
        chkval("res_score", Some(r.resonance.score), expect["res_score"].as_f64(), 1e-9, &mut errors);
        chkval("signal_score", Some(r.signal_score), expect["signal_score"].as_f64(), 1e-9, &mut errors);
        // 终态：Rust final_score 对齐 Python combine 与 gold
        chkval("final_score", Some(r.final_score), expect["final_score"].as_f64(), 1e-9, &mut errors);
        chkval("gold_score", Some(r.final_score), expect["gold_score"].as_f64(), 1e-9, &mut errors);
    }
    if !errors.is_empty() {
        panic!("评分链对拍失败 {} 项：\n{}", errors.len(), errors.join("\n"));
    }
    println!("评分链对拍通过：3 股 × (年线滤网/资金/大盘/主升浪/共振/综合评分) 全匹配");
}
