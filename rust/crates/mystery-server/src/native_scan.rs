//! mystery-server::native_scan —— 板块成分股扫描原生化（W498）。
//!
//! 去除 `sector_scan_panel.py` 的 `stocks` / `top10` 两个子命令桥接，
//! 与「全市场扫描 / 个股详情」共用同一套 Rust 原生口径：
//!   - `stocks`：直接读 `stock_sector_rel`（data::SqlClient::sector_stocks），
//!     返回 Python 契约 `{ok, code, n, stocks:[{stock_code, code_name}]}`。
//!   - `top10`：取前 10 只成分股，逐只取最新 payload 快照（与个股详情
//!     `/api/stock/analyze-live` 完全同源，`AnalysisResult.to_dict()` 全字段），
//!     按 score 降序；并落一笔 scan_jobs + scan_results（scan_type=sector:{name}），
//!     与原版 `scan_market` 的写库口径一致。
//!
//! 快照缺失时以 `mystery_core::analyze_payload::assemble_payload` 实时兜底
//! （数据层喂入日K/指数/财务/MACD/行业），保证无快照环境也能出结果。
//!
//! W499：`bg` 后台全量扫描也原生化——`bg_sector_scan` 由 systemd-run 拉起的
//! `mystery-server --bg-sector` 子进程执行：逐只取快照/实时 payload（与 top10
//! 同源、W498 已对拍 diff=0），节流写 `bg_task_log` 进度心跳，落 scan_jobs/
//! scan_results，最后写终态。彻底去除 `sector_scan_panel.py bg` 桥接。

use serde_json::{json, Value};

use crate::data::{db_code_of, local_iso_now, sector_ti_code, RowSet, SqlClient};

/// W587：读取年线滤网评分规则覆盖层（Web「运行时配置」保存）。
/// 优先级：显式 env > czsc_mi/data > mystery-runtime/data > 包目录 data。
/// 返回 core 期望的稀疏 JSON {mode, per_pct, cap, ma_period}；
/// 缺失/损坏 → None（交给 YearlineFilterCfg::default 兜底 hard）。
fn yearline_filter_cfg_value() -> Option<Value> {
    // (env键, core短键)
    let keys = [
        ("MYSTERY_YLFILTER_MODE", "mode"),
        ("MYSTERY_YLFILTER_PER_PCT", "per_pct"),
        ("MYSTERY_YLFILTER_CAP", "cap"),
        ("MYSTERY_YLFILTER_MA_PERIOD", "ma_period"),
        // W590：7 项扣分比例（0..1）
        ("MYSTERY_YLFILTER_W_CLOSE_BASE", "w_close_base"),
        ("MYSTERY_YLFILTER_W_CLOSE_MA60", "w_close_ma60"),
        ("MYSTERY_YLFILTER_W_MA5_BASE", "w_ma5_base"),
        ("MYSTERY_YLFILTER_W_MA10_BASE", "w_ma10_base"),
        ("MYSTERY_YLFILTER_W_MA20_BASE", "w_ma20_base"),
        ("MYSTERY_YLFILTER_W_MA60_BASE", "w_ma60_base"),
        ("MYSTERY_YLFILTER_W_BULL", "w_bull"),
    ];
    let mut out = serde_json::Map::new();
    // 1) 覆盖层文件
    let candidates = [
        "/home/ubuntu/stock/czsc_mi/data/yearline_filter_override.json",
        "/home/ubuntu/stock/mystery-runtime/data/yearline_filter_override.json",
    ];
    let mut file_vals: Option<serde_json::Map<String, Value>> = None;
    for p in candidates {
        if let Ok(t) = std::fs::read_to_string(p) {
            if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&t) {
                file_vals = Some(m);
                break;
            }
        }
    }
    // 2) 显式 env 优先，其次覆盖层文件；统一转成 core 短键名
    for (ek, short) in keys {
        let raw = std::env::var(ek).ok().filter(|v| !v.trim().is_empty())
            .or_else(|| file_vals.as_ref().and_then(|m| m.get(ek).map(|v| v.to_string().trim_matches('"').to_string())));
        if let Some(s) = raw {
            if short == "mode" {
                out.insert(short.to_string(), json!(s));
            } else if let Ok(n) = s.parse::<f64>() {
                out.insert(short.to_string(), json!(n));
            }
        }
    }
    if out.is_empty() { None } else { Some(Value::Object(out)) }
}

/// stock_sector_rel 里存的是库内格式 `sh.600519`；scan_results.symbol 用
/// `600519.SH`。对齐 data::db_code_of 的逆向口径。
pub fn symbol_of(db_code: &str) -> String {
    let s = db_code.trim();
    if let Some((left, right)) = s.split_once('.') {
        let ru = right.to_ascii_uppercase();
        if matches!(ru.as_str(), "SH" | "SZ" | "BJ") && !left.is_empty() {
            return format!("{}.{}", left, ru);
        }
        // 已是 sh.600519 → 600519.SH
        if left.len() <= 2 && right.chars().all(|c| c.is_ascii_digit()) {
            return format!("{}.{}", right, left.to_ascii_uppercase());
        }
    }
    s.to_string()
}

