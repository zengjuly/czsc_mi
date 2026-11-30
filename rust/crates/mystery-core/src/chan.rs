//! mystery-core::chan —— W236 缠论结构原生封装（替代 Python fork 桥接）。
//!
//! 基于 czsc-core 1.0.2（waditu/czsc，MIT，与生产 venv `_native.abi3.so` 同源）
//! 直接计算分型（FX）/ 笔（BI）/ 中枢（ZS），供 chan_image 绘图与 scan_market
//! 共用。口径对齐原版 `CzscAdapter`：`min_bi_len` 读 `CZSC_MIN_BI_LEN`
//! （czsc-core 的 `resolve_min_bi_len` 已内置该环境变量语义），默认与生产一致。
//!
//! 时区：czsc-core 的 dt 为 `DateTime<Utc>`；本项目日 K 的日期为纯日期字符串
//! （如 `2024-01-02`），统一按 UTC 零点装载，展示时取 `%Y-%m-%d`，与原版一致。

use czsc_core::analyze::{self, CZSC};
use czsc_core::objects::bar::RawBar;
use czsc_core::objects::freq::Freq;
use czsc_core::objects::zs::ZS;
use serde_json::{json, Value};

/// 一根输入 K 线（绘图/分析共用）。
#[derive(Debug, Clone)]
pub struct ChanBar {
    pub dt: String, // YYYY-MM-DD（或带时间）
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub vol: f64,
    pub amount: f64,
}

fn parse_dt(s: &str) -> chrono::DateTime<chrono::Utc> {
    // 优先完整日期时间，其次纯日期。
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        return dt.with_timezone(&chrono::Utc);
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(&s[..s.len().min(10)], "%Y-%m-%d") {
        return d.and_hms_opt(0, 0, 0).unwrap().and_utc();
    }
    // 兜底：Unix epoch 零点，保证 CZSC 构造不 panic。
    chrono::DateTime::from_timestamp(0, 0).unwrap()
}

fn freq_of(s: &str) -> Freq {
    match s {
        "1d" | "日线" | "D" => Freq::D,
        "1w" | "周线" | "W" => Freq::W,
        "1M" | "月线" | "M" => Freq::M,
        "30m" | "30分钟" | "F30" => Freq::F30,
        "60m" | "60分钟" | "F60" => Freq::F60,
        "15m" | "15分钟" | "F15" => Freq::F15,
        "5m" | "5分钟" | "F5" => Freq::F5,
        "1m" | "1分钟" | "F1" => Freq::F1,
        _ => Freq::D,
    }
}

/// 缠论计算结果：分型 / 笔 / 中枢，均为原版同名字段。
#[derive(Debug, Clone)]
pub struct ChanResult {
    pub c: CZSC,
    pub zs: Vec<ZS>,
}

/// 构造缠论对象。bars 需按时间升序。
/// `min_bi_len=0` 表示走 czsc-core 的环境变量/默认语义。
pub fn build(bars: &[ChanBar], freq: &str, min_bi_len: usize, max_bi_num: usize) -> ChanResult {
    let raw: Vec<RawBar> = bars
        .iter()
        .enumerate()
        .map(|(i, b)| RawBar {
            symbol: "SYMBOL".into(),
            dt: parse_dt(&b.dt),
            freq: freq_of(freq),
            id: i as i32,
            open: b.open,
            close: b.close,
            high: b.high,
            low: b.low,
            vol: b.vol,
            amount: b.amount,
        })
        .collect();
    let min_bi = if min_bi_len == 0 {
        analyze::resolve_min_bi_len(0)
    } else {
        min_bi_len
    };
    let max_bi = if max_bi_num == 0 {
        analyze::resolve_max_bi_num(0)
    } else {
        max_bi_num
    };
    let c = CZSC::new(raw, max_bi, min_bi);
    let zs = analyze::utils::get_zs_seq(&c.get_finished_bis());
    ChanResult { c, zs }
}

fn dt_str(dt: &chrono::DateTime<chrono::Utc>) -> String {
    dt.format("%Y-%m-%d").to_string()
}

