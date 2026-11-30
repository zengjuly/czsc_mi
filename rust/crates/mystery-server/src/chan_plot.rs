//! mystery-server::chan_plot —— W236 缠论交互图原生生成（去 Python fork）。
//!
//! 用 mystery_core::chan（czsc-core Rust）算分型/笔/中枢，用 serde_json 直接
//! 构造 plotly Figure（data + layout），套标准 to_html 模板产出自包含 HTML。
//! 口径对齐原版 `CzscAdapter.plot_figure`（K线+MA6+分型+笔+中枢+量+MACD，
//! 三子图 domain 0.62/0.13/0.25、涨红跌绿、czsc MACD 口径柱×2）。
//!
//! 与原版差异（不影响功能）：数值用普通 JSON 数组而非 plotly binary(bdata)
//! 编码——渲染结果一致，规避 numpy 二进制序列化依赖；UUID 每次随机（原版亦如此，
//! 故不做 HTML 逐字节对拍，改对拍 Figure 结构/字段/数值）。

use mystery_core::chan::{self, ChanBar, ChanResult};
use mystery_core::{macd, sma};
use serde_json::{json, Value};
use chrono::Datelike;

/// 主题色（对齐原版 _THEME_COLORS["light"]）。
const C_UP: &str = "#D9463E";      // 涨红
const C_DOWN: &str = "#2E8B57";    // 跌绿
const C_FX: &str = "#8A6BB0";
const C_BI: &str = "#2B5FA8";
const C_ZS_FILL: &str = "rgba(31,60,110,0.14)";
const C_ZS_EDGE: &str = "#1F3C6E";
const C_ZS_OUTER: &str = "#8A9BB5";
const C_BG: &str = "#FFFFFF";
const C_GRID: &str = "#E8E2D4";
const C_TEXT: &str = "#2B2B2B";
const C_MACD_DIFF: &str = "#C78A2E";
const C_MACD_DEA: &str = "#4A76B8";
const MA_COLORS: [&str; 6] = ["#C78A2E", "#B05C9E", "#4A76B8", "#3C9E8F", "#8A6BB0", "#C25B5B"];
const MA_PERIODS: [usize; 6] = [5, 10, 20, 55, 233, 610];

fn dt_iso(s: &str) -> String {
    // 原版 x 轴 datetime64[ns] → "YYYY-MM-DDT00:00:00.000000000"
    let d = &s[..s.len().min(10)];
    format!("{}T00:00:00.000000000", d)
}

/// 从 RowSet（date/open/high/low/close/volume/turn）构造日 K bars（升序）。
pub fn bars_from_rows(
    cols: &[String],
    rows: &[Vec<serde_json::Value>],
) -> Vec<ChanBar> {
    let idx = |k: &str| cols.iter().position(|c| c == k);
    let (di, oi, hi, li, ci, vi, ti) = (
        idx("date"), idx("open"), idx("high"), idx("low"),
        idx("close"), idx("volume"), idx("turn"),
    );
    let g = |r: &[serde_json::Value], i: Option<usize>| -> f64 {
        i.and_then(|k| r.get(k)).and_then(|v| v.as_f64()).unwrap_or(0.0)
    };
    let s = |r: &[serde_json::Value], i: Option<usize>| -> String {
        i.and_then(|k| r.get(k)).and_then(|v| v.as_str()).unwrap_or("").to_string()
    };
    rows.iter().map(|r| ChanBar {
        dt: s(r, di), open: g(r, oi), high: g(r, hi), low: g(r, li),
        close: g(r, ci), vol: g(r, vi), amount: g(r, ti),
    }).collect()
}

/// 日 K → 周/月 K（复刻原版 resample：W-FRI 自然周 / 自然月，
/// OHLC 聚合、成交量额求和、剔除周末、保留最新未完成周期）。
pub fn resample(daily: &[ChanBar], freq: &str) -> Vec<ChanBar> {
    if freq == "1d" { return daily.to_vec(); }
    // 按 (年, 周或月) 分组。周用 ISO 周，锚点取该组最后日期（周五近似）。
    let mut groups: std::collections::BTreeMap<String, Vec<&ChanBar>> =
        std::collections::BTreeMap::new();
    for b in daily {
        if b.dt.len() < 10 { continue; }
        let y = &b.dt[0..4];
        let mo = &b.dt[5..7];
        let day = &b.dt[8..10];
        // 剔除 weekend（原版 dayofweek<5）
        if let (Ok(yy), Ok(mm), Ok(dd)) = (y.parse::<i32>(), mo.parse::<u32>(), day.parse::<u32>()) {
            if chrono::NaiveDate::from_ymd_opt(yy, mm, dd)
                .map(|d| d.weekday().num_days_from_monday() >= 5).unwrap_or(false) { continue; }
        }
        let key = if freq == "1M" {
            format!("{}-{}", y, mo)
        } else {
            // 自然周：以ISO周编号归一
            let iso = chrono::NaiveDate::parse_from_str(&b.dt[..10], "%Y-%m-%d")
                .map(|d| d.iso_week().week()).unwrap_or(0);
            format!("{}-W{:02}", y, iso)
        };
        groups.entry(key).or_default().push(b);
    }
    let mut out = Vec::new();
    for (_k, g) in groups {
        if g.is_empty() { continue; }
        let first = g[0];
        let last = g[g.len() - 1];
        let high = g.iter().map(|b| b.high).fold(f64::NEG_INFINITY, f64::max);
        let low = g.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
        let vol: f64 = g.iter().map(|b| b.vol).sum();
        let amount: f64 = g.iter().map(|b| b.amount).sum();
        out.push(ChanBar {
            dt: last.dt.clone(), open: first.open, high, low,
            close: last.close, vol, amount,
        });
    }
    out
}