/// 只读：板块成分股（对齐 sector_scan_panel.py::cmd_stocks 的返回契约）。
/// W175 自动同步兜底：本地 rel 表无成分股时，尝试用网络板块成分股补一次
/// （不写库，仅本次返回；生产库已全量回填，通常不会触发）。
pub fn sector_stocks_native(sql: &SqlClient, code: &str) -> Result<Value, String> {
    // 前端传入纯 6 位（881167）或 881167.TI；归一化到 rel 表 .TI 格式。
    let ti = sector_ti_code(code);
    let rs: RowSet = sql.exec_blocking(
        "SELECT r.stock_code, i.code_name \
         FROM stock_sector_rel r \
         LEFT JOIN stock_industry_info i ON i.code=r.stock_code \
         WHERE r.sector_code=? ORDER BY r.is_primary DESC",
        vec![json!(ti)],
    )?;
    let mut stocks: Vec<Value> = Vec::new();
    for row in &rs.rows {
        let stock_code = rs.str_at(row, "stock_code").unwrap_or_default();
        let code_name = rs.str_at(row, "code_name").unwrap_or_default();
        stocks.push(json!({"stock_code": stock_code, "code_name": code_name}));
    }
    Ok(json!({
        "ok": true, "code": code, "n": stocks.len(), "stocks": stocks,
    }))
}

/// 取某 symbol 的最新完整 payload 快照（与个股详情 analyze-live 同源）。
fn snapshot_payload(sql: &SqlClient, symbol: &str) -> Option<Value> {
    let rs = sql.exec_blocking(
        "SELECT payload_json FROM scan_results WHERE symbol=? \
         ORDER BY job_id DESC LIMIT 1",
        vec![json!(symbol)],
    ).ok()?;
    let raw = rs.str_at(rs.rows.first()?, "payload_json")?;
    serde_json::from_str::<Value>(&raw).ok()
}

/// 实时兜底：从 DB 读日K + 指数 + 财务 + MACD + 行业，用 core 编排完整 payload。
/// `include_detail`：top10 对齐 include_detail=False；bg 对齐 True（完整明细）。
/// W503：`full_daily` 控制日K根数——false=末300根（bg/top10 快路径），
/// true=全量（个股实时分析，对齐 Python analyze_one_stock 读全量库的口径）。
/// W576：板块/指数代码从 sector_kline 读日K，转成个股同构 Bar。
/// 覆盖库内 tdx_880418 / ths_881105 / 裸 880418 三种格式；sector_kline 无
/// turn/pctChg，填 0（与个股在线源缺数同口径，不影响评分/缠论主计算）。
fn sector_bars(sql: &SqlClient, symbol: &str, full_daily: bool) -> Vec<mystery_core::analyze_payload::Bar> {
    use mystery_core::analyze_payload::Bar;
    let digits: String = symbol.trim().split('.').next().unwrap_or("")
        .chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() != 6 { return vec![]; }
    let tail = if full_daily { String::new() } else { " LIMIT 300".to_string() };
    let sql_txt = format!(
        "SELECT date, open, high, low, close, volume, amount FROM ( \
         SELECT trade_date AS date, open, high, low, close, volume, amount \
         FROM sector_kline WHERE sector_code IN ('tdx_{d}','ths_{d}','{d}') \
         ORDER BY trade_date DESC{tail} ) ORDER BY date ASC",
        d = digits, tail = tail);
    let rs = match sql.exec_blocking(&sql_txt, vec![]) { Ok(v) => v, Err(_) => return vec![] };
    let mut out: Vec<Bar> = Vec::with_capacity(rs.rows.len());
    for r in &rs.rows {
        let c = rs.f64_at(r, "close").unwrap_or(0.0);
        if !c.is_finite() || c <= 0.0 { continue; }
        out.push(Bar {
            date: rs.str_at(r, "date").unwrap_or_default().chars().take(10).collect::<String>(),
            open: rs.f64_at(r, "open").unwrap_or(0.0),
            high: rs.f64_at(r, "high").unwrap_or(0.0),
            low: rs.f64_at(r, "low").unwrap_or(0.0),
            close: c,
            volume: rs.f64_at(r, "volume").unwrap_or(0.0),
            amount: rs.f64_at(r, "amount").unwrap_or(0.0),
            turn: 0.0,
            pct_chg: 0.0,
        });
    }
    out
}

