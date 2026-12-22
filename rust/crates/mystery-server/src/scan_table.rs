//! mystery-server::scan_table —— 扫描结果展示表的全字段派生（P0-2）。
//!
//! 对齐原版 Python `views/scan.py::_scan_table_data` + `result_fields.py` +
//! `core/turnover_tag.py` + `core/bc_resonance.py` + `core/accumulation.py`，
//! 把 scan_results.payload_json（单个 AnalysisResult.to_dict）派生为 ~66 列
//! 展示行。纯函数、零 IO、零 Python 依赖：所有列只读 payload 已有字段，
//! 不取数、不重算评分/信号、不改判，保证与 Python 展示层逐字段同口径。
//!
//! 列顺序即展示顺序（与 W204 基线 / 原版 gold 对齐）。「详情」列在 Rust 端
//! 生成稳定相对 URL `?stock=<code>`（原版带 nav_key/at token，Rust SPA 无
//! 该鉴权体系，前端点击名称切到个股页即可）。

use serde_json::{json, Value};

/// 展示列定义：(列名, 类型标记)。type 用于前端数值/文本渲染与排序。
/// num = 数值列；txt = 文本；flag = ✅/❌/— 旗标；link = 详情链接。
pub const COLUMNS: &[(&str, &str)] = &[
    ("序号", "num"),
    ("名称", "link"),
    ("代码", "txt"),
    ("类型", "txt"),
    ("所属板块", "txt"),
    ("评分", "num"),
    ("建议", "txt"),
    ("年线滤网", "flag"),
    ("周线锚定", "flag"),
    ("5周线", "txt"),
    ("★主升浪8项", "num"),
    ("★三浪铁律", "txt"),
    ("★250六要素", "txt"),
    ("★PB", "num"),
    ("★PE", "num"),
    ("★股息率%", "num"),
    ("MACD30", "txt"),
    ("MACD60", "txt"),
    ("破五反五", "flag"),
    ("主升浪8项", "num"),
    ("筹码低位", "txt"),
    ("高位缩量", "txt"),
    ("换手分档", "txt"),
    ("风格", "txt"),
    ("回撤%", "num"),
    ("日期", "txt"),
    ("指纹", "txt"),
    ("背驰共振", "txt"),
    ("日线背驰", "txt"),
    ("三浪结论", "txt"),
    ("三浪阶段", "txt"),
    ("多周期位置", "txt"),
    ("周期共振", "txt"),
    ("三浪铁律", "txt"),
    ("三浪流程", "num"),
    ("三浪买点", "num"),
    ("三浪止损", "num"),
    ("三浪建议(手)", "num"),
    ("组合缩放", "num"),
    ("250结论", "txt"),
    ("250阶段", "txt"),
    ("250六要素", "txt"),
    ("250距年线%", "num"),
    ("250止损", "num"),
    ("日K形态", "txt"),
    ("周K形态", "txt"),
    ("形态重点观察", "txt"),
    ("指数研判", "txt"),
    ("主力吸筹", "txt"),
    ("吸筹阶段", "txt"),
    ("详情", "link"),
    ("年线·价>MA250", "flag"),
    ("年线·价>MA60", "flag"),
    ("年线·均线多头", "flag"),
    ("年线·MA5>250", "flag"),
    ("年线·MA10>250", "flag"),
    ("年线·MA20>250", "flag"),
    ("年线·MA60>250", "flag"),
    ("主升浪·长期横盘", "flag"),
    ("主升浪·MA60向上", "flag"),
    ("主升浪·突破平台", "flag"),
    ("主升浪·放量2倍", "flag"),
    ("主升浪·回踩+金叉", "flag"),
    ("主升浪·RSI>50", "flag"),
    ("主升浪·资金流入", "flag"),
    ("主升浪·板块走强", "flag"),
    // W571：当前价相对 MA250/MA610 的差距百分比（正=价在均线上方）。
    ("距MA250%", "num"),
    ("距MA610%", "num"),
    // W588：年线滤网评分规则（hard/distance/off）与距离扣分分数。
    // 加在末尾以不破坏既有 68 列顺序与「详情」link 的固定 index 50。
    ("滤网模式", "txt"),
    ("滤网扣分", "num"),
    // W593：妖股四标准 + 首板复盘观测三列（来自 payload["妖股观测"]）。
    ("流通市值", "num"),
    ("连板数", "num"),
    ("妖股观测", "txt"),
];