fn dt_shape(s: &str) -> String {
    // shapes 的 x0/x1 用 pd.to_datetime → "YYYY-MM-DDT00:00:00"
    let d = &s[..s.len().min(10)];
    format!("{}T00:00:00", d)
}

/// 生成缠论 HTML。symbol 仅用于标题。
/// bars 需按时间升序、全集（tail_bars 在此截断）。
pub fn plot_html(
    bars: &[ChanBar],
    symbol: &str,
    freq_label: &str,
    tail_bars: usize,
    min_bi_len: usize,
    partial_note: &str,
) -> Result<String, String> {
    if bars.len() < 30 {
        return Err(format!("insufficient bars: {}", bars.len()));
    }
    let n_all = bars.len();
    let start = if tail_bars > 0 && tail_bars < n_all { n_all - tail_bars } else { 0 };
    let window = &bars[start..];

    let c: ChanResult = chan::build(bars, "1d", min_bi_len, 50);

    // ---- x（尾窗） ----
    let x: Vec<String> = window.iter().map(|b| dt_iso(&b.dt)).collect();
    let closes_all: Vec<f64> = bars.iter().map(|b| b.close).collect();

    // ---- 13 traces ----
    let mut traces: Vec<Value> = Vec::new();

    // 1) K线（普通数组编码）
    traces.push(json!({
        "type": "candlestick", "name": "K线",
        "x": x,
        "open": window.iter().map(|b| b.open).collect::<Vec<_>>(),
        "high": window.iter().map(|b| b.high).collect::<Vec<_>>(),
        "low": window.iter().map(|b| b.low).collect::<Vec<_>>(),
        "close": window.iter().map(|b| b.close).collect::<Vec<_>>(),
        "increasing": {"line": {"color": C_UP}, "fillcolor": C_UP},
        "decreasing": {"line": {"color": C_DOWN}, "fillcolor": C_DOWN},
    }));

    // 2) MA 5/10/20/55/233/610（全集滚动均值 → 截窗）
    for (k, &p) in MA_PERIODS.iter().enumerate() {
        let full = sma(&closes_all, p);
        let vy: Vec<Value> = full[start..].iter().map(|v| match v {
            Some(x) => json!(x), None => Value::Null,
        }).collect();
        traces.push(json!({
            "type": "scatter", "name": format!("MA{}", p), "mode": "lines",
            "x": x, "y": vy,
            "line": {"color": MA_COLORS[k], "width": 1.1},
            "hovertemplate": format!("MA{} %{{y:.2f}}<extra></extra>", p),
        }));
    }

    // 3) 分型（同 time 去重保首）
    let mut fx_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut fx_pts: Vec<(String, f64)> = Vec::new();
    for fx in c.c.get_fx_list() {
        let d = fx.dt.format("%Y-%m-%d").to_string();
        if d.as_str() < window[0].dt.as_str() { continue; }
        if fx_seen.insert(d.clone()) { fx_pts.push((dt_iso(&d), fx.fx)); }
    }
    if !fx_pts.is_empty() {
        traces.push(json!({
            "type": "scatter", "name": "分型", "mode": "lines",
            "x": fx_pts.iter().map(|p| p.0.clone()).collect::<Vec<_>>(),
            "y": fx_pts.iter().map(|p| p.1).collect::<Vec<_>>(),
            "line": {"color": C_FX, "width": 1, "dash": "dot"},
            "hovertemplate": "分型 %{y:.2f}<extra></extra>",
        }));
    }

    // 4) 笔（端点折线，同 time 去重保后）
    let mut bi_map: std::collections::BTreeMap<String, f64> = std::collections::BTreeMap::new();
    for bi in c.c.get_finished_bis() {
        let da = bi.fx_a.dt.format("%Y-%m-%d").to_string();
        let db = bi.fx_b.dt.format("%Y-%m-%d").to_string();
        if db.as_str() < window[0].dt.as_str() { continue; }
        bi_map.insert(da, bi.fx_a.fx);
        bi_map.insert(db, bi.fx_b.fx);
    }
    if !bi_map.is_empty() {
        traces.push(json!({
            "type": "scatter", "name": "笔", "mode": "lines",
            "x": bi_map.keys().map(|k| dt_iso(k)).collect::<Vec<_>>(),
            "y": bi_map.values().copied().collect::<Vec<_>>(),
            "line": {"color": C_BI, "width": 1.6},
            "hovertemplate": "笔 %{y:.2f}<extra></extra>",
        }));
    }

    // 5) 中枢 shapes + annotations
    let mut shapes: Vec<Value> = Vec::new();
    let mut annotations: Vec<Value> = Vec::new();
    for z in &c.zs {
        let edt = z.edt.format("%Y-%m-%d").to_string();
        if edt.as_str() < window[0].dt.as_str() { continue; }
        let sdt = z.sdt.format("%Y-%m-%d").to_string();
        shapes.push(json!({
            "type": "rect", "xref": "x", "yref": "y",
            "x0": dt_shape(&sdt), "x1": dt_shape(&edt),
            "y0": z.zd, "y1": z.zg,
            "fillcolor": C_ZS_FILL, "line": {"color": C_ZS_EDGE, "width": 1},
        }));
        shapes.push(json!({
            "type": "rect", "xref": "x", "yref": "y",
            "x0": dt_shape(&sdt), "x1": dt_shape(&edt),
            "y0": z.dd, "y1": z.gg,
            "fillcolor": "rgba(0,0,0,0)",
            "line": {"color": C_ZS_OUTER, "width": 1, "dash": "dot"},
        }));
        annotations.push(json!({
            "xref": "x", "yref": "y", "x": dt_shape(&sdt), "y": z.zg,
            "text": format!("中枢 {}笔", z.bis.len()), "showarrow": false,
            "font": {"size": 10, "color": C_ZS_EDGE},
            "xanchor": "left", "yanchor": "bottom",
        }));
    }

    // 6) 成交量（colorscale 0/1）
    traces.push(json!({
        "type": "bar", "name": "成交量",
        "x": x,
        "y": window.iter().map(|b| b.vol).collect::<Vec<_>>(),
        "marker": {"color": window.iter().map(|b| if b.close >= b.open {1.0} else {0.0}).collect::<Vec<_>>(),
                   "colorscale": [[0, C_DOWN], [1, C_UP]], "showscale": false},
        "opacity": 0.75, "hovertemplate": "量 %{y:,.0f}<extra></extra>",
        "xaxis": "x2", "yaxis": "y2",
    }));

    // 7) MACD（czsc 口径：首值种子 EMA + 柱×2）
    let (dif_all, dea_all, hist_all) = macd(&closes_all, 12, 26, 9);
    let slice_dif: Vec<f64> = dif_all[start..].to_vec();
    let slice_dea: Vec<f64> = dea_all[start..].to_vec();
    let slice_hist: Vec<f64> = hist_all[start..].to_vec();
    traces.push(json!({
        "type": "scatter", "name": "DIFF", "x": x, "y": slice_dif,
        "line": {"color": C_MACD_DIFF, "width": 1},
        "hovertemplate": "DIFF %{y:.3f}<extra></extra>", "xaxis": "x3", "yaxis": "y3",
    }));
    traces.push(json!({
        "type": "scatter", "name": "DEA", "x": x, "y": slice_dea,
        "line": {"color": C_MACD_DEA, "width": 1},
        "hovertemplate": "DEA %{y:.3f}<extra></extra>", "xaxis": "x3", "yaxis": "y3",
    }));
    traces.push(json!({
        "type": "bar", "name": "MACD", "x": x, "y": slice_hist,
        "marker": {"color": slice_hist.iter().map(|v| if *v >= 0.0 {1.0} else {0.0}).collect::<Vec<_>>(),
                   "colorscale": [[0, C_DOWN], [1, C_UP]], "showscale": false},
        "hovertemplate": "MACD %{y:.3f}<extra></extra>", "xaxis": "x3", "yaxis": "y3",
    }));

    // 8) 子图标题 annotations
    annotations.push(json!({
        "xref": "x2 domain", "yref": "y2 domain", "x": 0.5, "y": 1.0,
        "text": "成交量", "showarrow": false, "font": {"size": 12},
        "xanchor": "center", "yanchor": "bottom",
    }));
    annotations.push(json!({
        "xref": "x3 domain", "yref": "y3 domain", "x": 0.5, "y": 1.0,
        "text": "MACD(12,26,9)", "showarrow": false, "font": {"size": 12},
        "xanchor": "center", "yanchor": "bottom",
    }));

    // ---- layout ----
    let title = format!(
        "{} 缠论结构（{}{}）<span style='font-size:11px; color:#888'>　MACD: czsc 口径（首值种子+柱×2），与规则分口径不同</span>",
        symbol, freq_label, partial_note
    );
    let layout = json!({
        "title": {"text": title},
        "height": 720,
        "margin": {"l": 40, "r": 20, "t": 64, "b": 24},
        "paper_bgcolor": C_BG, "plot_bgcolor": C_BG,
        "font": {"color": C_TEXT, "size": 12},
        "legend": {"orientation": "h", "yanchor": "bottom", "y": 1.0, "x": 0},
        "hovermode": "x unified",
        "xaxis": {"domain": [0.0, 1.0], "anchor": "y", "matches": "x3", "showticklabels": false, "type": "date", "showgrid": true, "gridcolor": C_GRID, "rangeslider": {"visible": false}},
        "yaxis": {"domain": [0.4172, 1.0], "anchor": "x", "gridcolor": C_GRID, "zerolinecolor": C_GRID},
        "xaxis2": {"domain": [0.0, 1.0], "anchor": "y2", "matches": "x3", "showticklabels": false, "type": "date", "showgrid": true, "gridcolor": C_GRID},
        "yaxis2": {"domain": [0.265, 0.3872], "anchor": "x2", "gridcolor": C_GRID, "zerolinecolor": C_GRID},
        "xaxis3": {"domain": [0.0, 1.0], "anchor": "y3", "type": "date", "showgrid": true, "gridcolor": C_GRID},
        "yaxis3": {"domain": [0.0, 0.235], "anchor": "x3", "gridcolor": C_GRID, "zerolinecolor": C_GRID},
        "shapes": shapes, "annotations": annotations,
    });

    let figure = json!({"data": traces, "layout": layout});
    Ok(wrap_html(&figure.to_string()))
}