fn live_payload_ex(sql: &SqlClient, symbol: &str, include_detail: bool, full_daily: bool) -> Option<Value> {
    use mystery_core::analyze_payload::{assemble_payload, Bar, PayloadInput};

    let dbc = db_code_of(symbol);
    let bars_sql = if full_daily {
        "SELECT date, open, high, low, close, volume, amount, turn, pctChg \
         FROM stock_kline_data WHERE code=? AND period='daily' ORDER BY date ASC"
    } else {
        "SELECT date, open, high, low, close, volume, amount, turn, pctChg \
         FROM (SELECT date, open, high, low, close, volume, amount, turn, pctChg \
               FROM stock_kline_data WHERE code=? AND period='daily' \
               ORDER BY date DESC LIMIT 300) ORDER BY date ASC"
    };
    let bars_rs = sql.exec_blocking(bars_sql, vec![json!(dbc)]).ok()?;
    let bars: Vec<Bar> = bars_rs.rows.iter().map(|r| Bar {
        date: bars_rs.str_at(r, "date").unwrap_or_default(),
        open: bars_rs.f64_at(r, "open").unwrap_or(0.0),
        high: bars_rs.f64_at(r, "high").unwrap_or(0.0),
        low: bars_rs.f64_at(r, "low").unwrap_or(0.0),
        close: bars_rs.f64_at(r, "close").unwrap_or(0.0),
        volume: bars_rs.f64_at(r, "volume").unwrap_or(0.0),
        amount: bars_rs.f64_at(r, "amount").unwrap_or(0.0),
        turn: bars_rs.f64_at(r, "turn").unwrap_or(0.0),
        pct_chg: bars_rs.f64_at(r, "pctChg").unwrap_or(0.0),
    }).collect();
    // W576：个股K线为空时，板块/指数回退 sector_kline，使自选扫描里的板块/指数
    // 能走完整分析（进评分/Top8/Excel），而不是计入 failed。
    let bars: Vec<Bar> = if bars.is_empty() {
        sector_bars(sql, symbol, full_daily)
    } else { bars };
    if bars.is_empty() { return None; }

    // 上证指数日K（大盘腿）。
    let idx_rs = sql.exec_blocking(
        "SELECT date, close, volume, amount, turn, pctChg FROM \
         (SELECT date, close, volume, amount, turn, pctChg FROM stock_kline_data \
          WHERE code='sh.000001' AND period='daily' \
          ORDER BY date DESC LIMIT 300) ORDER BY date ASC",
        vec![],
    ).ok()?;
    let index: Vec<Bar> = idx_rs.rows.iter().map(|r| Bar {
        date: idx_rs.str_at(r, "date").unwrap_or_default(),
        open: 0.0,
        high: idx_rs.f64_at(r, "close").unwrap_or(0.0),
        low: idx_rs.f64_at(r, "close").unwrap_or(0.0),
        close: idx_rs.f64_at(r, "close").unwrap_or(0.0),
        volume: idx_rs.f64_at(r, "volume").unwrap_or(0.0),
        amount: idx_rs.f64_at(r, "amount").unwrap_or(0.0),
        turn: idx_rs.f64_at(r, "turn").unwrap_or(0.0),
        pct_chg: idx_rs.f64_at(r, "pctChg").unwrap_or(0.0),
    }).collect();

    // 财务（透传给 payload.financial，前端只读展示）。
    // W504：full_daily=true（个股实时兜底）改为 Python get_financial 的小写键契约
    // （report_date/roe/roe_avg/...），与前端 jfmt("roe") 及金标逐字段对齐；
    // full_daily=false（bg/top10 快路径）保留原中文键，行为零变化。
    let fin_rs = sql.exec_blocking(
        "SELECT report_date, roe, roe_avg, np_margin, gp_margin, net_profit, eps_ttm, \
         PB, PE, divid_cash, dividend_yield, dividend_per_share \
         FROM stock_financial_data WHERE code=? ORDER BY report_date DESC LIMIT 1",
        vec![json!(dbc)],
    ).ok();
    let financial = fin_rs.and_then(|rs| rs.rows.first().map(|r| {
        if full_daily {
            json!({
                "report_date": rs.str_at(r, "report_date").unwrap_or_default(),
                "roe": rs.f64_at(r, "roe"),
                "roe_avg": rs.f64_at(r, "roe_avg"),
                "np_margin": rs.f64_at(r, "np_margin"),
                "gp_margin": rs.f64_at(r, "gp_margin"),
                "net_profit": rs.f64_at(r, "net_profit"),
                "eps_ttm": rs.f64_at(r, "eps_ttm"),
                "PB": rs.f64_at(r, "PB"),
                "PE": rs.f64_at(r, "PE"),
                "divid_cash": rs.f64_at(r, "divid_cash"),
                "dividend_yield": rs.f64_at(r, "dividend_yield"),
                "dividend_per_share": rs.f64_at(r, "dividend_per_share"),
            })
        } else {
            json!({
                "报告期": rs.str_at(r, "report_date").unwrap_or_default(),
                "ROE": rs.f64_at(r, "roe"),
                "ROE均值": rs.f64_at(r, "roe_avg"),
                "净利率": rs.f64_at(r, "np_margin"),
                "毛利率": rs.f64_at(r, "gp_margin"),
                "EPS_TTM": rs.f64_at(r, "eps_ttm"),
                "PB": rs.f64_at(r, "PB"),
                "PE": rs.f64_at(r, "PE"),
                "股息率": rs.f64_at(r, "dividend_yield"),
                "每股股息": rs.f64_at(r, "dividend_per_share"),
            })
        }
    })).unwrap_or_else(|| json!({}));

    // 分钟 MACD（原样透传）。
    let macd_rs = sql.exec_blocking(
        "SELECT freq, state, cross, dif, dea, hist, ts FROM macd_state \
         WHERE code=? ORDER BY freq",
        vec![json!(symbol)],
    ).ok();
    let macd = match macd_rs {
        Some(rs) => {
            let mut m = serde_json::Map::new();
            for row in &rs.rows {
                let freq = rs.str_at(row, "freq").unwrap_or_default();
                let cross = rs.str_at(row, "cross").unwrap_or_default();
                let mut obj = json!({
                    "state": rs.str_at(row, "state").unwrap_or_default(),
                    "dif": rs.f64_at(row, "dif"),
                    "dea": rs.f64_at(row, "dea"),
                    "hist": rs.f64_at(row, "hist"),
                    "ts": rs.str_at(row, "ts").unwrap_or_default(),
                });
                // W504：full_daily=true（个股实时兜底）对齐 Python macd_state dict——
                // cross 为空时不带该键（Python 只在有值时写入）；bg/top10 保留原空串零变化。
                if !(full_daily && cross.is_empty()) {
                    obj["cross"] = json!(cross);
                }
                m.insert(freq, obj);
            }
            Value::Object(m)
        }
        None => json!({}),
    };

    // 行业名称（供 sector 区 + 行业趋势分）。
    let ind_rs = sql.exec_blocking(
        "SELECT code_name, industry FROM stock_industry_info WHERE code=? LIMIT 1",
        vec![json!(dbc)],
    ).ok();
    let (industry_name, name) = match ind_rs.as_ref().and_then(|rs| rs.rows.first()) {
        Some(r) => {
            let rs = ind_rs.as_ref().unwrap();
            (
                rs.str_at(r, "industry").unwrap_or_default(),
                rs.str_at(r, "code_name").unwrap_or_else(|| symbol.to_string()),
            )
        }
        None => (String::new(), symbol.to_string()),
    };
    // W576：板块/指数在 stock_industry_info 无个股名 → 从 sector_kline.sector_name 兜底，
    // 使详情/报告显示中文名（如 880418.SH→传媒娱乐）而非裸代码。
    let name = if name == symbol {
        let digits: String = symbol.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() == 6 {
            let q = format!(
                "SELECT sector_name FROM sector_kline WHERE sector_code IN ('tdx_{d}','ths_{d}','{d}') \
                 AND sector_name IS NOT NULL AND sector_name!='' LIMIT 1", d = digits);
            sql.exec_blocking(&q, vec![]).ok()
                .and_then(|rs| rs.rows.first().and_then(|r| rs.str_at(r, "sector_name")))
                .unwrap_or(name)
        } else { name }
    } else { name };

    // W504：full_daily=true（个股实时兜底）行业源对齐 Python build_market_context →
    // sector.get_industry（is_primary=1 一级行业 + 行业趋势分/趋势）。stock_industry_info
    // 存的是概念板块名（如「一带一路」），与 Python 一级行业口径不一致，导致 mystery 区
    // resonance/checklist8/signal 的「行业趋势」判断连锁差异。改用 resolve_primary_industry
    // （W254 已对拍口径：881 一级行业优先 + industry_score 0~25 + >12.5 向上）。
    // full_daily=false（bg/top10 快路径）保留原行业名 + score/up=None，行为零变化。
    let (industry_name, industry_score, industry_up) = if full_daily {
        match crate::native_sector::resolve_primary_industry(sql, symbol) {
            Some((_code, ind_name, score, up)) => (ind_name, Some(score), Some(up)),
            None => (industry_name, None, None),
        }
    } else {
        (industry_name, None, None)
    };

    let input = PayloadInput {
        symbol: symbol.to_string(),
        name,
        bars,
        index,
        industry_name,
        industry_score,
        industry_up,
        financial,
        macd,
        chan_signals: None,
        yl_filter: yearline_filter_cfg_value(),
        include_detail,
    };
    Some(assemble_payload(&input))
}