// ---- 小工具 -------------------------------------------------------------

fn obj<'a>(v: &'a Value, key: &str) -> &'a Value {
    static NULL: Value = Value::Null;
    v.get(key).unwrap_or(&NULL)
}

fn is_true(v: &Value) -> bool { v.as_bool() == Some(true) }

/// W585：标的展示类型判定（板块/指数/个股；ETF 按个股展示）。
/// 覆盖三类编码格式：tdx_/ths_ 前缀、NNNNNN.SH/SZ 后缀、sh./sz. 前缀。
/// 板块优先判定（881/880/884/885/886/887 与 tdx_/ths_ 前缀），
/// 其余指数段按交易所+数字前缀识别。与 canonical_code::infer_kind 口径一致。
fn symbol_kind_label(code: &str) -> &'static str {
    let s = code.trim().to_ascii_lowercase();
    if s.starts_with("tdx_") || s.starts_with("ths_") { return "板块"; }
    // 取 6 位数字与交易所
    let (digits, exch) = if let Some((left, right)) = s.split_once('.') {
        if left.len() == 2 && right.len() == 6 {
            (right.to_string(), left.to_string())   // sh.600519 / sz.399967
        } else if left.len() == 6 && (right == "sh" || right == "sz") {
            (left.to_string(), right.to_string())   // 600519.sh
        } else if right.eq_ignore_ascii_case("sh") || right.eq_ignore_ascii_case("sz") {
            (left.to_string(), right.to_ascii_lowercase())
        } else {
            (String::new(), String::new())
        }
    } else if s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()) {
        (s.clone(), String::new())
    } else {
        (String::new(), String::new())
    };
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit()) {
        // 板块段（通达信 880 + 同花顺 881/884/885/886/887）
        if digits.starts_with("880") || digits.starts_with("881")
            || digits.starts_with("884") || digits.starts_with("885")
            || digits.starts_with("886") || digits.starts_with("887") {
            return "板块";
        }
        // 指数段：sh.000xxx / sh.300xxx / sz.399xxx
        if (exch == "sh" && (digits.starts_with("000") || digits.starts_with("300")))
            || (exch == "sz" && digits.starts_with("399")) {
            return "指数";
        }
    }
    "个股"
}
fn is_false(v: &Value) -> bool { v.as_bool() == Some(false) }

fn as_f64(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
}

fn num_or_dash(v: &Value) -> Value {
    match v {
        Value::Null => json!("-"),
        Value::String(s) if s.is_empty() => json!("-"),
        Value::Number(_) => v.clone(),
        Value::Bool(_) => v.clone(),
        _ => v.clone(),
    }
}

/// ✅/❌/''（缺失空串，对齐 _sig_flag）
fn flag3(v: &Value) -> Value {
    if is_true(v) { json!("✅") }
    else if is_false(v) { json!("❌") }
    else { json!("") }
}

/// 复刻 Python round(v, 1)：基于精确 f64 值的 half-even 舍入。
/// Rust 的 format!("{:.1}") 与 Python round 同语义（David Gay / ties-to-even），
/// 避免 (v*1000).round() 在 3.55 这类值上误得 3.6。
fn py_round1(v: f64) -> f64 {
    format!("{:.1}", v).parse::<f64>().unwrap_or(v)
}

/// ✅/❌/—（缺失 —，用于年线/主升浪具体条件，原版空串显示为 ''，此处用 '' 保持一致）
fn flag_empty(v: &Value) -> Value {
    if is_true(v) { json!("✅") }
    else if is_false(v) { json!("❌") }
    else { json!("") }
}

/// 三浪/250 字符串单元格：None/'' → '-'
fn cell_str(v: &Value) -> Value {
    match v {
        Value::Null => json!("-"),
        Value::String(s) if s.is_empty() => json!("-"),
        _ => v.clone(),
    }
}

/// 250 bool → ✅/❌
fn bool_cell(v: &Value) -> Value {
    match v {
        Value::Bool(b) => json!(if *b { "✅" } else { "❌" }),
        Value::Null => json!("-"),
        Value::String(s) if s.is_empty() => json!("-"),
        _ => v.clone(),
    }
}

// ---- 派生函数 -----------------------------------------------------------

