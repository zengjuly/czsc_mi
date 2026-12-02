//! mystery-server::native_report —— W233 扫描报告详情板块分析页原生实现。
//! 去 Python 桥接：用 calamine 纯 Rust 读生产 Excel 三 sheet（各大指数/行业板块/三振诊断），
//! 复刻 report_context_panel.py 的 _sheet_table + 强相关个股拆分，口径零偏差。
//! W265：job 专属报告缺失时回退到最新正式日报（对齐 Python W162 _daily_report_path），
//! 并兼容日报 `sz.300364` 小写前缀个股代码，修复「板块分析页空白」。

use calamine::{open_workbook, Data, Reader, Xlsx};
use serde_json::{json, Value};
use std::path::PathBuf;

fn output_dir() -> PathBuf {
    PathBuf::from(std::env::var("MYSTERY_OUTPUT_DIR")
        .unwrap_or_else(|_| "/home/ubuntu/stock/output".into()))
}

/// Data → JSON 值（对齐 openpyxl data_only 的 Python 类型）。
fn data_to_json(d: &Data) -> Value {
    match d {
        Data::String(s) => json!(s),
        Data::Int(v) => json!(v),
        Data::Float(v) => json!(v),
        Data::Bool(v) => json!(v),
        Data::DateTime(v) => json!(format!("{}", v)),
        Data::Empty => json!(""),
        Data::Error(e) => json!(format!("{:?}", e)),
        Data::DateTimeIso(s) => json!(s),
        Data::DurationIso(s) => json!(s),
        _ => json!(""),
    }
}

/// 复刻 _sheet_table：首行列名（空值→""，去尾部空列）；数据行 None→""，跳全空行。
fn sheet_table(range: &calamine::Range<Data>) -> (Vec<String>, Vec<Vec<Value>>) {
    let mut rows_iter = range.rows();
    let header = match rows_iter.next() {
        Some(r) => r,
        None => return (vec![], vec![]),
    };
    let mut columns: Vec<String> = header.iter().map(|c| match c {
        Data::String(s) => s.clone(),
        Data::Empty => String::new(),
        _ => format!("{}", c),
    }).collect();
    while columns.last().map(|s| s.is_empty()).unwrap_or(false) { columns.pop(); }
    let width = if columns.is_empty() { header.len() } else { columns.len() };
    let mut rows = Vec::new();
    for r in rows_iter {
        let vals: Vec<Value> = r.iter().take(width).map(data_to_json).collect();
        let all_empty = vals.iter().all(|v| match v {
            Value::String(s) => s.is_empty(),
            Value::Null => true,
            _ => false,
        });
        if all_empty { continue; }
        rows.push(vals);
    }
    (columns, rows)
}

/// 股票代码识别：同时接受 `600519.SH`（大写后缀·点）与 `sz.300364` / `bj.920021`
/// （小写前缀·点）两种生产写法。W265 前仅认前者，导致回退到日报后强相关个股明细全空。
fn is_stock_code(s: &str) -> bool {
    let s = s.trim();
    if s.len() == 9 {
        let digits = &s[..6];
        let suffix = &s[6..];
        if digits.chars().all(|c| c.is_ascii_digit()) && matches!(suffix, ".SH"|".SZ"|".BJ") {
            return true;
        }
    }
    let mut parts = s.split('.');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(pre), Some(num), None) if matches!(pre, "sh"|"sz"|"bj") =>
            num.len() == 6 && num.chars().all(|c| c.is_ascii_digit()),
        _ => false,
    }
}

