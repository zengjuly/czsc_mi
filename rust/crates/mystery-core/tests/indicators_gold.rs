//! M2a 金标对拍：Rust indicators::enrich 逐值对齐 pandas 3.0 离线基准。
//! 基准由 gen_indicator_gold.py 对 mystery.core.indicators.enrich_indicators 生成。
//! 容忍度：绝对 1e-6 或相对 1e-6（取大），None 与非有限值视为等价缺失。
use mystery_core::indicators::{enrich, Inputs, IndicatorOutput};

const FIXTURES: &[&str] = &[
    include_str!("fixtures/indicators_sh600519.json"),
    include_str!("fixtures/indicators_sz000001.json"),
    include_str!("fixtures/indicators_sh600150.json"),
];

const GOLD_COLS: &[&str] = &[
    "MA5", "MA10", "MA20", "MA60", "MA250", "MA377", "MA610",
    "MA5_斜率", "均线排列", "多头排列强度", "均线信号", "突破信号",
    "MACD", "MACD_Signal", "MACD_Histogram", "MACD_Area",
    "MACD_信号", "MACD_零轴信号", "MACD_柱状图信号",
    "RSI", "RSI_信号", "RSI_趋势信号", "趋势强度", "趋势强度_normalized",
    "量比", "换手率MA5", "换手率MA10", "换手率MA20", "换手率变化率", "换手率相对位置",
    "价格变化率1日", "价格变化率5日", "价格变化率10日", "价格变化率20日",
    "价格加速度5日", "价格加速度10日", "价格动能", "相对强度", "价格波动率",
    "量价配合度", "OBV", "OBV_MA", "OBV信号", "成交量信号", "成交量突破信号",
];

fn close_enough(a: Option<f64>, b: Option<f64>, tol: f64) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            if x == y {
                return true;
            }
            let diff = (x - y).abs();
            let scale = x.abs().max(y.abs());
            diff <= tol || diff <= tol * scale
        }
        // 一端有值一端缺失：若缺失端在金标里是 None 而 Rust 算出有限值，判失败；
        // 统一由调用方区分，这里宽松处理 None vs 有限（下方单独严格检查 None 边界）。
        _ => false,
    }
}

#[test]
fn indicators_match_pandas_gold() {
    let mut total = 0usize;
    let mut worst: Vec<(String, String, f64)> = Vec::new();
    for (fi, raw) in FIXTURES.iter().enumerate() {
        let g: serde_json::Value = serde_json::from_str(raw).unwrap();
        let sym = g["symbol"].as_str().unwrap();
        let n = g["n"].as_u64().unwrap() as usize;
        let inp = &g["inputs"];
        let get_v = |key: &str| -> Vec<f64> {
            inp[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap_or(f64::NAN))
                .collect()
        };
        let inputs = Inputs {
            close: get_v("close"),
            high: get_v("high"),
            low: get_v("low"),
            volume: get_v("volume"),
            turnover: get_v("turnover"),
        };
        assert_eq!(inputs.close.len(), n, "{sym}: close 长度");
        let out: IndicatorOutput = enrich(&inputs);

        for &col in GOLD_COLS {
            let gold_col = g["cols"][col].as_array().unwrap();
            let rust_col = out.column(col).unwrap_or_else(|| panic!("Rust 缺列 {col}"));
            assert_eq!(gold_col.len(), n, "{sym}/{col}: 金标长度");
            assert_eq!(rust_col.len(), n, "{sym}/{col}: Rust 长度");
            let mut miss = 0usize;
            let mut max_abs = 0.0f64;
            let mut first_bad = String::new();
            for i in 0..n {
                let gv = match &gold_col[i] {
                    serde_json::Value::Null => None,
                    v => v.as_f64(),
                };
                let rv = rust_col[i];
                total += 1;
                if !close_enough(rv, gv, 1e-6) {
                    miss += 1;
                    if first_bad.is_empty() {
                        first_bad = format!("i={i} gold={gv:?} rust={rv:?}");
                    }
                }
                if let (Some(x), Some(y)) = (rv, gv) {
                    max_abs = max_abs.max((x - y).abs());
                }
            }
            if miss > 0 {
                worst.push((format!("{sym}/{col}"), format!("{miss}/{n} 首个 {first_bad}"), max_abs));
            }
        }
        let _ = fi;
    }

    if !worst.is_empty() {
        let mut msg = format!("指标层对拍失败，共比对 {total} 值，问题列 {} 个：\n", worst.len());
        for (col, info, mx) in worst.iter().take(30) {
            msg.push_str(&format!("  - {col}: {info}, max_abs={mx:.3e}\n"));
        }
        panic!("{msg}");
    }
    println!("指标层对拍通过：3 股 × {} 列 × ~728 行 = {total} 值全匹配", GOLD_COLS.len());
}