fn mystery(row: &Value) -> &Value { obj(row, "mystery") }
fn signal(row: &Value) -> &Value { obj(mystery(row), "signal") }
fn checklist8(row: &Value) -> &Value { obj(mystery(row), "checklist8") }

fn sig_flag(row: &Value, key: &str) -> Value {
    flag3(obj(signal(row), key))
}

fn five_week(row: &Value) -> Value {
    let v = obj(row, "above_5w");
    if is_true(v) { json!("站上") }
    else if is_false(v) { json!("跌破") }
    else { json!("—") }
}

fn main_wave_count(row: &Value) -> Value {
    let v = obj(checklist8(row), "满足数量");
    match as_f64(v) {
        Some(n) => json!(n as i64),
        None => Value::Null,
    }
}

fn wave3_cell(row: &Value, key: &str) -> Value {
    cell_str(obj(obj(row, "wave3"), key))
}

fn yearline_cell(row: &Value, key: &str) -> Value {
    bool_cell(obj(obj(row, "yearline_wave"), key))
}

fn yearline_six(row: &Value) -> Value {
    let y = obj(row, "yearline_wave");
    if !y.is_object() || obj(y, "verdict").is_null() {
        return json!("-");
    }
    let mut s = String::new();
    for k in ["平", "粘", "翘", "穿", "踩", "涨"] {
        let v = obj(y, k);
        if let Some(b) = v.as_bool() {
            s.push(if b { '✅' } else { '❌' });
        } else {
            s.push('-');
        }
    }
    json!(s)
}

fn fin_num(row: &Value, key: &str) -> Value {
    num_or_dash(obj(obj(row, "financial"), key))
}

fn macd_state(row: &Value, freq: &str) -> Value {
    let st = obj(obj(obj(row, "macd"), freq), "state");
    match st {
        Value::Null => json!("—"),
        Value::String(s) if s.is_empty() => json!("—"),
        _ => st.clone(),
    }
}

/// 换手分档（core.turnover_tag.turnover_tag → TAG_CN）
fn turnover_tag_cn(turn: Option<f64>) -> &'static str {
    let v = match turn { Some(x) if x > 0.0 && x.is_finite() => x, _ => return "未知" };
    if v >= 70.0 { "极端换手(≥70)" }
    else if v >= 25.0 { "高换手(≥25)" }
    else if (8.0..=15.0).contains(&v) { "流入(8-15)" }
    else if (3.0..=5.0).contains(&v) { "吸筹区(3-5)" }
    else { "常规" }
}

/// 风格（core.turnover_tag.style_tag → STYLE_CN）
fn style_tag_cn(turn: Option<f64>, yl: Option<bool>, mb: Option<bool>) -> &'static str {
    let valid = turn.filter(|x| x.is_finite() && *x > 0.0);
    let high_turn = valid.map(|v| v >= 15.0).unwrap_or(false);
    let trend_side = yl.unwrap_or(false) || mb.unwrap_or(false);
    if valid.is_none() && yl.is_none() && mb.is_none() { return "未知"; }
    if high_turn && trend_side { "混合" }
    else if high_turn { "情绪" }
    else if trend_side { "趋势" }
    else { "未知" }
}

fn turn_tags(row: &Value) -> (&'static str, &'static str) {
    let sig = signal(row);
    let yl = obj(sig, "年线滤网").as_bool();
    let mb = obj(sig, "主升浪信号").as_bool();
    let turn = as_f64(obj(row, "turnover_20"));
    (turnover_tag_cn(turn), style_tag_cn(turn, yl, mb))
}

fn bc_resonance(row: &Value) -> String {
    fn cn(chan: &Value, freq: &str) -> String {
        let d = obj(obj(chan, freq), "divergence").as_str().unwrap_or("");
        if d.contains("顶背驰") { "顶".to_string() }
        else if d.contains("底背驰") { "底".to_string() }
        else { String::new() }
    }
    let chan = obj(row, "chan");
    let d1 = cn(chan, "1d");
    let dw = cn(chan, "1w");
    if !d1.is_empty() && !dw.is_empty() {
        if d1 == dw { format!("日+周共振{}背驰", d1) }
        else { format!("日线{}背驰 · 周线{}背驰", d1, dw) }
    } else if !d1.is_empty() { format!("日线{}背驰", d1) }
    else if !dw.is_empty() { format!("周线{}背驰", dw) }
    else { String::new() }
}