/// W574：从已缓存 30/60min K 线现算 MA5/MA10 金叉死叉状态（展示字段，对齐 Python
/// `analyze.py::_minute_ma_of`）。口径恒定 MA5/MA10（周期/死区取 minute 组配置，
/// 默认 5/10/0.002），与盘中 cron 的 mode 无关。读本地独立表，不触发任何分钟数据
/// 拉取。输出 `{freq:{state,dif(=MA快),dea(=MA慢),hist,cross,ts,fast,slow}}`；
/// 无分钟K线或数据不足返回空对象（前端显示「—」）。
fn ma_cross_of(sql: &SqlClient, symbol: &str) -> Value {
    // 周期/死区：与 runtime_settings.minute_cross_options 同默认；Rust 侧不读
    // override 文件（快照/live 展示取生产默认口径，配置生效以 Python 快照为准）。
    let fast = 5usize;
    let slow = 10usize;
    let deadzone_rel = 0.002f64;
    // 未收盘 bar 剔除阈值：本地当前时间 '%Y-%m-%d %H:%M'（对齐 Python
    // _drop_unclosed_bar：dt 是该 bar 时段结束时刻，> now 的还没走完）。
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let min_bars = 40usize;
    let mut out = serde_json::Map::new();
    for freq in ["30m", "60m"] {
        let rs = match sql.exec_blocking(
            "SELECT dt, close FROM stock_kline_min30 WHERE code=? AND period=? \
             AND dt<=? ORDER BY dt",
            vec![json!(symbol), json!(freq), json!(now)],
        ) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let closes: Vec<f64> = rs.rows.iter()
            .filter_map(|row| rs.f64_at(row, "close"))
            .collect();
        if closes.len() < min_bars {
            continue;
        }
        // MA 序列：第 i 项窗口不足时用已有均值（对齐 Python core.macd.ma）。
        let sma = |period: usize| -> Vec<f64> {
            let mut acc = 0.0f64;
            let mut res = Vec::with_capacity(closes.len());
            for (i, &v) in closes.iter().enumerate() {
                acc += v;
                if i >= period { acc -= closes[i - period]; }
                let len = period.min(i + 1);
                res.push(acc / len as f64);
            }
            res
        };
        let fl = sma(fast);
        let sl = sma(slow);
        let f = fl[fl.len() - 1];
        let s = sl[sl.len() - 1];
        let pf = fl[fl.len() - 2];
        let ps = sl[sl.len() - 2];
        let zone = |f: f64, s: f64| -> bool {
            (deadzone_rel * s.abs()) > 0.0 && (f - s).abs() < deadzone_rel * s.abs()
        };
        let in_zone = zone(f, s);
        let (raw_state, state) = if f > s {
            ("金叉", if in_zone { "粘合" } else { "金叉" })
        } else if f < s {
            ("死叉", if in_zone { "粘合" } else { "死叉" })
        } else {
            ("粘合", "粘合")
        };
        let cross = if !in_zone && !zone(pf, ps) {
            if pf <= ps && f > s { "golden" }
            else if pf >= ps && f < s { "death" }
            else { "" }
        } else { "" };
        let ts = rs.rows.last()
            .and_then(|row| rs.str_at(row, "dt"))
            .unwrap_or_default();
        let obj = json!({
            "state": state, "raw_state": raw_state, "cross": cross,
            "dif": (f * 10000.0).round() / 10000.0,
            "dea": (s * 10000.0).round() / 10000.0,
            "hist": ((f - s) * 10000.0).round() / 10000.0,
            "ts": ts.chars().take(16).collect::<String>(),
            "fast": fast, "slow": slow,
        });
        out.insert(freq.to_string(), obj);
    }
    Value::Object(out)
}