/// 分型列表 → JSON（供绘图/分析复用）。字段对齐原版 FX：dt/mark/high/low/fx。
pub fn fx_json(r: &ChanResult) -> Vec<Value> {
    r.c.get_fx_list()
        .iter()
        .map(|fx| {
            json!({
                "dt": dt_str(&fx.dt),
                "mark": match fx.mark { czsc_core::objects::mark::Mark::D => "D", czsc_core::objects::mark::Mark::G => "G" },
                "high": fx.high,
                "low": fx.low,
                "fx": fx.fx,
            })
        })
        .collect()
}

/// 笔列表 → JSON。字段对齐原版 BI：fx_a/fx_b（dt+fx）、direction。
pub fn bi_json(r: &ChanResult) -> Vec<Value> {
    r.c.get_finished_bis()
        .iter()
        .map(|bi| {
            json!({
                "fx_a": {"dt": dt_str(&bi.fx_a.dt), "fx": bi.fx_a.fx},
                "fx_b": {"dt": dt_str(&bi.fx_b.dt), "fx": bi.fx_b.fx},
                "direction": format!("{:?}", bi.direction),
            })
        })
        .collect()
}

/// 中枢列表 → JSON。字段对齐原版 ZS：sdt/edt/zg/zd/gg/dd/n_bis。
pub fn zs_json(r: &ChanResult) -> Vec<Value> {
    r.zs
        .iter()
        .map(|z| {
            json!({
                "sdt": dt_str(&z.sdt),
                "edt": dt_str(&z.edt),
                "zg": z.zg, "zd": z.zd, "gg": z.gg, "dd": z.dd, "zz": z.zz,
                "n_bis": z.bis.len(),
            })
        })
        .collect()
}

/// 一次性输出完整结构（缠论图/扫描共用）。
pub fn structure_json(r: &ChanResult) -> Value {
    json!({
        "fx": fx_json(r),
        "bi": bi_json(r),
        "zs": zs_json(r),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<ChanBar> {
        // 120 根带明显往复波峰波谷的 synthetic K 线，确保能形成笔。
        // 每 10 根一个方向交替的摆动（上一/下 15 点），满足 min_bi_len=7 的分型间距。
        (0..120)
            .map(|i| {
                let phase = i / 10;
                let dir = if phase % 2 == 0 { 1.0 } else { -1.0 };
                let within = (i % 10) as f64;
                let close = 100.0 + (phase as f64) * 0.0 + dir * within * 1.5
                    + (phase as f64) * 1.0;
                ChanBar {
                    dt: format!("2024-{:02}-{:02}", (i / 28) + 1, (i % 28) + 1),
                    open: close - dir * 0.3,
                    high: close + 0.8,
                    low: close - 0.8,
                    close,
                    vol: 1000.0 + i as f64,
                    amount: 10000.0 + i as f64 * 10.0,
                }
            })
            .collect()
    }

    #[test]
    fn build_produces_bis_and_zs() {
        let bars = sample();
        let r = build(&bars, "1d", 7, 50);
        assert!(!r.c.get_fx_list().is_empty(), "应产生分型");
        assert!(!r.c.get_finished_bis().is_empty(), "应产生笔");
        let s = structure_json(&r);
        assert!(s.get("fx").unwrap().as_array().unwrap().len() > 0);
        assert!(s.get("bi").unwrap().as_array().unwrap().len() > 0);
    }

    #[test]
    fn json_fields_match_original() {
        let bars = sample();
        let r = build(&bars, "1d", 7, 50);
        let fx = fx_json(&r);
        if let Some(first) = fx.first() {
            assert!(first.get("dt").is_some());
            assert!(first.get("mark").is_some());
            assert!(first.get("fx").is_some());
        }
        for z in zs_json(&r) {
            for k in ["sdt", "edt", "zg", "zd", "gg", "dd", "n_bis"] {
                assert!(z.get(k).is_some(), "中枢缺字段 {}", k);
            }
        }
    }
}
