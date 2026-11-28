//! M2c 展示型规则对拍：多周期因子 / 换手标签 / VAP-ATR 平台。
//! 读取 Python 真实函数生成的 display_*.json，逐字段对齐。
use mystery_core::display::*;

fn arr(v: &serde_json::Value, k: &str) -> Vec<f64> {
    v[k].as_array().unwrap().iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect()
}

fn close_enough(a: f64, b: f64, tol: f64) -> bool {
    if a == b { return true; }
    let scale = a.abs().max(b.abs()).max(1.0);
    (a - b).abs() <= tol * scale
}

#[test]
fn display_gold_all_symbols() {
    let cases = [
        ("sz000001", include_str!("fixtures/display_sz000001.json")),
        ("sh600519", include_str!("fixtures/display_sh600519.json")),
        ("sh600150", include_str!("fixtures/display_sh600150.json")),
    ];
    for (sym, raw) in cases {
        let g: serde_json::Value = serde_json::from_str(raw).unwrap();
        let inp = &g["inputs"];
        let exp = &g["expect"];
        let d = &inp["daily"];

        // ---- 多周期因子 ----
        let monthly = arr(&inp["monthly"], "close");
        let weekly = arr(&inp["weekly"], "close");
        let daily_c = arr(d, "close");
        let mpd = compute_multi_period_factor(Some(&daily_c), Some(&weekly), Some(&monthly));

        let em = &exp["mpd"];
        assert_eq!(mpd.month_trend, em["月线方向"].as_str().unwrap(), "{sym} 月线方向");
        assert_eq!(mpd.week_trend, em["周线方向"].as_str().unwrap(), "{sym} 周线方向");
        assert_eq!(mpd.day_trend, em["日线方向"].as_str().unwrap(), "{sym} 日线方向");
        assert!(close_enough(mpd.month_slope, em["月线斜率%"].as_f64().unwrap(), 1e-9), "{sym} 月线斜率");
        assert!(close_enough(mpd.week_slope, em["周线斜率%"].as_f64().unwrap(), 1e-9), "{sym} 周线斜率");
        assert!(close_enough(mpd.day_slope, em["日线斜率%"].as_f64().unwrap(), 1e-9), "{sym} 日线斜率");
        assert!(close_enough(mpd.baseline, em["基线权重"].as_f64().unwrap(), 1e-9), "{sym} 基线权重");
        assert!(close_enough(mpd.bonus, em["同向共振加分"].as_f64().unwrap(), 1e-9), "{sym} 同向加分");
        assert!(close_enough(mpd.penalty, em["逆势降权"].as_f64().unwrap(), 1e-9), "{sym} 逆势降权");
        assert_eq!(mpd.complete, em["数据完整"].as_bool().unwrap(), "{sym} 数据完整");
        let notes_sw: Vec<&str> = em["因子说明"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        assert_eq!(mpd.notes, notes_sw, "{sym} 因子说明");

        // apply_factor
        assert!(close_enough(apply_factor(49.0, &mpd), exp["mpd_applied_49"].as_f64().unwrap(), 1e-9), "{sym} applied49");
        assert!(close_enough(apply_factor(0.0, &mpd), exp["mpd_applied_0"].as_f64().unwrap(), 1e-9), "{sym} applied0");

        // ---- 换手标签 ----
        let turn20 = inp["turn20"].as_f64();
        assert_eq!(turnover_tag(turn20), exp["turnover_tag"].as_str().unwrap(), "{sym} 换手标签");
        let yl = inp["yearline_pass"].as_bool();
        let mb = inp["main_bull"].as_bool();
        assert_eq!(style_tag(turn20, yl, mb), exp["style_tag"].as_str().unwrap(), "{sym} 风格标签");

        // ---- VAP-ATR 平台 ----
        let bars = DailyBars {
            close: daily_c.clone(), open: arr(d, "open"), high: arr(d, "high"),
            low: arr(d, "low"), volume: arr(d, "volume"), turnover: arr(d, "turnover"),
        };
        let plat = analyze_platform(&bars, sym);
        let ep = &exp["platform"];
        assert_eq!(plat.poc.map(|x| (x * 100.0).round() / 100.0), ep["POC"].as_f64().map(|x| (x * 100.0).round() / 100.0), "{sym} POC");
        assert_eq!(plat.upper.map(|x| (x * 100.0).round() / 100.0), ep["自适应上轨"].as_f64().map(|x| (x * 100.0).round() / 100.0), "{sym} 上轨");
        assert_eq!(plat.lower.map(|x| (x * 100.0).round() / 100.0), ep["自适应下轨"].as_f64().map(|x| (x * 100.0).round() / 100.0), "{sym} 下轨");
        assert_eq!(plat.atr.map(|x| (x * 10000.0).round() / 10000.0), ep["ATR"].as_f64().map(|x| (x * 10000.0).round() / 10000.0), "{sym} ATR");
        assert_eq!(plat.breakout, ep["突破信号"].as_bool().unwrap(), "{sym} 突破信号");
        let eperiod = &ep["自适应周期"];
        assert_eq!(plat.adaptive_n as u64, eperiod["adaptive_n"].as_u64().unwrap(), "{sym} adaptive_n");
        assert_eq!(plat.atr_m as u64, eperiod["atr_m"].as_u64().unwrap(), "{sym} atr_m");
        assert!(close_enough(plat.k, eperiod["k"].as_f64().unwrap(), 1e-9), "{sym} k");

        // ---- 阶段识别 ----
        let stage = analyze_stage(&bars, sym);
        let es = &exp["stage"];
        assert_eq!(stage.stage, es["stage"].as_str().unwrap(), "{sym} stage");
        assert!(close_enough(stage.confidence, es["stage_confidence"].as_f64().unwrap(), 1e-9), "{sym} stage置信度");
        let emt = &es["metrics"];
        macro_rules! chk_metric {
            ($field:ident, $key:literal) => {
                match (stage.$field, emt[$key].as_f64()) {
                    (Some(a), Some(b)) => assert!(close_enough(a, b, 1e-4), "{sym} {}: {} vs {}", $key, a, b),
                    (None, None) => {},
                    _ => panic!("{sym} {}: {:?} vs {:?}", $key, stage.$field, emt[$key]),
                }
            };
        }
        chk_metric!(price_trend_20, "price_trend_20");
        chk_metric!(price_trend_5, "price_trend_5");
        chk_metric!(price_trend_60, "price_trend_60");
        chk_metric!(vol_trend, "vol_trend");
        chk_metric!(amplitude_20, "amplitude_20");
        chk_metric!(poc_now, "poc_now");
        chk_metric!(poc_slope_20, "poc_slope_20");
        chk_metric!(poc_slope_60, "poc_slope_60");
        assert_eq!(stage.near_top, emt["near_top"].as_bool().unwrap(), "{sym} near_top");
        assert_eq!(stage.near_bottom, emt["near_bottom"].as_bool().unwrap(), "{sym} near_bottom");

        println!("{sym}: mpd基线={} 同向={} | 平台POC={:?} 上轨={:?} 突破={} | 阶段={}({}) | 标签={}/{} OK",
            mpd.baseline, mpd.bonus, plat.poc, plat.upper, plat.breakout,
            stage.stage, stage.confidence, turnover_tag(turn20), style_tag(turn20, yl, mb));
    }
}