/// 渲染单个 index_analysis 对象为「站上年线(x%)·MA多头」文本（指数/大盘共用）。
fn index_analysis_cell(ia: &Value) -> Value {
    let above = obj(ia, "above_year").as_bool();
    let dist = as_f64(obj(ia, "year_dist_pct"));
    let ma = obj(ia, "ma_aligned").as_bool();
    let y = match above {
        Some(true) => "站上年线",
        Some(false) => "跌破年线",
        None => "未知",
    };
    let mut s = y.to_string();
    if let Some(d) = dist { s.push_str(&format!("({:+.1}%)", d)); }
    let m = match ma { Some(true) => "多头", Some(false) => "非多头", None => "未知" };
    s.push_str(&format!("·MA{}", m));
    json!(s)
}

/// 指数研判列：指数行取自身 index_analysis；个股行无此字段时（W591）
/// 用大盘研判（上证指数）兜底，避免整列显示「—」。
fn index_cell(row: &Value, market_judge: Option<&Value>) -> Value {
    let ia = obj(row, "index_analysis");
    if ia.is_object() { return index_analysis_cell(ia); }
    if let Some(mj) = market_judge {
        if mj.is_object() { return index_analysis_cell(mj); }
    }
    json!("—")
}

const LEVEL_CN: [&str; 5] = ["强吸筹", "疑似吸筹", "观察", "非吸筹", "数据不足"];

/// 吸筹推导（core.accumulation.accumulation_from_result 复刻），返回 (level_cn, stage)。
fn accumulation(row: &Value) -> (String, String) {
    // 指数行取 index_analysis
    let is_index = is_true(obj(row, "is_index"));
    if is_index {
        let ia = obj(row, "index_analysis");
        let lvl = obj(ia, "accumulation_level").as_str().unwrap_or("—").to_string();
        let stg = obj(obj(ia, "accumulation"), "stage").as_str().unwrap_or("—").to_string();
        return (lvl, stg);
    }
    // 优先 payload 顶层 accumulation
    let acc = obj(row, "accumulation");
    if acc.is_object() && obj(acc, "level_cn").as_str().is_some() {
        let lvl = obj(acc, "level_cn").as_str().unwrap_or("—").to_string();
        let stg = obj(acc, "stage").as_str().unwrap_or("—").to_string();
        return (lvl, stg);
    }
    // 纯字段推导
    let m = mystery(row);
    let stg = obj(obj(m, "stage"), "stage").as_str().unwrap_or("未知").to_string();
    let chip_low = is_true(obj(row, "chip_low")) && !is_true(obj(row, "chip_low_unknown"));
    let turn = as_f64(obj(row, "turnover_20"));
    let price = as_f64(obj(row, "price"));
    let hi120 = as_f64(obj(row, "high_120"));
    let retrace = match (price, hi120) {
        (Some(p), Some(h)) if h != 0.0 => Some(1.0 - p / h),
        _ => None,
    };
    let low = retrace.map(|r| r >= 0.15).unwrap_or(false) || chip_low;
    let sig = signal(row);
    let above_year = obj(sig, "年线滤网").as_bool(); // 缺字段保持 None，不把未知当跌破
    let flat = stg == "吸筹" || stg == "震荡";
    let amp_low = stg == "吸筹";
    let distrib = stg == "派发";
    let rally = stg == "拉升" || stg == "派发";
    // _grade（对齐 core.accumulation._grade；vol_state="常量" 不加量能分）
    let mut score = 0i32;
    if low { score += 30; }
    if flat { score += 15; }
    if amp_low { score += 8; }
    if stg == "吸筹" { score += 20; }
    else if stg == "打压吸筹" { score += 12; }
    else if stg == "洗盘" { score += 8; }
    if chip_low { score += 20; }
    if let Some(t) = turn {
        if t < 2.0 { score += 8; }
        else if (3.0..=5.0).contains(&t) { score += 8; }
    }
    // vol_state 固定为"常量"，不在 Python 的 ("缩量沉淀","温和放量") 内 → strong_ok 恒 false
    let strong_ok = false;
    let level = if distrib || rally { 3 }
        else if score >= 75 && strong_ok { 0 }
        else if score >= 75 && low && flat && above_year == Some(false) { 1 } // 跌破年线降级
        else if score >= 45 { 1 }
        else if score >= 20 { 2 }
        else { 3 };
    (LEVEL_CN[level].to_string(), stg)
}