/// 复刻 plotly `fig.to_html(full_html=True, include_plotlyjs="cdn")` 的模板。
/// plotly.js 走同源 /api/plotly.js（与原版本地化一致）。
fn wrap_html(figure_json: &str) -> String {
    // 简易 UUID v4（不需要密码学强度，仅 DOM id 唯一）。
    let id = format!("{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
        now_nanos() as u32, (now_nanos() >> 12) as u16 & 0x0fff,
        (now_nanos() >> 20) as u16 & 0x0fff, (now_nanos() >> 28) as u16 & 0x0fff,
        now_nanos() & 0x0fff_ffff_ffff);
    format!(concat!(
        "<!doctype html>\n<html>\n<head>\n    <meta charset=\"utf-8\" />\n",
        "    <style>html, body {{height: 100%;}}</style>\n</head>\n<body>\n",
        "    <div style=\"height:720px; width:100%;\">                        <script>window.PlotlyConfig = {{MathJaxConfig: 'local'}};</script>\n",
        "        <script charset=\"utf-8\" src=\"/api/plotly.js\"></script>                <div id=\"{id}\" class=\"plotly-graph-div\" style=\"height:100%; width:100%;\"></div>            <script>                window.PLOTLYENV=window.PLOTLYENV || {{}};                                if (document.getElementById(\"{id}\")) {{                    Plotly.newPlot(                        \"{id}\",                        ",
        "{figure},                        {{\"responsive\": true}}                    )                }};            </script>        </div>\n</body>\n</html>"
    ), id = id, figure = figure_json)
}

fn now_nanos() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars() -> Vec<ChanBar> {
        (0..120).map(|i| {
            let phase = i / 10;
            let dir = if phase % 2 == 0 { 1.0 } else { -1.0 };
            let close = 100.0 + dir * (i % 10) as f64 * 1.5 + phase as f64;
            ChanBar {
                dt: format!("2024-{:02}-{:02}", (i / 28) + 1, (i % 28) + 1),
                open: close - dir * 0.3, high: close + 0.8, low: close - 0.8, close,
                vol: 1000.0 + i as f64, amount: 10000.0,
            }
        }).collect()
    }

    #[test]
    fn plot_html_has_all_traces() {
        let html = plot_html(&bars(), "600872.SH", "日线", 60, 7, "").unwrap();
        assert!(html.contains("Plotly.newPlot"));
        assert!(html.contains("K线"));
        assert!(html.contains("MA5"));
        assert!(html.contains("MA610"));
        assert!(html.contains("成交量"));
        assert!(html.contains("MACD(12,26,9)"));
        assert!(html.contains("/api/plotly.js"));
    }
}