/// W503：个股分析实时现算（对齐 analyze_live_panel.py 的 cmd_analyze 口径）。
/// `live_payload_ex(full_daily=true)` 用 W489 已对拍的 `assemble_payload` 产出 8 区 payload，
/// 读全量日K（对齐 Python analyze_one_stock），这里补上 Python 桥接脚本挂的
/// accumulation 与 W254 一级行业兜底，使原生现算与脚本现算/扫描快照三条路径完全同构。
pub fn live_payload_for_analyze(sql: &SqlClient, symbol: &str, include_detail: bool) -> Option<Value> {
    let mut payload = live_payload_ex(sql, symbol, include_detail, true)?;
    // W574：个股详情补 MA5/MA10 金叉死叉现算字段（快照路径由 Python analyze 挂载；
    // 此处覆盖 live 兜底路径，使两条路径前端展示一致）。失败降级为空、不阻断主 payload。
    let ma = ma_cross_of(sql, symbol);
    if ma.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
        payload["ma_cross"] = ma;
    }
    // W504：顶层 turnover_20 round 4，对齐 Python `_avg_turnover_20` 的 `round(x, 4)`。
    // 必须在 accum::enrich 之前——accum 区 turnover_20 直接读顶层值（native_accum:52），
    // 顶层先 round 则两处同时对齐。仅 analyze 路径生效，bg/top10/快照零变化。
    if let Some(tv) = payload.get("turnover_20").and_then(|v| v.as_f64()) {
        payload["turnover_20"] = json!((tv * 10000.0).round() / 10000.0);
    }
    // W548：补齐三浪(wave3)/250日线主升浪(yearline_wave)。
    // assemble_payload 不产这两区，历史上只有扫描快照经 attach_strategies 附加；
    // 个股实时兜底(live)路径未扫描时这两区恒空。此处复用同一函数（幂等），
    // 使详情页与扫描快照同构。失败降级为空对象，不影响主 payload。
    crate::native_bg_scan::attach_strategies(sql, &mut payload);

    // W548：为 sector 补「行业代码 + 板块源」（前端据此直接调通达信板块分析 API）。
    // assemble_payload 只产 name/score/up；enrich 因名称非空会跳过，故在此单独补。
    if let Some(obj) = payload.get_mut("sector").and_then(|v| v.as_object_mut()) {
        if let Some((sc, nm, src)) = crate::native_industry::resolve(sql, symbol) {
            obj.insert("行业代码".into(), json!(sc));
            obj.insert("板块源".into(), json!(src));
            if src == crate::native_industry::SOURCE_TDX {
                obj.insert("行业名称".into(), json!(nm));
            }
        }
    }
    let enriched = crate::native_accum::enrich(&payload);
    let mut enriched = enriched;
    crate::native_sector::enrich(&mut enriched, sql);
    attach_yaogu_observe(sql, symbol, &mut enriched);
    Some(enriched)
}

/// W592：个股详情附加「妖股/首板观测」字段（四标准 + 首板复盘战法，宽严两套口径）。
/// 只读日K与流通股本快照，失败降级不阻断主 payload。
pub fn attach_yaogu_observe(sql: &SqlClient, symbol: &str, payload: &mut Value) {
    let dbc = crate::data::db_code_of(symbol);
    let rs = match sql.exec_blocking(
        "SELECT date, open, high, low, close, volume, turn FROM \
         (SELECT date, open, high, low, close, volume, turn FROM stock_kline_data \
          WHERE code=? AND period='daily' ORDER BY date DESC LIMIT 400) ORDER BY date ASC",
        vec![json!(dbc)],
    ) {
        Ok(r) => r,
        Err(_) => return,
    };
    let bars: Vec<mystery_core::yaogu::DailyBar> = rs.rows.iter().map(|r| {
        mystery_core::yaogu::DailyBar {
            date: rs.str_at(r, "date").unwrap_or_default(),
            open: rs.f64_at(r, "open").unwrap_or(0.0),
            high: rs.f64_at(r, "high").unwrap_or(0.0),
            low: rs.f64_at(r, "low").unwrap_or(0.0),
            close: rs.f64_at(r, "close").unwrap_or(0.0),
            volume: rs.f64_at(r, "volume").unwrap_or(0.0),
            turn: rs.f64_at(r, "turn").unwrap_or(0.0),
        }
    }).collect();
    if bars.is_empty() { return; }
    let disp = crate::data::display_code_of(symbol);
    let shares = sql.exec_blocking(
        "SELECT float_shares FROM float_share_snapshot WHERE thscode=? AND float_shares>0 \
         ORDER BY as_of DESC LIMIT 1",
        vec![json!(disp)],
    ).ok().and_then(|r| r.rows.first().and_then(|row| r.f64_at(row, "float_shares")));
    payload["妖股观测"] = mystery_core::yaogu::compute(&bars, shares, symbol);
}

