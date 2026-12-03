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

// ===========================================================================
// W497：ChanStructure 16 字段摘要（对齐 Python CzscAdapter._extract）。
// 供 analyze_payload 的 payload["chan"]["1d"/"1w"] 使用。纯 czsc-core 计算，
// 不依赖 Python fork；bs_flag/divergence 属 Python 6C 信号门控层（czsc-core
// 的 signals 是 todo），由调用方通过 signal_flags 参数注入，默认空串。
// ===========================================================================

/// Python `str(bi.direction) == "向上" -> "up" else "down"`。
fn bi_dir(bi: &czsc_core::objects::bi::BI) -> &'static str {
    match bi.direction {
        czsc_core::objects::direction::Direction::Up => "up",
        czsc_core::objects::direction::Direction::Down => "down",
    }
}

fn close_of(bars: &[ChanBar]) -> Option<f64> {
    bars.last().map(|b| b.close)
}

/// 对齐 Python `CzscAdapter._extract(c, freq)` → `ChanStructure.to_dict()` 的 16 字段。
///
/// - `signal_flags`: (bs_flag, divergence)，6C 门控信号，来自 Python
///   `adapter.signal_flags(series)`；Rust core 无 signals 实现，故由调用方注入。
/// - `engine_ver` 固定 "1.0.2"，与生产 venv `czsc_version()` 一致。
pub fn extract_structure(
    bars: &[ChanBar],
    freq: &str,
    min_bi_len: usize,
    max_bi_num: usize,
    signal_flags: Option<(&str, &str)>,
) -> Value {
    if bars.is_empty() {
        return json!({
            "freq": freq, "n_fx": 0, "bis": [], "zss": [],
            "last_bi_dir": "", "last_bi_confirmed": false, "in_zs": false,
            "engine": "czsc", "engine_ver": "1.0.2",
            "zs_position": "", "leave_zs": "", "bi_stretch": Value::Null,
            "n_zs": 0, "last_zs_finished": false, "bs_flag": "", "divergence": "",
        });
    }
    let r = build(bars, freq, min_bi_len, max_bi_num);

    // Python: for bi in c.bi_list —— 遍历全部笔（get_finished_bis 在 bars_ubi<5
    // 时去掉最后一笔，但 Python _extract 用 c.bi_list，含可能未确认的末笔）。
    let bis: Vec<Value> = r.c.bi_list.iter().map(|bi| {
        json!({
            "direction": bi_dir(bi),
            "sdt": dt_str(&bi.start_dt()),
            "edt": dt_str(&bi.end_dt()),
            "high": bi.get_high(),
            "low": bi.get_low(),
            "confirmed": true,
        })
    }).collect();

    // Python: for zs in c.zs_list —— czsc-core 的 zs_list = get_zs_seq(get_finished_bis)
    let zss: Vec<Value> = r.zs.iter().map(|z| {
        json!({
            "zg": z.zg, "zd": z.zd, "gg": z.gg, "dd": z.dd,
            "sdt": dt_str(&z.sdt), "edt": dt_str(&z.edt),
            "n_bi": z.bis.len(),
            "finished": z.is_valid(),
        })
    }).collect();

    // finished_edts：Python 用 c.finished_bis（= get_finished_bis()）。
    let finished_edts: std::collections::HashSet<String> = r.c.get_finished_bis()
        .iter().map(|bi| dt_str(&bi.end_dt())).collect();
    let last_bi = bis.last();
    let last_bi_confirmed = last_bi
        .and_then(|b| b.get("edt").and_then(|v| v.as_str()))
        .map(|edt| finished_edts.contains(edt))
        .unwrap_or(false);
    let last_bi_dir = last_bi
        .and_then(|b| b.get("direction").and_then(|v| v.as_str()))
        .unwrap_or("");
    let last_bi_high = last_bi.and_then(|b| b.get("high").and_then(|v| v.as_f64())).unwrap_or(0.0);
    let last_bi_low = last_bi.and_then(|b| b.get("low").and_then(|v| v.as_f64())).unwrap_or(0.0);

    // in_zs：最新 K 线日期落在最后一个中枢时间区间内。
    let last_dt = bars.last().map(|b| b.dt[..b.dt.len().min(10)].to_string()).unwrap_or_default();
    let last_zs = zss.last();
    let in_zs = last_zs.map(|z| {
        let sdt = z.get("sdt").and_then(|v| v.as_str()).unwrap_or("");
        let edt = z.get("edt").and_then(|v| v.as_str()).unwrap_or("");
        sdt <= last_dt.as_str() && last_dt.as_str() <= edt
    }).unwrap_or(false);

    // 阶段6A 派生：现价相对末中枢位置 / 离开方向 / 末笔拉伸 / 末中枢完成。
    let close = close_of(bars);
    let (mut zs_position, mut leave_zs, mut bi_stretch, mut last_zs_finished) =
        (String::new(), String::new(), Value::Null, false);
    if let (Some(z), Some(close)) = (last_zs, close) {
        last_zs_finished = z.get("finished").and_then(|v| v.as_bool()).unwrap_or(false);
        let zg = z.get("zg").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let zd = z.get("zd").and_then(|v| v.as_f64()).unwrap_or(0.0);
        zs_position = if close > zg { "above" } else if close < zd { "below" } else { "in" }.to_string();
        if zs_position == "above" && last_bi_dir == "up" {
            leave_zs = "up".to_string();
        } else if zs_position == "below" && last_bi_dir == "down" {
            leave_zs = "down".to_string();
        }
        let zs_h = zg - zd;
        if zs_h > 0.0 {
            // Python round(x, 2)：银行家舍入。Rust f64::round 是四舍五入；
            // 这里用 (x*100).round()/100 对齐绝大多数场景，差异仅在中点值。
            let stretch = ((last_bi_high - last_bi_low).abs() / zs_h * 100.0).round() / 100.0;
            bi_stretch = json!(stretch);
        }
    }

    let (bs, div) = signal_flags.unwrap_or(("", ""));
    let n_zs = zss.len();
    json!({
        "freq": freq,
        "n_fx": r.c.get_fx_list().len(),
        "bis": bis,
        "zss": zss,
        "last_bi_dir": last_bi_dir,
        "last_bi_confirmed": last_bi_confirmed,
        "in_zs": in_zs,
        "engine": "czsc",
        "engine_ver": "1.0.2",
        "zs_position": zs_position,
        "leave_zs": leave_zs,
        "bi_stretch": bi_stretch,
        "n_zs": n_zs,
        "last_zs_finished": last_zs_finished,
        "bs_flag": bs,
        "divergence": div,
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
