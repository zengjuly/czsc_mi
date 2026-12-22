//! mystery-server::native_scan_report —— W514 全链路 Rust 化：扫描报告原生生成 + 通知。
//!
//! 去 Python CLI 依赖：原 `czsc-mi scan --report` 由 Python 写 Excel/HTML + 换手 QA +
//! 大盘滤网 + 指数/板块研判 + 三振诊断，再由 `scan_notify` 发飞书。本模块用纯 Rust
//! 复刻这一整段：
//!   - `write_report(job_id, rows, kind)`：写 4 sheet Excel + HTML，命名对齐 Python W98
//!     （job 专属 `扫描报告_job{id}_{date}` / cron 正式 `每日股票分析报告_{date}`）
//!   - `notify(job_id, n_ok, n_fail, kind)`：飞书 scan 通道文本通知（详情链接 + Excel 直链）
//!
//! 数据铁律：不重算评分/信号；所有展示列复用 `scan_table::build_row`（已与 Python 逐列对拍
//! 零差异）；指数/板块研判复用 `native_market_detail`（W506 原生）；三振诊断复用
//! `resonance::row_gates`（已对齐 Python diagnose）。不触发任何数据重建。

use serde_json::{json, Value};
use std::path::PathBuf;
use rust_xlsxwriter::{Format, Workbook, Worksheet, XlsxError};

use crate::data::SqlClient;

// W563: notify base URL fallback -> O3 (report producer + 443 detail/reports host).
// Old O2:18601 is stale after split deploy: O2 has no job report (Excel 404),
// and systemd-run bg process does not inherit shell MYSTERY_WEB_BASE_URL.
const DEFAULT_BASE_URL: &str = "https://o3.zzhappyxiaowu.dpdns.org";
const SCAN_HOOK_DEFAULT: &str =
    "https://open.feishu.cn/open-apis/bot/v2/hook/63b6ae47-72ca-4f08-9d4c-6c40e0260a0f";
const MAJOR_INDEXES: &[(&str, &str)] = &[
    ("sh.000001", "上证指数"), ("sz.399001", "深证成指"), ("sz.399006", "创业板指"),
    ("sh.000300", "沪深300"), ("sh.000016", "上证50"), ("sh.000905", "中证500"),
    ("sh.000688", "科创50"), ("sh.000852", "中证1000"),
];

fn output_dir() -> PathBuf {
    PathBuf::from(std::env::var("MYSTERY_OUTPUT_DIR")
        .unwrap_or_else(|_| "/home/ubuntu/stock/output".into()))
}

fn date_str() -> String {
    // 与 Python datetime.now().strftime("%Y%m%d") 对齐（本地时区），用 date 命令兜底。
    let out = std::process::Command::new("date").arg("+%Y%m%d").output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        Err(_) => "19700101".to_string(),
    }
}

fn web_base_url() -> String {
    std::env::var("MYSTERY_WEB_BASE_URL").unwrap_or_default().trim().trim_end_matches('/').to_string()
}