pub fn context(job_id: i64) -> Value {
    if job_id <= 0 { return json!({"ok":false,"error":"bad job_id"}); }
    // 选最新报告：扫描报告_job{id}_*.xlsx，按文件名倒序。
    let pattern = format!("扫描报告_job{}_*.xlsx", job_id);
    let mut files: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(output_dir()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(&format!("扫描报告_job{}_", job_id)) && name.ends_with(".xlsx") {
                files.push(e.path());
            }
        }
    }
    files.sort_by(|a, b| b.cmp(a)); // 倒序（最新在前）
    // W265：对齐 Python W162 `_daily_report_path()` 回退——生产后台扫描/cron 日报
    // 落盘用「每日股票分析报告_YYYYMMDD.xlsx」，并无 job 专属命名；找不到 job
    // 专属报告时回退到最新正式日报（排除「回放」），保证板块分析页不再空白。
    let (path, fallback) = match files.first() {
        Some(p) => (p.clone(), false),
        None => {
            let mut daily: Vec<PathBuf> = Vec::new();
            if let Ok(rd) = std::fs::read_dir(output_dir()) {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name.starts_with("每日股票分析报告_") && name.ends_with(".xlsx")
                        && !name.contains("回放") {
                        daily.push(e.path());
                    }
                }
            }
            daily.sort_by(|a, b| b.cmp(a));
            match daily.first() {
                Some(p) => (p.clone(), true),
                None => return json!({"ok":false,"error":"no report","job_id":job_id}),
            }
        }
    };
    let name = path.file_name().and_then(|x| x.to_str()).unwrap_or("").to_string();
    let date_part = name.rsplit_once('_')
        .map(|(_, d)| d.trim_end_matches(".xlsx").to_string()).unwrap_or_default();

    let mut wb: Xlsx<_> = match open_workbook(&path) {
        Ok(w) => w,
        Err(e) => return json!({"ok":false,"error":format!("open: {}", e),"report":name}),
    };
    let names = wb.sheet_names();
    let mut tables = serde_json::Map::new();
    for (key, sheet) in [("indexes","各大指数"),("sectors","行业板块"),("diag","三振诊断")] {
        if names.iter().any(|n| n == sheet) {
            if let Ok(range) = wb.worksheet_range(sheet) {
                let (cols, rows) = sheet_table(&range);
                tables.insert(key.into(), json!({"columns":cols,"rows":rows}));
                continue;
            }
        }
        tables.insert(key.into(), json!({"columns":[],"rows":[]}));
    }

    // 行业板块 sheet 拆分：前段是板块研判，后段是强相关个股明细。
    let sec = tables.get("sectors").cloned().unwrap_or(json!({"columns":[],"rows":[]}));
    let sec_rows = sec.get("rows").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut split = sec_rows.len();
    let code_re = is_stock_code;
    for (i, row) in sec_rows.iter().enumerate() {
        let arr = match row.as_array() { Some(a) => a, None => continue };
        let c0 = arr.get(0).and_then(|x| x.as_str()).unwrap_or("");
        let c1 = arr.get(1).and_then(|x| x.as_str()).unwrap_or("");
        if !c0.is_empty() && !c0.starts_with("ths_") && !c1.is_empty() && c0 == "板块" {
            split = i; break;
        }
        if arr.len() >= 3 && c0.starts_with("ths_") {
            let c2 = arr.get(2).and_then(|x| x.as_str()).unwrap_or("");
            if code_re(c2) { split = i; break; }
        }
    }
    let sec_only: Vec<Value> = sec_rows[..split].to_vec();
    let rel_rows: Vec<Value> = sec_rows[split..].to_vec();
    tables.insert("sectors".into(), json!({"columns":sec.get("columns").cloned().unwrap_or(json!([])),"rows":sec_only}));
    // 明细区仅保留第3列为股票代码（dddddd.SH/SZ/BJ）的真实行，取前7列。
    let rel_clean: Vec<Value> = rel_rows.iter().filter_map(|r| {
        let arr = r.as_array()?;
        if arr.len() < 3 { return None; }
        let c2 = arr.get(2)?.as_str().unwrap_or("");
        if !code_re(c2.trim()) { return None; }
        Some(json!(arr[..arr.len().min(7)].to_vec()))
    }).collect();
    tables.insert("related".into(), json!({
        "columns":["板块","强相关个股","代码","相关系数","本期已分析","评分","吸筹"],
        "rows":rel_clean,
    }));

    let mut out = serde_json::Map::new();
    out.insert("ok".into(), json!(true));
    out.insert("job_id".into(), json!(job_id));
    out.insert("report".into(), json!(name));
    out.insert("report_date".into(), json!(date_part));
    out.insert("fallback".into(), json!(fallback));
    for (k, v) in tables { out.insert(k, v); }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w265_stock_code_both_formats() {
        // 生产日报写法（小写前缀·点）
        assert!(is_stock_code("sz.300364"));
        assert!(is_stock_code("sh.600519"));
        assert!(is_stock_code("bj.920021"));
        assert!(is_stock_code(" sz.300364 "));
        // 旧 job 报告写法（大写后缀·点）
        assert!(is_stock_code("300364.SZ"));
        assert!(is_stock_code("600519.SH"));
        assert!(is_stock_code("920021.BJ"));
        // 非股票代码
        assert!(!is_stock_code("ths_881164"));
        assert!(!is_stock_code("881101"));
        assert!(!is_stock_code("sz.30036"));
        assert!(!is_stock_code("xx.300364"));
        assert!(!is_stock_code(""));
    }
}