fn candlestick_text(row: &Value, key: &str) -> Value {
    let v = obj(obj(row, "candlestick"), key);
    match v {
        Value::Null => json!("—"),
        Value::String(s) if s.is_empty() => json!("—"),
        _ => v.clone(),
    }
}

fn focus_text(row: &Value) -> Value {
    let cs = obj(row, "candlestick");
    if !cs.is_object() { return json!("—"); }
    for key in ["focus", "focus_daily"] {
        let v = obj(cs, key);
        if let Some(s) = v.as_str() {
            if !s.is_empty() && s != "—" { return json!(s); }
        }
    }
    // 回退 hits[].detail.重点观察（最多 3，按 code 去重）
    let daily = obj(obj(cs, "daily"), "hits");
    let mut seen: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    if let Some(arr) = daily.as_array() {
        for h in arr {
            let code = obj(h, "code").as_str().unwrap_or("").to_string();
            let focus = obj(obj(h, "detail"), "重点观察").as_str().unwrap_or("");
            if focus.is_empty() || seen.contains(&code) { continue; }
            seen.push(code);
            let name = obj(h, "name").as_str().unwrap_or("?");
            parts.push(format!("{}：{}", name, focus));
            if parts.len() >= 3 { break; }
        }
    }
    if parts.is_empty() { json!("—") } else { json!(parts.join("；")) }
}

const YEARLINE_DISP: [(&str, &str); 7] = [
    ("收盘价>MA250", "年线·价>MA250"),
    ("收盘价>MA60", "年线·价>MA60"),
    ("均线多头排列", "年线·均线多头"),
    ("MA5>MA250", "年线·MA5>250"),
    ("MA10>MA250", "年线·MA10>250"),
    ("MA20>MA250", "年线·MA20>250"),
    ("MA60>MA250", "年线·MA60>250"),
];

const MAINWAVE_DISP: [(&str, &str); 8] = [
    ("长期横盘3个月以上", "主升浪·长期横盘"),
    ("60日均线开始向上", "主升浪·MA60向上"),
    ("股价突破平台", "主升浪·突破平台"),
    ("放量超20日均量2倍", "主升浪·放量2倍"),
    ("回踩不破+MACD零轴金叉", "主升浪·回踩+金叉"),
    ("RSI>50继续走强", "主升浪·RSI>50"),
    ("主力资金连续流入", "主升浪·资金流入"),
    ("行业板块同步走强", "主升浪·板块走强"),
];

/// 从单条 payload 派生一行（按 COLUMNS 顺序返回值数组）。
/// 构建扫描表单行（金标对拍入口，行为与历史完全一致：个股行指数研判为「—」）。
/// idx: 1-based 序号；board: 所属板块（由调用方从 sector 反查，缺省用 payload.sector.行业名称）。
pub fn build_row(payload: &Value, idx: usize, board: &str) -> Vec<Value> {
    build_row_inner(payload, idx, board, None)
}

/// W591：带大盘研判的行构建。个股行无自身 index_analysis 时，
/// 「指数研判」列用大盘研判（上证指数）填充；指数行仍取自身研判。
/// 其余列与 build_row 完全一致，金标不受影响。
pub fn build_row_with_market(payload: &Value, idx: usize, board: &str, market_judge: &Value) -> Vec<Value> {
    build_row_inner(payload, idx, board, Some(market_judge))
}