/// 从成分股代码列表组装扫描 rows（快照优先、实时兜底）。
fn build_rows(sql: &SqlClient, codes: &[String]) -> Vec<Value> {
    let mut rows: Vec<Value> = codes.iter().filter_map(|code| {
        let symbol = symbol_of(code);
        let payload = snapshot_payload(sql, &symbol)
            .or_else(|| live_payload_ex(sql, &symbol, false, false))?;
        if payload.get("symbol").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
            return None;
        }
        Some(payload)
    }).collect();
    rows.sort_by(|a, b| {
        let sa = a.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        let sb = b.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    rows
}

/// 落一笔 scan_jobs + scan_results（对齐 Python `save_scan_results`）。
/// W499：`limit_n` 参数化——top10 传 Some(10)，bg 全量传 None（对齐 Python
/// `_build_scan_meta` 的 `limit_n=int(limit) if limit else None`）。
fn persist_scan(sql: &SqlClient, name: &str, codes_n: usize, rows: &[Value],
                limit_n: Option<i64>) -> Result<i64, String> {
    let now = local_iso_now();
    let trade_date = rows.first()
        .and_then(|r| r.get("trade_date").and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let scan_type = format!("sector:{}", name);
    let rs = sql.exec_blocking(
        "INSERT INTO scan_jobs (trade_date, started_at, finished_at, n_ok, n_fail, \
         scan_type, scope, universe_n, limit_n) VALUES (?,?,?,?,?,?,?,?,?)",
        vec![
            json!(trade_date), json!(now), json!(now),
            json!(rows.len()), json!(codes_n.saturating_sub(rows.len())),
            json!(scan_type), json!("sector"), json!(codes_n),
            limit_n.map(|v| json!(v)).unwrap_or(Value::Null),
        ],
    )?;
    let job_id = rs.lastrowid;
    for r in rows {
        sql.exec_blocking(
            "INSERT OR REPLACE INTO scan_results \
             (job_id, symbol, trade_date, score, true_resonance, vap_atr_break, \
              chip_low, payload_json) VALUES (?,?,?,?,?,?,?,?)",
            vec![
                json!(job_id),
                json!(r.get("symbol").cloned().unwrap_or(json!(""))),
                json!(r.get("trade_date").cloned().unwrap_or(json!(""))),
                r.get("score").cloned().unwrap_or(Value::Null),
                json!(if r.get("true_resonance").and_then(|v| v.as_bool()).unwrap_or(false) { 1 } else { 0 }),
                json!(if r.get("vap_atr_break").and_then(|v| v.as_bool()).unwrap_or(false) { 1 } else { 0 }),
                json!(if r.get("chip_low").and_then(|v| v.as_bool()).unwrap_or(false) { 1 } else { 0 }),
                json!(serde_json::to_string(r).unwrap_or_default()),
            ],
        )?;
    }
    // 对齐 Python _scan_job_keep：同类型只保留最新 5 份（新插入 job 始终保留）。
    let keep: i64 = std::env::var("MYSTERY_SCAN_JOB_KEEP")
        .ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    let keep_older = keep.saturating_sub(1);
    sql.exec_blocking(
        "DELETE FROM scan_results WHERE job_id IN (\
         SELECT id FROM scan_jobs WHERE scan_type=? AND id<>? \
         ORDER BY id DESC LIMIT -1 OFFSET ?)",
        vec![json!(scan_type), json!(job_id), json!(keep_older)],
    ).ok();
    sql.exec_blocking(
        "DELETE FROM scan_jobs WHERE id IN (\
         SELECT id FROM scan_jobs WHERE scan_type=? AND id<>? \
         ORDER BY id DESC LIMIT -1 OFFSET ?)",
        vec![json!(scan_type), json!(job_id), json!(keep_older)],
    ).ok();
    Ok(job_id)
}

/// 写：同步扫描前 10 只成分股（对齐 sector_scan_panel.py::cmd_top10）。
pub fn scan_top10_native(sql: &SqlClient, code: &str, name: &str) -> Result<Value, String> {
    let ti = sector_ti_code(code);
    let rs: RowSet = sql.exec_blocking(
        "SELECT r.stock_code FROM stock_sector_rel r \
         WHERE r.sector_code=? ORDER BY r.is_primary DESC LIMIT 10",
        vec![json!(ti)],
    )?;
    let codes: Vec<String> = rs.rows.iter()
        .filter_map(|r| rs.str_at(r, "stock_code"))
        .collect();
    if codes.is_empty() {
        return Ok(json!({"ok": false, "error": "板块无成分股（含自动同步仍为空）"}));
    }
    let mut rows = build_rows(sql, &codes);
    // W501：按 top10 池重算 wave3 组合（去快照全市场口径）。
    recompute_wave3_portfolio(sql, &mut rows);
    let job_id = persist_scan(sql, name, codes.len(), &rows, Some(10))?;
    Ok(json!({
        "ok": true, "code": code, "name": name,
        "n": rows.len(), "rows": rows, "job_id": job_id,
    }))
}

// ─────────────────────────────────────────────────────────────────────────────
// W499：bg 后台全量扫描原生化（systemd-run 拉起 `--bg-sector` 子进程执行）。
// ─────────────────────────────────────────────────────────────────────────────

/// 进度心跳节流阈值（对齐 sector_scan_panel.py::_cb：5 秒或 50 只）。
const BG_TICK_SECS: u64 = 5;
const BG_TICK_DONE: i64 = 50;

/// 台账进度心跳（对齐 Python bg_task_log.log_progress，仅更新 running 任务）。
fn bg_log_progress(sql: &SqlClient, task_id: &str, done: usize, total: usize, stage: &str) {
    let ts = local_iso_now();
    let _ = sql.exec_blocking(
        "UPDATE bg_task_log SET done=?, total=?, stage=?, updated_at=? \
         WHERE id=? AND status='running'",
        vec![json!(done), json!(total), json!(stage), json!(ts), json!(task_id)],
    );
}

/// 台账终态（对齐 Python bg_task_log.log_finish）。
fn bg_log_finish(sql: &SqlClient, task_id: &str, status: &str,
                 job_id: Option<i64>, n_results: usize, error: &str) {
    let ts = local_iso_now();
    let _ = sql.exec_blocking(
        "UPDATE bg_task_log SET status=?, job_id=?, n_results=?, error=?, \
         updated_at=? WHERE id=?",
        vec![
            json!(status),
            job_id.map(|v| json!(v)).unwrap_or(Value::Null),
            json!(n_results),
            json!(error.chars().take(300).collect::<String>()),
            json!(ts),
            json!(task_id),
        ],
    );
}

/// bg 专用：取全市场扫描（scan_type='market'）的完整 payload 快照。
///
/// 与 top10 的 `snapshot_payload` 不同：bg 对齐 Python `scan_market(
/// include_detail=True)`，必须用 market 类型的完整快照（含 platform/vap_atr/
/// patterns 明细）；top10 对齐的是 `include_detail=False`，用任意最新快照即可。
/// 生产库每日全市场扫描（job18=5590 只）覆盖全市场，核心字段与 Python bg
/// 逐字段 diff=0；仅 wave3 组合级字段随扫描池大小不同（Python 本身亦如此）。
fn market_snapshot_payload(sql: &SqlClient, symbol: &str) -> Option<Value> {
    let rs = sql.exec_blocking(
        "SELECT r.payload_json FROM scan_results r \
         JOIN scan_jobs j ON j.id=r.job_id \
         WHERE r.symbol=? AND j.scan_type='market' \
         ORDER BY j.id DESC LIMIT 1",
        vec![json!(symbol)],
    ).ok()?;
    let raw = rs.str_at(rs.rows.first()?, "payload_json")?;
    serde_json::from_str::<Value>(&raw).ok()
}

// ─────────────────────────────────────────────────────────────────────────────
// W501：三浪组合引擎按扫描池重算（去快照 wave3_portfolio 全市场口径残留）。
// 对齐 Python `mystery.services.wave3_scan.attach_wave3_to_results`：
// 全量日 K → resample 周/月 → 逐票 evaluate → 候选收 returns → 组合风险/缩放 →
// summary + compact 回填。核心纯函数在 mystery-core::wave3（W501 已对拍 diff=0）。
// ─────────────────────────────────────────────────────────────────────────────

/// 读 wave3 运行参数（对齐 Python runtime_settings/env 默认）。
/// MYSTERY_SCAN_WAVE3=0 时跳过重算（保留快照值）。
fn wave3_config() -> (bool, f64, f64, bool) {
    let enabled = std::env::var("MYSTERY_SCAN_WAVE3")
        .ok().map(|s| !matches!(s.trim(), "0" | "false" | "False" | "no"))
        .unwrap_or(true);
    let eq = std::env::var("MYSTERY_WAVE3_EQUITY").ok()
        .and_then(|s| s.parse().ok()).unwrap_or(1_000_000.0);
    let rp = std::env::var("MYSTERY_WAVE3_RISK_PCT").ok()
        .and_then(|s| s.parse().ok()).unwrap_or(0.01);
    let strict = std::env::var("MYSTERY_SCAN_WAVE3_STRICT").ok()
        .map(|s| matches!(s.trim(), "1" | "true" | "True" | "yes"))
        .unwrap_or(false);
    (enabled, eq, rp, strict)
}

/// 读某 symbol 的全量日 K（wave3 原始输入，不限根数，对齐 Python `_daily_from_db`）。
fn wave3_full_daily(sql: &SqlClient, symbol: &str) -> Vec<Value> {
    let dbc = db_code_of(symbol);
    let rs = match sql.exec_blocking(
        "SELECT date, open, high, low, close, volume FROM stock_kline_data \
         WHERE code=? AND period='daily' ORDER BY date ASC",
        vec![json!(dbc)],
    ) {
        Ok(rs) => rs,
        Err(_) => return Vec::new(),
    };
    rs.rows.iter().map(|r| json!({
        "dt": rs.str_at(r, "date").unwrap_or_default(),
        "open": rs.f64_at(r, "open").unwrap_or(0.0),
        "high": rs.f64_at(r, "high").unwrap_or(0.0),
        "low": rs.f64_at(r, "low").unwrap_or(0.0),
        "close": rs.f64_at(r, "close").unwrap_or(0.0),
        "volume": rs.f64_at(r, "volume").unwrap_or(0.0),
    })).collect()
}

/// 按当前扫描池重算 wave3 组合，把每只的 `wave3`（compact）与共享
/// `wave3_portfolio`（summary）回填到 rows（原地）。失败时保留快照原值，
/// 不影响既有扫描结果（对齐 Python 的附加策略硬隔离）。
fn recompute_wave3_portfolio(sql: &SqlClient, rows: &mut [Value]) {
    let (enabled, eq, rp, strict) = wave3_config();
    if !enabled || rows.is_empty() { return; }

    let mut w3rows: Vec<Value> = Vec::with_capacity(rows.len());
    let mut idx_by_sym: Vec<usize> = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let sym = r.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
        if sym.is_empty() { continue; }
        let daily = wave3_full_daily(sql, sym);
        if daily.len() < 60 { continue; } // Python MIN_BARS=60
        w3rows.push(json!({
            "symbol": sym,
            "name": r.get("name").cloned().unwrap_or_else(|| json!(sym)),
            "daily": daily,
        }));
        idx_by_sym.push(i);
    }
    if w3rows.is_empty() { return; }

    let loaded = w3rows.len();
    let failed = rows.len().saturating_sub(loaded);
    let pool_meta = json!({
        "enabled": true, "strict": strict,
        "requested": rows.len(), "loaded": loaded, "failed": failed,
        "auto_limited": false, "cap_reason": "none", "cap": Value::Null,
        "pool_size": rows.len(),
    });
    let out = mystery_core::wave3::evaluate_portfolio_from_rows(
        &w3rows, eq, rp, strict, &pool_meta);
    let summary = out.get("summary").cloned().unwrap_or(Value::Null);
    let compacts = match out.get("compacts").and_then(|v| v.as_object()) {
        Some(c) => c,
        None => return,
    };
    for (i, sym_idx) in idx_by_sym.into_iter().enumerate() {
        let sym = w3rows[i].get("symbol").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(compact) = compacts.get(sym) {
            if let Some(row) = rows.get_mut(sym_idx) {
                row["wave3"] = compact.clone();
                row["wave3_portfolio"] = summary.clone();
            }
        }
    }
}

/// 原生后台全量扫描入口（对齐 sector_scan_panel.py::cmd_bg）。
///
/// 由 `mystery-server --bg-sector CODE NAME TASK_ID` 子进程调用。逐只取
/// payload（全市场完整快照优先、实时兜底），按信号/评分排序后落库，节流上报
/// 进度，最后写终态。返回与 Python cmd_bg 一致的 `{ok,task_id,status,n,job_id,error}`。
pub fn bg_sector_scan(sql: &SqlClient, code: &str, name: &str, task_id: &str) -> Result<Value, String> {
    let ti = sector_ti_code(code);
    let rs: RowSet = sql.exec_blocking(
        "SELECT r.stock_code FROM stock_sector_rel r \
         WHERE r.sector_code=? ORDER BY r.is_primary DESC",
        vec![json!(ti)],
    )?;
    let codes: Vec<String> = rs.rows.iter()
        .filter_map(|r| rs.str_at(r, "stock_code"))
        .collect();
    if codes.is_empty() {
        bg_log_finish(sql, task_id, "error", None, 0, "板块无成分股");
        return Ok(json!({"ok": false, "task_id": task_id, "status": "error",
                         "n": 0, "job_id": Value::Null, "error": "板块无成分股"}));
    }

    let total = codes.len();
    let mut rows: Vec<Value> = Vec::with_capacity(total);
    let mut last_tick = std::time::Instant::now();
    let mut last_done: i64 = -1;
    for (i, dbc) in codes.iter().enumerate() {
        let symbol = symbol_of(dbc);
        if let Some(payload) = market_snapshot_payload(sql, &symbol)
            .or_else(|| live_payload_ex(sql, &symbol, true, false))
        {
            if !payload.get("symbol").and_then(|v| v.as_str()).unwrap_or("").is_empty() {
                rows.push(payload);
            }
        }
        let done = i + 1;
        let since = last_tick.elapsed().as_secs();
        if since >= BG_TICK_SECS || (done as i64) - last_done >= BG_TICK_DONE {
            bg_log_progress(sql, task_id, done, total, "分析成分股");
            last_tick = std::time::Instant::now();
            last_done = done as i64;
        }
    }
    // 收尾阶段单独上报一次（对齐 Python "收尾·写入扫描结果"）。
    bg_log_progress(sql, task_id, total, total, "收尾·写入扫描结果");
    rows.sort_by(|a, b| {
        let sa = a.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        let sb = b.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });

    // W501：按当前板块池重算 wave3 组合（去全市场快照口径残留）。
    recompute_wave3_portfolio(sql, &mut rows);

    match persist_scan(sql, name, total, &rows, None) {
        Ok(job_id) => {
            bg_log_finish(sql, task_id, "done", Some(job_id), rows.len(), "");
            Ok(json!({"ok": true, "task_id": task_id, "status": "done",
                      "n": rows.len(), "job_id": job_id, "error": ""}))
        }
        Err(e) => {
            let err = format!("写库失败: {}", e);
            bg_log_finish(sql, task_id, "error", None, rows.len(), &err);
            Ok(json!({"ok": false, "task_id": task_id, "status": "error",
                      "n": rows.len(), "job_id": Value::Null, "error": err}))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_of_formats() {
        assert_eq!(symbol_of("sh.600519"), "600519.SH");
        assert_eq!(symbol_of("sz.000001"), "000001.SZ");
        assert_eq!(symbol_of("bj.920839"), "920839.BJ");
        assert_eq!(symbol_of("600519.SH"), "600519.SH");
        assert_eq!(symbol_of(""), "");
    }

    #[test]
    fn sort_rows_by_score_desc() {
        let rows = vec![
            json!({"symbol": "A", "score": 30.0}),
            json!({"symbol": "B", "score": 80.0}),
            json!({"symbol": "C", "score": 55.0}),
        ];
        let mut r = rows;
        r.sort_by(|a, b| {
            let sa = a.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
            let sb = b.get("score").and_then(|v| v.as_f64()).unwrap_or(f64::NEG_INFINITY);
            sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
        });
        assert_eq!(r[0]["symbol"], "B");
        assert_eq!(r[1]["symbol"], "C");
        assert_eq!(r[2]["symbol"], "A");
    }
}