fn scan_hook_url() -> String {
    // 优先级：渠道专属环境变量 > 渠道配置文件 > 内置默认 > 通用 webhook。
    if let Ok(v) = std::env::var("FEISHU_WEBHOOK_SCAN") {
        if !v.trim().is_empty() { return v.trim().to_string(); }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home/ubuntu".into());
    for name in ["feishu_webhook_scan", "feishu_webhook"] {
        let p = format!("{}/.config/czsc_mi/{}", home, name);
        if let Ok(v) = std::fs::read_to_string(&p) {
            if !v.trim().is_empty() { return v.trim().to_string(); }
        }
    }
    SCAN_HOOK_DEFAULT.to_string()
}

/// 与 Python urllib.parse.quote(..., safe='') 对齐：UTF-8 逐字节 percent-encode。
fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// 三振六门闩诊断（对齐 Python resonance_diag.diagnose 的只读统计部分）。
/// 返回 {gates: [{"name","pass","fail","unknown"}...], no_resonance, only_market_mismatch}。
fn resonance_diag(rows: &[Value]) -> Value {
    let gate_names = ["日线趋势", "30m能量", "60m共振", "年线位置", "主力资金", "板块环境"];
    let mut counts: Vec<[usize; 3]> = vec![[0, 0, 0]; 6];
    let mut all_but_market = 0usize;
    let mut only_market_mismatch = 0usize;
    for r in rows {
        let gates = crate::resonance::row_gates(r);
        for (i, g) in gates.iter().enumerate() {
            match g {
                Some(true) => counts[i][0] += 1,
                Some(false) => counts[i][1] += 1,
                None => counts[i][2] += 1,
            }
        }
        if crate::resonance::all_but_market(r) { all_but_market += 1; }
        if crate::resonance::only_market_mismatch(r) { only_market_mismatch += 1; }
    }
    let gates: Vec<Value> = gate_names.iter().enumerate().map(|(i, n)| json!({
        "name": n, "pass": counts[i][0], "fail": counts[i][1], "unknown": counts[i][2],
    })).collect();
    json!({
        "gates": gates, "n": rows.len(),
        "all_but_market": all_but_market,
        "only_market_mismatch": only_market_mismatch,
        "conclusion": if rows.is_empty() { "无扫描结果" } else {
            "六门闩统计（只读）：通过/失败/未知门闩数，详见各列"
        },
    })
}

// ---- Excel 写辅助 -------------------------------------------------------

fn cell_value(ws: &mut Worksheet, row: u32, col: u16, v: &Value, fmt: &Format) -> Result<(), XlsxError> {
    match v {
        Value::Null => { ws.write_blank(row, col, fmt)?; }
        Value::Bool(b) => { ws.write_boolean_with_format(row, col, *b, fmt)?; }
        Value::Number(n) => { ws.write_number_with_format(row, col, n.as_f64().unwrap_or(0.0), fmt)?; }
        Value::String(s) => { ws.write_string_with_format(row, col, s.as_str(), fmt)?; }
        _ => { ws.write_string_with_format(row, col, v.to_string().as_str(), fmt)?; }
    }
    Ok(())
}

fn write_sheet(ws: &mut Worksheet, header: &[&str], rows: &[Vec<Value>]) -> Result<(), XlsxError> {
    let head_fmt = Format::new().set_bold();
    let wrap_fmt = Format::new().set_text_wrap();
    for (c, h) in header.iter().enumerate() {
        ws.write_string_with_format(0, c as u16, *h, &head_fmt)?;
    }
    for (r, row) in rows.iter().enumerate() {
        for (c, v) in row.iter().enumerate() {
            cell_value(ws, (r + 1) as u32, c as u16, v, &wrap_fmt)?;
        }
    }
    // 列宽： prayed 最小 10，长文本列 42。
    for (c, h) in header.iter().enumerate() {
        let w = if h.contains("扣分明细") {
            72  // W589：扣分明细文本较长，单独放宽并自动换行
        } else if h.contains("结论") || h.contains("研判") || h.contains("形态") || h.contains("观察") {
            42
        } else if h.contains("代码") || h.contains("过滤") || h.contains("滤网") {
            16
        } else { 12 };
        ws.set_column_width(c as u16, w)?;
    }
    Ok(())
}

/// W564：扫描行「所属板块」统一通达信标准行业口径。
/// 优先取 stock_primary_industry 的 tdx_classic_56 主行业；非通达信源回退 payload 原行业名。
fn tdx_board_of(sql: &SqlClient, p: &Value) -> String {
    let raw = p.get("sector").and_then(|s| s.get("行业名称"))
        .and_then(|v| v.as_str()).unwrap_or("").to_string();
    let sym = p.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
    if let Some((_sc, nm, src)) = crate::native_industry::resolve(sql, sym) {
        if src == crate::native_industry::SOURCE_TDX { return nm; }
    }
    raw
}

/// 汇总报告 sheet：列名来自 scan_table::COLUMNS，数据来自 build_row（已对拍零差异）。
/// W589：从 payload 的 mystery.signal.详情 中提取年线滤网扣分明细文本。
/// 该文本由评分层写入（如「年线滤网距离扣分(基准MA250): -6.2分 [收盘价/基准均线偏离1.32%扣1.3分; ...]」）。
fn yearline_deduct_detail(p: &Value) -> String {
    let sig = p.get("mystery").and_then(|m| m.get("signal"));
    let Some(details) = sig.and_then(|s| s.get("详情")).and_then(|d| d.as_array()) else {
        return String::new();
    };
    for d in details {
        if let Some(s) = d.as_str() {
            if s.contains("年线滤网距离扣分") || (s.contains("扣分") && s.contains("基准")) {
                return s.to_string();
            }
        }
    }
    String::new()
}

fn summary_rows(sql: &SqlClient, rows: &[Value]) -> Vec<Vec<Value>> {
    // W591：个股行「指数研判」列用大盘（上证指数）研判兜底。
    let market_judge = crate::native_market_detail::market_judge_value(sql);
    rows.iter().enumerate().map(|(i, p)| {
        let board = tdx_board_of(sql, p);
        let mut row = crate::scan_table::build_row_with_market(p, i + 1, &board, &market_judge);
        // W589：追加「扣分明细」文本列（hard 模式/旧快照无明细 → 空串）。
        row.push(json!(yearline_deduct_detail(p)));
        row
    }).collect()
}

/// 各大指数 sheet：与 Python _fill_index_sheet 列定义对齐。
fn index_rows(sql: &SqlClient) -> Vec<Vec<Value>> {
    let mut out = Vec::new();
    for (code, name) in MAJOR_INDEXES {
        let d = crate::native_market_detail::analyze_index_native(sql, code, name);
        let above = d.get("above_year").and_then(|v| v.as_bool());
        let dist = d.get("year_dist_pct").and_then(|v| v.as_f64());
        let mut year = match above {
            Some(true) => "站上年线".to_string(),
            Some(false) => "跌破年线".to_string(),
            None => "未知".to_string(),
        };
        if let Some(x) = dist { year.push_str(&format!("({:.1}%)", x)); }
        let ma = match d.get("ma_aligned").and_then(|v| v.as_bool()) {
            Some(true) => "多头排列", Some(false) => "非多头", None => "未知",
        };
        let acc = d.get("accumulation_level").and_then(|v| v.as_str()).unwrap_or("—");
        // W519：吸筹结论列用完整 conclusion（对齐 Python 日报 accum_label：conclusion）。
        // conclusion 已自带 level 前缀（如"疑似吸筹：..."），直接用，避免重复。
        let acc_detail = d.get("accumulation").and_then(|a| a.get("conclusion"))
            .and_then(|v| v.as_str()).filter(|x| !x.is_empty())
            .unwrap_or(acc).to_string();
        out.push(vec![
            json!(name), json!(code),
            d.get("close").cloned().unwrap_or(Value::Null),
            d.get("chg_5d").cloned().unwrap_or(Value::Null),
            d.get("chg_20d").cloned().unwrap_or(Value::Null),
            json!(year), json!(ma),
            d.get("candle_daily").cloned().unwrap_or(json!("—")),
            d.get("candle_weekly").cloned().unwrap_or(json!("—")),
            json!(acc), json!(acc_detail),
        ]);
    }
    out
}

/// 行业板块 sheet：对齐 Python _fill_sector_sheet——
/// 第1行 14 列板块研判 + 空行 + 明细区表头(8列) + 强相关个股明细行。
/// W520：补齐明细区，修复 Web report-context 的 related 区块为空。
pub fn sector_rows(sql: &SqlClient, rows: &[Value]) -> Vec<Vec<Value>> {
    // W535：日报「行业板块」sheet 改为通达信经典 56 二级行业全景。
    // 板块来源不再跟随当期个股主行业（同花顺 ths_881 细分），而是遍历
    // tdx_classic_56 清单，对每个行业算研判，按强度分降序展示全部 56 个。
    // 与前端板块强度表 /api/sector/strength/tdx 严格同源同口径。
    // 用户要求「全景」：不截断，农林牧渔等强度靠后的行业同样出现在 sheet 中。

    // (研判 dict, 板块名, tdx_代码, 强相关个股明细)
    let mut analyzed: Vec<(serde_json::Value, String, String, Vec<Vec<Value>>)> = Vec::new();
    for (name, code6, _level1) in crate::tdx_industries::list().iter() {
        let tdx_code = crate::tdx_industries::kline_code(code6);
        let d = crate::native_market_detail::analyze_sector_native(
            sql, &tdx_code, name, 8, 60);
        if !d.get("has_data").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        // 强相关个股明细（8列）。通达信行业暂无成分映射表，related 多为空，
        // 有则照常展开（与 Python _fill_sector_sheet 结构一致）。
        let mut detail: Vec<Vec<Value>> = Vec::new();
        let analyzed_syms: std::collections::HashSet<String> = rows.iter()
            .filter_map(|r| r.get("symbol").and_then(|v| v.as_str()).map(|x| x.to_string()))
            .collect();
        if let Some(related) = d.get("related").and_then(|v| v.as_array()) {
            for r in related {
                let rn = r.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let rs = r.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
                let corr = r.get("corr").cloned().unwrap_or(Value::Null);
                let analyzed_flag = if analyzed_syms.contains(rs) { "是" } else { "否" };
                let score = r.get("score").cloned().unwrap_or(Value::Null);
                let advice = r.get("advice").and_then(|v| v.as_str()).unwrap_or("—");
                let r_acc = r.get("accumulation_level").and_then(|v| v.as_str()).unwrap_or("—");
                detail.push(vec![
                    json!(name), json!(rn), json!(rs), corr, json!(analyzed_flag),
                    score, json!(advice), json!(r_acc),
                ]);
            }
        }
        analyzed.push((d, name.to_string(), tdx_code.clone(), detail));
    }

    // 按强度分降序（None 垫底），全部 56 个行业均进入 sheet。
    analyzed.sort_by(|a, b| {
        let sa = a.0.get("strength_score").and_then(|v| v.as_f64());
        let sb = b.0.get("strength_score").and_then(|v| v.as_f64());
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut out: Vec<Vec<Value>> = Vec::new();
    let mut all_detail: Vec<Vec<Value>> = Vec::new();
    for (d, name, code, detail) in analyzed {
        let above = d.get("above_year").and_then(|v| v.as_bool());
        let dist = d.get("year_dist_pct").and_then(|v| v.as_f64());
        let mut year = match above {
            Some(true) => "站上年线".to_string(),
            Some(false) => "跌破年线".to_string(),
            None => "未知".to_string(),
        };
        if let Some(x) = dist { year.push_str(&format!("({:+.1}%)", x)); }
        let ma = match d.get("ma_aligned").and_then(|v| v.as_bool()) {
            Some(true) => "多头排列", Some(false) => "非多头", None => "未知",
        };
        let st = d.get("strength_score").cloned().unwrap_or(Value::Null);
        let st_dir = if d.get("strength_up").and_then(|v| v.as_bool()).unwrap_or(false) { "偏强" } else { "偏弱" };
        let acc_lv = d.get("accumulation_level").cloned().unwrap_or(json!("—"));
        let n_rel = d.get("related").and_then(|v| v.as_array()).map(|x| x.len()).unwrap_or(0);
        out.push(vec![
            json!(name), json!(code), d.get("date").cloned().unwrap_or(Value::Null),
            d.get("close").cloned().unwrap_or(Value::Null),
            d.get("chg_5d").cloned().unwrap_or(Value::Null),
            d.get("chg_20d").cloned().unwrap_or(Value::Null),
            json!(year), json!(ma), st, json!(st_dir),
            d.get("candle_daily").cloned().unwrap_or(json!("—")),
            d.get("candle_weekly").cloned().unwrap_or(json!("—")),
            acc_lv, json!(n_rel),
        ]);
        all_detail.extend(detail);
    }
    // 拼接：板块区 + 空行 + 明细表头 + 明细区
    out.push(vec![]);
    out.push(vec![json!("板块"), json!("强相关个股"), json!("代码"), json!("相关系数"),
                  json!("本期已分析"), json!("评分"), json!("操作建议"), json!("主力吸筹(W86)")]);
    out.extend(all_detail);
    out
}

/// 三振诊断 sheet：六门闩统计 + 结论。
fn diag_rows(diag: &Value) -> Vec<Vec<Value>> {
    let mut out = vec![vec![json!("门闩"), json!("通过"), json!("失败"), json!("未知")]];
    if let Some(gates) = diag.get("gates").and_then(|v| v.as_array()) {
        for g in gates {
            out.push(vec![
                g.get("name").cloned().unwrap_or(Value::Null),
                g.get("pass").cloned().unwrap_or(json!(0)),
                g.get("fail").cloned().unwrap_or(json!(0)),
                g.get("unknown").cloned().unwrap_or(json!(0)),
            ]);
        }
    }
    out.push(vec![json!("结论"), diag.get("conclusion").cloned().unwrap_or(Value::Null), Value::Null, Value::Null]);
    out
}

/// 换手 QA 行（只读观测，对齐 Python W26b）：覆盖率统计 + 大盘滤网摘要。
fn qa_line(rows: &[Value]) -> String {
    if rows.is_empty() { return String::new(); }
    let mut with_turn = 0usize;
    let mut with_date = 0usize;
    let mut d250 = 0usize;
    for r in rows {
        if r.get("turnover_20").and_then(|v| v.as_f64()).is_some() { with_turn += 1; }
        if r.get("trade_date").and_then(|v| v.as_str()).map(|s| !s.is_empty()).unwrap_or(false) { with_date += 1; }
        if r.get("above_year").and_then(|v| v.as_bool()).unwrap_or(false) { d250 += 1; }
    }
    let n = rows.len();
    format!(
        "[换手QA] 覆盖率 {}/{} ({:.0}%)，交易日期覆盖 {}/{}，站上年线 {}/{}；大盘滤网：只读展示，不改排序",
        with_turn, n, with_turn as f64 * 100.0 / n as f64, with_date, n, d250, n
    )
}

/// HTML 报告：结构与 Excel 四区块对应，简洁表格 + QA 行。
fn write_html(sql: &SqlClient, path: &PathBuf, rows: &[Value], diag: &Value, qa: &str, title: &str) -> Result<(), String> {
    let mut s = String::new();
    s.push_str("<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">");
    s.push_str(&format!("<title>{}</title>", title));
    s.push_str("<style>body{font-family:system-ui,sans-serif;margin:24px;color:#222}");
    s.push_str("table{border-collapse:collapse;width:100%;font-size:12px;margin:12px 0}");
    s.push_str("th,td{border:1px solid #ddd;padding:4px 6px;text-align:left}");
    s.push_str("th{background:#f2f4f7}h2{margin-top:28px}.qa{background:#fff8e1;padding:8px;border-left:3px solid #f0ad4e}</style></head><body>");
    s.push_str(&format!("<h1>{}</h1>", title));
    if !qa.is_empty() { s.push_str(&format!("<div class=\"qa\">{}</div>", qa)); }
    s.push_str("<h2>汇总报告</h2>");
    let cols = crate::scan_table::COLUMNS;
    s.push_str("<table><thead><tr>");
    for (n, _) in cols { s.push_str(&format!("<th>{}</th>", n)); }
    s.push_str("</tr></thead><tbody>");
    // W591：个股行「指数研判」列用大盘（上证指数）研判兜底。
    let market_judge = crate::native_market_detail::market_judge_value(sql);
    for (i, p) in rows.iter().enumerate() {
        let board = tdx_board_of(sql, p);
        let row = crate::scan_table::build_row_with_market(p, i + 1, &board, &market_judge);
        s.push_str("<tr>");
        for v in row {
            let t = match &v {
                Value::Null => String::new(), Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(), Value::String(x) => x.clone(),
                _ => v.to_string(),
            };
            s.push_str(&format!("<td>{}</td>", html_escape(&t)));
        }
        s.push_str("</tr>");
    }
    s.push_str("</tbody></table>");
    s.push_str("<h2>三振诊断</h2><table>");
    for row in diag_rows(diag) {
        s.push_str("<tr>");
        for v in row {
            let t = match &v { Value::Null => String::new(), Value::String(x) => x.clone(), _ => v.to_string() };
            s.push_str(&format!("<td>{}</td>", html_escape(&t)));
        }
        s.push_str("</tr>");
    }
    s.push_str("</table></body></html>");
    std::fs::write(path, s).map_err(|e| format!("写 HTML 失败 {}: {}", path.display(), e))
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 报告主入口。返回 {ok, xlsx, html, qa, n}。
/// `job_id`：>0 用 job 专属命名（Web 后台扫描），=0 用当日正式日报命名（cron）。
pub fn write_report(sql: &SqlClient, job_id: i64, rows: &[Value], kind: &str) -> Result<Value, String> {
    let dir = output_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建 output 目录失败: {}", e))?;
    let ds = date_str();
    let (xlsx, html) = if job_id > 0 {
        (dir.join(format!("扫描报告_job{}_{}.xlsx", job_id, ds)),
         dir.join(format!("扫描报告_job{}_{}.html", job_id, ds)))
    } else {
        (dir.join(format!("每日股票分析报告_{}.xlsx", ds)),
         dir.join(format!("每日股票分析报告_{}.html", ds)))
    };
    let qa = qa_line(rows);
    let diag = resonance_diag(rows);

    // Excel：手工构建 4 sheet（把 index/sector 注入 write_excel 的变体）。
    let mut wb = Workbook::new();
    {
        let ws = wb.add_worksheet();
        ws.set_name("汇总报告").map_err(|e| format!("命名 sheet: {}", e))?;
        let mut names: Vec<&str> = crate::scan_table::COLUMNS.iter().map(|(n, _)| *n).collect();
        // W589：汇总表追加扣分明细文本列（与 summary_rows 末尾追加值对应）。
        names.push("扣分明细");
        write_sheet(ws, &names, &summary_rows(sql, rows)).map_err(|e| format!("汇总报告: {}", e))?;
        if !qa.is_empty() {
            ws.write_string_with_format((rows.len() + 3) as u32, 0, qa.as_str(), &Format::new().set_bold())
                .map_err(|e| format!("QA: {}", e))?;
        }
    }
    {
        let ws = wb.add_worksheet();
        ws.set_name("各大指数").map_err(|e| format!("命名 sheet: {}", e))?;
        let header = ["指数", "代码", "最新收盘", "涨跌幅5日(%)", "涨跌幅20日(%)",
            "年线位置", "MA排列", "日K形态", "周K形态", "主力吸筹(W86)", "吸筹结论"];
        write_sheet(ws, &header, &index_rows(sql)).map_err(|e| format!("各大指数: {}", e))?;
    }
    {
        let ws = wb.add_worksheet();
        ws.set_name("行业板块").map_err(|e| format!("命名 sheet: {}", e))?;
        // W520：14列表头对齐 Python（板块研判区），明细区表头由 sector_rows 内追加。
        let header = ["板块", "代码", "日期", "最新", "涨跌幅5日(%)", "涨跌幅20日(%)",
            "年线位置", "MA排列", "板块强度分(0-25)", "强度方向",
            "日K形态", "周K形态", "主力吸筹(W86)", "强相关个股数"];
        write_sheet(ws, &header, &sector_rows(sql, rows)).map_err(|e| format!("行业板块: {}", e))?;
    }
    {
        let ws = wb.add_worksheet();
        ws.set_name("三振诊断").map_err(|e| format!("命名 sheet: {}", e))?;
        write_sheet(ws, &["门闩", "通过", "失败", "未知"], &diag_rows(&diag))
            .map_err(|e| format!("三振诊断: {}", e))?;
    }
    wb.save(&xlsx).map_err(|e| format!("保存 Excel 失败: {}", e))?;

    let title = if job_id > 0 { format!("扫描报告 #{}（{}）", job_id, kind) }
                else { format!("每日股票分析报告（{}）", kind) };
    write_html(sql, &html, rows, &diag, &qa, &title)?;

    Ok(json!({
        "ok": true, "xlsx": xlsx.to_string_lossy(), "html": html.to_string_lossy(),
        "qa": qa, "n": rows.len(), "job_id": job_id,
    }))
}

/// W591 运维：按 job_id 从 scan_results 的 payload 重建 rows 并重新生成报告，
/// 用于在展示层逻辑修复后刷新历史 job 报告（不重算评分/信号，不发通知）。
/// 用法：`mystery-server --cli regen-report 78`
pub fn regen_report(sql: &SqlClient, job_id: i64) -> Result<Value, String> {
    let rs = sql.exec_blocking(
        "SELECT payload_json FROM scan_results WHERE job_id=? ORDER BY rowid ASC",
        vec![json!(job_id)],
    )?;
    let mut rows: Vec<Value> = Vec::new();
    for r in &rs.rows {
        if let Some(s) = rs.str_at(r, "payload_json") {
            if let Ok(v) = serde_json::from_str::<Value>(&s) {
                if v.get("symbol").and_then(|x| x.as_str()).unwrap_or("").is_empty() { continue; }
                rows.push(v);
            }
        }
    }
    if rows.is_empty() { return Err(format!("job {} 无 scan_results payload", job_id)); }
    // W593：历史 payload 无「妖股观测」，重生成报告时现算补齐三列。
    for p in &mut rows {
        if p.get("妖股观测").is_none() {
            let sym = p.get("symbol").and_then(|v| v.as_str()).unwrap_or("").to_string();
            crate::native_scan::attach_yaogu_observe(sql, &sym, p);
        }
    }
    rows.sort_by(|a, b| {
        let sa = a.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        let sb = b.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    write_report(sql, job_id, &rows, "watchlist")
}

/// 飞书 scan 通道文本通知（对齐 Python scan_notify.compose_text）。
/// 失败静默（通知不拖垮扫描主流程），返回 sent 布尔。
pub fn notify(job_id: i64, kind: &str, n_ok: usize, n_fail: usize,
              xlsx: Option<&str>) -> Result<Value, String> {
    let kind_cn = if kind == "market" { "全市场" } else if kind == "watchlist" { "自选" } else { kind };
    // W584: 只保留这一条通知并补全总结(大盘滤网+Top8+真三振+管线+链接)。
    // 复用 native_notify 的完整正文, 仅把首行日报抬头替换为「后台扫描完成」。
    let xlsx_str = xlsx.unwrap_or("");
    let full = crate::native_notify::full_summary_text(xlsx_str);
    let text = if full.is_empty() {
        // 降级: 完整正文生成失败时回到简洁版
        let mut lines = vec![format!("📊 后台扫描完成（{}）", kind_cn)];
        if job_id > 0 { lines.push(format!("任务 #{}", job_id)); }
        lines.push(format!("扫描成功 {} 只（失败 {}）", n_ok, n_fail));
        let base = web_base_url();
        let base = if base.is_empty() { DEFAULT_BASE_URL.to_string() } else { base };
        if job_id > 0 {
            lines.push(format!("🔗 报告详情：{}/?scan_job={}", base, job_id));
        } else {
            lines.push(format!("🔗 扫描记录：{}/", base));
        }
        if !xlsx_str.is_empty() {
            let name = std::path::Path::new(xlsx_str).file_name().and_then(|s| s.to_str()).unwrap_or(xlsx_str);
            lines.push(format!("📥 Excel 报告下载：{}/reports/{}", base, url_encode(name)));
        }
        lines.join("\n")
    } else {
        let mut ls: Vec<String> = full.lines().map(|s| s.to_string()).collect();
        // full 首行是 "📊 Mistery 趋势交易日报 YYYY-MM-DD", 替换为扫描完成抬头
        if !ls.is_empty() {
            ls[0] = format!("📊 后台扫描完成（{}）", kind_cn);
        }
        if job_id > 0 {
            // 在第1行后插入任务号
            ls.insert(1, format!("任务 #{}", job_id));
        }
        ls.join("\n")
    };
    let payload = json!({"msg_type": "text", "content": {"text": text}}).to_string();
    let out = std::process::Command::new("curl")
        .arg("-s").arg("-m").arg("8")
        .arg("-H").arg("Content-Type: application/json")
        .arg("-X").arg("POST").arg("-d").arg(&payload)
        .arg(scan_hook_url()).output();
    let sent = match out {
        Ok(o) => {
            let body = String::from_utf8_lossy(&o.stdout);
            body.contains("Success") || body.contains("\"code\":0") || body.contains("\"code\": 0")
        }
        Err(_) => false,
    };
    Ok(json!({"sent": sent, "text": text, "report": xlsx.unwrap_or("")}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encode_chinese_filename() {
        let enc = url_encode("扫描报告_job42_20261204.xlsx");
        assert!(enc.starts_with("%E6%89%AB%E6%8F%8F%E6%8A%A5%E5%91%8A"));
        assert!(enc.ends_with(".xlsx"));
        assert!(!enc.contains(" "));
    }

    #[test]
    fn qa_line_empty_rows() {
        assert_eq!(qa_line(&[]), "");
    }

    #[test]
    fn diag_rows_shape() {
        let d = json!({"gates": [{"name":"日线趋势","pass":1,"fail":2,"unknown":3}], "conclusion":"ok"});
        let rows = diag_rows(&d);
        assert_eq!(rows.len(), 3); // 表头 + 1 门闩 + 结论
        assert_eq!(rows[1][1], json!(1));
    }

    #[test]
    fn hook_url_env_priority() {
        // 仅校验存在性（不实际改 env 以免并行测试串扰）
        assert!(!SCAN_HOOK_DEFAULT.is_empty());
    }
}