fn build_row_inner(payload: &Value, idx: usize, board: &str, market_judge: Option<&Value>) -> Vec<Value> {
    let row = payload;
    let code = obj(row, "symbol").as_str().unwrap_or("").to_string();
    let name = obj(row, "name").as_str().unwrap_or("未知");
    let detail = format!("?stock={}", code);
    let mut b = board.to_string();
    if b.is_empty() {
        b = obj(obj(row, "sector"), "行业名称").as_str().unwrap_or("").to_string();
    }
    // W585：板块类标的没有「所属行业」，所属板块直接显示自身名称（如「机器人」）。
    if symbol_kind_label(&code) == "板块" && b.is_empty() {
        b = name.to_string();
    }
    let mwc = main_wave_count(row);
    let (turn_tag, style) = turn_tags(row);
    let (acc_level, acc_stage) = accumulation(row);

    let mut yearline_conds: Vec<(&str, Value)> = Vec::new();
    let yc = obj(signal(row), "年线条件");
    for (src, disp) in YEARLINE_DISP.iter() {
        yearline_conds.push((disp, flag_empty(obj(yc, src))));
    }
    let mut mainwave_conds: Vec<(&str, Value)> = Vec::new();
    for (src, disp) in MAINWAVE_DISP.iter() {
        mainwave_conds.push((disp, flag_empty(obj(checklist8(row), src))));
    }

    // 按 COLUMNS 顺序构造（用 HashMap 兜底环形查找）
    let mut vals: Vec<(&str, Value)> = Vec::with_capacity(COLUMNS.len());
    vals.push(("序号", json!(idx)));
    vals.push(("名称", json!(name)));
    vals.push(("代码", json!(code)));
    vals.push(("类型", json!(symbol_kind_label(&code))));
    vals.push(("所属板块", json!(b)));
    vals.push(("评分", num_or_dash(obj(row, "score"))));
    // 原版 advice 用 row.get('advice','')：空串原样返回（非 '-'）
    vals.push(("建议", obj(row, "advice").clone()));

    vals.push(("年线滤网", sig_flag(row, "年线滤网")));
    vals.push(("周线锚定", sig_flag(row, "周线锚定")));
    vals.push(("5周线", five_week(row)));
    vals.push(("★主升浪8项", mwc.clone()));
    vals.push(("★三浪铁律", wave3_cell(row, "hard")));
    vals.push(("★250六要素", yearline_six(row)));
    vals.push(("★PB", fin_num(row, "PB")));
    vals.push(("★PE", fin_num(row, "PE")));
    vals.push(("★股息率%", fin_num(row, "dividend_yield")));
    vals.push(("MACD30", macd_state(row, "30m")));
    vals.push(("MACD60", macd_state(row, "60m")));
    vals.push(("破五反五", sig_flag(row, "破五反五")));
    vals.push(("主升浪8项", mwc.clone()));
    vals.push(("筹码低位", json!(if is_true(obj(row, "chip_low")) { "是" } else { "否" })));
    vals.push(("高位缩量", json!(if is_true(obj(row, "chip_quiet")) { "是" } else { "否" })));
    vals.push(("换手分档", json!(turn_tag)));
    vals.push(("风格", json!(style)));
    let pp = obj(row, "price_pos");
    vals.push(("回撤%", match as_f64(pp) {
        Some(x) => json!(py_round1(x * 100.0)),
        None => Value::Null,
    }));

    vals.push(("日期", cell_str(obj(row, "trade_date"))));
    vals.push(("指纹", json!(format!("{}/{}",
        obj(row, "bars_fingerprint").as_str().unwrap_or("-"),
        obj(row, "data_source").as_str().unwrap_or("-")))));
    vals.push(("背驰共振", {
        let s = bc_resonance(row);
        if s.is_empty() { json!("-") } else { json!(s) }
    }));
    vals.push(("日线背驰", {
        let d = obj(obj(obj(row, "chan"), "1d"), "divergence").as_str().unwrap_or("");
        if d.is_empty() { json!("-") } else { json!(d) }
    }));
    vals.push(("三浪结论", wave3_cell(row, "verdict")));
    vals.push(("三浪阶段", wave3_cell(row, "phase")));
    vals.push(("多周期位置", wave3_cell(row, "position")));
    vals.push(("周期共振", wave3_cell(row, "resonance")));
    vals.push(("三浪铁律", wave3_cell(row, "hard")));
    vals.push(("三浪流程", wave3_cell(row, "stage")));
    vals.push(("三浪买点", wave3_cell(row, "entry")));
    vals.push(("三浪止损", wave3_cell(row, "stop")));
    vals.push(("三浪建议(手)", wave3_cell(row, "lots")));
    vals.push(("组合缩放", wave3_cell(row, "scale_down")));
    vals.push(("250结论", yearline_cell(row, "verdict")));
    vals.push(("250阶段", yearline_cell(row, "stage_name")));
    vals.push(("250六要素", yearline_six(row)));
    vals.push(("250距年线%", yearline_cell(row, "d250")));
    vals.push(("250止损", yearline_cell(row, "stop")));
    vals.push(("日K形态", candlestick_text(row, "summary_daily")));
    vals.push(("周K形态", candlestick_text(row, "summary_weekly")));
    vals.push(("形态重点观察", focus_text(row)));
    vals.push(("指数研判", index_cell(row, market_judge)));
    vals.push(("主力吸筹", json!(acc_level)));
    vals.push(("吸筹阶段", json!(acc_stage)));
    vals.push(("详情", json!(detail)));
    for (disp, v) in yearline_conds.iter() { vals.push((disp, v.clone())); }
    for (disp, v) in mainwave_conds.iter() { vals.push((disp, v.clone())); }
    // W571：MA 差距百分比（payload 顶层；旧快照无此字段 → "—"）。
    vals.push(("距MA250%", num_or_dash(obj(row, "ma250_gap_pct"))));
    vals.push(("距MA610%", num_or_dash(obj(row, "ma610_gap_pct"))));
    // W588：年线滤网评分规则（signal 内；hard 模式/旧快照无字段 → "—"）。
    // mode：hard/distance/off 原样展示；deduct：距离扣分分数（hard 模式无此字段）。
    let yl_mode = obj(signal(row), "年线滤网模式");
    vals.push(("滤网模式", if yl_mode.is_string() { yl_mode.clone() } else { json!("—") }));
    vals.push(("滤网扣分", num_or_dash(obj(signal(row), "年线滤网扣分"))));
    // W593：妖股四标准与首板复盘观测。扫描/详情路径在 payload 上附加「妖股观测」对象；
    // 旧快照或板块/指数无此字段 → 三列均为「-」。
    let yg = obj(row, "妖股观测");
    vals.push(("流通市值", num_or_dash(obj(yg, "流通市值(亿)"))));
    vals.push(("连板数", num_or_dash(obj(yg, "连板数"))));
    vals.push(("妖股观测", if !yg.is_object() { json!("-") } else {
        let loose = obj(yg, "选妖四标准_宽松").as_str().unwrap_or("0/4");
        let strict = obj(yg, "选妖四标准_严格").as_str().unwrap_or("0/4");
        let mut text = format!("宽松{}·严格{}", loose, strict);
        if let Some(c) = obj(yg, "战法结论").as_str() {
            if !c.is_empty() { text.push_str("｜"); text.push_str(c); }
        }
        json!(text)
    }));

    assert_eq!(vals.len(), COLUMNS.len(), "派生列数与 COLUMNS 定义不一致");
    // 用列名校验顺序
    for (i, (col, _)) in COLUMNS.iter().enumerate() {
        debug_assert_eq!(vals[i].0, *col, "第 {} 列名不匹配: {} != {}", i, vals[i].0, col);
    }
    vals.into_iter().map(|(_, v)| v).collect()
}

