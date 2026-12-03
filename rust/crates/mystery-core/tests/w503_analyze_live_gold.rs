//! W503：analyze_live 原生现算金标结构契约测试。
//!
//! 金标由生产 `analyze_live_panel.py::cmd_analyze` 现算产出（5 股 × 21 顶层字段），
//! O3 实测原生 `live_payload_for_analyze` 的核心计算字段（mystery 9 区 /
//! chan / candlestick / score 引擎 / turnover_20）与金标对齐。
//! 本测试在 CI 离线校验金标 fixture 的解析与结构完整性，
//! 防止 fixture 损坏或字段契约漂移。逐字段对拍脚本见 scripts/_verify/diff_w503.py。

#[test]
fn w503_analyze_live_gold_structure() {
    let raw = include_str!("fixtures/w503_analyze_live_gold.json");
    let gold: serde_json::Value = serde_json::from_str(raw)
        .expect("W503 金标 fixture 必须是合法 JSON");
    let obj = gold.as_object().expect("金标顶层必须是 object");
    assert_eq!(obj.len(), 5, "金标应含 5 只标的");

    let expect_symbols = ["600312.SH", "300436.SZ", "600519.SH", "000690.SZ", "920839.BJ"];
    let core_top = ["symbol", "name", "score", "advice", "mystery", "chan",
                    "candlestick", "sector", "financial", "macd", "accumulation",
                    "turnover_20", "above_5w", "trade_date", "bars_fingerprint"];

    for sym in expect_symbols {
        let p = obj.get(sym).unwrap_or_else(|| panic!("金标缺少 {}", sym));
        assert!(p.get("score").is_some(), "{} 缺 score", sym);
        assert!(p.get("mystery").and_then(|v| v.as_object()).is_some(), "{} 缺 mystery 区", sym);
        assert!(p.get("chan").and_then(|v| v.as_object()).is_some(), "{} 缺 chan 区", sym);
        assert!(p.get("candlestick").and_then(|v| v.as_object()).is_some(), "{} 缺 candlestick 区", sym);
        assert!(p.get("accumulation").and_then(|v| v.as_object()).is_some(), "{} 缺 accumulation", sym);
        // 顶层契约字段至少覆盖大部分（金标可能无 symbol/name 等个别展示字段）
        let present = core_top.iter().filter(|k| p.get(**k).is_some()).count();
        assert!(present >= 10, "{} 核心顶层字段覆盖不足: {}/{}", sym, present, core_top.len());
    }
}