/// 返回给前端的列元数据。
pub fn columns_meta() -> Vec<Value> {
    COLUMNS.iter().map(|(name, ty)| json!({"name": name, "type": ty})).collect()
}

// ===========================================================================
// 单元测试：用原版 Python _scan_table_data 金标逐列对拍（P0-2 自测）
// ===========================================================================
#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("scan_table_fixture.json");

    fn approx_eq(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Null, Value::Null) => true,
            (Value::Null, Value::String(s)) => s.is_empty() || s == "-" || s == "None",
            (Value::String(s), Value::Null) => s.is_empty() || s == "-" || s == "None",
            (Value::Number(x), Value::Number(y)) => {
                (x.as_f64().unwrap_or(f64::NAN) - y.as_f64().unwrap_or(f64::NAN)).abs() < 1e-6
            }
            // 数值 vs 数字字符串（金标 default=str 可能转串）
            (Value::Number(x), Value::String(s)) | (Value::String(s), Value::Number(x)) => {
                s.parse::<f64>().ok().map(|y| (x.as_f64().unwrap_or(f64::NAN) - y).abs() < 1e-6)
                    .unwrap_or(false)
            }
            (Value::String(x), Value::String(y)) => x == y,
            (Value::Bool(x), Value::Bool(y)) => x == y,
            _ => a == b,
        }
    }

    #[test]
    fn columns_count_is_73() {
        assert_eq!(COLUMNS.len(), 73);
        assert_eq!(columns_meta().len(), 73);
    }

    #[test]
    fn yaogu_columns_derived_from_payload() {
        let mut p: Value = serde_json::from_str(r#"{"symbol":"000639.SZ","name":"西王食品"}"#).unwrap();
        let row = build_row(&p, 1, "");
        assert_eq!(row[70], json!("-"));
        assert_eq!(row[71], json!("-"));
        assert_eq!(row[72], json!("-"));
        p["妖股观测"] = json!({
            "流通市值(亿)": 16.08, "连板数": 1,
            "选妖四标准_宽松": "3/4", "选妖四标准_严格": "2/4",
            "战法结论": "🐉 首板已确认，观察两日缩量回踩"
        });
        let row = build_row(&p, 1, "");
        assert_eq!(row[70], json!(16.08));
        assert_eq!(row[71], json!(1));
        assert!(row[72].as_str().unwrap().contains("宽松3/4·严格2/4"));
        assert!(row[72].as_str().unwrap().contains("首板已确认"));
    }

    #[test]
    fn build_row_matches_python_gold() {
        let fx: Value = serde_json::from_str(FIXTURE).expect("fixture json");
        let payloads = fx.get("payloads").and_then(|v| v.as_array()).unwrap();
        let expected = fx.get("expected").and_then(|v| v.as_array()).unwrap();
        let detail_idx = fx.get("detail_idx").and_then(|v| v.as_u64()).unwrap() as usize;
        let cols = fx.get("columns").and_then(|v| v.as_array()).unwrap();

        assert_eq!(payloads.len(), expected.len());
        let mut mismatches: Vec<String> = Vec::new();
        for (ri, payload) in payloads.iter().enumerate() {
            let got = build_row(payload, ri + 1, "");
            let exp = expected.get(ri).and_then(|v| v.as_array()).unwrap();
            assert_eq!(got.len(), exp.len(), "第 {} 行列数不符", ri);
            for ci in 0..got.len() {
                if ci == detail_idx { continue; } // 详情链接口径不同（SPA 稳定 URL）
                let cname = cols.get(ci).and_then(|v| v.as_str()).unwrap_or("?");
                if !approx_eq(&got[ci], &exp[ci]) {
                    mismatches.push(format!(
                        "row{} col{} [{}]: got={} expected={}",
                        ri, ci, cname,
                        serde_json::to_string(&got[ci]).unwrap_or_default(),
                        serde_json::to_string(&exp[ci]).unwrap_or_default(),
                    ));
                }
            }
        }
        if !mismatches.is_empty() {
            panic!("与 Python 金标不一致 ({} 处):\n{}", mismatches.len(), mismatches.join("\n"));
        }
    }

    #[test]
    fn symbol_kind_label_covers_all_formats() {
        // 用户关注：881314.SH 通达信板块 → 板块
        assert_eq!(symbol_kind_label("881314.SH"), "板块");
        assert_eq!(symbol_kind_label("880360.SH"), "板块");
        assert_eq!(symbol_kind_label("tdx_881314"), "板块");
        assert_eq!(symbol_kind_label("ths_886015"), "板块");
        // 399967.SZ 深证指数 → 指数（三种格式）
        assert_eq!(symbol_kind_label("399967.SZ"), "指数");
        assert_eq!(symbol_kind_label("sz.399967"), "指数");
        assert_eq!(symbol_kind_label("sh.000001"), "指数");
        assert_eq!(symbol_kind_label("000001.SH"), "指数");
        // 普通个股/ETF → 个股
        assert_eq!(symbol_kind_label("000100.SZ"), "个股");
        assert_eq!(symbol_kind_label("600519.SH"), "个股");
        assert_eq!(symbol_kind_label("159742.SZ"), "个股");
        assert_eq!(symbol_kind_label("bj920002"), "个股");
    }

    #[test]
    fn board_falls_back_to_self_name_for_sector() {
        let sector_payload: Value = serde_json::from_str(r#"{
            "symbol": "881314.SH", "name": "机器人",
            "sector": {"行业名称": ""}
        }"#).unwrap();
        let row = build_row(&sector_payload, 1, "");
        // 类型列 index 3, 所属板块 index 4
        assert_eq!(row[3], json!("板块"), "类型列应为板块");
        assert_eq!(row[4], json!("机器人"), "板块所属板块应为自身名称");
    }

    #[test]
    fn detail_link_is_stable() {
        let fx: Value = serde_json::from_str(FIXTURE).unwrap();
        let p = &fx["payloads"][0];
        let got = build_row(p, 1, "");
        let detail = got[50].as_str().unwrap();
        assert!(detail.starts_with("?stock="), "详情链接应为稳定相对 URL: {}", detail);
    }
}
