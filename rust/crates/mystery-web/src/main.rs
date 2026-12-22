//! mystery-web：Leptos CSR / WASM 前端。
//! M1：骨架 + Ping；M3：真实数据看板（指数列表 + 实时分析）。
//! M3b：新增扫描结果 / 板块 / 自选 / 个股详情只读视图。
//! 侧边导航：对齐原版 Streamlit 11 个导航页，未迁移项显示占位。
//! 由 trunk 构建为 wasm32-unknown-unknown，产物由 mystery-server 托管。

use leptos::prelude::*;
use serde_json::Value;
use wasm_bindgen::JsCast;

fn main() {
    mount_to_body(|| view! { <AuthGate/> });
}

// ===========================================================================
// W249：登录鉴权闸门（对齐原版 Python Web 的密码校验）
// - 启动时请求 /api/auth/status（跨标签 ?at= token 一并带上）；
//   required=false（无凭据部署）或 authenticated=true → 直接进主界面；
//   否则显示登录页。登录成功写 HttpOnly cookie，后续 API 同源自动携带。
// ===========================================================================
#[component]
fn AuthGate() -> impl IntoView {
    // None = 检查中；Some(true) = 已放行；Some(false) = 需登录
    let (state, set_state) = signal::<Option<bool>>(None);
    let (user, set_user) = signal(String::new());
    let (pwd, set_pwd) = signal(String::new());
    let (err, set_err) = signal(String::new());
    let (busy, set_busy) = signal(false);

    // 启动时检查鉴权状态（带上当前 URL 的 ?at= token）
    create_effect(move |_| {
        let at = web_sys::window()
            .and_then(|w| w.location().search().ok())
            .and_then(|s| s.split('&').find_map(|kv| kv.strip_prefix("?at=").or_else(|| kv.strip_prefix("at="))).map(|x| x.to_string()))
            .unwrap_or_default();
        let url = if at.is_empty() { "/api/auth/status".to_string() }
                  else { format!("/api/auth/status?at={}", at) };
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_json(&url).await {
                Ok(v) => {
                    let required = v.get("required").and_then(|x| x.as_bool()).unwrap_or(false);
                    let authed = v.get("authenticated").and_then(|x| x.as_bool()).unwrap_or(false);
                    set_state.set(Some(!required || authed));
                }
                Err(_) => set_state.set(Some(true)), // 状态检查失败 → 放行（避免锁死，服务端仍有 API 鉴权）
            }
        });
    });

    let on_login = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let u = user.get_untracked();
        let p = pwd.get_untracked();
        if u.trim().is_empty() || p.is_empty() {
            set_err.set("请输入用户名和密码".to_string());
            return;
        }
        set_busy.set(true);
        set_err.set(String::new());
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"user": u.trim(), "password": p});
            match fetch_post("/api/auth/login", &body).await {
                Ok(_) => {
                    set_state.set(Some(true));
                    set_busy.set(false);
                }
                Err(e) => {
                    set_err.set(e);
                    set_busy.set(false);
                }
            }
        });
    };

    view! {
        {move || match state.get() {
            None => view! { <div class="auth-loading">"正在检查登录状态…"</div> }.into_any(),
            Some(true) => view! { <App/> }.into_any(),
            Some(false) => view! { <div class="auth-wrap">
                <form class="auth-card" on:submit=on_login>
                    <h1>"czsc_mi"</h1>
                    <p class="muted">"请输入用户名与密码登录"</p>
                    <label>"用户名"<input type="text" autocomplete="username"
                        prop:value=user on:input=move |ev| set_user.set(event_target_value(&ev)) /></label>
                    <label>"密码"<input type="password" autocomplete="current-password"
                        prop:value=pwd on:input=move |ev| set_pwd.set(event_target_value(&ev)) /></label>
                    {move || if err.get().is_empty() { None } else {
                        Some(view! { <p class="auth-error">{err.get()}</p> })
                    }}
                    <button type="submit" prop:disabled=busy>
                        {move || if busy.get() { "登录中…" } else { "登录" }}
                    </button>
                </form>
            </div> }.into_any(),
        }}
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    // 已迁移（5）
    Indices, Scan, Sector, Watch, Stock,
    // W221：个股完整明细独立页（对齐原版个股详情页，不再内嵌在个股分析页）
    StockDetail,
    // W221：扫描任务详情独立页（对齐原版 ?scan_job=ID 新标签详情）
    ScanDetail,
    // W574：运行时配置独立入口（原嵌在「系统状态」页底部，用户找不到）
    Config,
    // 原版 11 页中尚未迁移的 6 页（占位，避免误导已实现）
    Resonance, System, SectorStrength, Cron, WatchRules, Yearline, DataOps,
}

/// 侧边导航项：label + 是否已迁移。未迁移项点击显示占位卡片。
fn nav_items() -> Vec<(Tab, &'static str, bool)> {
    vec![
        (Tab::Indices, "📊 大盘指数", true),
        (Tab::Stock, "📈 个股分析", true),
        // W252：个股完整明细已并入「个股分析」，不再单列导航项
        (Tab::Watch, "⭐ 自选股", true),
        (Tab::Scan, "🔍 全市场扫描", true),
        (Tab::Resonance, "🎯 真三振池", true),
        (Tab::Sector, "🏭 板块钻取", true),
        (Tab::SectorStrength, "📋 板块强度表", true),
        (Tab::System, "🖥️ 系统状态", true),
        (Tab::Config, "⚙️ 运行时配置", true),
        (Tab::WatchRules, "🔔 观测条件", true),
        (Tab::Yearline, "📐 250战法参数", true),
        (Tab::DataOps, "🛠️ 数据维护", true),
        (Tab::Cron, "⏰ 定时任务", true),
    ]
}

fn page_title(t: Tab) -> &'static str {
    match t {
        Tab::Indices => "大盘指数", Tab::Stock => "个股分析", Tab::StockDetail => "个股完整明细", Tab::ScanDetail => "扫描任务详情", Tab::Watch => "自选股",
        Tab::Scan => "全市场扫描", Tab::Sector => "板块钻取", Tab::Resonance => "真三振池",
        Tab::System => "系统状态", Tab::Config => "运行时配置", Tab::SectorStrength => "板块强度表", Tab::Cron => "定时任务",
        Tab::WatchRules => "观测条件", Tab::Yearline => "250战法参数", Tab::DataOps => "数据维护",
    }
}

// ===========================================================================
// W247：深色模式（浅色 / 深色 / 跟随系统三态，持久化 localStorage）
// ===========================================================================
#[derive(Clone, Copy, PartialEq, Eq)]
enum ThemeMode { Light, Dark, System }

fn system_prefers_dark() -> bool {
    web_sys::window()
        .and_then(|w| w.match_media("(prefers-color-scheme: dark)").ok().flatten())
        .map(|m| m.matches())
        .unwrap_or(false)
}

/// 把主题应用到 <html data-theme>，驱动 style.css 的颜色变量覆盖。
fn apply_theme(mode: ThemeMode) {
    let dark = match mode {
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
        ThemeMode::System => system_prefers_dark(),
    };
    if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
        if let Some(el) = doc.document_element() {
            let _ = el.set_attribute("data-theme", if dark { "dark" } else { "light" });
        }
    }
}

#[component]
fn App() -> impl IntoView {
    // W247：主题状态（从 localStorage 恢复）
    let saved_theme = web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item("czsc_theme").ok().flatten())
        .unwrap_or_default();
    let (theme, set_theme) = signal(match saved_theme.as_str() {
        "dark" => ThemeMode::Dark,
        "light" => ThemeMode::Light,
        _ => ThemeMode::System,
    });
    apply_theme(theme.get_untracked());
    create_effect(move |_| {
        let t = theme.get();
        apply_theme(t);
        let val = match t {
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
            ThemeMode::System => "system",
        };
        if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = s.set_item("czsc_theme", val);
        }
    });
    // 跟随系统：监听 prefers-color-scheme 变化（仅 System 模式响应）
    {
        let t = theme;
        let on_change = wasm_bindgen::closure::Closure::wrap(Box::new(move |_evt: web_sys::Event| {
            if t.get_untracked() == ThemeMode::System { apply_theme(ThemeMode::System); }
        }) as Box<dyn FnMut(web_sys::Event)>);
        if let Some(mql) = web_sys::window().and_then(|w| w.match_media("(prefers-color-scheme: dark)").ok().flatten()) {
            let _ = mql.add_listener_with_opt_callback(Some(on_change.as_ref().unchecked_ref()));
        }
        on_change.forget();
    }

    let (tab, set_tab) = signal(Tab::Indices);
    let (drawer_open, set_drawer_open) = signal(false);
    let items = nav_items();
    // P0-2：跨页跳转 context（扫描表点名称 → 个股页自动查询）
    let goto_stock = RwSignal::new(String::new());
    // P1-b：板块强度表点板块 → 板块钻取页自动加载
    let goto_sector = RwSignal::new(String::new());
    // W221：扫描任务详情（?scan_job=ID 新标签直达）
    let scan_job_id = RwSignal::new(0i64);
    // W543-3：个股详情是否显示「上一个/下一个」（从列表新页签打开时 nav=1）
    let nav_from_list = RwSignal::new(false);
    {
        if let Some(win) = web_sys::window() {
            if let Ok(search) = win.location().search() {
                if let Some(id) = search.split('&').find_map(|kv| kv.strip_prefix("?scan_job=").or_else(|| kv.strip_prefix("scan_job="))) {
                    if let Ok(n) = id.parse::<i64>() {
                        scan_job_id.set(n);
                        set_tab.set(Tab::ScanDetail);
                    }
                }
                // W225：个股完整明细新标签直达 ?stock=CODE（扫描表「详情↗」用）
                if let Some(sc) = search.split('&').find_map(|kv| kv.strip_prefix("?stock=").or_else(|| kv.strip_prefix("stock="))) {
                    let sc = sc.trim().to_string();
                    if !sc.is_empty() {
                        goto_stock.set(sc);
                        set_tab.set(Tab::StockDetail);
                    }
                }
                // W543-3：nav=1 表示从列表新页签打开，详情页启用前后导航
                if search.split('&').any(|kv| kv == "nav=1" || kv == "?nav=1") {
                    nav_from_list.set(true);
                }
            }
        }
    }
    provide_context(AppCtx { goto_stock, goto_sector, scan_job_id, nav_from_list, set_tab });
    // 选中导航后切页并关闭抽屉（移动端点完侧栏要消失）
    let pick = move |t: Tab| {
        set_tab.set(t);
        set_drawer_open.set(false);
    };
    view! {
        <div class="app-shell">
            // 遮罩：仅移动端抽屉打开时显示，点遮罩关闭
            <div
                class=move || if drawer_open.get() { "drawer-backdrop show" } else { "drawer-backdrop" }
                on:click=move |_| set_drawer_open.set(false)
            ></div>
            <aside class=move || if drawer_open.get() { "sidebar drawer-open" } else { "sidebar" }>
                <div class="brand">
                    <h1>"czsc_mi · Rust Web"</h1>
                    <p>"全栈 Rust 重构 M3d"</p>
                    // 抽屉内关闭按钮（移动端）
                    <button class="drawer-close" on:click=move |_| set_drawer_open.set(false) aria-label="关闭菜单">"✕"</button>
                </div>
                <div class="nav-caption">"分析"</div>
                <nav class="side-nav">
                    {items.into_iter().take(13).map(|(t, label, _)| {
                        let l = label.to_string();
                        let on_pick = pick;
                        view! {
                            <button
                                class=move || if tab.get() == t { "side-link sel" } else { "side-link" }
                                on:click=move |_| on_pick(t)
                            >{l}</button>
                        }
                    }).collect_view()}
                </nav>
                {move || if nav_items().into_iter().skip(13).count() > 0 {
                    view! {
                        <div class="nav-caption">"策略与系统（待迁移）"</div>
                        <nav class="side-nav">
                            {nav_items().into_iter().skip(13).map(|(t, label, _)| {
                                let l = label.to_string();
                                let on_pick = pick;
                                view! {
                                    <button
                                        class=move || if tab.get() == t { "side-link sel todo" } else { "side-link todo" }
                                        on:click=move |_| on_pick(t)
                                    >{l}</button>
                                }
                            }).collect_view()}
                        </nav>
                    }.into_any()
                } else { view! { <span></span> }.into_any() }}
                <div class="side-foot">
                    <span>"rust_main · M3d"</span>
                </div>
            </aside>
            <main class="content">
                <header class="content-head">
                    // 移动端汉堡菜单按钮（桌面端 CSS 隐藏）
                    <button class="menu-toggle" on:click=move |_| set_drawer_open.set(true) aria-label="打开菜单">"☰"</button>
                    <div class="head-row">
                        <h2>{move || page_title(tab.get())}</h2>
                        // W247：主题切换（浅色 / 深色 / 跟随系统）
                        <div class="theme-switch" role="group" aria-label="主题切换">
                            <button class=move || if theme.get()==ThemeMode::Light {"sel"} else {""}
                                on:click=move |_| set_theme.set(ThemeMode::Light) aria-label="浅色主题">"☀ 浅色"</button>
                            <button class=move || if theme.get()==ThemeMode::Dark {"sel"} else {""}
                                on:click=move |_| set_theme.set(ThemeMode::Dark) aria-label="深色主题">"☾ 深色"</button>
                            <button class=move || if theme.get()==ThemeMode::System {"sel"} else {""}
                                on:click=move |_| set_theme.set(ThemeMode::System) aria-label="跟随系统">"◐ 跟随系统"</button>
                        </div>
                    </div>
                    <p class="sub">"全栈 Rust 重构 M3d — 只读展示 + 后台任务编排（Leptos WASM + Axum + mystery-core）"</p>
                </header>
                {move || match tab.get() {
                    Tab::Indices => view! { <IndicesView/> }.into_any(),
                    Tab::Scan => view! { <ScanView/> }.into_any(),
                    Tab::Resonance => view! { <ResonanceView/> }.into_any(),
                    Tab::Sector => view! { <SectorView/> }.into_any(),
                    Tab::SectorStrength => view! { <SectorStrengthView/> }.into_any(),
                    Tab::Watch => view! { <><WatchlistOpsView/><WatchlistTierView/><WatchView/></> }.into_any(),
                    // W252：个股分析与个股完整明细合并为统一页（8区实时+自选）
                    Tab::Stock => view! { <StockFullView/> }.into_any(),
                    Tab::StockDetail => view! { <StockFullView/> }.into_any(),
                    Tab::ScanDetail => view! { <ScanDetailView/> }.into_any(),
                    Tab::System => view! { <SystemView/> }.into_any(),
                    Tab::Config => view! { <ConfigPanelView/> }.into_any(),
                    Tab::WatchRules => view! { <WatchRulesView/> }.into_any(),
                    Tab::Yearline => view! { <YearlineView/> }.into_any(),
                    Tab::DataOps => view! { <DataOpsView/> }.into_any(),
                    Tab::Cron => view! { <CronView/> }.into_any(),
                    _ => view! {
                        <section class="card todo-card">
                            <h3>"🚧 该页面尚未迁移"</h3>
                            <p class="muted">
                                {format!("「{}」在原版 Streamlit 中存在，全量迁移进行中。", page_title(tab.get()))}
                            </p>
                            <p class="muted">"完整功能规格见 W204 基线文档；本页将在后续迭代补齐。"</p>
                        </section>
                    }.into_any(),
                }}
                <footer>"czsc_mi rust_main branch · M3d 全功能（只读展示 + 任务编排）"</footer>
            </main>
        </div>
    }
}

// ===========================================================================
// 大盘指数（M3 原功能）
// ===========================================================================
#[derive(Clone, Debug)]
struct IndexItem {
    code: String, name: String, date: String, close: f64,
    kind: String, etf_name: String,
}

#[component]
fn IndicesView() -> impl IntoView {
    let (indices, set_indices) = signal::<Vec<IndexItem>>(Vec::new());
    let (selected, set_selected) = signal::<Option<String>>(None);
    let (analysis, set_analysis) = signal::<Option<Value>>(None);
    let (err, set_err) = signal::<Option<String>>(None);
    let (loading, set_loading) = signal(false);

    let load_indices = move || {
        set_err.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_json("/api/indices").await {
                Ok(v) => {
                    let mut items = Vec::new();
                    if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
                        for it in arr {
                            items.push(IndexItem {
                                code: jstr(it, "code"), name: jstr(it, "name"),
                                date: jstr(it, "date"), close: jf64(it, "close"),
                                kind: jstr(it, "kind"), etf_name: jstr(it, "etf_name"),
                            });
                        }
                    }
                    if items.is_empty() {
                        set_err.set(Some("数据源不可用（MYSTERY_SQL_ENABLED=0？）".into()));
                    }
                    set_indices.set(items);
                }
                Err(e) => set_err.set(Some(e)),
            }
        });
    };

    let on_select = move |code: String| {
        let c = code.clone();
        set_selected.set(Some(code));
        set_analysis.set(None);
        set_err.set(None);
        set_loading.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/analysis?code={}&bars=300", urlencode(&c));
            match fetch_json(&url).await {
                Ok(v) => set_analysis.set(v.get("data").cloned()),
                Err(e) => set_err.set(Some(e)),
            }
            set_loading.set(false);
        });
    };

    load_indices();

    view! {
        <section class="card">
            <h2>"大盘指数（真实数据）"</h2>
            <button on:click=move |_| load_indices()>"刷新指数列表"</button>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            <div class="index-list">
                {move || indices.get().into_iter().map(|it| {
                    let code = it.code.clone();
                    let code2 = code.clone();
                    let is_sel = selected.get().as_deref() == Some(code.as_str());
                    // W549：港股指数用 ETF 行情驱动，标注跟踪 ETF（如恒生科技指数≈159742）。
                    let label = if it.name.is_empty() {
                        code.clone()
                    } else if it.kind == "hk_index" {
                        format!("{}（{}·ETF跟踪）", it.name, it.etf_name)
                    } else {
                        format!("{}（{}）", it.name, code)
                    };
                    view! {
                        <div class="idx-row">
                            <button class="name-link idx-name" on:click={
                                let c = code2.clone();
                                move |_| {
                                    if let Some(cx) = use_context::<AppCtx>() {
                                        cx.goto_stock.set(c.clone());
                                        cx.set_tab.set(Tab::StockDetail);
                                    }
                                }
                            }>{label}</button>
                            <button class=if is_sel { "idx sel" } else { "idx" }
                                on:click=move |_| on_select(code.clone())>
                                <span class="close">{format!("{:.2}", it.close)}</span>
                                <span class="date">{it.date.clone()}</span>
                            </button>
                        </div>
                    }
                }).collect::<Vec<_>>()}
            </div>
        </section>
        <section class="card">
            <h2>"实时分析"</h2>
            {move || if loading.get() {
                view! { <p class="muted">"计算中…"</p> }.into_any()
            } else {
                match analysis.get() {
                    Some(v) => view! { <AnalysisView data=v/> }.into_any(),
                    None => view! { <p class="muted">"点击上方指数查看实时分析。"</p> }.into_any(),
                }
            }}
        </section>
    }
}

#[component]
fn AnalysisView(data: Value) -> impl IntoView {
    let s = |k: &str| data.get(k).and_then(|x| x.as_str()).unwrap_or("—").to_string();
    let f = |k: &str| match data.get(k).and_then(|x| x.as_f64()) {
        Some(x) => format!("{:.2}", x), None => "—".to_string(),
    };
    let ind = data.get("indicators").cloned().unwrap_or(Value::Null);
    let plat = data.get("platform").cloned().unwrap_or(Value::Null);
    let stage = data.get("stage").cloned().unwrap_or(Value::Null);
    let iv = |k: &str| match ind.get(k).and_then(|x| x.as_f64()) {
        Some(x) => format!("{:.2}", x), None => "—".into(),
    };
    let pv = |k: &str| match plat.get(k).and_then(|x| x.as_f64()) {
        Some(x) => format!("{:.2}", x), None => "—".into(),
    };
    let sv = |k: &str| match stage.get(k).and_then(|x| x.as_f64()) {
        Some(x) => format!("{:.4}", x), None => "—".into(),
    };
    let macd = ind.get("MACD").cloned().unwrap_or(Value::Null);
    let macd_v = |k: &str| match macd.get(k).and_then(|x| x.as_f64()) {
        Some(x) => format!("{:.2}", x), None => "—".into(),
    };
    let stage_name = jstr(&stage, "阶段");
    view! {
        <div class="analysis">
            <p><strong>"标的: "</strong>{s("code")}"  | 日期: " {s("date")}" | 最新价: " {f("最新价")}</p>
            <h3>"均线 / 动量"</h3>
            <table>
                <tr><th>MA5</th><th>MA10</th><th>MA20</th><th>MA60</th><th>MA250</th><th>RSI</th><th>量比</th></tr>
                <tr>
                    <td>{iv("MA5")}</td><td>{iv("MA10")}</td><td>{iv("MA20")}</td>
                    <td>{iv("MA60")}</td><td>{iv("MA250")}</td><td>{iv("RSI")}</td><td>{iv("量比")}</td>
                </tr>
            </table>
            <h3>"MACD"</h3>
            <p>"DIF=" {macd_v("dif")}"  DEA=" {macd_v("dea")}"  柱=" {macd_v("hist")}</p>
            <h3>"VAP-ATR 平台 / 阶段"</h3>
            <p>"POC=" {pv("POC")}"  上轨=" {pv("上轨")}"  下轨=" {pv("下轨")}"  ATR=" {pv("ATR")}</p>
            <p>"阶段=" {stage_name}"  置信度=" {sv("置信度")}</p>
        </div>
    }
}

// W254：指数/板块研判详情（对齐原版 analyze_index/analyze_sector 展示口径）。
#[component]
fn MarketDetailView(data: Value, kind: String) -> impl IntoView {
    let s = |k: &str| data.get(k).and_then(|x| x.as_str())
        .filter(|x| !x.is_empty()).unwrap_or("—").to_string();
    let num = |k: &str| match data.get(k).and_then(|x| x.as_f64()) {
        Some(x) => format!("{:.2}", x), None => "—".to_string(),
    };
    let pct = |k: &str| match data.get(k).and_then(|x| x.as_f64()) {
        Some(x) => format!("{:+.2}%", x), None => "—".to_string(),
    };
    let yn = |k: &str| match data.get(k).and_then(|x| x.as_bool()) {
        Some(true) => "是", Some(false) => "否", None => "—",
    };
    let acc = data.get("accumulation").cloned().unwrap_or(Value::Null);
    let acc_label = s("accumulation_level");
    let acc_stage = jstr(&acc, "stage");
    let acc_ev = jarr(&acc, "evidence");
    let acc_conclusion = jstr(&acc, "conclusion");
    let related = arr_of(&data, "related");
    let is_sector = kind == "sector";
    view! {
        <div class="market-detail">
            <h3>{if is_sector { "📊 板块研判（真实指数口径）" } else { "📊 指数研判" }}</h3>
            <p><strong>"标的: "</strong>{s("name")}"（"{s("code")}"）  | 日期: " {s("date")}" | 收盘: " {num("close")}</p>
            <table class="grid">
                <tr><th>"近5日"</th><th>"近20日"</th><th>"年线位置"</th><th>"年线距离"</th><th>"均线多头"</th><th>{if is_sector { "板块强度分" } else { "强度分" }}</th></tr>
                <tr>
                    <td>{pct("chg_5d")}</td><td>{pct("chg_20d")}</td>
                    <td>{if data.get("above_year").and_then(|x| x.as_bool()).unwrap_or(false) { "站上" } else { "跌破" }}</td>
                    <td>{pct("year_dist_pct")}</td><td>{yn("ma_aligned")}</td>
                    {if is_sector { view! { <td>{num("strength_score")}" "{if data.get("strength_up").and_then(|x|x.as_bool()).unwrap_or(false) {"↑走强"} else {"↓走弱"}}</td> }.into_any() } else { view! { <td>"—"</td> }.into_any() }}
                </tr>
            </table>

            // W496：指数/板块与个股「主力吸筹研判」拉齐 —— 四层证据链 + 结论 + 量能/回撤。
            <details open=if ["strong","medium"].contains(&jstr(&acc,"level").as_str()) { true } else { false }>
                <summary>"主力建仓 / 吸筹研判：" {acc_label.clone()}</summary>
                <p class="muted">"阶段 " {acc_stage}" · 四层证据链（位置/量能/筹码/阶段），仅展示不进综合分"</p>
                <table class="grid">
                    <tr><th>"回撤%"</th><th>"量能"</th><th>"20日涨跌%"</th><th>"年线"</th><th>"换手20日"</th></tr>
                    <tr>
                        <td class="num">{jfmt(&acc,"retrace_pct")}</td>
                        <td>{jstr(&acc,"vol_state")}</td>
                        <td class="num">{jfmt(&acc,"chg_20d")}</td>
                        <td>{match jtri(&acc,"above_year") { Some(true)=>"站上".to_string(), Some(false)=>"跌破".to_string(), None=>"未知".to_string() }}</td>
                        <td class="num">{jfmt(&acc,"turnover_20")}</td>
                    </tr>
                </table>
                <ul>{acc_ev.into_iter().map(|e| view! { <li>{vstr(&e)}</li> }).collect::<Vec<_>>()}</ul>
                <p><strong>"结论: "</strong>{acc_conclusion}</p>
            </details>

            // W496：K 线形态明细（日/周）与个股「典型K线组合」区块对齐。
            <details>
                <summary>"典型 K 线组合形态（日K / 周K）"</summary>
                <p><strong>"日 K: "</strong>{s("candle_daily")}</p>
                <p><strong>"周 K: "</strong>{s("candle_weekly")}</p>
            </details>

            {if is_sector && !related.is_empty() { view! { <div>
                <h4>"强相关个股（板块指数 Pearson topN）"</h4>
                <table class="grid">
                    <tr><th>"名称"</th><th>"代码"</th><th>"相关系数"</th><th>"吸筹"</th><th>"建议"</th></tr>
                    {related.into_iter().map(|r| {
                        let nm = jstr(&r, "name");
                        let sym = jstr(&r, "symbol");
                        view! { <tr><td>{nm}</td><td>{sym}</td><td>{jfmt(&r, "corr")}</td>
                            <td>{jstr(&r, "accumulation_level")}</td><td>{jstr(&r, "advice")}</td></tr> }
                    }).collect::<Vec<_>>()}
                </table>
            </div> }.into_any() } else { view! { <span></span> }.into_any() }}
            <p class="muted">"注：指数/板块无个股财务与缠论结构，研判口径与原版 analyze_index / analyze_sector 一致；个股完整明细请查个股代码。"</p>
        </div>
    }
}

// ===========================================================================
// 扫描结果（M3b → P0-2：全 ~66 列 + 名字链接 + 冻结 + 筛选 + 排序）
// ===========================================================================
#[derive(Clone, Copy)]
struct AppCtx {
    goto_stock: RwSignal<String>,
    goto_sector: RwSignal<String>,
    scan_job_id: RwSignal<i64>,
    nav_from_list: RwSignal<bool>,
    set_tab: WriteSignal<Tab>,
}

// W188 表头筛选的 8 个列索引（对应后端 COLUMNS 顺序）
const FILTER_COLS: [usize; 8] = [3, 4, 6, 7, 8, 9, 20, 22];
// W189 排序字段：(显示名, 列索引)
const SORT_COLS: [(&str, usize); 13] = [
    ("评分", 5), ("序号", 0), ("回撤%", 24), ("★主升浪8项", 10),
    ("★三浪铁律", 11), ("★250六要素", 12), ("★PB", 13), ("★PE", 14),
    ("★股息率%", 15), ("换手分档", 22), ("所属板块", 4), ("名称", 1), ("代码", 2),
];
const NAME_COL: usize = 1;
const CODE_COL: usize = 2;
const DETAIL_COL: usize = 50;

fn cell_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => v.to_string(),
    }
}

fn cell_num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| cell_text(v).parse::<f64>().ok())
}

#[component]
fn ScanView() -> impl IntoView {
    let (jobs, set_jobs) = signal::<Vec<Value>>(Vec::new());
    let (job_id, set_job_id) = signal::<i64>(0);
    let (sig_filter, set_sig_filter) = signal::<String>(String::new());
    let (columns, set_columns) = signal::<Vec<Value>>(Vec::new());
    let (raw, set_raw) = signal::<Vec<Vec<Value>>>(Vec::new());
    // W542-3：与 raw 平行的拼音首字母（小写），供筛选框做首字母匹配
    let (initials, set_initials) = signal::<Vec<String>>(Vec::new());
    let (shown, set_shown) = signal::<Vec<Vec<Value>>>(Vec::new());
    let (err, set_err) = signal::<Option<String>>(None);
    let (keyword, set_keyword) = signal::<String>(String::new());
    let (sels, set_sels) = signal::<Vec<Option<String>>>(vec![None; FILTER_COLS.len()]);
    let (sort_idx, set_sort_idx) = signal::<usize>(0);   // 默认按评分
    let (sort_desc, set_sort_desc) = signal::<bool>(true);
    // Web原则：长表格分页（每页 50 行）
    let (page, set_page) = signal::<usize>(0);
    let page_size: usize = 50;

    // 派生：筛选 + 排序（对全部原始行，跨页生效）
    let recompute = move || {
        let cols = columns.get();
        let kw = keyword.get().trim().to_lowercase();
        let selections = sels.get();
        let data = raw.get();
        let ini = initials.get();
        let mut out: Vec<Vec<Value>> = data.into_iter().enumerate().filter(|(ri, row)| {
            if !kw.is_empty() {
                // W542-3：名称 + 代码 + 板块 + 拼音首字母（与行索引对齐）
                let py = ini.get(*ri).map(|s| s.as_str()).unwrap_or("");
                let hay = format!("{} {} {} {}",
                    row.get(NAME_COL).map(cell_text).unwrap_or_default(),
                    row.get(CODE_COL).map(cell_text).unwrap_or_default(),
                    row.get(4).map(cell_text).unwrap_or_default(),
                    py).to_lowercase();
                if !hay.contains(&kw) { return false; }
            }
            for (k, &ci) in FILTER_COLS.iter().enumerate() {
                if let Some(s) = selections.get(k).and_then(|x| x.as_ref()) {
                    if s != "全部" && row.get(ci).map(cell_text).unwrap_or_default() != *s {
                        return false;
                    }
                }
            }
            true
        }).map(|(_, row)| row).collect();
        let si = SORT_COLS[sort_idx.get()].1;
        let desc = sort_desc.get();
        // 空值恒末尾；数值列(0,5,10,13,14,15,24)按 float 比，其余按文本
        let numeric = matches!(si, 0 | 5 | 10 | 13 | 14 | 15 | 24);
        out.sort_by(|a, b| {
            let va = a.get(si).cloned().unwrap_or(Value::Null);
            let vb = b.get(si).cloned().unwrap_or(Value::Null);
            let ka = if numeric { cell_num(&va) } else { None };
            let kb = if numeric { cell_num(&vb) } else { None };
            let ord = if numeric {
                match (ka, kb) {
                    (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (Some(_), None) => std::cmp::Ordering::Less,
                }
            } else {
                let sa = cell_text(&va); let sb = cell_text(&vb);
                let ea = sa.is_empty() || sa == "-";
                let eb = sb.is_empty() || sb == "-";
                match (ea, eb) {
                    (true, true) => std::cmp::Ordering::Equal,
                    (true, false) => std::cmp::Ordering::Greater,
                    (false, true) => std::cmp::Ordering::Less,
                    (false, false) => sa.cmp(&sb),
                }
            };
            if desc { ord.reverse() } else { ord }
        });
        let _ = cols; // 保留列元数据的响应式依赖
        set_shown.set(out);
        set_page.set(0);
    };

    let load_jobs = move || {
        set_err.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_json("/api/scan/jobs?n=20").await {
                Ok(v) => {
                    // W242：全市场扫描页只列任务入口，不自动加载详情（详情走"扫描任务台账"单独打开）
                    let items = arr_of(&v, "items");
                    // W496：任务列表改为下拉；默认选中最新一个 job 并加载其表格。
                    if let Some(first) = items.first() {
                        let id = first.get("id").and_then(|x| x.as_f64()).unwrap_or(0.0) as i64;
                        if id > 0 && job_id.get() == 0 {
                            set_job_id.set(id);
                            load_table(id, sig_filter.get(), set_columns, set_raw, set_initials, set_err);
                        }
                    }
                    set_jobs.set(items);
                }
                Err(e) => set_err.set(Some(e)),
            }
        });
    };
    let on_job = move |id: i64| {
        set_job_id.set(id);
        load_table(id, sig_filter.get(), set_columns, set_raw, set_initials, set_err);
    };
    let on_sig = move |s: String| {
        set_sig_filter.set(s.clone());
        load_table(job_id.get(), s, set_columns, set_raw, set_initials, set_err);
    };
    // raw 变化时自动重算展示
    {
        let r = recompute.clone();
        create_effect(move |_| { let _ = raw.get(); r(); });
    }
    let on_keyword = move |ev: leptos::ev::Event| {
        set_keyword.set(event_target_value(&ev));
        recompute();
    };
    let on_sort = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        if let Some(i) = SORT_COLS.iter().position(|(n, _)| *n == v) { set_sort_idx.set(i); }
        recompute();
    };
    let toggle_desc = move |_| { set_sort_desc.set(!sort_desc.get()); recompute(); };
    let clear_filters = move |_| {
        set_keyword.set(String::new());
        set_sels.set(vec![None; FILTER_COLS.len()]);
        recompute();
    };
    // Web原则：表头点击排序（列索引 → SORT_COLS 映射，重复点同列切换升降序）
    let on_header_sort = move |col: usize| {
        if let Some(i) = SORT_COLS.iter().position(|(_, ci)| *ci == col) {
            if sort_idx.get() == i {
                set_sort_desc.set(!sort_desc.get());
            } else {
                set_sort_idx.set(i);
                set_sort_desc.set(true);
            }
            recompute();
        }
    };

    load_jobs();

    view! {
        <section class="card">
            <h2>"扫描任务"</h2>
            <button on:click=move |_| load_jobs()>"刷新任务"</button>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            // W496：任务列表改为下拉选择，选中即加载该 job 结果表
            <div class="filter-bar job-select-bar">
                <label for="scan-job-select">"扫描任务"</label>
                <select id="scan-job-select" prop:value=move || job_id.get().to_string()
                    on:change=move |ev| {
                        let v = event_target_value(&ev);
                        if let Ok(id) = v.parse::<i64>() { on_job(id); }
                    }>
                    {move || jobs.get().into_iter().map(|j| {
                        let id = j.get("id").and_then(|x| x.as_f64()).unwrap_or(0.0) as i64;
                        let date = j.get("trade_date").and_then(|x| x.as_str()).unwrap_or("");
                        let nok = j.get("n_ok").and_then(|x| x.as_f64()).unwrap_or(0.0) as i64;
                        let nfail = j.get("n_fail").and_then(|x| x.as_f64()).unwrap_or(0.0) as i64;
                        let label = format!("#{} · {} · {} ok/{} fail", id, date, nok, nfail);
                        view! { <option value=id.to_string()>{label}</option> }
                    }).collect::<Vec<_>>()}
                </select>
                <span class="muted">"共 " {move || jobs.get().len()} " 个任务（详情在下方台账单独打开）"</span>
            </div>
            <div class="chip-list">
                {move || {
                    let opts = [("全部", ""), ("真三振", "true_resonance"),
                        ("VAP-ATR突破", "vap_atr"), ("筹码低位", "chip_low"),
                        ("除大盘外全满足", "all_but_market"), ("仅大盘不匹配", "market_mismatch")];
                    opts.into_iter().map(|(lab, key)| {
                        let sel = sig_filter.get() == key;
                        let k = key.to_string();
                        view! { <button class=if sel { "chip sel" } else { "chip" }
                            on:click=move |_| on_sig(k.clone())>{lab}</button> }
                    }).collect::<Vec<_>>()
                }}
            </div>
            // W188 筛选条 + W189 排序控件
            <div class="filter-bar">
                <input type="text" placeholder="筛选：名称/代码/板块/首字母，如 gzmt" prop:value=keyword on:input=on_keyword />
                <label>"排序"</label>
                <select on:change=on_sort>
                    {SORT_COLS.iter().map(|(n, _)| {
                        let name = n.to_string();
                        let val = name.clone();
                        view! { <option value=val>{name}</option> }
                    }).collect::<Vec<_>>()}
                </select>
                <button on:click=toggle_desc>{move || if sort_desc.get() { "降序↓".to_string() } else { "升序↑".to_string() }}</button>
                <button on:click=clear_filters>"清除筛选"</button>
            </div>
            // W188 8 列下拉筛选
            <div class="filter-bar col-filters">
                {move || FILTER_COLS.iter().enumerate().map(|(k, &ci)| {
                    let col_name = columns.get().get(ci).and_then(|c| c.get("name")).and_then(|v| v.as_str())
                        .unwrap_or("列").to_string();
                    // 从 raw 取该列去重值
                    let mut opts: Vec<String> = raw.get().iter().filter_map(|r| r.get(ci))
                        .map(cell_text).filter(|s| !s.is_empty() && s != "-").collect();
                    opts.sort(); opts.dedup();
                    let cur = sels.get().get(k).cloned().flatten().unwrap_or_else(|| "全部".to_string());
                    view! { <label class="col-filter">
                        <span>{col_name}</span>
                        <select prop:value=cur on:change={
                            let k = k;
                            move |ev: leptos::ev::Event| {
                                let v = event_target_value(&ev);
                                let mut s = sels.get();
                                if s.len() != FILTER_COLS.len() { s = vec![None; FILTER_COLS.len()]; }
                                s[k] = if v == "全部" { None } else { Some(v) };
                                set_sels.set(s);
                                recompute();
                            }
                        }>
                            <option value="全部">"全部"</option>
                            {opts.into_iter().map(|o| {
                                let o2 = o.clone();
                                view! { <option value=o>{o2}</option> }
                            }).collect::<Vec<_>>()}
                        </select>
                    </label> }
                }).collect::<Vec<_>>()}
            </div>
            <p class="muted">"共 " {move || shown.get().len()} " 条 / 原始 " {move || raw.get().len()}
               " 条（全量筛选排序，名称可点进详情，横向滚动冻结前两列）"</p>
            <div class="table-wrap scan-table-wrap">
            <table class="grid scan-grid">
                <tr>
                    {move || columns.get().iter().enumerate().map(|(i, c)| {
                        let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let cls = if i == 0 { "pin pin-0" } else if i == NAME_COL { "pin pin-1" } else { "" };
                        let sortable = SORT_COLS.iter().any(|(_, ci)| *ci == i);
                        let marker = if sortable && sort_idx.get() == i {
                            if sort_desc.get() { " ↓" } else { " ↑" }
                        } else { "" };
                        view! { <th class=cls>
                            {if sortable {
                                view! { <button class="th-sort" on:click=move |_| on_header_sort(i)>{name}{marker}</button> }.into_any()
                            } else {
                                view! { <span>{name}</span> }.into_any()
                            }}
                        </th> }
                    }).collect::<Vec<_>>()}
                </tr>
                {move || {
                    // W543-2/3：主扫描表同样新页签打开 + 写入前后导航上下文
                    let all = shown.get();
                    let codes: Vec<String> = all.iter()
                        .map(|r| r.get(CODE_COL).map(cell_text).unwrap_or_default()).collect();
                    let start = page.get() * page_size;
                    all.into_iter().skip(start).take(page_size).enumerate().map(|(pi, row)| {
                    let gpos = start + pi;
                    let code = row.get(CODE_COL).map(cell_text).unwrap_or_default();
                    view! { <tr>
                        {row.into_iter().enumerate().map(|(i, v)| {
                            let cls = if i == 0 { "pin pin-0" } else if i == NAME_COL { "pin pin-1" } else if i == DETAIL_COL { "detail-col" } else { "" };
                            if i == NAME_COL || i == DETAIL_COL {
                                let label = if i == DETAIL_COL { "详情↗".to_string() } else { cell_text(&v) };
                                let c = code.clone();
                                let nav_codes = codes.clone();
                                view! { <td class=cls><button class="name-link" on:click=move |_| {
                                    open_stock_with_nav(&nav_codes, gpos, &c);
                                }>{label}</button></td> }.into_any()
                            } else {
                                view! { <td class=cls>{cell_text(&v)}</td> }.into_any()
                            }
                        }).collect::<Vec<_>>()}
                    </tr> }
                    }).collect::<Vec<_>>()
                }}
            </table>
            </div>
            // Web原则：分页控件 + 统计摘要
            <div class="table-pager">
                <button on:click=move |_| set_page.set(page.get().saturating_sub(1))>"← 上一页"</button>
                <span>"第 " {move || page.get() + 1} " / " {move || (shown.get().len() + page_size - 1) / page_size} " 页（每页 " {page_size} " 条）"</span>
                <button on:click=move |_| {
                    let maxp = (shown.get().len() + page_size - 1) / page_size;
                    if page.get() + 1 < maxp { set_page.set(page.get() + 1); }
                }>"下一页 →"</button>
            </div>
            <div class="table-stats">
                {move || {
                    let rows = shown.get();
                    if rows.is_empty() { return view! { <span></span> }.into_any(); }
                    let avg = |ci: usize| -> String {
                        let vals: Vec<f64> = rows.iter().filter_map(|r| r.get(ci).and_then(cell_num)).collect();
                        if vals.is_empty() { "—".to_string() }
                        else { format!("{:.2}", vals.iter().sum::<f64>() / vals.len() as f64) }
                    };
                    view! { <p class="muted">
                        "统计（当前筛选 " {rows.len()} " 条）："
                        " 评分均值 " {avg(5)} "  回撤均值 " {avg(24)}
                        "  PB均值 " {avg(13)} "  PE均值 " {avg(14)} "  股息率均值 " {avg(15)}
                    </p> }.into_any()
                }}
            </div>
        </section>
        <TaskPanel/>
    }
}

// W231：报告分析 sheet 通用只读表格（{columns,rows} → 冻结表头 grid）。
// 用于扫描报告详情的「各大指数研判/行业板块研判/六门闩诊断」三个区块，
// 数据来自生产 Excel 报告同源 sheet，口径与用户下载的 xlsx 完全一致。
#[component]
fn AnalysisSheetTable(columns: Vec<String>, rows: Vec<Vec<Value>>) -> impl IntoView {
    view! {
        <div class="table-wrap">
        <table class="grid">
            <tr>{columns.iter().map(|c| view! { <th>{c.clone()}</th> }).collect::<Vec<_>>()}</tr>
            {rows.into_iter().map(|row| view! { <tr>
                {row.into_iter().map(|v| view! { <td>{vstr(&v)}</td> }).collect::<Vec<_>>()}
            </tr> }.into_any()).collect::<Vec<_>>()}
        </table>
        </div>
    }
}

/// W231：把 API 返回的 {columns,rows}（值为任意 JSON）转成组件入参。
fn sheet_parts(t: Option<&Value>) -> (Vec<String>, Vec<Vec<Value>>) {
    let cols = t.and_then(|x| x.get("columns")).and_then(|v| v.as_array())
        .map(|a| a.iter().map(vstr).collect()).unwrap_or_default();
    let rows = t.and_then(|x| x.get("rows")).and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|r| r.as_array().cloned()).collect()).unwrap_or_default();
    (cols, rows)
}

// W221：扫描任务详情独立页（对齐原版 ?scan_job=ID 新标签详情）。
// 从 URL ?scan_job=ID 直达；展示该 job 的完整结果表（名称可跳个股明细）+ Excel 下载。
#[component]
fn ScanDetailView() -> impl IntoView {
    let ctx = use_context::<AppCtx>();
    let (jobs, set_jobs) = signal::<Vec<Value>>(Vec::new());
    let (job_id, set_job_id) = signal::<i64>(0);
    let (columns, set_columns) = signal::<Vec<Value>>(Vec::new());
    let (rows, set_rows) = signal::<Vec<Vec<Value>>>(Vec::new());
    // W542-3：详情表平行拼音首字母（小写），供筛选框首字母匹配
    let (initials, set_initials) = signal::<Vec<String>>(Vec::new());
    // W222：详情页同样支持全量筛选 / 排序 / 统计（与主扫描表口径一致）
    let (shown, set_shown) = signal::<Vec<Vec<Value>>>(Vec::new());
    let (keyword, set_keyword) = signal::<String>(String::new());
    let (sels, set_sels) = signal::<Vec<Option<String>>>(vec![None; FILTER_COLS.len()]);
    let (sort_idx, set_sort_idx) = signal::<usize>(0);
    let (sort_desc, set_sort_desc) = signal::<bool>(true);
    let (reports, set_reports) = signal::<Vec<Value>>(Vec::new());
    // W231：报告分析 sheet（各大指数/行业板块/强相关个股/六门闩诊断）
    let (rctx, set_rctx) = signal::<Option<Value>>(None);
    let (err, set_err) = signal::<Option<String>>(None);
    let (loading, set_loading) = signal(false);
    let (page, set_page) = signal::<usize>(0);
    let page_size: usize = 100;

    let load_job = move |jid: i64| {
        if jid <= 0 { return; }
        set_loading.set(true);
        set_err.set(None);
        set_rctx.set(None);
        // W231：并行拉取报告分析 sheet（板块分析页）
        {
            let url = format!("/api/scan/report-context?job_id={}", jid);
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(v) = fetch_json(&url).await {
                    if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                        set_rctx.set(Some(v));
                    }
                }
            });
        }
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/scan/table?job_id={}&n=3000", jid);
            match fetch_json(&url).await {
                Ok(v) => {
                    set_columns.set(arr_of(&v, "columns"));
                    // W542-3：平行首字母数组
                    set_initials.set(v.get("initials").and_then(|x| x.as_array())
                        .map(|a| a.iter().map(|s| s.as_str().unwrap_or("").to_string()).collect())
                        .unwrap_or_default());
                    set_rows.set(arr_of(&v, "rows").into_iter()
                        .filter_map(|r| r.as_array().cloned()).collect());
                }
                Err(e) => set_err.set(Some(e)),
            }
            set_loading.set(false);
        });
    };
    let load_job_btn = { let f = load_job; move |_| f(job_id.get()) };

    // 全量筛选 + 排序（跨页生效，空值恒末尾）
    let recompute = move || {
        let kw = keyword.get().trim().to_lowercase();
        let selections = sels.get();
        let ini = initials.get();
        let mut out: Vec<Vec<Value>> = rows.get().into_iter().enumerate().filter(|(ri, row)| {
            if !kw.is_empty() {
                // W542-3：名称 + 代码 + 板块 + 拼音首字母（与行索引对齐）
                let py = ini.get(*ri).map(|s| s.as_str()).unwrap_or("");
                let hay = format!("{} {} {} {}",
                    row.get(NAME_COL).map(cell_text).unwrap_or_default(),
                    row.get(CODE_COL).map(cell_text).unwrap_or_default(),
                    row.get(4).map(cell_text).unwrap_or_default(),
                    py).to_lowercase();
                if !hay.contains(&kw) { return false; }
            }
            for (k, &ci) in FILTER_COLS.iter().enumerate() {
                if let Some(s) = selections.get(k).and_then(|x| x.as_ref()) {
                    if s != "全部" && row.get(ci).map(cell_text).unwrap_or_default() != *s { return false; }
                }
            }
            true
        }).map(|(_, row)| row).collect();
        let si = SORT_COLS[sort_idx.get()].1;
        let desc = sort_desc.get();
        let numeric = matches!(si, 0 | 5 | 10 | 13 | 14 | 15 | 24);
        out.sort_by(|a, b| {
            let va = a.get(si).cloned().unwrap_or(Value::Null);
            let vb = b.get(si).cloned().unwrap_or(Value::Null);
            let ka = if numeric { cell_num(&va) } else { None };
            let kb = if numeric { cell_num(&vb) } else { None };
            let ord = if numeric {
                match (ka, kb) {
                    (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (Some(_), None) => std::cmp::Ordering::Less,
                }
            } else {
                let sa = cell_text(&va); let sb = cell_text(&vb);
                let ea = sa.is_empty() || sa == "-";
                let eb = sb.is_empty() || sb == "-";
                match (ea, eb) {
                    (true, true) => std::cmp::Ordering::Equal,
                    (true, false) => std::cmp::Ordering::Greater,
                    (false, true) => std::cmp::Ordering::Less,
                    (false, false) => sa.cmp(&sb),
                }
            };
            if desc { ord.reverse() } else { ord }
        });
        set_shown.set(out);
        set_page.set(0);
    };
    { let r = recompute.clone(); create_effect(move |_| { let _ = rows.get(); r(); }); }
    let on_keyword = move |ev: leptos::ev::Event| {
        set_keyword.set(event_target_value(&ev));
        recompute();
    };
    let on_sort = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        if let Some(i) = SORT_COLS.iter().position(|(n, _)| *n == v) { set_sort_idx.set(i); }
        recompute();
    };
    let toggle_desc = move |_| { set_sort_desc.set(!sort_desc.get()); recompute(); };
    let clear_filters = move |_| {
        set_keyword.set(String::new());
        set_sels.set(vec![None; FILTER_COLS.len()]);
        recompute();
    };
    let on_header_sort = move |col: usize| {
        if let Some(i) = SORT_COLS.iter().position(|(_, ci)| *ci == col) {
            if sort_idx.get() == i { set_sort_desc.set(!sort_desc.get()); }
            else { set_sort_idx.set(i); set_sort_desc.set(true); }
            recompute();
        }
    };

    // 从 AppCtx 读 URL 传入的 job_id，自动加载
    {
        let jid = ctx.map(|x| x.scan_job_id).unwrap_or_else(|| RwSignal::new(0));
        create_effect(move |_| {
            let id = jid.get();
            if id > 0 { set_job_id.set(id); load_job(id); }
        });
    }
    // jobs + 报告列表
    wasm_bindgen_futures::spawn_local(async move {
        if let Ok(v) = fetch_json("/api/scan/jobs?limit=20").await { set_jobs.set(arr_of(&v, "items")); }
        if let Ok(v) = fetch_json("/api/scan/reports").await { set_reports.set(arr_of(&v, "items")); }
    });

    view! {
        <section class="card">
            <h2>"📄 扫描任务详情（独立页）"</h2>
            <p class="muted">"对齐原版 ?scan_job=ID 详情页：单个任务的结果大表 + Excel 下载。分页展示，名称可点进个股完整明细。"</p>
            <div class="filter-bar">
                <label>"选择任务" <select on:change=move |ev: leptos::ev::Event| {
                    let v = event_target_value(&ev);
                    if let Ok(id) = v.parse::<i64>() { set_job_id.set(id); load_job(id); }
                }>
                    <option value="0">"-- 请选择 --"</option>
                    {move || jobs.get().into_iter().map(|j| {
                        let id = jf64(&j, "id") as i64;
                        let label = format!("job#{} · {} · {} · 成功{}/失败{}",
                            id, jstr(&j, "trade_date"), jstr(&j, "scan_type"),
                            jf64(&j, "n_ok") as i64, jf64(&j, "n_fail") as i64);
                        view! { <option value=id.to_string()>{label}</option> }
                    }).collect::<Vec<_>>()}
                </select></label>
                <input type="number" placeholder="或直接输入 job_id" prop:value=job_id
                    on:input=move |ev| set_job_id.set(event_target_value(&ev).parse().unwrap_or(0)) />
                <button class="primary" on:click=load_job_btn>"加载结果"</button>
            </div>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            {move || if loading.get() { view! { <p class="muted">"加载中…"</p> }.into_any() } else { view! { <span></span> }.into_any() }}
            // Excel 下载（匹配该 job 的落盘报告）
            {move || {
                let jid = job_id.get();
                let matched: Vec<Value> = match_report_links(&reports.get(), jid);
                if matched.is_empty() { return view! { <span></span> }.into_any(); }
                view! { <div class="filter-bar">
                    <strong>"Excel 报告："</strong>
                    {matched.into_iter().map(|r| {
                        let url = jstr(&r, "url");
                        let name = jstr(&r, "name");
                        view! { <a href=url download>{name}</a> }
                    }).collect::<Vec<_>>()}
                </div> }.into_any()
            }}
            // W231：板块分析页（对齐原版 ?scan_job 结果表上方三区块，Excel 同源）
            {move || {
                let rc = match rctx.get() { Some(v) => v, None => return view! { <span></span> }.into_any() };
                let rname = jstr(&rc, "report");
                let (ic, ir) = sheet_parts(rc.get("indexes"));
                let (sc, sr) = sheet_parts(rc.get("sectors"));
                let (dc, dr) = sheet_parts(rc.get("diag"));
                let (rc2, rs2) = sheet_parts(rc.get("related"));
                let (ic2, ir2, sc2, sr2, dc2, dr2, rc3, rs3) =
                    (ic.clone(), ir.clone(), sc.clone(), sr.clone(), dc.clone(), dr.clone(), rc2.clone(), rs2.clone());
                view! { <div class="report-analysis">
                    <p class="muted">{format!("板块分析（与下载报告 {} 同源；各大指数 / 行业板块 / 六门闩诊断）", rname)}</p>
                    <details open>
                        <summary>{format!("📊 各大指数研判（{}）", ir.len())}</summary>
                        <AnalysisSheetTable columns=ic2 rows=ir2 />
                    </details>
                    <details>
                        <summary>{format!("🏭 行业板块研判（{} 板块 · {} 强相关个股）", sr.len(), rs3.len())}</summary>
                        <AnalysisSheetTable columns=sc2 rows=sr2 />
                        <details><summary>{format!("展开 {} 条板块强相关个股明细", rs3.len())}</summary>
                            <AnalysisSheetTable columns=rc3.clone() rows=rs3.clone() />
                        </details>
                    </details>
                    <details>
                        <summary>"🔍 为什么没有三振？六门闩诊断"</summary>
                        <AnalysisSheetTable columns=dc2 rows=dr2 />
                    </details>
                </div> }.into_any()
            }}
            <div class="filter-bar">
                <input type="text" placeholder="筛选：名称/代码/板块/首字母，如 gzmt" prop:value=keyword on:input=on_keyword />
                <label>"排序"</label>
                <select on:change=on_sort>
                    {SORT_COLS.iter().map(|(n, _)| {
                        let name = n.to_string();
                        let val = name.clone();
                        view! { <option value=val>{name}</option> }
                    }).collect::<Vec<_>>()}
                </select>
                <button on:click=toggle_desc>{move || if sort_desc.get() { "降序↓".to_string() } else { "升序↑".to_string() }}</button>
                <button on:click=clear_filters>"清除筛选"</button>
            </div>
            <div class="filter-bar col-filters">
                {move || FILTER_COLS.iter().enumerate().map(|(k, &ci)| {
                    let col_name = columns.get().get(ci).and_then(|c| c.get("name")).and_then(|v| v.as_str())
                        .unwrap_or("列").to_string();
                    let mut opts: Vec<String> = rows.get().iter().filter_map(|r| r.get(ci))
                        .map(cell_text).filter(|s| !s.is_empty() && s != "-").collect();
                    opts.sort(); opts.dedup();
                    let cur = sels.get().get(k).cloned().flatten().unwrap_or_else(|| "全部".to_string());
                    view! { <label class="col-filter">
                        <span>{col_name}</span>
                        <select prop:value=cur on:change={
                            let k = k;
                            move |ev: leptos::ev::Event| {
                                let v = event_target_value(&ev);
                                let mut s = sels.get();
                                if s.len() != FILTER_COLS.len() { s = vec![None; FILTER_COLS.len()]; }
                                s[k] = if v == "全部" { None } else { Some(v) };
                                set_sels.set(s);
                                recompute();
                            }
                        }>
                            <option value="全部">"全部"</option>
                            {opts.into_iter().map(|o| {
                                let o2 = o.clone();
                                view! { <option value=o>{o2}</option> }
                            }).collect::<Vec<_>>()}
                        </select>
                    </label> }
                }).collect::<Vec<_>>()}
            </div>
            <p class="muted">"共 " {move || shown.get().len()} " 条 / 原始 " {move || rows.get().len()} " 条结果"</p>
            <div class="table-wrap scan-table-wrap">
            <table class="grid scan-grid">
                <tr>{move || columns.get().iter().enumerate().map(|(i, c)| {
                    let name = jstr(c, "name");
                    let sortable = SORT_COLS.iter().any(|(_, ci)| *ci == i);
                    let marker = if sortable && sort_idx.get() == i {
                        if sort_desc.get() { " ↓" } else { " ↑" }
                    } else { "" };
                    if sortable {
                        view! { <th><button class="th-sort" on:click=move |_| on_header_sort(i)>{name}{marker}</button></th> }.into_any()
                    } else {
                        view! { <th>{name}</th> }.into_any()
                    }
                }).collect::<Vec<_>>()}</tr>
                {move || {
                    // W543-2/3：当前筛选结果的代码序列 + 全局位置，供新页签个股详情前后导航
                    let all = shown.get();
                    let codes: Vec<String> = all.iter()
                        .map(|r| r.get(CODE_COL).map(cell_text).unwrap_or_default()).collect();
                    let start = page.get() * page_size;
                    all.into_iter().skip(start).take(page_size).enumerate().map(|(pi, row)| {
                    let gpos = start + pi;
                    let code = row.get(CODE_COL).map(cell_text).unwrap_or_default();
                    view! { <tr>{row.into_iter().enumerate().map(|(i, v)| {
                        if i == NAME_COL || i == DETAIL_COL {
                            let c = code.clone();
                            let nav_codes = codes.clone();
                            let label = if i == DETAIL_COL { "详情↗".to_string() } else { cell_text(&v) };
                            view! { <td><button class="name-link" on:click=move |_| {
                                open_stock_with_nav(&nav_codes, gpos, &c);
                            }>{label}</button></td> }.into_any()
                        } else {
                            view! { <td>{cell_text(&v)}</td> }.into_any()
                        }
                    }).collect::<Vec<_>>()}</tr> }
                    }).collect::<Vec<_>>()
                }}
            </table>
            </div>
            <div class="table-pager">
                <button on:click=move |_| set_page.set(page.get().saturating_sub(1))>"← 上一页"</button>
                <span>"第 " {move || page.get() + 1} " / " {move || (shown.get().len() + page_size - 1) / page_size} " 页（每页 " {page_size} " 条）"</span>
                <button on:click=move |_| {
                    let maxp = (shown.get().len() + page_size - 1) / page_size;
                    if page.get() + 1 < maxp { set_page.set(page.get() + 1); }
                }>"下一页 →"</button>
            </div>
            <div class="table-stats">
                {move || {
                    let data = shown.get();
                    if data.is_empty() { return view! { <span></span> }.into_any(); }
                    let avg = |ci: usize| -> String {
                        let vals: Vec<f64> = data.iter().filter_map(|r| r.get(ci).and_then(cell_num)).collect();
                        if vals.is_empty() { "—".to_string() }
                        else { format!("{:.2}", vals.iter().sum::<f64>() / vals.len() as f64) }
                    };
                    view! { <p class="muted">
                        "统计（当前筛选 " {data.len()} " 条）："
                        " 评分均值 " {avg(5)} "  回撤均值 " {avg(24)}
                        "  PB均值 " {avg(13)} "  PE均值 " {avg(14)} "  股息率均值 " {avg(15)}
                    </p> }.into_any()
                }}
            </div>
        </section>
    }
}

#[component]
fn TaskPanel() -> impl IntoView {
    let (tasks, set_tasks) = signal::<Vec<Value>>(Vec::new());
    let (scan_jobs, set_scan_jobs) = signal::<Vec<Value>>(Vec::new());
    // W242：Excel 报告列表（按 job_id 匹配，供统一台账下载链接用）
    let (reports, set_reports) = signal::<Vec<Value>>(Vec::new());
    let (msg, set_msg) = signal::<String>(String::new());
    let (write_on, set_write_on) = signal::<bool>(false);
    let (busy, set_busy) = signal::<bool>(false); // 防止重复点击启动

    let load_tasks = move || {
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(v) = fetch_json("/api/task/list?limit=20").await {
                set_tasks.set(arr_of(&v, "items"));
            }
            if let Ok(v) = fetch_json("/api/scan/jobs?limit=15").await {
                set_scan_jobs.set(arr_of(&v, "items"));
            }
            if let Ok(v) = fetch_json("/api/scan/reports").await {
                set_reports.set(arr_of(&v, "items"));
            }
        });
    };
    // 探测写开关（health）
    wasm_bindgen_futures::spawn_local(async move {
        if let Ok(v) = fetch_json("/api/health").await {
            set_write_on.set(v.get("write_enabled").and_then(|x| x.as_bool()).unwrap_or(false));
        }
    });
    // 自动轮询台账（每 3 秒），实时刷新任务进度（零新增依赖：web_sys set_interval）
    let poller = load_tasks.clone();
    let cb = wasm_bindgen::closure::Closure::wrap(Box::new(move || poller())
        as Box<dyn FnMut()>);
    if let Some(w) = web_sys::window() {
        let _ = w.set_interval_with_callback_and_timeout_and_arguments_0(
            cb.as_ref().unchecked_ref(), 3_000);
    }
    cb.forget();

    let launch = move |kind: String| {
        if busy.get() { return; } // 防重复点击
        let k = kind.clone();
        set_busy.set(true);
        set_msg.set("启动中…".to_string());
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"kind": k});
            match fetch_post("/api/task/start", &body).await {
                Ok(v) => {
                    let tid = jstr(&v, "task_id");
                    set_msg.set(format!("已启动任务 {} —— 请勿重复点击，进度见下方台账（每 3 秒自动刷新）", tid));
                    load_tasks();
                }
                Err(e) => set_msg.set(format!("启动失败: {}", e)),
            }
            set_busy.set(false);
        });
    };
    let stop = move |tid: String| {
        set_msg.set(format!("终止 {} …", tid));
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"task_id": tid});
            match fetch_post("/api/task/stop", &body).await {
                Ok(_) => { set_msg.set("已发送终止".to_string()); load_tasks(); }
                Err(e) => set_msg.set(format!("终止失败: {}", e)),
            }
        });
    };
    // W496：删除台账记录（编排任务 / 历史扫描 job）。
    let del_task = move |tid: String| {
        if !confirm_delete("该编排任务记录") { return; }
        let t = tid.clone();
        set_msg.set(format!("删除任务 {} …", tid));
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"task_id": t});
            match fetch_post("/api/task/delete", &body).await {
                Ok(_) => { set_msg.set("已删除".to_string()); load_tasks(); }
                Err(e) => set_msg.set(format!("删除失败: {}", e)),
            }
        });
    };
    let del_job = move |jid: i64| {
        if !confirm_delete("该历史扫描记录（含结果）") { return; }
        set_msg.set(format!("删除扫描 job#{} …", jid));
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"job_id": jid});
            match fetch_post("/api/scan/job/delete", &body).await {
                Ok(_) => { set_msg.set("已删除".to_string()); load_tasks(); }
                Err(e) => set_msg.set(format!("删除失败: {}", e)),
            }
        });
    };

    load_tasks();

    view! {
        <section class="card">
            <h2>"扫描任务台账（后台编排 + 历史扫描，详情单独打开）"</h2>
            <p class="muted">
                {move || if write_on.get() { "写操作已启用（MYSTERY_WRITE_ENABLED=1）" }
                    else { "写操作未启用：启动/终止按钮将在服务端返回 403（默认只读保护）" }}
            </p>
            <p class="muted">
                {move || {
                    let n = tasks.get().iter().filter(|t| jstr(t, "status") == "running").count();
                    if n > 0 { format!("⚠️ 有 {} 个任务正在运行（并发扫描互斥，请勿重复启动）", n) }
                    else { "当前无运行中任务".to_string() }
                }}
            </p>
            <div class="chip-list">
                <button
                    prop:disabled=move || busy.get() || tasks.get().iter().any(|t| jstr(t, "status") == "running")
                    on:click=move |_| launch("market".to_string())>"🚀 后台扫描全部股票"</button>
                <button
                    prop:disabled=move || busy.get() || tasks.get().iter().any(|t| jstr(t, "status") == "running")
                    on:click=move |_| launch("watchlist".to_string())>"🚀 后台扫描自选股"</button>
                <button on:click=move |_| load_tasks()>"🔄 刷新台账"</button>
            </div>
            {move || if msg.get().is_empty() { None }
                else { Some(view! { <p class="muted">{msg.get()}</p> })}}
            // W242：后台任务编排 + 扫描任务台账合并为一张统一台账表
            <p class="muted">"序号为自然编号（1,2,3…）；删除会移除整条台账记录，扫描 job 连同其结果一并删除。"</p>
            <div class="table-wrap">
            <table class="grid">
                <tr><th>序号</th><th>任务</th><th>来源</th><th>状态</th><th>进度</th><th>结果</th><th>交易日</th><th>耗时(s)</th><th>更新</th><th>Excel 报告</th><th>操作</th></tr>
                // ① 后台编排任务（运行中/最近）
                // W496：交易日取 created_at 日期；耗时取 created_at→updated_at 秒差；操作列补删除。
                {move || tasks.get().into_iter().enumerate().map(|(idx, t)| {
                    let id = jstr(&t, "id");
                    let st = jstr(&t, "status");
                    let running = st == "running";
                    let stop_id = id.clone();
                    let del_id = id.clone();
                    let job_id = jf64(&t, "job_id") as i64; // 0 = 尚无关联 job
                    let jid_detail = job_id;
                    let created = jstr(&t, "created_at");
                    let updated = jstr(&t, "updated_at");
                    let trade_date = iso_date(&created);
                    let duration = match iso_duration_sec(&created, &updated) {
                        Some(s) => s.to_string(), None => "—".to_string(),
                    };
                    // 按 job_id 匹配落盘 Excel 报告
                    let links: Vec<Value> = match_report_links(&reports.get(), job_id);
                    let excel_cell = if links.is_empty() {
                        view! { <span class="muted">"—"</span> }.into_any()
                    } else {
                        view! { <span class="chip-list">
                            {links.into_iter().map(|r| {
                                let url = jstr(&r, "url");
                                let label = format!("{} ({}KB)↗", jstr(&r, "date"), jf64(&r, "size_kb") as i64);
                                view! { <a class="report-link" href=url download>{label}</a> }
                            }).collect::<Vec<_>>()}
                        </span> }.into_any()
                    };
                    let task_no = idx + 1;
                    let id_title = id.clone();
                    let id_show = id.clone();
                    view! { <tr>
                        <td class="num">{task_no}</td>
                        <td title=id_title><span class="muted">{id_show}</span></td>
                        <td><span class="muted">"编排"</span></td>
                        <td>{st.clone()}</td>
                        <td>{format!("{}/{}", jf64(&t, "done") as i64, jf64(&t, "total") as i64)}</td>
                        <td>{jf64(&t, "n_results") as i64}</td>
                        <td>{trade_date}</td>
                        <td>{duration}</td>
                        <td>{updated.clone()}</td>
                        <td>{excel_cell}</td>
                        <td><span class="op-cell">
                            {if running {
                                view! { <button class="danger" on:click=move |_| stop(stop_id.clone())>"终止"</button> }.into_any()
                            } else if job_id > 0 {
                                view! { <button class="name-link" on:click=move |_| {
                                    if let Some(w) = web_sys::window() {
                                        let url = format!("/?scan_job={}", jid_detail);
                                        let _ = w.open_with_url_and_target(&url, "_blank");
                                    }
                                }>"详情↗"</button> }.into_any()
                            } else {
                                view! { <span class="muted">"—"</span> }.into_any()
                            }}
                            {if !running { view! { <button class="danger" on:click=move |_| del_task(del_id.clone())>"删除"</button> }.into_any() }
                             else { view! { <span></span> }.into_any() }}
                        </span></td>
                    </tr> }
                }).collect::<Vec<_>>()}
                // ② 历史扫描 job（详情新标签独立打开 + Excel 下载链接 + 删除）
                // W542-1：被编排任务关联的 job 不再在历史扫描区重复显示——
                // 编排任务行已带详情/Excel/删除，若历史区再次列出同一 job_id 即为重复记录。
                {move || {
                    let linked: std::collections::HashSet<i64> = tasks.get().iter()
                        .map(|t| jf64(t, "job_id") as i64).filter(|x| *x > 0).collect();
                    let offset = tasks.get().len();
                    scan_jobs.get().into_iter()
                        .filter(|j| !linked.contains(&(jf64(j, "id") as i64)))
                        .enumerate().map(|(idx, j)| {
                    let id = jf64(&j, "id") as i64;
                    let jid2 = id;
                    // 匹配该 job 的落盘报告（Excel 4 sheet / MACD 明细）
                    let links: Vec<Value> = match_report_links(&reports.get(), id);
                    let excel_cell = if links.is_empty() {
                        view! { <span class="muted">"—"</span> }.into_any()
                    } else {
                        view! { <span class="chip-list">
                            {links.into_iter().map(|r| {
                                let url = jstr(&r, "url");
                                let label = format!("{} ({}KB)↗", jstr(&r, "date"), jf64(&r, "size_kb") as i64);
                                view! { <a class="report-link" href=url download>{label}</a> }
                            }).collect::<Vec<_>>()}
                        </span> }.into_any()
                    };
                    let task_no = offset + idx + 1;
                    view! { <tr>
                        <td class="num">{task_no}</td>
                        <td><span class="muted">"job#"{id}</span></td>
                        <td><span class="muted">"扫描"</span></td>
                        <td><span class="ok">"完成"</span></td>
                        <td><span class="muted">"—"</span></td>
                        <td>{format!("{} ok/{} fail", jf64(&j, "n_ok") as i64, jf64(&j, "n_fail") as i64)}</td>
                        <td>{jstr(&j, "trade_date")}</td>
                        <td>{format!("{:.1}", jf64(&j, "duration_sec"))}</td>
                        <td>{jstr(&j, "started_at")}</td>
                        <td>{excel_cell}</td>
                        <td><span class="op-cell">
                            <button class="name-link" on:click=move |_| {
                                if let Some(w) = web_sys::window() {
                                    let url = format!("/?scan_job={}", jid2);
                                    let _ = w.open_with_url_and_target(&url, "_blank");
                                }
                            }>"详情↗"</button>
                            <button class="danger" on:click=move |_| del_job(id)>"删除"</button>
                        </span></td>
                    </tr> }
                }).collect::<Vec<_>>() }}
            </table>
            </div>
        </section>
    }
}


fn load_table(job_id: i64, sig: String,
    set_columns: WriteSignal<Vec<Value>>, set_raw: WriteSignal<Vec<Vec<Value>>>,
    set_initials: WriteSignal<Vec<String>>,
    set_err: WriteSignal<Option<String>>) {
    wasm_bindgen_futures::spawn_local(async move {
        let url = format!("/api/scan/table?job_id={}&signal={}&n=3000", job_id, urlencode(&sig));
        match fetch_json(&url).await {
            Ok(v) => {
                set_columns.set(arr_of(&v, "columns"));
                let rows = arr_of(&v, "rows").into_iter()
                    .filter_map(|r| r.as_array().cloned()).collect();
                // W542-3：平行首字母数组
                set_initials.set(v.get("initials").and_then(|x| x.as_array())
                    .map(|a| a.iter().map(|s| s.as_str().unwrap_or("").to_string()).collect())
                    .unwrap_or_default());
                set_raw.set(rows);
                set_err.set(None);
            }
            Err(e) => set_err.set(Some(e)),
        }
    });
}

// ===========================================================================
// P1-a：真三振池（对齐原版 view_true_resonance，最近一次扫描 true_resonance）
// ===========================================================================
#[component]
fn ResonanceView() -> impl IntoView {
    let ctx = use_context::<AppCtx>();
    let (rows, set_rows) = signal::<Vec<Vec<Value>>>(Vec::new());
    let (job, set_job) = signal::<i64>(0);
    let (err, set_err) = signal::<Option<String>>(None);

    wasm_bindgen_futures::spawn_local(async move {
        let jid = match fetch_json("/api/scan/jobs?n=1").await {
            Ok(v) => arr_of(&v, "items").first()
                .and_then(|x| x.get("id")).and_then(|x| x.as_f64()).unwrap_or(0.0) as i64,
            Err(e) => { set_err.set(Some(e)); 0 }
        };
        if jid <= 0 { return; }
        set_job.set(jid);
        let url = format!("/api/scan/table?job_id={}&signal=true_resonance&n=3000", jid);
        match fetch_json(&url).await {
            Ok(v) => set_rows.set(arr_of(&v, "rows").into_iter().filter_map(|r| r.as_array().cloned()).collect()),
            Err(e) => set_err.set(Some(e)),
        }
    });

    view! {
        <section class="card">
            <h2>"真三振池（最近一次全市场扫描）"</h2>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            <p class="muted">"来自 scan job #" {job} " · 共 " {move || rows.get().len()} " 只真三振（六门闩全过；点名称进详情）"</p>
            <p class="muted">"快捷筛选见「全市场扫描」页：除大盘外全满足(W193) / 仅大盘不匹配(W99)"</p>
            <div class="table-wrap scan-table-wrap">
            <table class="grid scan-grid">
                <tr>
                    <th class="pin pin-0">"序号"</th><th class="pin pin-1">"名称"</th>
                    <th>"代码"</th><th>"评分"</th><th>"建议"</th><th>"日期"</th><th>"★三浪铁律"</th><th>"真三振"</th>
                </tr>
                {move || rows.get().into_iter().map(|row| {
                    let code = row.get(CODE_COL).map(cell_text).unwrap_or_default();
                    let ctx2 = ctx;
                    let name = row.get(NAME_COL).map(cell_text).unwrap_or_default();
                    let score = row.get(5).map(cell_text).unwrap_or_default();
                    let advice = row.get(6).map(cell_text).unwrap_or_default();
                    let date = row.get(25).map(cell_text).unwrap_or_default();
                    let hard = row.get(11).map(cell_text).unwrap_or_default();
                    let code_cell = code.clone();
                    view! { <tr>
                        <td class="pin pin-0">{cell_text(row.get(0).unwrap_or(&Value::Null))}</td>
                        <td class="pin pin-1"><button class="name-link" on:click=move |_| {
                            if let Some(cx) = ctx2 { cx.goto_stock.set(code.clone()); cx.set_tab.set(Tab::StockDetail); }
                        }>{name}</button></td>
                        <td>{code_cell}</td><td>{score}</td><td>{advice}</td><td>{date}</td><td>{hard}</td><td>"✅"</td>
                    </tr> }
                }).collect::<Vec<_>>()}
            </table>
            </div>
            {move || if rows.get().is_empty() { Some(view! { <p class="muted">"最近一次扫描无真三振标的（可调宽共振口径后重扫）。"</p> }) } else { None }}
        </section>
    }
}

// ===========================================================================
// P1-b：板块强度表（对齐原版 view_sector_strength，真实板块指数）
// ===========================================================================
#[component]
fn SectorStrengthView() -> impl IntoView {
    let ctx = use_context::<AppCtx>();
    let (rows, set_rows) = signal::<Vec<Value>>(Vec::new());
    let (err, set_err) = signal::<Option<String>>(None);

    wasm_bindgen_futures::spawn_local(async move {
        match fetch_json("/api/sector/strength/tdx").await {
            Ok(v) => { set_rows.set(arr_of(&v, "items")); set_err.set(None); }
            Err(e) => set_err.set(Some(e)),
        }
    });

    view! {
        <section class="card">
            <h2>"板块强度表（通达信标准行业 · 真实指数，非成分股抽样）"</h2>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            <p class="muted">"共 " {move || rows.get().len()} " 个通达信标准行业，按强度分降序（信息 tdx_local · 行情 tdx_api 880指数，非同花顺口径）"</p>
            <div class="table-wrap">
            <table class="grid">
                <tr><th>"行业板块"</th><th>"代码"</th><th>"强度分"</th><th>"近5日%"</th><th>"近10日%"</th><th>"近20日%"</th><th>"最新点位"</th><th>"钻取"</th></tr>
                {move || rows.get().into_iter().map(|r| {
                    let name = jstr(&r, "板块");
                    let code = jstr(&r, "代码");
                    let code2 = code.clone();
                    let ctx2 = ctx;
                    view! { <tr>
                        <td>{name}</td>
                        <td>{code}</td>
                        <td class="num">{format!("{:.2}", r.get("强度分").and_then(|v| v.as_f64()).unwrap_or(0.0))}</td>
                        <td class="num">{match r.get("近5日%").and_then(|v| v.as_f64()) { Some(x) => format!("{:+.2}", x), None => "—".to_string() }}</td>
                        <td class="num">{match r.get("近10日%").and_then(|v| v.as_f64()) { Some(x) => format!("{:+.2}", x), None => "—".to_string() }}</td>
                        <td class="num">{match r.get("近20日%").and_then(|v| v.as_f64()) { Some(x) => format!("{:+.2}", x), None => "—".to_string() }}</td>
                        <td class="num">{format!("{:.2}", r.get("最新收盘").and_then(|v| v.as_f64()).unwrap_or(0.0))}</td>
                        <td><button class="name-link" on:click=move |_| {
                            if let Some(cx) = ctx2 { cx.goto_sector.set(code2.clone()); cx.set_tab.set(Tab::Sector); }
                        }>"钻取↗"</button></td>
                    </tr> }
                }).collect::<Vec<_>>()}
            </table>
            </div>
        </section>
    }
}

// ===========================================================================
// P1-c：系统状态（对齐原版 view_system 只读信息块）
// ===========================================================================
#[component]
fn SystemView() -> impl IntoView {
    let (cfg, set_cfg) = signal::<Vec<(String, String)>>(Vec::new());
    let (tasks, set_tasks) = signal::<Vec<Value>>(Vec::new());
    let (err, set_err) = signal::<Option<String>>(None);

    wasm_bindgen_futures::spawn_local(async move {
        match fetch_json("/api/system/status").await {
            Ok(v) => {
                let obj = v.get("config").cloned().unwrap_or(Value::Null);
                let mut pairs = Vec::new();
                if let Some(m) = obj.as_object() {
                    for (k, val) in m {
                        let s = match val {
                            Value::String(x) => x.clone(),
                            Value::Array(a) => a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "),
                            _ => val.to_string(),
                        };
                        pairs.push((k.clone(), s));
                    }
                }
                pairs.sort_by(|a, b| a.0.cmp(&b.0));
                set_cfg.set(pairs);
            }
            Err(e) => set_err.set(Some(e)),
        }
        if let Ok(v) = fetch_json("/api/task/list?limit=20").await {
            set_tasks.set(arr_of(&v, "items"));
        }
    });

    view! {
        <section class="card">
            <h2>"系统状态（只读）"</h2>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            <h3>"运行配置"</h3>
            <div class="table-wrap"><table class="grid">
                <tr><th>"配置项"</th><th>"值"</th></tr>
                {move || cfg.get().into_iter().map(|(k, v)| view! { <tr><td>{k}</td><td>{v}</td></tr> }).collect::<Vec<_>>()}
            </table></div>
            <h3>"任务台账（后台扫描 / 重建）"</h3>
            <div class="table-wrap"><table class="grid">
                <tr><th>"任务ID"</th><th>"标签"</th><th>"状态"</th><th>"进度"</th><th>"结果数"</th><th>"更新"</th></tr>
                {move || tasks.get().into_iter().map(|t| view! { <tr>
                    <td>{jstr(&t,"id")}</td><td>{jstr(&t,"label")}</td><td>{jstr(&t,"status")}</td>
                    <td>{format!("{}/{}", jf64(&t,"done") as i64, jf64(&t,"total") as i64)}</td>
                    <td>{jf64(&t,"n_results") as i64}</td><td>{jstr(&t,"updated_at")}</td>
                </tr> }).collect::<Vec<_>>()}
            </table></div>
        </section>
        <ConfigPanelView/>
    }
}

// ===========================================================================
// W218：运行时配置覆盖层（对齐原版 system.py 四组表单 + yearline_view 参数页）
// 字段元数据/默认值/生效值由原版单一来源驱动（/api/config/overview）；
// 保存/还原写操作受 write_guard 保护，后端复用原版原子写并留备份。
// ===========================================================================
#[component]
fn ConfigPanelView() -> impl IntoView {
    let (ov, set_ov) = signal::<Value>(serde_json::json!({}));
    let (edits, set_edits) = signal::<Value>(serde_json::json!({}));
    let (msg, set_msg) = signal::<Option<(bool, String)>>(None);
    let (busy, set_busy) = signal(false);

    // 用 display 值初始化编辑态（深拷贝 value）。
    let load = move || {
        let set_ov2 = set_ov;
        let set_edits2 = set_edits;
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_json("/api/config/overview").await {
                Ok(v) => {
                    let data = v.get("data").cloned().unwrap_or(serde_json::json!({}));
                    let mut e = serde_json::json!({});
                    if let Some(m) = data.as_object() {
                        for (g, gv) in m {
                            let d = gv.get("display").cloned().unwrap_or(serde_json::json!({}));
                            e[g] = d;
                        }
                    }
                    set_edits2.set(e);
                    set_ov2.set(data);
                }
                Err(err) => set_msg.set(Some((false, format!("读取配置失败：{}", err)))),
            }
        });
    };
    load();

    // 更新某组某字段的编辑值。
    let set_field = move |group: String, key: String, val: String| {
        set_edits.update(|e| {
            if e.get(group.clone()).is_none() { e[group.clone()] = serde_json::json!({}); }
            e[group][key] = serde_json::Value::String(val);
        });
    };

    let group_names = vec![
        // W574：盘中金叉死叉判断置顶——这是最常被修改的组，避免藏在列表最底部找不到。
        ("minute", "⏱️ 盘中金叉死叉判断（W573）"),
        ("resonance", "⚙️ 三振共振口径（W74）"),
        ("wave3", "🌊 三浪扫描参数（W76/W75）"),
        ("candle", "🕯️ K线形态配置（W82）"),
        ("sector", "🏭 行业板块关注（W85）"),
        ("yearline", "📐 250日线主升浪参数（W178）"),
        ("yearline_filter", "🚧 年线滤网评分规则（距离扣分）"),
        ("chan", "🧬 缠论结构与混合分开关（W230）"),
    ];

    let post_action = move |url: &str, body: Value, tip: String| {
        let url = url.to_string();
        set_busy.set(true);
        set_msg.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_post(&url, &body).await {
                Ok(_) => set_msg.set(Some((true, tip))),
                Err(e) => set_msg.set(Some((false, format!("操作失败：{}", e)))),
            }
            set_busy.set(false);
            // 重新拉取配置；load 闭包已在上方定义，这里内联重读
            match fetch_json("/api/config/overview").await {
                Ok(v) => {
                    let data = v.get("data").cloned().unwrap_or(serde_json::json!({}));
                    let mut e = serde_json::json!({});
                    if let Some(m) = data.as_object() {
                        for (g, gv) in m {
                            e[g] = gv.get("display").cloned().unwrap_or(serde_json::json!({}));
                        }
                    }
                    set_edits.set(e);
                    set_ov.set(data);
                }
                Err(_) => {}
            }
        });
    };

    view! {
        <section class="card">
            <h2>"⚙️ 运行时配置（网页可改 + 一键还原）"</h2>
            <p class="muted">"下列参数由原版同一套配置驱动，保存后立即热生效（下次分析/扫描即用新口径）；「一键还原」恢复生产默认。所有写操作自动备份覆盖层。"</p>
            {move || msg.get().map(|(ok, m)| view! { <p class=if ok {"ok"} else {"bad"}>{m}</p> })}
            {move || if busy.get() { view! { <p class="muted">"处理中…"</p> }.into_any() } else { view! { <span></span> }.into_any() }}
            {move || {
              let ov_snap = ov.get();
              group_names.iter().map(|(gkey, gtitle)| {
                let gkey = (*gkey).to_string();
                let gtitle = (*gtitle).to_string();
                let gkey_s = gkey.clone();
                let gkey_r = gkey.clone();
                let ov_g = ov_snap.get(gkey.clone()).cloned().unwrap_or(serde_json::json!({}));
                let exists = ov_g.get("exists").and_then(|b| b.as_bool()).unwrap_or(false);
                let fields = ov_g.get("fields").and_then(|f| f.as_array()).cloned().unwrap_or_default();
                let display = ov_g.get("display").cloned().unwrap_or(serde_json::json!({}));
                let defaults = ov_g.get("defaults").cloned().unwrap_or(serde_json::json!({}));
                let set_field = set_field.clone();
                let post_action = post_action.clone();
                // W574：盘中金叉死叉组默认展开，打开配置页即可看到（不必逐一点开）。
                let is_minute = gkey == "minute";

                view! {
                    <details class="cfg-group" open=is_minute>
                        <summary>
                            {gtitle} " " {if exists { "✅ 已自定义" } else { "默认" }}
                        </summary>
                        <div class="table-wrap"><table class="grid">
                            <tr><th>"参数"</th><th>"当前生效"</th><th>"生产默认"</th></tr>
                            {fields.iter().map(|f| {
                                let key = f.get(0).and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let label = f.get(1).and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let cur = display.get(&key).map(|v| v.as_str().unwrap_or(&v.to_string()).to_string()).unwrap_or_default();
                                let def = defaults.get(&key).map(|v| v.as_str().unwrap_or(&v.to_string()).to_string()).unwrap_or_default();
                                view! { <tr><td>{label}</td><td>{cur}</td><td>{def}</td></tr> }
                            }).collect::<Vec<_>>()}
                        </table></div>
                        <div class="cfg-form">
                            {fields.iter().map(|f| {
                                let key = f.get(0).and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let label = f.get(1).and_then(|x| x.as_str()).unwrap_or("").to_string();
                                let kind = f.get(2).and_then(|x| x.as_str()).unwrap_or("text").to_string();
                                let extra = f.get(3).cloned().unwrap_or(serde_json::json!([]));
                                let cur = display.get(&key).map(|v| v.as_str().unwrap_or(&v.to_string()).to_string()).unwrap_or_default();
                                let gk = gkey_s.clone();
                                let kk = key.clone();
                                let init = cur.clone();
                                let input = match kind.as_str() {
                                    "select" => {
                                        let opts = extra.as_array().cloned().unwrap_or_default();
                                        view! { <select prop:value=init.clone() on:change=move |ev| {
                                            let v = event_target_value(&ev);
                                            set_field(gk.clone(), kk.clone(), v);
                                        }>
                                            {opts.into_iter().map(|o| {
                                                let val = o.as_str().unwrap_or("").to_string();
                                                view! { <option value=val.clone()>{val.clone()}</option> }
                                            }).collect::<Vec<_>>()}
                                        </select> }.into_any()
                                    },
                                    "number" => {
                                        let mn = extra.get(0).and_then(|x| x.as_f64()).unwrap_or(0.0);
                                        let mx = extra.get(1).and_then(|x| x.as_f64()).unwrap_or(100000.0);
                                        let step = extra.get(2).and_then(|x| x.as_f64()).unwrap_or(1.0);
                                        view! { <input type="number" prop:value=init.clone() min=mn max=mx step=step on:input=move |ev| {
                                            let v = event_target_value(&ev);
                                            set_field(gk.clone(), kk.clone(), v);
                                        } /> }.into_any()
                                    },
                                    _ => view! { <input type="text" prop:value=init.clone() on:input=move |ev| {
                                        let v = event_target_value(&ev);
                                        set_field(gk.clone(), kk.clone(), v);
                                    } /> }.into_any(),
                                };
                                view! { <label class="cfg-field"><span>{label}</span>{input}</label> }
                            }).collect::<Vec<_>>()}
                        </div>
                        <div class="cfg-actions">
                            <button class="primary" disabled=move || busy.get() on:click=move |_| {
                                let body = serde_json::json!({"group": gkey_s.clone(), "opts": edits.get().get(gkey_s.clone()).cloned().unwrap_or(serde_json::json!({}))});
                                let tip = format!("已保存「{}」并热生效", gkey_s.clone());
                                post_action("/api/config/save", body, tip);
                            }>"💾 保存配置"</button>
                            <button disabled=move || busy.get() on:click=move |_| {
                                if !web_sys::window().and_then(|w| w.confirm_with_message("确认一键还原到生产默认？（当前配置会自动备份）").ok()).unwrap_or(false) { return; }
                                let body = serde_json::json!({"group": gkey_r.clone()});
                                let tip = format!("「{}」已还原到生产默认", gkey_r.clone());
                                post_action("/api/config/reset", body, tip);
                            }>"♻ 一键还原默认"</button>
                        </div>
                    </details>
                }
              }).collect::<Vec<_>>()
            }}
        </section>
    }
}

// ===========================================================================
// W257：观测条件结构化编辑器——字段信号组（对齐原版 watch_view._cond_editor）。
// 用 8 组固定字段信号 + 条件数信号，字段值变化只更新自身、不重建列表，避免输入框失焦。
#[derive(Clone, Copy)]
struct WrCondFields {
    metric: RwSignal<String>,
    period: RwSignal<String>,
    op: RwSignal<String>,
    n: RwSignal<String>,
    n2: RwSignal<String>,
    signal: RwSignal<String>,
    threshold: RwSignal<String>,
    note: RwSignal<String>,
}
impl WrCondFields {
    fn new() -> Self {
        Self {
            metric: RwSignal::new("ma".into()), period: RwSignal::new("daily".into()),
            op: RwSignal::new("above".into()), n: RwSignal::new("233".into()),
            n2: RwSignal::new("20".into()), signal: RwSignal::new("9".into()),
            threshold: RwSignal::new("5".into()), note: RwSignal::new(String::new()),
        }
    }
    fn reset(&self) {
        self.metric.set("ma".into()); self.period.set("daily".into());
        self.op.set("above".into()); self.n.set("233".into());
        self.n2.set("20".into()); self.signal.set("9".into());
        self.threshold.set("5".into()); self.note.set(String::new());
    }
    /// 由后端详情 condition 载入；数字字段缺失时保留默认，0 视为显式值（threshold 可为 0）。
    fn load(&self, c: &Value) {
        let m = jstr(c, "metric");
        if matches!(m.as_str(), "ma" | "macd" | "bias"
            | "mcap_lt" | "price_lt" | "chip_clean" | "base_consolidation"
            | "first_limit_up" | "limit_streak" | "major_trend"
            | "pullback_ma5" | "yaogu_buy" | "yaogu_avoid") { self.metric.set(m.clone()); }
        let p = jstr(c, "period");
        if matches!(p.as_str(), "daily" | "weekly" | "30m" | "60m") { self.period.set(p); }
        let ops = wr_ops(&self.metric.get());
        let op = jstr(c, "op");
        self.op.set(if ops.iter().any(|(v, _)| *v == op) { op } else { ops[0].0.to_string() });
        for (key, sig, def) in [
            ("n", self.n, "233"), ("n2", self.n2, "20"),
            ("signal", self.signal, "9"), ("threshold", self.threshold, "5"),
        ] {
            sig.set(match c.get(key) {
                Some(Value::Number(x)) => x.to_string(),
                _ => def.to_string(),
            });
        }
        self.note.set(jstr(c, "note"));
    }
}
fn wr_ops(metric: &str) -> &'static [(&'static str, &'static str)] {
    match metric {
        "ma" => &[("above", "站上"), ("below", "跌破"), ("golden", "金叉"), ("death", "死叉")],
        "macd" => &[("golden", "金叉"), ("death", "死叉"), ("above_zero", "零轴上"), ("below_zero", "零轴下")],
        "bias" => &[("gt", "大于 >"), ("lt", "小于 <")],
        "mcap_lt" | "price_lt" => &[("lt", "小于 <")],
        "chip_clean" | "first_limit_up" | "yaogu_buy" | "yaogu_avoid" => &[("is", "成立")],
        "base_consolidation" | "major_trend" | "pullback_ma5" => &[("loose", "宽松"), ("strict", "严格")],
        "limit_streak" => &[("eq", "等于 ="), ("lte", "不超过 ≤"), ("gte", "至少 ≥")],
        _ => &[],
    }
}
fn wr_op_label(metric: &str, op: &str) -> String {
    wr_ops(metric).iter().find(|(v, _)| *v == op)
        .map(|(_, l)| l.to_string()).unwrap_or_else(|| op.to_string())
}
fn wr_metric_label(m: &str) -> String {
    match m {
        "ma" => "均线 MA", "macd" => "MACD", "bias" => "乖离率 BIAS",
        "mcap_lt" => "流通市值 < 阈值(亿)", "price_lt" => "股价 < 阈值(元)",
        "chip_clean" => "筹码洗净(不看基本面)", "base_consolidation" => "底部横盘久/未主升",
        "first_limit_up" => "首板涨停", "limit_streak" => "连板数",
        "major_trend" => "大周期趋势向好", "pullback_ma5" => "缩量回踩不破5日线",
        "yaogu_buy" => "第三天低吸窗口", "yaogu_avoid" => "2板以上高位回避",
        _ => m,
    }.to_string()
}
fn wr_period_label(p: &str) -> String {
    match p { "daily" => "日线", "weekly" => "周线", "30m" => "30分钟", "60m" => "60分钟", _ => p }.to_string()
}
fn wr_parse_i(s: &str, lo: i64, hi: i64, label: &str) -> Result<i64, String> {
    let v: i64 = s.trim().parse().map_err(|_| format!("{} 需为整数", label))?;
    if !(lo..=hi).contains(&v) { return Err(format!("{} 需在 {}-{} 之间", label, lo, hi)); }
    Ok(v)
}
/// 由结构化表单构建单条条件（字段/范围与后端 wr_encode_payload 一致，避免 400 空 body）。
fn wr_build_cond(f: &WrCondFields) -> Result<Value, String> {
    let m = f.metric.get();
    let p = f.period.get();
    let op = f.op.get();
    if !matches!(m.as_str(), "ma" | "macd" | "bias" | "mcap_lt" | "price_lt"
        | "chip_clean" | "base_consolidation" | "first_limit_up" | "limit_streak"
        | "major_trend" | "pullback_ma5" | "yaogu_buy" | "yaogu_avoid")
        || !matches!(p.as_str(), "daily" | "weekly" | "30m" | "60m")
        || op.is_empty() {
        return Err("指标/级别/操作不能为空".into());
    }
    if !wr_ops(&m).iter().any(|(v, _)| *v == op) {
        return Err(format!("「{}」不支持操作「{}」", wr_metric_label(&m), op));
    }
    let mut c = serde_json::json!({"metric": m, "period": p, "op": op});
    match m.as_str() {
        "ma" => {
            c["n"] = serde_json::json!(wr_parse_i(&f.n.get(), 2, 2000, "均线周期N")?);
            if matches!(op.as_str(), "golden" | "death") {
                c["n2"] = serde_json::json!(wr_parse_i(&f.n2.get(), 2, 2000, "长均线N2")?);
            }
        }
        "macd" => {
            c["n"] = serde_json::json!(wr_parse_i(&f.n.get(), 2, 2000, "fast")?);
            c["n2"] = serde_json::json!(wr_parse_i(&f.n2.get(), 2, 2000, "slow")?);
            c["signal"] = serde_json::json!(wr_parse_i(&f.signal.get(), 2, 200, "signal")?);
        }
        "bias" => {
            c["n"] = serde_json::json!(wr_parse_i(&f.n.get(), 2, 2000, "BIAS周期N")?);
            let th: f64 = f.threshold.get().trim().parse()
                .map_err(|_| "阈值需为数字".to_string())?;
            if !th.is_finite() || th.abs() > 1000.0 {
                return Err("阈值需在 -1000~1000 之间".into());
            }
            c["threshold"] = serde_json::json!(th);
        }
        "mcap_lt" | "price_lt" | "limit_streak" => {
            let th: f64 = f.threshold.get().trim().parse()
                .map_err(|_| "阈值需为数字".to_string())?;
            if !th.is_finite() || th < 0.0 || th > 10000.0 {
                return Err("阈值需在 0~10000 之间".into());
            }
            c["threshold"] = serde_json::json!(th);
        }
        _ => {}
    }
    c["note"] = serde_json::json!(f.note.get());
    Ok(c)
}

// P1-c：观测条件（对齐原版 view_watch_rules_page，规则 CRUD + 详情）
// W220：补齐新增/编辑/删除（多标的 + 条件编辑 + 启用/通知开关），复用原版口径。
// W257：条件编辑由 JSON textarea 改为结构化表单（指标/级别/操作/参数/理由）。
// ===========================================================================
#[component]
fn WatchRulesView() -> impl IntoView {
    let (rules, set_rules) = signal::<Vec<Value>>(Vec::new());
    let (active, set_active) = signal::<i64>(0);
    let (detail, set_detail) = signal::<Option<Value>>(None);
    let (err, set_err) = signal::<Option<String>>(None);
    let (msg, set_msg) = signal::<Option<String>>(None);
    // W221：手动触发观测检测结果
    let (check_res, set_check_res) = signal::<Option<(usize, usize, usize)>>(None);
    let (checking, set_checking) = signal(false);

    // 表单字段（W220）
    let (show_form, set_show_form) = signal(false);
    let (edit_id, set_edit_id) = signal::<i64>(0); // 0=新增，>0=编辑
    let (f_name, set_f_name) = signal(String::new());
    let (f_logic, set_f_logic) = signal("AND".to_string());
    let (f_reason, set_f_reason) = signal(String::new());
    let (f_enabled, set_f_enabled) = signal(true);
    let (f_notify, set_f_notify) = signal(true);
    let (f_targets, set_f_targets) = signal(String::new());
    // W257：结构化条件编辑器（替代原 JSON textarea）。数组为 Copy，可安全跨多个 move 闭包。
    let cond_fields: [WrCondFields; 8] = std::array::from_fn(|_| WrCondFields::new());
    let (cond_count, set_cond_count) = signal(1usize);
    // W222：观测条件多标的编辑器首字母联想（对齐原版 W158）
    let (tgt_q, set_tgt_q) = signal(String::new());
    let (tgt_items, set_tgt_items) = signal::<Vec<Value>>(Vec::new());
    let (show_tgt, set_show_tgt) = signal(false);
    // W226：动态作用域（全部自选股 / 子目录），避免展示所有自选股票
    let (scope, set_scope) = signal("explicit".to_string()); // explicit|all|board
    let (boards, set_boards) = signal::<Vec<Value>>(Vec::new());
    let (board_sel, set_board_sel) = signal(String::new());
    let (dyn_count, set_dyn_count) = signal::<Option<usize>>(None);

    let reload = move || {
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_json("/api/watch/rules").await {
                Ok(v) => { set_rules.set(arr_of(&v, "items")); set_err.set(None); }
                Err(e) => set_err.set(Some(e)),
            }
        });
    };
    reload();

    // W226：加载已同步子目录列表（供 board 动态作用域下拉）
    wasm_bindgen_futures::spawn_local(async move {
        if let Ok(v) = fetch_json("/api/watch/boards").await {
            if let Some(bs) = v.get("data").and_then(|d| d.get("boards")).and_then(|x| x.as_array()) {
                set_boards.set(bs.clone());
            }
        }
    });

    // W226：动态作用域实时预览覆盖只数
    let preview_dyn = move || {
        let sc = scope.get();
        let url = if sc == "all" {
            "/api/watch/resolve?kind=all".to_string()
        } else if sc == "board" {
            format!("/api/watch/resolve?kind=board&name={}", urlencode(&board_sel.get()))
        } else {
            set_dyn_count.set(None);
            return;
        };
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(v) = fetch_json(&url).await {
                if let Some(n) = v.get("data").and_then(|d| d.get("count")).and_then(|x| x.as_u64()) {
                    set_dyn_count.set(Some(n as usize));
                }
            }
        });
    };

    let on_row = move |rid: i64| {
        set_active.set(rid);
        set_detail.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/watch/detail?id={}", rid);
            if let Ok(v) = fetch_json(&url).await { set_detail.set(Some(v)); }
        });
    };

    // 打开新增表单（清空字段）
    let on_new = {
        let cfs = cond_fields;
        move |_| {
        set_edit_id.set(0);
        set_f_name.set(String::new());
        set_f_logic.set("AND".to_string());
        set_f_reason.set(String::new());
        set_f_enabled.set(true);
        set_f_notify.set(true);
        set_f_targets.set(String::new());
        for f in cfs.iter() { f.reset(); }
        set_cond_count.set(1);
        set_scope.set("explicit".to_string());
        set_board_sel.set(String::new());
        set_dyn_count.set(None);
        set_msg.set(None);
        set_show_form.set(true);
        }
    };

    // W222：多标的编辑器首字母联想
    let on_tgt_input = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        set_tgt_q.set(v.clone());
        if v.trim().is_empty() {
            set_tgt_items.set(Vec::new());
            set_show_tgt.set(false);
            return;
        }
        set_show_tgt.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            // W267：统一搜索（含指数/板块），供观测条件标的选用。
            let url = format!("/api/search/all?q={}&limit=8", urlencode(v.trim()));
            if let Ok(res) = fetch_json(&url).await {
                set_tgt_items.set(arr_of(&res, "items"));
            }
        });
    };

    // W221：手动触发观测检测（对齐原版「运行观测检测」，会发飞书通知）
    let on_check = move |_| {
        set_checking.set(true);
        set_check_res.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_post("/api/watch/rule/check", &serde_json::json!({"notify": true})).await {
                Ok(v) => {
                    let n = v.get("data").and_then(|d| d.get("n_rules")).and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                    let notified = v.get("data").and_then(|d| d.get("notified")).and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                    // W538：命中条数（rows 中 hit=true），避免"通知0条"被误读为"没成立"。
                    let hit = v.get("data").and_then(|d| d.get("rows")).and_then(|x| x.as_array())
                        .map(|a| a.iter().filter(|r| r.get("hit").and_then(|h| h.as_bool()).unwrap_or(false)).count())
                        .unwrap_or(0);
                    set_check_res.set(Some((n, hit, notified)));
                }
                Err(e) => set_msg.set(Some(format!("检测失败: {}", e))),
            }
            set_checking.set(false);
        });
    };

    // 打开编辑表单（载入当前规则详情）
    let on_edit = {
        let cfs = cond_fields;
        move |rid: i64| {
        let d = detail.get().unwrap_or(Value::Null);
        set_edit_id.set(rid);
        set_f_name.set(jstr(&d, "name"));
        set_f_logic.set(jstr(&d, "logic"));
        set_f_reason.set(jstr(&d, "reason"));
        set_f_enabled.set(jbool(&d, "enabled"));
        set_f_notify.set(jbool(&d, "notify"));
        let tgs_all = arr_of(&d, "targets");
        // W226：若规则含动态标记，载入对应作用域，不把动态标记当普通标的塞进文本框
        let dyn_t = tgs_all.iter().find(|t| {
            let s = jstr(t, "symbol"); let sec = jstr(t, "sec_type");
            sec == "all" || s == "ALL_WATCHLIST" || sec == "board" || s.starts_with("BOARD_DIR")
        });
        if let Some(t) = dyn_t {
            let sec = jstr(t, "sec_type");
            if sec == "board" || jstr(t, "symbol").starts_with("BOARD_DIR") {
                set_scope.set("board".to_string());
                set_board_sel.set(jstr(t, "name"));
            } else {
                set_scope.set("all".to_string());
            }
        } else {
            set_scope.set("explicit".to_string());
        }
        let tgs = tgs_all.iter().filter(|t| {
            let s = jstr(t, "symbol"); let sec = jstr(t, "sec_type");
            !(sec == "all" || s == "ALL_WATCHLIST" || sec == "board" || s.starts_with("BOARD_DIR"))
        }).map(|t| {
            format!("{}|{}|{}", jstr(t, "symbol"), jstr(t, "name"), jstr(t, "sec_type"))
        }).collect::<Vec<_>>().join("\n");
        set_f_targets.set(tgs);
        // W257：结构化载入条件（最多 8 条，与后端上限一致）
        let conds = arr_of(&d, "conditions");
        let n = conds.len().clamp(1, 8);
        for (i, f) in cfs.iter().enumerate() {
            if i < conds.len() { f.load(&conds[i]); } else { f.reset(); }
        }
        set_cond_count.set(n);
        set_msg.set(None);
        set_show_form.set(true);
        }
    };

    // 删除规则
    let on_delete = move |rid: i64| {
        set_msg.set(None);
        let body = serde_json::json!({ "id": rid });
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_post("/api/watch/rule/delete", &body).await {
                Ok(_) => {
                    set_active.set(0);
                    set_detail.set(None);
                    set_msg.set(Some(format!("已删除规则 #{}", rid)));
                    let v = fetch_json("/api/watch/rules").await;
                    if let Ok(v) = v { set_rules.set(arr_of(&v, "items")); }
                }
                Err(e) => set_msg.set(Some(format!("删除失败: {}", e))),
            }
        });
    };

    // 保存规则（新增或更新）
    let on_save = {
        let cfs = cond_fields;
        move |_| {
        let name = f_name.get();
        let logic = f_logic.get();
        let reason = f_reason.get();
        let enabled = f_enabled.get();
        let notify = f_notify.get();
        let targets_txt = f_targets.get();
        let rid = edit_id.get();
        if name.trim().is_empty() {
            set_msg.set(Some("请填写规则名称".to_string()));
            return;
        }
        // W226：动态作用域——全部自选股 / 子目录只存一条标记，不展开股票列表
        let sc = scope.get();
        let targets: Vec<Value> = if sc == "all" {
            vec![serde_json::json!({"symbol":"ALL_WATCHLIST","name":"全部自选股","sec_type":"all"})]
        } else if sc == "board" {
            let bn = board_sel.get();
            if bn.trim().is_empty() {
                set_msg.set(Some("请选择子目录".to_string()));
                return;
            }
            vec![serde_json::json!({"symbol":"BOARD_DIR","name":bn,"sec_type":"board"})]
        } else {
            // 显式标的：每行 "代码|名称|类型"
            targets_txt.lines().filter_map(|ln| {
                let ln = ln.trim();
                if ln.is_empty() { return None; }
                let mut p = ln.splitn(3, '|');
                let symbol = p.next().unwrap_or("").trim();
                if symbol.is_empty() { return None; }
                let nm = p.next().unwrap_or("").trim();
                let st = p.next().unwrap_or("stock").trim();
                Some(serde_json::json!({
                    "symbol": symbol, "name": nm,
                    "sec_type": if matches!(st, "stock"|"index"|"sector"|"etf") { st } else { "stock" }
                }))
            }).collect()
        };
        if targets.is_empty() {
            set_msg.set(Some("请至少填写一个标的（每行一个：代码|名称|类型）".to_string()));
            return;
        }
        // W257：从结构化表单逐条构建并校验条件（不再解析 JSON 文本）
        let mut conds: Vec<Value> = Vec::new();
        for i in 0..cond_count.get() {
            match wr_build_cond(&cfs[i]) {
                Ok(c) => conds.push(c),
                Err(e) => { set_msg.set(Some(format!("条件 {}: {}", i + 1, e))); return; }
            }
        }
        if conds.is_empty() {
            set_msg.set(Some("请至少填写一个条件".to_string()));
            return;
        }
        let mut body = serde_json::json!({
            "name": name, "logic": logic, "reason": reason,
            "enabled": enabled, "notify": notify,
            "targets": targets, "conditions": conds,
        });
        if rid > 0 { body["id"] = serde_json::json!(rid); }
        let url = if rid > 0 { "/api/watch/rule/update" } else { "/api/watch/rule/add" };
        set_msg.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_post(url, &body).await {
                Ok(_) => {
                    set_show_form.set(false);
                    set_msg.set(Some(if rid > 0 { "规则已更新".to_string() } else { "规则已新增".to_string() }));
                    let v = fetch_json("/api/watch/rules").await;
                    if let Ok(v) = v { set_rules.set(arr_of(&v, "items")); }
                }
                Err(e) => set_msg.set(Some(format!("保存失败: {}", e))),
            }
        });
        }
    };

    let cfs_ui = cond_fields;
    view! {
        <section class="card">
            <h2>"🎯 定制观测条件（与/或 + 飞书通知）"</h2>
            <p class="muted">"支持均线/MACD/乖离多级别条件按 AND/OR 组合；条件成立时飞书通知，每日每规则首次成立通知一次。"</p>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            {move || msg.get().map(|m| view! { <p class="ok"> {m}</p> })}

            <div class="wr-actions">
                <button on:click=on_new class="primary">"➕ 新增规则"</button>
                <button on:click=on_check>"🧪 运行观测检测（含飞书通知）"</button>
                {move || if checking.get() { view! { <span class="muted">"检测中…"</span> }.into_any() } else { view! { <span></span> }.into_any() }}
            </div>
            {move || check_res.get().map(|(n, hit, notified)| view! {
                <p class="ok">"检测完成：" {n} " 条规则，命中 " {hit} " 条，本次通知 " {notified} " 条"</p>
                {move || if notified == 0 && hit > 0 { view! {
                    <p class="muted">"命中条件已于今日首次检测时通知过，按「每日每规则一次」不再重复发送。"</p>
                }.into_any() } else { view! { <span></span> }.into_any() }}
            })}

            {move || if show_form.get() {
                let title = if edit_id.get() > 0 { format!("编辑规则 #{}", edit_id.get()) } else { "新增规则".to_string() };
                Some(view! { <div class="wr-form">
                    <h3>{title}</h3>
                    <div class="wr-row">
                        <label>"规则名称" <input type="text" prop:value=f_name on:input=move |ev| set_f_name.set(event_target_value(&ev)) /></label>
                        <label>"条件关系" <select prop:value=f_logic on:change=move |ev| set_f_logic.set(event_target_value(&ev))>
                            <option value="AND">"AND"</option><option value="OR">"OR"</option>
                        </select></label>
                    </div>
                    <label class="wr-label">"观测理由（随通知发出）" <textarea rows="2" prop:value=f_reason on:input=move |ev| set_f_reason.set(event_target_value(&ev))></textarea></label>
                    <div class="wr-row">
                        <label><input type="checkbox" prop:checked=f_enabled on:change=move |ev| set_f_enabled.set(event_target_checked(&ev)) /> "启用"</label>
                        <label><input type="checkbox" prop:checked=f_notify on:change=move |ev| set_f_notify.set(event_target_checked(&ev)) /> "成立时飞书通知"</label>
                    </div>
                    <div class="wr-scope">
                        <label>"作用范围 "
                            <select prop:value=scope on:change=move |ev| {
                                set_scope.set(event_target_value(&ev));
                                preview_dyn();
                            }>
                                <option value="explicit">"指定标的"</option>
                                <option value="all">"全部自选股（动态）"</option>
                                <option value="board">"自选子目录（动态）"</option>
                            </select>
                        </label>
                        {move || if scope.get() == "board" {
                            Some(view! { <label>"子目录 "
                                <select prop:value=board_sel on:change=move |ev| {
                                    set_board_sel.set(event_target_value(&ev));
                                    preview_dyn();
                                }>
                                    <option value="">"请选择"</option>
                                    {boards.get().into_iter().map(|b| {
                                        let bn = jstr(&b, "name");
                                        let n = jf64(&b, "count") as i64;
                                        view! { <option value=bn.clone()>{format!("{}（{}只）", bn, n)}</option> }
                                    }).collect::<Vec<_>>()}
                                </select>
                            </label> })
                        } else { None }}
                        {move || if scope.get() != "explicit" {
                            Some(view! { <span class="dyn-preview">"将覆盖 " {move || dyn_count.get().map(|n| format!("{}", n)).unwrap_or_else(|| "…".to_string())} " 只（随自选股/板块变化自动生效）"</span> })
                        } else { None }}
                    </div>
                    {move || if scope.get() == "explicit" {
                        Some(view! { <div class="search-box">
                            <input type="text" placeholder="标的搜索：名称 / 代码 / 首字母，如 gzmt" prop:value=tgt_q
                                on:input=on_tgt_input />
                            {move || if show_tgt.get() && !tgt_items.get().is_empty() {
                                Some(view! { <div class="suggest-list">
                                    {tgt_items.get().into_iter().map(|s| {
                                        let nm = jstr(&s, "name");
                                        let cd = jstr(&s, "code");
                                        let py = jstr(&s, "initials");
                                        let kd = jstr(&s, "kind");
                                        let tag = match kd.as_str() { "index" => "指数", "sector" => "板块", "etf" => "ETF", _ => "个股" };
                                        let label = format!("[{}] {}（{}） · {}", tag, nm, cd, py);
                                        view! { <button class="suggest-item" on:click=move |_| {
                                            let cur = f_targets.get();
                                            // W267：按 kind 写 sec_type；板块/指数保留 code 原格式（tdx_880xxx / sh.000001），
                                            // market_code 仅用于个股 sh.000690→000690.SH 规范化。
                                            let st = if matches!(kd.as_str(), "index"|"sector"|"etf") { kd.as_str() } else { "stock" };
                                            let sym = if st == "stock" { market_code(&cd) } else { cd.clone() };
                                            let line = format!("{}|{}|{}", sym, nm, st);
                                            let next = if cur.trim().is_empty() { line } else { format!("{}\n{}", cur, line) };
                                            set_f_targets.set(next);
                                            set_show_tgt.set(false);
                                        }>{label}</button> }
                                    }).collect::<Vec<_>>()}
                                </div> })
                            } else { None }}
                        </div> })
                    } else { None }}
                    {move || if scope.get() == "explicit" {
                        Some(view! { <label class="wr-label">"标的（每行一个：代码|名称|类型，类型 stock/index/sector/etf 可省；支持板块 tdx_880xxx / 指数 sh.000001）"
                            <textarea rows="3" prop:value=f_targets on:input=move |ev| set_f_targets.set(event_target_value(&ev)) placeholder="600872.SH|中炬高新|stock"></textarea>
                        </label> })
                    } else { None }}
                    <div class="wr-cond-list">
                        <div class="wr-cond-head">
                            <strong>"条件（最多 8 条，按 " {move || f_logic.get()} " 组合）"</strong>
                            <button type="button" class="wr-cond-add"
                                disabled=move || cond_count.get() == 8
                                on:click=move |_| { set_cond_count.set((cond_count.get() + 1).min(8)); }>
                                "➕ 添加条件"
                            </button>
                        </div>
                        {move || {
                            let cfs = cfs_ui;
                            (0..cond_count.get()).map(|i| {
                                let f = cfs[i];
                                let cnt = cond_count;
                                let set_cnt = set_cond_count;
                                view! { <div class="wr-cond">
                                    <div class="wr-cond-title">
                                        <strong>{format!("条件 {}", i + 1)}</strong>
                                        <span class="wr-cond-summary">
                                            {move || format!("{} · {} · {}",
                                                wr_metric_label(&f.metric.get()),
                                                wr_period_label(&f.period.get()),
                                                wr_op_label(&f.metric.get(), &f.op.get()))}
                                        </span>
                                        <button type="button" class="wr-cond-del"
                                            disabled=move || cnt.get() == 1
                                            on:click=move |_| { set_cnt.set((cnt.get() - 1).max(1)); }>
                                            "✕ 删除"
                                        </button>
                                    </div>
                                    <div class="wr-row">
                                        <label>"指标"
                                            <select prop:value=move || f.metric.get()
                                                on:change=move |ev| {
                                                    let m = event_target_value(&ev);
                                                    f.op.set(wr_ops(&m)[0].0.to_string());
                                                    let th = match m.as_str() {
                                                        "mcap_lt" => "50", "price_lt" => "10",
                                                        "limit_streak" => "1", _ => "",
                                                    };
                                                    if !th.is_empty() { f.threshold.set(th.into()); }
                                                    f.metric.set(m);
                                                }>
                                                <option value="ma">"均线 MA"</option>
                                                <option value="macd">"MACD"</option>
                                                <option value="bias">"乖离率 BIAS"</option>
                                                <optgroup label="🐉 妖股/首板观测">
                                                    <option value="mcap_lt">"流通市值 < 阈值(亿)"</option>
                                                    <option value="price_lt">"股价 < 阈值(元)"</option>
                                                    <option value="chip_clean">"筹码洗净(不看基本面)"</option>
                                                    <option value="base_consolidation">"底部横盘久/未主升"</option>
                                                    <option value="first_limit_up">"首板涨停"</option>
                                                    <option value="limit_streak">"连板数"</option>
                                                    <option value="major_trend">"大周期趋势向好"</option>
                                                    <option value="pullback_ma5">"缩量回踩不破5日线"</option>
                                                    <option value="yaogu_buy">"第三天低吸窗口"</option>
                                                    <option value="yaogu_avoid">"2板以上高位回避"</option>
                                                </optgroup>
                                            </select>
                                        </label>
                                        <label>"级别"
                                            <select prop:value=move || f.period.get()
                                                on:change=move |ev| f.period.set(event_target_value(&ev))>
                                                <option value="daily">"日线"</option>
                                                <option value="weekly">"周线"</option>
                                                <option value="30m">"30分钟"</option>
                                                <option value="60m">"60分钟"</option>
                                            </select>
                                        </label>
                                        <label>"操作"
                                            <select prop:value=move || f.op.get()
                                                on:change=move |ev| f.op.set(event_target_value(&ev))>
                                                {move || wr_ops(&f.metric.get()).iter().map(|(v, l)| {
                                                    let label = *l;
                                                    view! { <option value=*v>{label}</option> }
                                                }).collect::<Vec<_>>()}
                                            </select>
                                        </label>
                                    </div>
                                    <div class="wr-row">
                                        {move || match f.metric.get().as_str() {
                                            "ma" => view! { <>
                                                <label class="wr-cond-num">"均线周期 N"
                                                    <input type="number" min="2" max="2000"
                                                        prop:value=move || f.n.get()
                                                        on:input=move |ev| f.n.set(event_target_value(&ev)) />
                                                </label>
                                                {move || if matches!(f.op.get().as_str(), "golden" | "death") {
                                                    view! { <label class="wr-cond-num">"长均线 N2"
                                                        <input type="number" min="2" max="2000"
                                                            prop:value=move || f.n2.get()
                                                            on:input=move |ev| f.n2.set(event_target_value(&ev)) />
                                                    </label> }.into_any()
                                                } else { view! { <span></span> }.into_any() }}
                                            </> }.into_any(),
                                            "macd" => view! { <>
                                                <label class="wr-cond-num">"快线 fast"
                                                    <input type="number" min="2" max="2000" prop:value=move || f.n.get()
                                                        on:input=move |ev| f.n.set(event_target_value(&ev)) />
                                                </label>
                                                <label class="wr-cond-num">"慢线 slow"
                                                    <input type="number" min="2" max="2000" prop:value=move || f.n2.get()
                                                        on:input=move |ev| f.n2.set(event_target_value(&ev)) />
                                                </label>
                                                <label class="wr-cond-num">"信号 signal"
                                                    <input type="number" min="2" max="200" prop:value=move || f.signal.get()
                                                        on:input=move |ev| f.signal.set(event_target_value(&ev)) />
                                                </label>
                                            </> }.into_any(),
                                            "bias" => view! { <>
                                                <label class="wr-cond-num">"BIAS 周期 N"
                                                    <input type="number" min="2" max="2000" prop:value=move || f.n.get()
                                                        on:input=move |ev| f.n.set(event_target_value(&ev)) />
                                                </label>
                                                <label class="wr-cond-num">"阈值 %"
                                                    <input type="number" step="0.1" prop:value=move || f.threshold.get()
                                                        on:input=move |ev| f.threshold.set(event_target_value(&ev)) />
                                                </label>
                                            </> }.into_any(),
                                            "mcap_lt" | "price_lt" | "limit_streak" => view! { <>
                                                <label class="wr-cond-num">"阈值"
                                                    <input type="number" step="0.1" prop:value=move || f.threshold.get()
                                                        on:input=move |ev| f.threshold.set(event_target_value(&ev)) />
                                                </label>
                                                <span class="muted">{move || match f.metric.get().as_str() {
                                                    "mcap_lt" => "流通市值上限（亿元，默认50）".to_string(),
                                                    "price_lt" => "股价上限（元，默认10）".to_string(),
                                                    _ => "连板数阈值（≥2 为高位回避）".to_string(),
                                                }}</span>
                                            </> }.into_any(),
                                            "chip_clean" | "base_consolidation" | "first_limit_up" | "major_trend"
                                            | "pullback_ma5" | "yaogu_buy" | "yaogu_avoid" => view! { <>
                                                <span class="muted">"🐉 妖股/首板观测指标，按日K与流通股本现算；宽严口径在操作下拉切换"</span>
                                            </> }.into_any(),
                                            _ => view! { <span></span> }.into_any(),
                                        }}
                                        <label class="wr-cond-note">"理由"
                                            <input type="text" prop:value=move || f.note.get()
                                                on:input=move |ev| f.note.set(event_target_value(&ev))
                                                placeholder="如：站上年线代表中长期趋势转强" />
                                        </label>
                                    </div>
                                </div> }
                            }).collect::<Vec<_>>()
                        }}
                    </div>
                    <p class="muted">"指标 / 级别 / 操作用下拉选择，参数按指标自动切换；保存前即时校验，格式错误会在本页提示。"</p>
                    <div class="wr-actions">
                        <button on:click=on_save class="primary">"💾 保存规则"</button>
                        <button on:click=move |_| set_show_form.set(false)>"取消"</button>
                    </div>
                </div> })
            } else { None }}

            <p class="muted">"共 " {move || rules.get().len()} " 条规则（点行查看详情）"</p>
            <div class="table-wrap"><table class="grid">
                <tr><th>"ID"</th><th>"名称"</th><th>"标的"</th><th>"逻辑"</th><th>"启用"</th><th>"通知"</th><th>"命中次数"</th><th>"最后命中"</th><th>"条件数"</th><th>"标的数"</th></tr>
                {move || rules.get().into_iter().map(|r| {
                    let rid = r.get("id").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
                    let rid2 = rid;
                    let scopes = arr_of(&r, "dynamic_scopes");
                    let tgt_disp = if scopes.is_empty() {
                        jstr(&r, "symbol")
                    } else {
                        scopes.iter().map(|s| {
                            let label = jstr(s, "label");
                            let n = jf64(s, "resolved") as i64;
                            format!("{}（动态 {} 只）", label, n)
                        }).collect::<Vec<_>>().join("、")
                    };
                    view! { <tr on:click=move |_| on_row(rid2)>
                        <td>{rid}</td><td>{jstr(&r,"name")}</td><td>{tgt_disp}</td>
                        <td>{jstr(&r,"logic")}</td>
                        <td>{if jbool(&r,"enabled") {"✅"} else {"—"}}</td>
                        <td>{if jbool(&r,"notify") {"✅"} else {"—"}}</td>
                        <td>{jf64(&r,"hit_count") as i64}</td>
                        <td>{jstr(&r,"last_hit_date")}</td>
                        <td>{jf64(&r,"n_cond") as i64}</td><td>{jf64(&r,"n_target") as i64}</td>
                    </tr> }
                }).collect::<Vec<_>>()}
            </table></div>
            {move || if active.get() > 0 {
                let d = detail.get();
                let conds = d.as_ref().map(|x| arr_of(x, "conditions")).unwrap_or_default();
                let targets = d.as_ref().map(|x| arr_of(x, "targets")).unwrap_or_default();
                let reason = d.as_ref().map(|x| jstr(x, "reason")).unwrap_or_default();
                let scopes = d.as_ref().map(|x| arr_of(x, "dynamic_scopes")).unwrap_or_default();
                let rid = active.get();
                let rid_e = rid;
                let rid_d = rid;
                Some(view! { <div class="detail">
                    <h3>"规则 #" {rid} " 详情"</h3>
                    <div class="wr-actions">
                        <button on:click=move |_| on_edit(rid_e) class="primary">"✏️ 编辑此规则"</button>
                        <button on:click=move |_| on_delete(rid_d)>"🗑 删除此规则"</button>
                    </div>
                    <p><strong>"观测理由："</strong>{reason}</p>
                    <p><strong>"条件 ("</strong>{conds.len()}<strong>")"</strong></p>
                    <div class="table-wrap"><table class="grid">
                        <tr><th>"指标"</th><th>"周期"</th><th>"N"</th><th>"算子"</th><th>"阈值"</th><th>"备注"</th></tr>
                        {conds.into_iter().map(|c| view! { <tr>
                            <td>{jstr(&c,"metric")}</td><td>{jstr(&c,"period")}</td>
                            <td>{jf64(&c,"n") as i64}</td><td>{jstr(&c,"op")}</td>
                            <td>{jf64(&c,"threshold")}</td><td>{jstr(&c,"note")}</td>
                        </tr> }).collect::<Vec<_>>()}
                    </table></div>
                    {if scopes.is_empty() {
                        view! { <>
                            <p><strong>"标的 ("</strong>{targets.len()}<strong>")"</strong></p>
                            <div class="table-wrap"><table class="grid">
                                <tr><th>"代码"</th><th>"名称"</th><th>"类型"</th></tr>
                                {targets.into_iter().take(60).map(|t| view! { <tr>
                                    <td>{jstr(&t,"symbol")}</td><td>{jstr(&t,"name")}</td><td>{jstr(&t,"sec_type")}</td>
                                </tr> }).collect::<Vec<_>>()}
                            </table></div>
                        </> }.into_any()
                    } else {
                        view! { <>
                            <p><strong>"动态作用域（不逐条罗列股票）"</strong></p>
                            <div class="table-wrap"><table class="grid">
                                <tr><th>"类型"</th><th>"范围"</th><th>"当前覆盖"</th><th>"示例标的"</th></tr>
                                {scopes.into_iter().map(|s| {
                                    let syms = arr_of(&s, "symbols").into_iter()
                                        .map(|x| vstr(&x)).collect::<Vec<_>>().join("、");
                                    view! { <tr>
                                        <td>{jstr(&s,"kind")}</td>
                                        <td>{jstr(&s,"label")}</td>
                                        <td>{jf64(&s,"resolved") as i64} " 只"</td>
                                        <td>{syms}</td>
                                    </tr> }
                                }).collect::<Vec<_>>()}
                            </table></div>
                        </> }.into_any()
                    }}
                </div> })
            } else { None }}
        </section>
    }
}

// ===========================================================================
// P1-c：250 战法参数（对齐原版 view_yearline_page 参数展示 + W178 基准）
// ===========================================================================
#[component]
fn YearlineView() -> impl IntoView {
    // W178 回测基准默认参数（对齐 core.yearline_wave.DEFAULTS / PARAM_FIELDS）
    let params: Vec<(String, String, String)> = vec![
        ("平·平台整理天数".into(), "platform_days".into(), "60".into()),
        ("粘·均线粘合阈值%".into(), "ma_converge_pct".into(), "3.0".into()),
        ("翘·MA250斜率阈值%".into(), "ma250_slope_pct".into(), "2.0".into()),
        ("穿·突破确认天数".into(), "breakout_days".into(), "5".into()),
        ("踩·回踩容差%".into(), "pullback_tol_pct".into(), "2.0".into()),
        ("涨·最小涨幅%".into(), "min_gain_pct".into(), "15.0".into()),
        ("硬门槛数".into(), "hard_min".into(), "4".into()),
        ("止损回撤%".into(), "stop_pct".into(), "8.0".into()),
    ];
    view! {
        <section class="card">
            <h2>"📐 250 日线主升浪战法参数"</h2>
            <p class="muted">"平·粘·翘·穿·踩·涨 六要素定性观察口诀 + 硬门槛过滤；以下为生产默认基准（W178 回测口径）。"</p>
            <div class="table-wrap"><table class="grid">
                <tr><th>"参数"</th><th>"键"</th><th>"默认值"</th></tr>
                {params.into_iter().map(|(label, key, val)| view! { <tr>
                    <td>{label}</td><td>{key}</td><td>{val}</td>
                </tr> }).collect::<Vec<_>>()}
            </table></div>
            <p class="muted">"ⓘ 参数覆盖层（resonance_override.json / MYSTERY_YL_* env）由 CLI 维护；网页只读展示，修改请走 `czsc-mi yearline-wave` 或配置覆盖层。"</p>
            <p class="muted">"回测基准见 W178_250日线主升浪_回测报告.md；生产默认口径见 W178 交付说明。"</p>
        </section>
    }
}

// ===========================================================================
// P1-d：数据维护（八类重建 + 后台任务终止 + 统一台账）
// 对齐原版 views/dataops.py；写操作走 /api/rebuild/start 与 /api/task/stop。
// ===========================================================================
#[component]
fn DataOpsView() -> impl IntoView {
    let (targets, set_targets) = signal::<Vec<Value>>(Vec::new());
    let (tasks, set_tasks) = signal::<Vec<Value>>(Vec::new());
    let (slow_sel, set_slow_sel) = signal(String::new());
    let (days, set_days) = signal(String::from("365"));
    let (skip_div, set_skip_div) = signal(true);
    let (msg, set_msg) = signal::<Option<(bool, String)>>(None);
    let (busy, set_busy) = signal(false);

    let reload_tasks = {
        move || {
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(v) = fetch_json("/api/task/list?limit=30").await {
                    set_tasks.set(arr_of(&v, "items"));
                }
            });
        }
    };

    // W227：重建任务自动轮询（每 2 秒），实时刷新进度（对齐 SystemView 3 秒轮询口径）。
    // 重建是长任务，无轮询则页面静止看不到进度；闭包 forget 常驻，页面卸载由浏览器回收。
    {
        let poller = reload_tasks.clone();
        let cb = wasm_bindgen::closure::Closure::wrap(Box::new(move || poller())
            as Box<dyn FnMut()>);
        if let Some(w) = web_sys::window() {
            let _ = w.set_interval_with_callback_and_timeout_and_arguments_0(
                cb.as_ref().unchecked_ref(), 2_000);
        }
        cb.forget();
    }

    {
        let reload0 = reload_tasks.clone();
        wasm_bindgen_futures::spawn_local(async move {
            if let Ok(v) = fetch_json("/api/rebuild/targets").await {
                let items = arr_of(&v, "items");
                if let Some(first) = items.iter().find(|x| jbool(x, "slow")) {
                    set_slow_sel.set(jstr(first, "target"));
                }
                set_targets.set(items);
            }
            reload0();
        });
    }

    let do_rebuild = move |target: String, d: Option<i64>, sd: bool| {
        let tlabel = target.clone();
        set_busy.set(true);
        set_msg.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let mut body = serde_json::json!({"target": tlabel});
            if let Some(x) = d { body["days"] = serde_json::json!(x); }
            if sd { body["skip_dividend"] = serde_json::json!(true); }
            let r = fetch_post("/api/rebuild/start", &body).await;
            set_busy.set(false);
            match r {
                Ok(v) => {
                    let tid = jstr(&v, "task_id");
                    set_msg.set(Some((true, format!("已启动重建 {}（任务 {}）", jstr(&v, "label"), tid))));
                }
                Err(e) => set_msg.set(Some((false, format!("启动失败：{}", e)))),
            }
            reload_tasks();
        });
    };

    let on_stop = move |tid: String| {
        set_msg.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"task_id": tid.clone()});
            match fetch_post("/api/task/stop", &body).await {
                Ok(_) => set_msg.set(Some((true, format!("已终止任务 {}", tid)))),
                Err(e) => set_msg.set(Some((false, format!("终止失败：{}", e)))),
            }
            reload_tasks();
        });
    };

    // 关键：所有数据读取放闭包内，才能随 signal 更新重新渲染（P1-d E2E 曾因一次性 get 全空）。
    let do_rebuild_quick = do_rebuild.clone();
    let do_rebuild_slow = do_rebuild.clone();

    view! {
        <section class="card">
            <h2>"🛠️ 数据维护（全量重建 / 任务终止）"</h2>
            <p class="muted">"每项以独立进程执行并写入任务台账，页面刷新/重启不影响；耗时项建议收盘后运行，进度见下方任务台账。"</p>
            {move || msg.get().map(|(ok, m)| view! {
                <p class=if ok { "ok-tip" } else { "bad" }>{m}</p>
            })}
            {move || if busy.get() { view! { <p class="muted">"正在提交…"</p> }.into_any() } else { view! { <span></span> }.into_any() }}

            <h3>"🔁 全量重建 · 快速项"</h3>
            <div class="rebuild-grid">
                {move || targets.get().into_iter().filter(|t| !jbool(t, "slow")).map(|t| {
                    let label = jstr(&t, "label");
                    let desc = jstr(&t, "desc");
                    let c = jstr(&t, "target");
                    let f = do_rebuild_quick.clone();
                    view! { <div class="rebuild-cell">
                        <div><strong>{label}</strong></div>
                        <div class="muted">{desc}</div>
                        <button on:click=move |_| f(c.clone(), None, false)>"重建"</button>
                    </div> }
                }).collect::<Vec<_>>()}
            </div>

            <h3>"⚠️ 全量重建 · 耗时项（建议收盘后）"</h3>
            <div class="rebuild-slow">
                <label>"目标 "</label>
                <select on:change=move |ev| {
                    let v = event_target_value(&ev);
                    set_slow_sel.set(v);
                }>
                    {move || targets.get().into_iter().filter(|t| jbool(t, "slow")).map(|t| {
                        let val = jstr(&t, "target");
                        let lab = jstr(&t, "label");
                        let v2 = val.clone();
                        view! { <option value=val selected=move || slow_sel.get() == v2>{lab}</option> }
                    }).collect::<Vec<_>>()}
                </select>
                <label>" 重灌天数 "</label>
                <input type="number" min="30" max="2000" value=days
                    on:input=move |ev| set_days.set(event_target_value(&ev)) />
                {move || if slow_sel.get() == "financial" {
                    view! { <label><input type="checkbox" prop:checked=skip_div.get()
                        on:change=move |ev| set_skip_div.set(event_target_checked(&ev)) /> "跳过逐票股息（快）"</label> }.into_any()
                } else { view! { <span></span> }.into_any() }}
                <button class="danger" on:click=move |_| {
                    let sel = slow_sel.get();
                    let is_fin = sel == "financial";
                    let dd = if sel == "daily" || sel == "weekly" || sel == "monthly" {
                        days.get().parse::<i64>().ok().filter(|d| (30..=2000).contains(d))
                    } else { None };
                    do_rebuild_slow(sel, dd, is_fin && skip_div.get());
                }>"⚠️ 开始重建"</button>
            </div>

            <h3>"⏹ 后台任务管理"</h3>
            {move || {
                let running: Vec<Value> = tasks.get().into_iter().filter(|t| jstr(t, "status") == "running").collect();
                if running.is_empty() {
                    view! { <p class="muted">"当前无运行中的后台任务。"</p> }.into_any()
                } else {
                    view! { <div class="table-wrap"><table class="grid">
                        <tr><th>"任务ID"</th><th>"标签"</th><th>"进度"</th><th>"阶段"</th><th>"操作"</th></tr>
                        {running.into_iter().map(|r| {
                            let tid = jstr(&r, "id");
                            let tid2 = tid.clone();
                            let f = on_stop.clone();
                            view! { <tr>
                                <td>{tid}</td><td>{jstr(&r, "label")}</td>
                                <td>{task_progress(jf64(&r,"done"), jf64(&r,"total"))}</td>
                                <td>{jstr(&r, "stage")}</td>
                                <td><button class="danger" on:click=move |_| f(tid2.clone())>"🛑 终止"</button></td>
                            </tr> }
                        }).collect::<Vec<_>>()}
                    </table></div> }.into_any()
                }
            }}

            <h3>"任务台账（最近 30 条）"</h3>
            <div class="table-wrap"><table class="grid">
                <tr><th>"任务ID"</th><th>"标签"</th><th>"状态"</th><th>"进度"</th><th>"结果数"</th><th>"更新"</th></tr>
                {move || tasks.get().into_iter().map(|t| view! { <tr>
                    <td>{jstr(&t,"id")}</td><td>{jstr(&t,"label")}</td><td>{jstr(&t,"status")}</td>
                    <td>{task_progress(jf64(&t,"done"), jf64(&t,"total"))}</td>
                    <td>{jf64(&t,"n_results") as i64}</td><td>{jstr(&t,"updated_at")}</td>
                </tr> }).collect::<Vec<_>>()}
            </table></div>
        </section>
    }
}

// ===========================================================================
// P2-a：定时任务管理（对齐原版 services/cron_manager.py + Web 页）
// 只读 list + 写操作 toggle/add/remove（受 MYSTERY_WRITE_ENABLED 保护）。
// ===========================================================================
#[component]
fn CronView() -> impl IntoView {
    let (jobs, set_jobs) = signal::<Vec<Value>>(Vec::new());
    let (msg, set_msg) = signal::<Option<(bool, String)>>(None);
    let (sch, set_sch) = signal(String::from("0 9 * * 1-5"));
    let (cmd, set_cmd) = signal(String::new());
    let (comment, set_comment) = signal(String::new());
    let (busy, set_busy) = signal(false);

    let reload = {
        move || {
            wasm_bindgen_futures::spawn_local(async move {
                match fetch_json("/api/cron/list").await {
                    Ok(v) => set_jobs.set(arr_of(&v, "items")),
                    Err(e) => set_msg.set(Some((false, format!("读取失败：{}", e)))),
                }
            });
        }
    };
    let reload0 = reload.clone();
    wasm_bindgen_futures::spawn_local(async move { reload0(); });

    let post_op = move |url: &str, body: Value, tip: String| {
        let url = url.to_string();
        set_busy.set(true);
        set_msg.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_post(&url, &body).await {
                Ok(_) => set_msg.set(Some((true, tip))),
                Err(e) => set_msg.set(Some((false, format!("操作失败：{}", e)))),
            }
            set_busy.set(false);
            reload();
        });
    };

    let on_toggle = {
        let p = post_op.clone();
        move |jid: String, en: bool| {
            p("/api/cron/toggle",
              serde_json::json!({"job_id": jid, "enabled": en}),
              format!("已{}任务", if en { "启用" } else { "停用" }));
        }
    };
    let on_remove = {
        let p = post_op.clone();
        move |jid: String| {
            // 删除为不可撤销操作，前端二次确认
            if !web_sys::window().and_then(|w| w.confirm_with_message("确认删除这条定时任务？").ok())
                    .unwrap_or(false) { return; }
            p("/api/cron/remove", serde_json::json!({"job_id": jid}), "已删除任务".to_string());
        }
    };
    let on_add = move |_| {
        let s = sch.get();
        let c = cmd.get();
        let m = comment.get();
        if s.trim().is_empty() || c.trim().is_empty() {
            set_msg.set(Some((false, "计划表达式与命令均不能为空".into())));
            return;
        }
        post_op("/api/cron/add",
                serde_json::json!({"schedule": s, "command": c, "comment": m}),
                "已新增任务".to_string());
    };

    view! {
        <section class="card">
            <h2>"⏰ 定时任务管理（用户 crontab）"</h2>
            <p class="muted">"对齐原版 cron_manager：job_id 为整行 SHA1 前 12 位；启停用注释/取消注释，只改目标行；env 行不暴露为任务。"</p>
            {move || msg.get().map(|(ok, m)| view! {
                <p class=if ok { "ok-tip" } else { "bad" }>{m}</p>
            })}
            <div class="table-wrap"><table class="grid">
                <tr><th>"job_id"</th><th>"友好名"</th><th>"分类"</th><th>"计划"</th><th>"命令"</th><th>"启用"</th><th>"操作"</th></tr>
                {move || jobs.get().into_iter().filter(|j| jstr(j,"kind") != "env").map(|j| {
                    let jid = jstr(&j, "job_id");
                    let jid_t = jid.clone();
                    let jid_r = jid.clone();
                    let en = jbool(&j, "enabled");
                    let en_op = !en;
                    let t = post_op.clone();
                    let r = post_op.clone();
                    view! { <tr>
                        <td>{jid}</td>
                        <td>{jstr(&j, "label")}</td>
                        <td>{jstr(&j, "kind")}</td>
                        <td>{jstr(&j, "schedule")}</td>
                        <td class="cron-cmd">{jstr(&j, "command")}</td>
                        <td>{if en { "✅" } else { "—" }}</td>
                        <td class="cron-ops">
                            <button on:click=move |_| t("/api/cron/toggle",
                                serde_json::json!({"job_id": jid_t.clone(), "enabled": en_op}),
                                format!("已{}任务", if en_op { "启用" } else { "停用" }))>
                                {if en { "停用" } else { "启用" }}
                            </button>
                            <button class="danger" on:click=move |_| {
                                if web_sys::window().and_then(|w| w.confirm_with_message("确认删除这条定时任务？").ok()).unwrap_or(false) {
                                    r("/api/cron/remove", serde_json::json!({"job_id": jid_r.clone()}), "已删除任务".to_string());
                                }
                            }>"删除"</button>
                        </td>
                    </tr> }
                }).collect::<Vec<_>>()}
            </table></div>
            <p class="muted">"共 " {move || jobs.get().iter().filter(|j| jstr(j,"kind") != "env").count()} " 条任务（env 行已过滤）"</p>

            <h3>"➕ 新增定时任务"</h3>
            <div class="cron-add">
                <label>"计划表达式 "</label>
                <input type="text" value=sch on:input=move |ev| set_sch.set(event_target_value(&ev)) placeholder="0 9 * * 1-5 或 @daily" />
                <label>" 命令 "</label>
                <input type="text" value=cmd on:input=move |ev| set_cmd.set(event_target_value(&ev)) placeholder="/bin/bash /path/to/script.sh" />
                <label>" 说明(可选) "</label>
                <input type="text" value=comment on:input=move |ev| set_comment.set(event_target_value(&ev)) />
                <button class="danger" on:click=on_add>"新增"</button>
            </div>
            <p class="muted">"⚠️ 写操作会真实修改当前用户 crontab；新增/删除不可自动回滚，请谨慎。"</p>
        </section>
    }
}

// ===========================================================================
// P2-b：自选股分级（W192）——自选股列表 + 级别设置（五档：持仓/P1/P2/P3/P9）
// 读 /api/watchlist/items；写复用 CLI /api/watchlist/priority。
// ===========================================================================
#[component]
fn WatchlistTierView() -> impl IntoView {
    let (items, set_items) = signal::<Vec<Value>>(Vec::new());
    let (sel, set_sel) = signal::<Vec<String>>(Vec::new());
    let (level, set_level) = signal(String::from("1"));
    let (msg, set_msg) = signal::<Option<(bool, String)>>(None);
    let (filter, set_filter) = signal(String::from("all"));
    // W226：自选股子目录（board）筛选
    let (board_filter, set_board_filter) = signal(String::from("all"));
    // W553：股票名筛选（部分匹配 + 代码 + 拼音首字母，与全市场扫描 W542-3 口径一致）
    let (name_kw, set_name_kw) = signal(String::new());
    // W253：子目录编辑表单（目录名 + 模式 add/remove/replace）
    let (board_name, set_board_name) = signal(String::new());
    let (board_mode, set_board_mode) = signal(String::from("add"));
    let (busy, set_busy) = signal(false);

    let reload = {
        move || {
            wasm_bindgen_futures::spawn_local(async move {
                match fetch_json("/api/watchlist/items").await {
                    Ok(v) => set_items.set(arr_of(&v, "items")),
                    Err(e) => set_msg.set(Some((false, format!("读取失败：{}", e)))),
                }
            });
        }
    };
    let reload0 = reload.clone();
    wasm_bindgen_futures::spawn_local(async move { reload0(); });

    let toggle_sel = move |code: String| {
        let mut cur = sel.get();
        if let Some(i) = cur.iter().position(|x| x == &code) { cur.remove(i); }
        else { cur.push(code); }
        set_sel.set(cur);
    };
    let on_apply = move |_| {
        let codes = sel.get();
        if codes.is_empty() {
            set_msg.set(Some((false, "请先勾选股票".into())));
            return;
        }
        let lv = level.get().parse::<i64>().unwrap_or(9);
        set_busy.set(true);
        set_msg.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"priority": lv, "codes": codes});
            let r = fetch_post("/api/watchlist/priority", &body).await;
            set_busy.set(false);
            match r {
                Ok(_) => { set_msg.set(Some((true, format!("已应用级别 {} 到选中股票", lv)))); set_sel.set(Vec::new()); }
                Err(e) => set_msg.set(Some((false, format!("设置失败：{}", e)))),
            }
            reload();
        });
    };

    // W557：批量移出自选股（二次确认；复用 /api/watchlist/remove-batch）
    let on_remove_batch = move |_| {
        let codes = sel.get();
        if codes.is_empty() {
            set_msg.set(Some((false, "请先勾选股票".into())));
            return;
        }
        let n = codes.len();
        if !web_sys::window().and_then(|w| w.confirm_with_message(
            &format!("确认从自选股移除选中的 {} 只股票？此操作不可自动恢复（有本地备份）。", n)).ok()).unwrap_or(false) {
            return;
        }
        set_busy.set(true);
        set_msg.set(None);
        let r = reload.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"codes": codes});
            let result = fetch_post("/api/watchlist/remove-batch", &body).await;
            set_busy.set(false);
            match result {
                Ok(v) => {
                    let removed = v.get("data").and_then(|d| d.get("removed")).and_then(|x| x.as_u64()).unwrap_or(0);
                    set_msg.set(Some((true, format!("已批量移除 {} 只自选股", removed))));
                    set_sel.set(Vec::new());
                }
                Err(e) => set_msg.set(Some((false, format!("批量移除失败：{}", e)))),
            }
            r();
        });
    };

    // W570：当前视图过滤后的代码列表（与表格渲染同一口径：档位+子目录+名称/代码/首字母）。
    // 用于表头"全选"只作用于当前可见行，不改变其它筛选视图下的已选。
    let visible_codes = move || -> Vec<String> {
        let f = filter.get();
        let bf = board_filter.get();
        let nk = name_kw.get().trim().to_lowercase();
        items.get().into_iter()
            .filter(|x| f == "all" || jstr(x, "tier") == f)
            .filter(|x| bf == "all" || board_text(x).split('、').any(|s| s == bf))
            .filter(|x| {
                if nk.is_empty() { return true; }
                let hay = format!("{} {} {}", jstr(x, "name"), jstr(x, "symbol"), jstr(x, "initials")).to_lowercase();
                hay.contains(&nk)
            })
            .map(|x| jstr(&x, "symbol"))
            .collect()
    };
    // W570：表头全选/全不选——仅针对当前视图可见行。
    let on_select_all = move |checked: bool| {
        let vis = visible_codes();
        let mut cur = sel.get();
        if checked {
            for c in vis { if !cur.contains(&c) { cur.push(c); } }
        } else {
            cur.retain(|c| !vis.contains(c));
        }
        set_sel.set(cur);
    };

    // W253：切换单只持仓（复用 /api/watchlist/hold）
    let on_toggle_hold = move |code: String, held: bool| {
        let r = reload.clone();
        set_busy.set(true);
        set_msg.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"codes": vec![code], "held": !held});
            match fetch_post("/api/watchlist/hold", &body).await {
                Ok(_) => set_msg.set(Some((true, if held { "已取消持仓".into() } else { "已设为持仓".into() }))),
                Err(e) => set_msg.set(Some((false, format!("持仓设置失败：{}", e)))),
            }
            set_busy.set(false);
            r();
        });
    };

    // W253：应用子目录到选中股票（复用 /api/watchlist/board）
    let on_apply_board = move |_| {
        let codes = sel.get();
        if codes.is_empty() {
            set_msg.set(Some((false, "请先勾选股票".into())));
            return;
        }
        let raw = board_name.get();
        let mode = board_mode.get();
        let boards: Vec<String> = raw.split(|c: char| c == '、' || c == ',' || c == '，' || c == '|')
            .map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if mode == "add" && boards.is_empty() {
            set_msg.set(Some((false, "请输入目录名".into())));
            return;
        }
        set_busy.set(true);
        set_msg.set(None);
        let r = reload.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::json!({"codes": codes, "boards": boards, "mode": mode});
            match fetch_post("/api/watchlist/board", &body).await {
                Ok(v) => {
                    let n = v.get("data").and_then(|d| d.get("changed")).and_then(|x| x.as_u64()).unwrap_or(0);
                    set_msg.set(Some((true, format!("已更新 {} 只股票的子目录", n))));
                }
                Err(e) => set_msg.set(Some((false, format!("子目录设置失败：{}", e)))),
            }
            set_busy.set(false);
            set_sel.set(Vec::new());
            r();
        });
    };

    view! {
        <section class="card">
            <h2>"⭐ 自选股分级（W192 五档通知）"</h2>
            <p class="muted">"持仓恒为最高挡；优先级 1/2/3 从高到低，9 为默认。盘中 MACD 通知按五档分组推送。"</p>
            {move || msg.get().map(|(ok, m)| view! { <p class=if ok { "ok-tip" } else { "bad" }>{m}</p> })}
            <div class="tier-filter">
                {move || {
                    let all = items.get();
                    let f = filter.get();
                    ["held", "P1", "P2", "P3", "P9"].iter().map(|t| {
                        let tv = t.to_string();
                        let cnt = all.iter().filter(|x| jstr(x, "tier") == *t).count();
                        let sel_cls = if f == *t { "chip sel" } else { "chip" };
                        view! { <button class=sel_cls on:click=move |_| set_filter.set(tv.clone())>{format!("{} {}", t, cnt)}</button> }
                    }).collect::<Vec<_>>()
                }}
                <button class=move || if filter.get() == "all" { "chip sel" } else { "chip" }
                    on:click=move |_| set_filter.set("all".to_string())>"全部"</button>
            </div>
            <div class="tier-filter board-filter">
                <span class="muted">"子目录："</span>
                {move || {
                    let all = items.get();
                    let mut names: Vec<String> = Vec::new();
                    for it in &all {
                        if let Some(arr) = it.get("board").and_then(|x| x.as_array()) {
                            for b in arr {
                                let s = vstr(b);
                                if !s.is_empty() && !names.contains(&s) { names.push(s); }
                            }
                        }
                    }
                    // (显示文案, 筛选值)：统一渲染，避免混合闭包类型
                    let mut entries: Vec<(String, String)> = vec![("全部目录".to_string(), "all".to_string())];
                    for bn in names {
                        let cnt = all.iter().filter(|x| board_text(x).split('、').any(|s| s == bn)).count();
                        entries.push((format!("{} {}", bn, cnt), bn));
                    }
                    let cur = board_filter.get();
                    entries.into_iter().map(|(label, val)| {
                        let cls = if cur == val { "chip sel" } else { "chip" };
                        view! { <button class=cls on:click=move |_| set_board_filter.set(val.clone())>{label}</button> }
                    }).collect::<Vec<_>>()
                }}
            </div>
            <div class="filter-bar name-filter-bar">
                <label>"名称筛选："</label>
                <input type="text" placeholder="部分匹配 / 首字母，如 茅台、gzmt" prop:value=name_kw
                    on:input=move |ev| set_name_kw.set(event_target_value(&ev)) />
                <button on:click=move |_| set_name_kw.set(String::new())>"清除"</button>
                <span class="muted">"支持名称部分匹配、代码、拼音首字母（如 gzmt→贵州茅台）"</span>
            </div>
            <div class="table-wrap"><table class="grid">
                <tr>
                    <th title="全选/全不选当前视图可见的股票">
                        <input type="checkbox"
                            prop:checked=move || {
                                let vis = visible_codes();
                                !vis.is_empty() && vis.iter().all(|c| sel.get().contains(c))
                            }
                            on:change=move |ev| on_select_all(event_target_checked(&ev)) />
                    </th>
                    <th>"代码"</th><th>"名称"</th><th>"来源"</th><th>"子目录/板块"</th><th>"持仓"</th><th>"级别"</th><th>"分档"</th>
                </tr>
                {move || {
                    let f = filter.get();
                    let bf = board_filter.get();
                    // W553：名称部分匹配 + 代码 + 拼音首字母（后端补 initials），与全市场扫描 W542-3 同口径
                    let nk = name_kw.get().trim().to_lowercase();
                    items.get().into_iter()
                        .filter(|x| f == "all" || jstr(x, "tier") == f)
                        .filter(|x| bf == "all" || board_text(x).split('、').any(|s| s == bf))
                        .filter(|x| {
                            if nk.is_empty() { return true; }
                            let hay = format!("{} {} {}",
                                jstr(x, "name"), jstr(x, "symbol"), jstr(x, "initials")).to_lowercase();
                            hay.contains(&nk)
                        })
                        .map(|x| {
                        let code = jstr(&x, "symbol");
                        let code2 = code.clone();
                        let code3 = code.clone();
                        let code4 = code.clone();
                        let code5 = code.clone();
                        let nm = jstr(&x, "name");
                        let tv = jstr(&x, "tier");
                        let held = jbool(&x, "held");
                        let held_cls = if held { "chip held" } else { "chip" };
                        let held_txt = if held { "✅ 持仓" } else { "☆ 设持仓" };
                        let tog = on_toggle_hold.clone();
                        view! { <tr>
                            <td><input type="checkbox" prop:checked=move || sel.get().contains(&code3)
                                on:change=move |_| toggle_sel(code2.clone()) /></td>
                            <td>{code}</td>
                            <td><button class="name-link" title="点击查看个股完整研判" on:click=move |_| {
                                if let Some(cx) = use_context::<AppCtx>() {
                                    cx.goto_stock.set(code5.clone());
                                    cx.set_tab.set(Tab::StockDetail);
                                }
                            }>{nm.clone()}</button></td>
                            <td>{jstr(&x, "source")}</td>
                            <td>{board_text(&x)}</td>
                            <td><button class=held_cls title="点击切换持仓" on:click=move |_| tog(code4.clone(), held)>{held_txt}</button></td>
                            <td>{jf64(&x, "priority") as i64}</td>
                            <td><span class="tier-badge">{tv}</span></td>
                        </tr> }
                    }).collect::<Vec<_>>()
                }}
            </table></div>
            <p class="muted">"共 " {move || items.get().len()} " 只自选股；当前筛选命中 "
                {move || {
                    let f = filter.get(); let bf = board_filter.get();
                    let nk = name_kw.get().trim().to_lowercase();
                    items.get().into_iter()
                        .filter(|x| f == "all" || jstr(x, "tier") == f)
                        .filter(|x| bf == "all" || board_text(x).split('、').any(|s| s == bf))
                        .filter(|x| nk.is_empty() || format!("{} {} {}", jstr(x,"name"), jstr(x,"symbol"), jstr(x,"initials")).to_lowercase().contains(&nk))
                        .count()
                }}
                " 只；已选 " {move || sel.get().len()} " 只"</p>
            <div class="cron-add">
                <label>"应用级别到选中 "</label>
                <select on:change=move |ev| set_level.set(event_target_value(&ev))>
                    <option value="1" selected>"优先级1（最高）"</option>
                    <option value="2">"优先级2"</option>
                    <option value="3">"优先级3"</option>
                    <option value="9">"默认9"</option>
                </select>
                <button class="danger" on:click=on_apply disabled=move || busy.get()>"应用级别到选中"</button>
                <button class="danger" on:click=on_remove_batch disabled=move || busy.get()>
                    {move || format!("删除选中股票（{}）", sel.get().len())}
                </button>
            </div>
            <div class="cron-add board-edit">
                <label>"修改子目录到选中 "</label>
                <input type="text" placeholder="目录名，多个用、分隔" prop:value=move || board_name.get()
                    on:input=move |ev| set_board_name.set(event_target_value(&ev)) />
                <select on:change=move |ev| set_board_mode.set(event_target_value(&ev))>
                    <option value="add" selected>"加入目录（保留其它）"</option>
                    <option value="remove">"移出目录"</option>
                    <option value="replace">"设为唯一目录（替换）"</option>
                </select>
                <button class="primary" on:click=on_apply_board disabled=move || busy.get()>"应用子目录"</button>
            </div>
            <p class="muted">"⚠️ 持仓股恒为最高挡（held），级别字段仅记录；设置经原版 CLI 执行，与原版通知分组完全一致。子目录为通达信自选板块归属，可直接编辑，无需重跑扫描。"</p>
        </section>
    }
}

// ===========================================================================
// P3：个股页完整明细（对齐原版 views/stock.py 的 8 个 expander + 缠论结构文本）
// 数据源：/api/stock/full（自动取该 symbol 最新 job 的 payload）。
// 缠论图为 czsc 计算的重型图，此处以「结构文本 + 中枢列表」对齐原版文本降级展示。
// ===========================================================================
fn jarr(v: &Value, k: &str) -> Vec<Value> {
    v.get(k).and_then(|x| x.as_array()).cloned().unwrap_or_default()
}
fn jobject(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or(Value::Null)
}
fn jfmt(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::Number(n)) => match n.as_f64() {
            Some(x) => format!("{:.2}", x),
            None => "-".into(),
        },
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => if *b { "是" } else { "否" }.into(),
        _ => "-".into(),
    }
}

/// 标的类型判定（个股 / 指数 / 板块）：W247 提取为全局，明细页与标的分析页共用。
fn detect_kind(c: &str) -> &'static str {
    let base = c.trim().split('.').next().unwrap_or("");
    let lower = c.trim().to_ascii_lowercase();
    // W564：通达信标准行业 tdx_880xxx（含下划线）——完整研判统一搜索可搜到，须识别为板块。
    // 必须先于个股判断，否则 tdx_880422 会被误判为个股走 analyze-live。
    if lower.starts_with("tdx_") { return "sector"; }
    // W247：板块须带 .TI 后缀，或纯 6 位数字且以 881/884 开头（同花顺行业/概念段）。
    // 不能把所有 6 位数字当板块——个股 600312.SH / 000001.SZ 的 base 也是 6 位数字。
    if lower.ends_with(".ti") { return "sector"; }
    if base.len() == 6 && base.bytes().all(|b| b.is_ascii_digit())
        && (base.starts_with("881") || base.starts_with("884")) { return "sector"; }
    // W549：ETF 段（深 15xxxx / 沪 51xxxx、56xxxx、58xxxx）——港股指数跟踪 ETF 走此类型。
    let pure: String = c.chars().filter(|x| x.is_ascii_digit()).collect();
    if pure.len() == 6 && (pure.starts_with("15") || pure.starts_with("51")
        || pure.starts_with("56") || pure.starts_with("58")) { return "etf"; }
    // 指数：sh.000xxx / sh.300xxx / sz.399xxx 等宽基指数段
    if lower.starts_with("sh.0") || lower.starts_with("sh.3") || lower.starts_with("sz.39") {
        return "index";
    }
    "stock"
}

#[component]
fn StockFullView() -> impl IntoView {
    let (full, set_full) = signal::<Option<Value>>(None);
    let (err, set_err) = signal::<Option<String>>(None);
    let (freq, set_freq) = signal(String::from("1d"));
    let (code, set_code) = signal(String::new());
    let (loading, set_loading) = signal(false);
    // W247：统一搜索联想（代码/名称/首字母，含指数/板块）
    let (suggests, set_suggests) = signal::<Vec<Value>>(Vec::new());
    let (show_suggest, set_show_suggest) = signal(false);
    // W247：标的类型（stock/index/sector）+ 技术分析（指数/板块无扫描快照时展示）
    let (kind, set_kind) = signal(String::from("stock"));
    let (analysis, set_analysis) = signal::<Option<Value>>(None);
    let (ana_loading, set_ana_loading) = signal(false);
    // W254：指数/板块研判详情（原版 analyze_index/analyze_sector）
    let (detail, set_detail) = signal::<Option<Value>>(None);
    // W247：板块分析（个股所属行业板块的技术研判）
    let (sector_analysis, set_sector_analysis) = signal::<Option<Value>>(None);
    // W547：流动性清扫+结构突破+回踩确认（个股分析详情区块）
    let (liquidity, set_liquidity) = signal::<Option<Value>>(None);
    // W217：缠论交互图（复用原版 czsc plot_html）。默认收起，点按钮展开 iframe。
    let (show_chart, set_show_chart) = signal(false);
    // W227：缠论图强制刷新（重建数据后手动更新，绕过 5 分钟缓存）
    let (chan_refresh, set_chan_refresh) = signal(false);
    // W222：个股评论（原版个股详情页底部区块，增删改查）
    let (comments, set_comments) = signal::<Vec<Value>>(Vec::new());
    let (cmt_text, set_cmt_text) = signal(String::new());
    let (cmt_edit, set_cmt_edit) = signal::<Option<(i64, String)>>(None);
    let (cmt_msg, set_cmt_msg) = signal(String::new());
    // W252：自选状态（当前标的是否已在自选 + 操作提示）
    let (in_watch, set_in_watch) = signal(false);
    let (watch_msg, set_watch_msg) = signal(String::new());
    // W543-3：从列表新页签打开时的「上一个/下一个」导航上下文
    let (nav_codes, set_nav_codes) = signal::<Vec<String>>(Vec::new());
    let (nav_pos, set_nav_pos) = signal::<usize>(0);
    let (nav_enabled, set_nav_enabled) = signal(false);

    // W543-3：页面初始化读取导航上下文（URL nav=1 + localStorage）
    {
        let ctx_nav = use_context::<AppCtx>().map(|x| x.nav_from_list).unwrap_or_else(|| RwSignal::new(false));
        create_effect(move |_| {
            if !ctx_nav.get() { return; }
            let (codes, pos) = read_nav_context();
            if codes.is_empty() { return; }
            set_nav_pos.set(pos.min(codes.len().saturating_sub(1)));
            set_nav_codes.set(codes);
            set_nav_enabled.set(true);
        });
    }

    let load_comments = move || {
        let sym = code.get();
        if sym.trim().is_empty() { set_comments.set(Vec::new()); return; }
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/comment/list?symbol={}", urlencode(&sym));
            if let Ok(v) = fetch_json(&url).await {
                set_comments.set(arr_of(&v, "data"));
            }
        });
    };
    { let f = load_comments.clone(); create_effect(move |_| { let _ = code.get(); f(); }); }

    // W252：自选状态检查（当前 symbol 是否已在自选列表）
    let check_watch = {
        move || {
            // W257：code signal 可能是内部格式 sz.000690，与 watchlist 的 000690.SZ 不一致，
            // 统一经 market_code 规范化，避免已在自选仍显示“加入自选”。
            let sym = market_code(&code.get());
            if sym.trim().is_empty() { set_in_watch.set(false); return; }
            wasm_bindgen_futures::spawn_local(async move {
                if let Ok(v) = fetch_json("/api/watchlist/items").await {
                    let hit = arr_of(&v, "items").iter().any(|it| {
                        let s = jstr(it, "symbol");
                        !s.is_empty() && s == sym
                    });
                    set_in_watch.set(hit);
                }
            });
        }
    };
    { let f = check_watch.clone(); create_effect(move |_| { let _ = code.get(); f(); }); }
    // W252：加入 / 移出自选（复用现有 API）
    let on_toggle_watch = {
        move |_| {
            // W257：统一成 000690.SZ 再写，后端 normalize_symbol 只认该格式。
            let sym = market_code(&code.get());
            if sym.trim().is_empty() { set_watch_msg.set("请先查询一只股票".into()); return; }
            let adding = !in_watch.get();
            // W544：带上当前标的名称，避免 watchlist.json 落库空 name 导致列表不显示名称。
            // W570：个股名在 full，指数/板块/ETF 名在 detail(market/detail) 或 analysis，逐级回退。
            let mut nm = full.get().map(|p| jstr(&p, "name")).unwrap_or_default();
            if nm.trim().is_empty() {
                nm = detail.get().map(|d| jstr(&d, "name")).unwrap_or_default();
            }
            if nm.trim().is_empty() {
                nm = analysis.get().map(|d| jstr(&d, "name")).unwrap_or_default();
            }
            let body = if adding {
                serde_json::json!({"code": sym, "name": nm, "source": "manual"})
            } else {
                serde_json::json!({"code": sym})
            };
            let ep = if adding { "/api/watchlist/add" } else { "/api/watchlist/remove" };
            let msg = if adding { "已加入自选" } else { "已移出自选" };
            wasm_bindgen_futures::spawn_local(async move {
                match fetch_post(ep, &body).await {
                    Ok(_) => { set_in_watch.set(adding); set_watch_msg.set(msg.into()); }
                    Err(e) => set_watch_msg.set(format!("操作失败: {}", e)),
                }
            });
        }
    };

    // W247：统一查询——按类型分流：个股取扫描快照+板块分析；指数/板块取技术分析
    let do_query = move |c: String| {
        if c.trim().is_empty() { return; }
        let c = c.trim().to_string();
        set_code.set(c.clone()); // 联想/跳转选中真实代码后同步，评论按该代码
        set_err.set(None);
        set_full.set(None);
        set_analysis.set(None);
        set_detail.set(None);
        set_sector_analysis.set(None);
        set_liquidity.set(None);
        set_show_suggest.set(false);
        let k = detect_kind(&c).to_string();
        set_kind.set(k.clone());
        // 指数/板块无扫描快照 → 走技术分析
        if k != "stock" {
            set_loading.set(true);
            let cc = c.clone();
            let kk = k.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let url = if kk == "sector" {
                    format!("/api/sector/analysis?code={}&n=300", urlencode(&cc))
                } else {
                    format!("/api/analysis?code={}&bars=300", urlencode(&cc))
                };
                match fetch_json(&url).await {
                    Ok(v) => set_analysis.set(v.get("data").cloned()),
                    Err(e) => set_err.set(Some(format!("技术分析获取失败: {}", e))),
                }
                // W254：研判详情（原版 analyze_sector/analyze_index，含年线/强度/吸筹/强相关）。
                let durl = format!("/api/market/detail?kind={}&code={}", kk, urlencode(&cc));
                if let Ok(v) = fetch_json(&durl).await {
                    if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                        set_detail.set(v.get("data").cloned());
                    }
                }
                set_loading.set(false);
            });
            return;
        }
        // W252：个股实时完整明细（快照优先 + 原版 analyze_one_stock 实时兜底）
        // 不再要求先跑全量扫描：任意标的即时产出与扫描快照同构的 8 区 payload。
        set_loading.set(true);
        let cc = c.clone();
        // W547：并行拉取流动性结构分析（失败不影响主明细）
        {
            let lq = cc.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let url = format!("/api/stock/liquidity?symbol={}", urlencode(&lq));
                if let Ok(v) = fetch_json(&url).await {
                    if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                        set_liquidity.set(Some(v));
                    }
                }
            });
        }
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/stock/analyze-live?symbol={}", urlencode(&cc));
            match fetch_json(&url).await {
                Ok(v) => {
                    if v.get("found").and_then(|x| x.as_bool()).unwrap_or(false) {
                        let p = jobject(&v, "payload");
                        set_full.set(Some(p.clone()));
                        // W548：个股明细带出所属主板块的技术研判（板块源已统一为通达信经典行业）。
                        // 优先用 payload.sector.行业代码（tdx_880xxx / 881xxx.TI）直接查；
                        // 仅当后端未带代码时才回退名称反查（限定 industry，避免命中概念板块）。
                        let sec = jobject(&p, "sector");
                        let sname = jstr(&sec, "行业名称").to_string();
                        let scode = jstr(&sec, "行业代码").to_string();
                        if !scode.is_empty() {
                            wasm_bindgen_futures::spawn_local(async move {
                                let url = format!("/api/sector/analysis?code={}&n=120", urlencode(&scode));
                                if let Ok(v) = fetch_json(&url).await {
                                    set_sector_analysis.set(v.get("data").cloned());
                                }
                            });
                        } else if !sname.is_empty() && sname != "未知" {
                            wasm_bindgen_futures::spawn_local(async move {
                                if let Ok(all) = fetch_json("/api/sectors?kind=industry").await {
                                    let code = arr_of(&all, "items").into_iter()
                                        .find(|s| jstr(s, "sector_name") == sname)
                                        .map(|s| jstr(&s, "sector_code").to_string())
                                        .unwrap_or_default();
                                    if !code.is_empty() {
                                        let url = format!("/api/sector/analysis?code={}&n=120", urlencode(&code));
                                        if let Ok(v) = fetch_json(&url).await {
                                            set_sector_analysis.set(v.get("data").cloned());
                                        }
                                    }
                                }
                            });
                        }
                    } else {
                        let emsg = v.get("error").and_then(|x| x.as_str()).unwrap_or("K线不足或代码未识别");
                        set_err.set(Some(format!("{} 实时分析未成功：{}", cc, emsg)));
                    }
                }
                Err(e) => set_err.set(Some(e)),
            }
            set_loading.set(false);
        });
    };
    // W543-3：前后导航——切换列表中的上一只/下一只，更新 URL 与 localStorage 位置
    let goto_nav = {
        let f = do_query.clone();
        move |delta: isize| {
            if !nav_enabled.get() { return; }
            let codes = nav_codes.get();
            if codes.is_empty() { return; }
            let cur = nav_pos.get() as isize;
            let target = cur + delta;
            if target < 0 || target >= codes.len() as isize { return; }
            let np = target as usize;
            let sym = codes[np].clone();
            set_nav_pos.set(np);
            set_code.set(sym.clone());
            // 同步 localStorage 位置；更新地址栏 stock= 便于刷新后仍是该标的
            if let Some(w) = web_sys::window() {
                if let Ok(Some(ls)) = w.local_storage() {
                    let _ = ls.set_item(NAV_POS_KEY, &np.to_string());
                }
                if let Ok(hist) = w.history() {
                    let _ = hist.replace_state_with_url(
                        &wasm_bindgen::JsValue::null(),
                        "", Some(&format!("/?stock={}&nav=1", urlencode(&sym))));
                }
            }
            f(sym);
        }
    };
    let do_query_btn = {
        let f = do_query;
        move |_| {
            let input = code.get();
            let lower = input.to_ascii_lowercase();
            // 形如代码（带点或 sh./sz. 前缀）直接用；名称/首字母/纯数字先解析
            let looks_like_code = input.contains('.')
                || lower.starts_with("sh") || lower.starts_with("sz");
            if looks_like_code || input.is_empty() {
                f(input);
            } else {
                let q = input.clone();
                let ff = f;
                wasm_bindgen_futures::spawn_local(async move {
                    let url = format!("/api/search/all?q={}&limit=1", urlencode(&q));
                    if let Ok(res) = fetch_json(&url).await {
                        if let Some(item) = arr_of(&res, "items").first() {
                            ff(jstr(item, "code").to_string());
                        }
                    }
                });
            }
        }
    };
    // W247：输入联想（统一搜索，支持名称/代码/首字母/指数/板块）
    let on_input = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        set_code.set(v.clone());
        if v.trim().is_empty() {
            set_suggests.set(Vec::new());
            set_show_suggest.set(false);
            return;
        }
        set_show_suggest.set(true);
        let q = v.trim().to_string();
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/search/all?q={}&limit=8", urlencode(&q));
            if let Ok(res) = fetch_json(&url).await {
                set_suggests.set(arr_of(&res, "items"));
            }
        });
    };

    let on_cmt_add = {
        let reload = load_comments.clone();
        move |_| {
            let sym = code.get();
            let content = cmt_text.get();
            if sym.trim().is_empty() { set_cmt_msg.set("请先查询一只股票".into()); return; }
            if content.trim().is_empty() { set_cmt_msg.set("评论内容不能为空".into()); return; }
            wasm_bindgen_futures::spawn_local(async move {
                let body = serde_json::json!({"symbol": sym, "content": content});
                match fetch_post("/api/comment/add", &body).await {
                    Ok(_) => { set_cmt_text.set(String::new()); set_cmt_msg.set("评论已保存".into()); reload(); }
                    Err(e) => set_cmt_msg.set(format!("保存失败: {}", e)),
                }
            });
        }
    };
    let on_cmt_save = {
        let reload = load_comments.clone();
        move |id: i64| {
            let content = cmt_edit.get().map(|(_, t)| t).unwrap_or_default();
            if content.trim().is_empty() { set_cmt_msg.set("评论内容不能为空".into()); return; }
            wasm_bindgen_futures::spawn_local(async move {
                let body = serde_json::json!({"id": id, "content": content});
                match fetch_post("/api/comment/update", &body).await {
                    Ok(_) => { set_cmt_edit.set(None); set_cmt_msg.set("评论已更新".into()); reload(); }
                    Err(e) => set_cmt_msg.set(format!("更新失败: {}", e)),
                }
            });
        }
    };
    let on_cmt_del = {
        let reload = load_comments.clone();
        move |id: i64| {
            wasm_bindgen_futures::spawn_local(async move {
                let body = serde_json::json!({"id": id});
                match fetch_post("/api/comment/delete", &body).await {
                    Ok(_) => { set_cmt_msg.set("评论已删除".into()); reload(); }
                    Err(e) => set_cmt_msg.set(format!("删除失败: {}", e)),
                }
            });
        }
    };

    // 跨页跳转：点任意个股名称 → 本页自动查询
    {
        let goto = use_context::<AppCtx>().map(|x| x.goto_stock);
        create_effect(move |_| {
            let c = goto.map(|g| g.get()).unwrap_or_default();
            if c.is_empty() { return; }
            set_code.set(c.clone());
            do_query(c);
        });
    }

    view! {
        <section class="card">
            <h2>"📈 个股分析 · 完整研判（8 区实时）"</h2>
            <p class="muted">"输入名称 / 代码 / 首字母即时分析，无需先跑全量扫描。个股展示缠论结构 / 主升浪8项 / 判定依据 / 分析明细 / 流动性清扫结构突破回踩确认 / 高级形态 / K线组合 / 30-60分MACD / 主力吸筹及板块分析，并可一键加入自选；指数与板块展示实时技术分析。"</p>
            <div class="search-box">
                <input type="text" placeholder="名称 / 代码 / 首字母，如 600872、gzmt、hs300、银行板块"
                    prop:value=code on:input=on_input />
                <button class="primary" on:click=do_query_btn>"🔍 查询明细"</button>
                {move || if show_suggest.get() && !suggests.get().is_empty() {
                    let pick = do_query;
                    Some(view! { <div class="suggest-list">
                        {suggests.get().into_iter().map(|s| {
                            let nm = jstr(&s, "name");
                            let cd = jstr(&s, "code");
                            let kd = jstr(&s, "kind");
                            let tag = match kd.as_str() { "index" => "指数", "sector" => "板块", "etf" => "ETF", _ => "个股" };
                            let label = format!("[{}] {}（{}） · {}", tag, nm, cd, jstr(&s, "initials"));
                            let f = pick;
                            view! { <button class="suggest-item" on:click=move |_| f(cd.clone())>{label}</button> }
                        }).collect_view()}
                    </div> })
                } else { None }}
            </div>
            // W543-3：从列表打开时的「上一个/下一个」导航条（只在有列表上下文时显示）
            {move || if nav_enabled.get() {
                let total = nav_codes.get().len();
                let pos = nav_pos.get();
                let nm = nav_codes.get().get(pos).cloned().unwrap_or_default();
                let at_start = pos == 0;
                let at_end = pos + 1 >= total;
                view! { <div class="nav-strip">
                    <button on:click=move |_| goto_nav(-1) prop:disabled=at_start>"← 上一个"</button>
                    <span class="muted">{format!("列表 {}/{} · {}", pos + 1, total, nm)}</span>
                    <button on:click=move |_| goto_nav(1) prop:disabled=at_end>"下一个 →"</button>
                </div> }.into_any()
            } else { view! { <span></span> }.into_any() }}
            {move || if loading.get() { view! { <p class="muted">"加载中…"</p> }.into_any() } else { view! { <span></span> }.into_any() }}
            {move || err.get().map(|e| view! { <p class="bad">"提示: " {e}</p> })}
            // W247：指数/板块 → 实时技术分析
            {move || if kind.get() != "stock" && !code.get().trim().is_empty() {
                let kd = kind.get();
                let tag = match kd.as_str() { "index" => "大盘指数", "sector" => "行业板块", "etf" => "ETF", _ => "个股" };
                Some(view! { <div class="analysis-box">
                    <h3>{format!("实时技术分析（{} · {}）", tag, code.get())}</h3>
                    // W267：指数/板块加入自选（与个股同款按钮，复用 on_toggle_watch）
                    <div class="wl-actions">
                        <button class=if in_watch.get() {"chip"} else {"chip sel"}
                            on:click=on_toggle_watch.clone()>
                            {if in_watch.get() {"⭐ 已自选 · 点击移出"} else {"☆ 加入自选"}}
                        </button>
                        <span class="muted">{move || watch_msg.get()}</span>
                    </div>
                    {move || if ana_loading.get() {
                        view! { <p class="muted">"计算中…"</p> }.into_any()
                    } else {
                        match analysis.get() {
                            Some(v) => view! { <AnalysisView data=v/> }.into_any(),
                            None => view! { <p class="muted">"该标的暂无技术分析数据（K 线不足或代码未识别）。"</p> }.into_any(),
                        }
                    }}
                </div> })
            } else { None }}
            // W254：指数/板块研判详情（原版 analyze_index/analyze_sector 口径）
            {move || if kind.get() != "stock" {
                let kd = kind.get();
                match detail.get() {
                    Some(v) => view! { <MarketDetailView data=v kind=kd/> }.into_any(),
                    None => view! { <span></span> }.into_any(),
                }
            } else { view! { <span></span> }.into_any() }}
            {move || if full.get().is_none() && analysis.get().is_none() && detail.get().is_none() && !loading.get() {
                view! { <p class="muted">"输入名称 / 代码 / 首字母查询；也可在扫描结果 / 自选股 / 板块成分中点击名称自动跳转到此页。"</p> }.into_any()
            } else { view! { <span></span> }.into_any() }}
            {move || match full.get() {
                Some(p) => {
                    let my = jobject(&p, "mystery");
                    let ch = jobject(&p, "chan");
                    let f = freq.get();
                    let chan_node = jobject(&ch, &f);
                    let bis = jarr(&chan_node, "bis");
                    let zss = jarr(&chan_node, "zss");
                    let c8 = jobject(&my, "checklist8");
                    let mw = jobject(&my, "main_wave");
                    let plat = jobject(&my, "platform");
                    let stage = jobject(&my, "stage");
                    let pat = jobject(&my, "patterns");
                    let candle = jobject(&p, "candlestick");
                    let eng = jobject(&pat, "强势反包阳");
                    let gap = jobject(&pat, "缺口");
                    let lowvol = jobject(&pat, "低位地量");
                    let tech = jobject(&my, "technical");
                    let vap = jobject(&my, "vap_atr");
                    // W225：吸筹由后端用原版纯函数现算并挂到 payload 顶层
                    let acc = jobject(&p, "accumulation");
                    let acc_ev = jarr(&acc, "evidence");
                    let cs_daily = jobject(&candle, "daily");
                    let cs_weekly = jobject(&candle, "weekly");
                    let cs_daily_hits = jarr(&cs_daily, "hits");
                    let cs_weekly_hits = jarr(&cs_weekly, "hits");
                    let reasons = jarr(&mw, "判定依据");
                    let macd = jobject(&p, "macd");
                    // W574：30/60 分钟 MA5/MA10 金叉死叉（口径恒定，与 cron mode 无关）
                    let ma_cross = jobject(&p, "ma_cross");
                    // W496：个股与 Excel 报表拉齐 —— 财务 / 250 日线主升浪 / 三浪 / 标签
                    let fin = jobject(&p, "financial");
                    let ylw = jobject(&p, "yearline_wave");
                    let w3 = jobject(&p, "wave3");
                    let labels = jarr(&p, "labels");
                    let has_ylw = ylw.get("verdict").is_some();
                    // W571：距 MA250/MA610 差距百分比文案（正=价在均线上方）。
                    let gap_text = |k: &str| -> String {
                        match p.get(k).and_then(|v| v.as_f64()) {
                            Some(x) if x.is_finite() => format!("{:+.2}%", x),
                            _ => "—".to_string(),
                        }
                    };
                    let gap250 = gap_text("ma250_gap_pct");
                    let gap610 = gap_text("ma610_gap_pct");
                    view! {
                        <div class="detail">
                            <h2 class="stock-detail-title">{jstr(&p, "name")}"（"{jstr(&p, "symbol")}"）  " {jstr(&p, "trade_date")}</h2>
                            // W252：自选操作（加入/移出）+ 结果提示
                            <div class="wl-actions">
                                <button class=if in_watch.get() {"chip"} else {"chip sel"}
                                    on:click=on_toggle_watch>
                                    {if in_watch.get() {"⭐ 已自选 · 点击移出"} else {"☆ 加入自选"}}
                                </button>
                                <span class="muted">{move || watch_msg.get()}</span>
                            </div>
                            <p><strong>"数据指纹: "</strong>{jstr(&p, "bars_fingerprint")}"  来源: " {jstr(&p, "data_source")}"  口径: " {jstr(&p, "rule_ver")}</p>
                            <p><strong>"综合评分: "</strong>{jfmt(&p, "score")}"  建议: " {jstr(&p, "advice")}"  最新价: " {jfmt(&p, "price")}"  站上5周线: " {if jbool(&p,"above_5w") {"站上"} else if jbool(&p,"below_5w") {"跌破"} else {"—"}}</p>
                            // W588：年线滤网评分规则体现（distance 模式扣分依据）
                            {
                                let sig = jobject(&my, "signal");
                                let yl_mode = jstr(&sig, "年线滤网模式");
                                let yl_deduct = jf64(&sig, "年线滤网扣分");
                                // W589：提取扣分明细整条文本，并把 [..] 内的分项拆成逐项表格。
                                let yl_detail_raw: String = jarr(&sig, "详情").into_iter()
                                    .map(|x| vstr(&x))
                                    .find(|s| s.contains("年线滤网距离扣分"))
                                    .unwrap_or_default();
                                let yl_items: Vec<String> = if let Some(a) = yl_detail_raw.find('[') {
                                    let inner = yl_detail_raw[a + 1..].trim_end_matches(']').trim();
                                    inner.split(';').map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty()).collect()
                                } else { Vec::new() };
                                let mode_txt = match yl_mode.as_str() {
                                    "distance" => "距离扣分".to_string(),
                                    "off" => "关闭（不参与评分）".to_string(),
                                    "hard" => "一刀切（一票否决）".to_string(),
                                    "" => "一刀切（默认）".to_string(),
                                    other => other.to_string(),
                                };
                                view! { <details open>
                                    <summary>"年线滤网评分规则: " {mode_txt.clone()}
                                        {if yl_mode == "distance" { format!(" · 扣分 {} 分", yl_deduct) } else { String::new() }}</summary>
                                    <p class="muted">"当前规则决定年线滤网如何影响综合评分；切换到「距离扣分」后，这里显示扣了多少分及逐项依据。"</p>
                                    {if !yl_items.is_empty() {
                                        view! { <div>
                                            <p><strong>"扣分合计: "</strong>{format!("{:.1} 分", yl_deduct)}</p>
                                            <div class="table-wrap"><table class="grid">
                                                <tr><th>"逐项扣分明细（偏离% → 扣分）"</th></tr>
                                                {yl_items.iter().map(|s| view! { <tr><td>{s.clone()}</td></tr> }).collect::<Vec<_>>()}
                                            </table></div>
                                        </div> }.into_any()
                                    } else if !yl_detail_raw.is_empty() {
                                        view! { <p>{yl_detail_raw.clone()}</p> }.into_any()
                                    } else { view! { <p class="muted">"（当前为一刀切模式，无距离扣分明细）"</p> }.into_any() }}
                                </details> }
                            }
                            <p><strong>"均线差距: "</strong>"距MA250 " {gap250.clone()}"   距MA610 " {gap610.clone()}
                                <span class="muted">"（当前价相对均线的百分比，正=价在均线上方；MA610 需≥610根日K，不足则显示—）"</span></p>
                            <p><strong>"所属主板块: "</strong>{jstr(&jobject(&p,"sector"),"行业名称")}"  " {if jbool(&jobject(&p,"sector"),"行业趋势") {"📈 行业走强"} else {"行业趋势—"}}
                                "  （" {match jstr(&jobject(&p,"sector"),"板块源").as_str() {
                                    "tdx_classic_56" => "通达信经典56".to_string(),
                                    "ths_881" | "ths_881_fallback" => "同花顺(回退)".to_string(),
                                    "" => "来源未标记".to_string(),
                                    other => other.to_string(),
                                }} "）"</p>

                            // W592：妖股四标准 + 首板复盘战法观测字段（宽严两套口径）
                            {
                                let yg = jobject(&p, "妖股观测");
                                let yd = jobject(&yg, "观测明细");
                                let y1 = jobject(&yd, "回踩第1日");
                                let y2 = jobject(&yd, "回踩第2日");
                                let yn = |b: bool| if b { "✅ 是" } else { "— 否" };
                                let yl = yn(jbool(&yg, "底部横盘_宽松"));
                                let ys = yn(jbool(&yg, "底部横盘_严格"));
                                let tl = yn(jbool(&yg, "大周期趋势_宽松"));
                                let ts = yn(jbool(&yg, "大周期趋势_严格"));
                                let pl = yn(jbool(&yg, "缩量回踩5日线_宽松"));
                                let ps = yn(jbool(&yg, "缩量回踩5日线_严格"));
                                view! { <details open>
                                    <summary>"🐉 妖股四标准 & 首板复盘观测：" {jstr(&yg, "战法结论")}</summary>
                                    <p class="muted">{jstr(&yg, "数据状态")}" · 不看基本面(PE/PB/ROE)，仅以换手/波动刻画筹码；宽松与严格两套口径并列展示。"</p>
                                    <div class="table-wrap"><table class="grid">
                                        <tr><th>"观测项"</th><th>"宽松口径"</th><th>"严格口径"</th><th>"实测值 / 说明"</th></tr>
                                        <tr><td>"流通市值 < 50亿"</td><td>{yn(jbool(&yg,"市值<50亿"))}</td><td>{yn(jbool(&yg,"市值<50亿"))}</td>
                                            <td>{jfmt(&yg,"流通市值(亿)")}" 亿（流通股本 "{jfmt(&yd,"流通股本(亿股)")}" 亿股）"</td></tr>
                                        <tr><td>"股价 < 10元"</td><td>{yn(jbool(&yg,"股价<10元"))}</td><td>{yn(jbool(&yg,"股价<10元"))}</td>
                                            <td>{jfmt(&yg,"最新价")}" 元"</td></tr>
                                        <tr><td>"筹码洗净（不看基本面）"</td><td>{yn(jbool(&yg,"筹码洗净"))}</td><td>{yn(jbool(&yg,"筹码洗净"))}</td>
                                            <td>"20日均换手 "{jfmt(&yd,"20日均换手%")}"% / 60日均换手 "{jfmt(&yd,"60日均换手%")}"%；近120日连板 "{jstr(&yd,"近120日出现连板")}</td></tr>
                                        <tr><td>"底部横盘久 / 未走主升"</td><td>{yl}</td><td>{ys}</td>
                                            <td>"横盘 "{jfmt(&yg,"横盘天数")}" 天；120日涨幅 "{jfmt(&yd,"近120日涨幅%")}"%；60日振幅 "{jfmt(&yd,"近60日振幅%")}"%；距MA250 "{jfmt(&yd,"距MA250%")}"%"</td></tr>
                                        <tr><td>"选妖四标准命中"</td><td>{jstr(&yg,"选妖四标准_宽松")}</td><td>{jstr(&yg,"选妖四标准_严格")}</td>
                                            <td>"四门槛同时满足才进入首板复盘池"</td></tr>
                                        <tr><td>"首板涨停 / 连板数"</td><td>{yn(jbool(&yg,"首板涨停"))}</td><td>{yn(jbool(&yg,"首板涨停"))}</td>
                                            <td>"连板 "{jfmt(&yg,"连板数")}"；最近涨停日 "{jstr(&yg,"最近涨停日")}"；高位接力回避 "{yn(jbool(&yg,"高位接力回避"))}</td></tr>
                                        <tr><td>"大周期趋势向好"</td><td>{tl}</td><td>{ts}</td>
                                            <td>"MA250上行 "{yn(jbool(&yd,"MA250上行"))}"（宽松：价>MA60或MA60>MA250；严格：价>MA60且MA60>MA250且MA250上行）"</td></tr>
                                        <tr><td>"两天缩量回踩不破5日线"</td><td>{pl}</td><td>{ps}</td>
                                            <td>{jstr(&yg,"回踩状态")}" · T+1 量比 "{jfmt(&y1,"量比首板")}" 收盘 "{jfmt(&y1,"收盘")}" / MA5 "{jfmt(&y1,"MA5")}"；T+2 量比 "{jfmt(&y2,"量比首板")}" 收盘 "{jfmt(&y2,"收盘")}" / MA5 "{jfmt(&y2,"MA5")}</td></tr>
                                        <tr><td>"第三天低吸窗口（博弈第四天二板）"</td><td>{yn(jbool(&yg,"第三天低吸窗口"))}</td><td>{yn(jbool(&yg,"第三天低吸窗口"))}</td>
                                            <td>{jstr(&yg,"战法结论")}</td></tr>
                                    </table></div>
                                    <p class="muted">{jstr(&yd,"口径说明")}</p>
                                </details> }
                            }

                            // W496：财务信息（与 Excel 报表财务列同源）
                            <details>
                                <summary>"财务信息（PE / PB / ROE / 股息率）"</summary>
                                <p class="muted">"报告期 " {jstr(&fin,"report_date")}"  · 财务数值来源同扫描/Excel 口径，随财报与估值同步更新"</p>
                                <div class="table-wrap"><table class="grid">
                                    <tr><th>"PE"</th><th>"PB"</th><th>"ROE%"</th><th>"ROE均%"</th><th>"净利率%"</th><th>"毛利率%"</th><th>"股息率%"</th><th>"每股股息"</th></tr>
                                    <tr>
                                        <td class="num">{jfmt(&fin,"PE")}</td>
                                        <td class="num">{jfmt(&fin,"PB")}</td>
                                        <td class="num">{jfmt(&fin,"roe")}</td>
                                        <td class="num">{jfmt(&fin,"roe_avg")}</td>
                                        <td class="num">{jfmt(&fin,"np_margin")}</td>
                                        <td class="num">{jfmt(&fin,"gp_margin")}</td>
                                        <td class="num">{jfmt(&fin,"dividend_yield")}</td>
                                        <td class="num">{jfmt(&fin,"dividend_per_share")}</td>
                                    </tr>
                                </table></div>
                            </details>

                            // W496：250 日线主升浪（与 Excel「250分析」同源）
                            <details>
                                <summary>"250 日线主升浪：" {jstr(&ylw,"verdict")}" · " {jstr(&ylw,"stage_name")}</summary>
                                {if has_ylw {
                                    view! { <div>
                                        <p><strong>"结论: "</strong>{jstr(&ylw,"verdict")}"  " {jstr(&ylw,"verdict_reason")}</p>
                                        <div class="table-wrap"><table class="grid">
                                            <tr><th>"阶段"</th><th>"收盘"</th><th>"MA250"</th><th>"距年线%"</th><th>"涨幅%"</th><th>"止损"</th><th>"硬条件"</th><th>"均线多头"</th></tr>
                                            <tr>
                                                <td>{jstr(&ylw,"stage_name")}</td>
                                                <td class="num">{jfmt(&ylw,"close")}</td>
                                                <td class="num">{jfmt(&ylw,"ma250")}</td>
                                                <td class="num">{jfmt(&ylw,"d250")}</td>
                                                <td class="num">{jfmt(&ylw,"gain")}</td>
                                                <td class="num">{jfmt(&ylw,"stop")}</td>
                                                <td>{jstr(&ylw,"hard")}</td>
                                                <td>{yn(jbool(&ylw,"bull_align"))}</td>
                                            </tr>
                                        </table></div>
                                        <p><strong>"六要素（平/粘/翘/穿/踩/涨）: "</strong>
                                            {format!("{}/{}/{}/{}/{}/{}",
                                                yn(jbool(&ylw,"平")), yn(jbool(&ylw,"粘")), yn(jbool(&ylw,"翘")),
                                                yn(jbool(&ylw,"穿")), yn(jbool(&ylw,"踩")), yn(jbool(&ylw,"涨")))}</p>
                                        <p class="muted">{jstr(&ylw,"disclaimer")}</p>
                                    </div> }.into_any()
                                } else {
                                    view! { <p class="muted">"该标的暂无 250 日线主升浪数据。"</p> }.into_any()
                                }}
                            </details>

                            // W496：三浪主升结构（wave3）
                            <details>
                                <summary>"三浪主升结构"</summary>
                                {if w3.get("verdict").is_some() {
                                    view! { <div>
                                        <p><strong>"判定: "</strong>{jstr(&w3,"verdict")}"  阶段: "
                                            {if jstr(&w3,"stage_name").is_empty() { jstr(&w3,"phase") } else { jstr(&w3,"stage_name") }}
                                            "  质量: " {jstr(&w3,"quality")}"  硬条件: " {jstr(&w3,"hard")}</p>
                                        <p class="muted">"仓位: " {jstr(&jobject(&w3,"position"),"位置摘要")}
                                            "  共振: " {jfmt(&jobject(&w3,"resonance"),"score")}
                                            "  入场 " {jfmt(&w3,"entry")}"  止损 " {jfmt(&w3,"stop")}</p>
                                        <ul>{match w3.get("reason") {
                                            Some(Value::Array(a)) => a.iter().map(|r| view! { <li>{vstr(r)}</li> }).collect::<Vec<_>>(),
                                            Some(Value::String(s)) => vec![view! { <li>{s.clone()}</li> }],
                                            _ => Vec::new(),
                                        }}</ul>
                                        {if !labels.is_empty() { view! { <p class="muted">"标签: " {labels.iter().map(vstr).collect::<Vec<_>>().join("、")}</p> }.into_any() }
                                         else { view! { <span></span> }.into_any() }}
                                    </div> }.into_any()
                                } else {
                                    view! { <p class="muted">"该标的暂无三浪主升结构数据。"</p> }.into_any()
                                }}
                            </details>

                            <details open>
                                <summary>"缠论结构（czsc，仅展示）"</summary>
                                <div class="freq-tabs">
                                    {[("1d","日线"),("1w","周线"),("1M","月线")].iter().map(|(k,lab)| {
                                        let kk = k.to_string();
                                        view! { <button class=if f == *k {"chip sel"} else {"chip"}
                                            on:click=move |_| set_freq.set(kk.clone())>{*lab}</button> }
                                    }).collect::<Vec<_>>()}
                                </div>
                                <div class="freq-tabs">
                                    <button class=if show_chart.get() {"chip sel"} else {"chip"}
                                        on:click=move |_| set_show_chart.update(|v| *v = !*v)>
                                        {if show_chart.get() {"📈 收起交互图"} else {"📈 缠论交互图（czsc 原版同源）"}}
                                    </button>
                                    {move || if show_chart.get() {
                                        Some(view! { <button class="chip"
                                            on:click=move |_| set_chan_refresh.update(|v| *v = !*v)>"🔄 刷新图"</button> })
                                    } else { None }}
                                </div>
                                {move || if show_chart.get() {
                                    let sym = jstr(&full.get().unwrap_or(Value::Null), "symbol");
                                    let fq = freq.get();
                                    let refresh_on = chan_refresh.get();
                                    let rf = if refresh_on { "&refresh=1" } else { "" };
                                    let nonce = if refresh_on { 1 } else { 0 };
                                    let src = format!("/api/stock/chan-image?symbol={}&freq={}{}&_t={}", urlencode(&sym), urlencode(&fq), rf, nonce);
                                    view! { <div class="chan-chart-wrap">
                                        <iframe class="chan-chart" src=src title="缠论交互图"></iframe>
                                        <p class="muted">"图由原版 czsc plot_html 生成（K线/均线/分型/笔/中枢盒），与原版个股页同源；已本地化 plotly 并缓存，重复打开秒开，重建数据后点「刷新图」更新。"</p>
                                    </div> }.into_any()
                                } else { view! { <span></span> }.into_any() }}
                                <p><strong>{f.clone()}</strong>{"：分型 "} {jf64(&chan_node,"n_fx") as i64}" 笔 " {bis.len()}" 中枢 " {zss.len()}" 最新笔 " {jstr(&chan_node,"last_bi_dir")}" 背驰 " {jstr(&chan_node,"divergence")}" 买卖点 " {jstr(&chan_node,"bs_flag")}</p>
                                <div class="table-wrap"><table class="grid">
                                    <tr><th>"中枢起"</th><th>"中枢止"</th><th>"ZG"</th><th>"ZD"</th><th>"GG"</th><th>"DD"</th><th>"笔数"</th></tr>
                                    {zss.into_iter().rev().take(5).map(|z| view! { <tr>
                                        <td>{jstr(&z,"sdt")}</td><td>{jstr(&z,"edt")}</td>
                                        <td class="num">{jfmt(&z,"zg")}</td><td class="num">{jfmt(&z,"zd")}</td>
                                        <td class="num">{jfmt(&z,"gg")}</td><td class="num">{jfmt(&z,"dd")}</td>
                                        <td>{jf64(&z,"n_bi") as i64}</td>
                                    </tr> }).collect::<Vec<_>>()}
                                </table></div>
                                <p class="muted">"缠论图由 czsc 计算生成；此处对齐原版「图不可用时的结构文本」降级展示，笔/中枢数据来源同上。"</p>
                            </details>

                            <details>
                                <summary>"主升浪 8 项指标"</summary>
                                <div class="table-wrap"><table class="grid">
                                    <tr><th>"指标"</th><th>"满足"</th></tr>
                                    {if let Some(obj) = c8.as_object() {
                                        obj.iter().map(|(k,v)| view! { <tr>
                                            <td>{k.clone()}</td>
                                            <td>{if v.as_bool().unwrap_or(false) {"✅"} else {"—"}}</td>
                                        </tr> }).collect::<Vec<_>>()
                                    } else { Vec::new() }}
                                </table></div>
                            </details>

                            <details>
                                <summary>"判定依据 / 平台 / 阶段"</summary>
                                <p><strong>"主升浪状态: "</strong>{jstr(&mw,"主升浪状态")}"  平台: " {jstr(&jobject(&plat,"平台范围"),"下沿")}"~"{jstr(&jobject(&plat,"平台范围"),"上沿")}</p>
                                <ul>{reasons.into_iter().map(|r| view! { <li>{r.as_str().unwrap_or("").to_string()}</li> }).collect::<Vec<_>>()}</ul>
                            </details>

                            <details>
                                <summary>"分析明细（均线/破五反五/量价/筹码/多周期）"</summary>
                                <p><strong>"均线:"</strong> {jstr(&jobject(&tech,"ma"),"排列状态")}"  均线信号 " {jfmt(&jobject(&tech,"ma"),"均线信号")}</p>
                                <p><strong>"筹码:"</strong> {jstr(&jobject(&tech,"chip"),"筹码集中度")}"  " {jstr(&jobject(&tech,"chip"),"筹码趋势")}</p>
                                <ul>{jarr(&jobject(&tech,"chip"),"详情").into_iter().map(|x| view! { <li>{vstr(&x)}</li> }).collect::<Vec<_>>()}</ul>
                                <p class="muted">"主要形态: " {jstr(&pat,"主要形态")}"  形态置信度 " {jfmt(&pat,"形态置信度")}</p>
                            </details>

                            // W547：流动性清扫 + 结构突破 + 回踩确认（mistery0789 第239期买点逻辑）
                            {move || match liquidity.get() {
                                Some(lq) => {
                                    let sig = jobject(&lq, "signal");
                                    let has_sig = sig.get("date").is_some();
                                    let strict = jbool(&sig, "strict_pass");
                                    let sc = jobject(&sig, "score");
                                    let vis = jobject(&sig, "visual");
                                    let markers = jobject(&vis, "markers");
                                    let cb = jobject(&sig, "chan_bi");
                                    let note = jstr(&lq, "risk_note");
                                    let empty_note = jstr(&lq, "note");
                                    view! { <details open=has_sig>
                                        <summary>"流动性清扫 · 结构突破 · 回踩确认（mistery0789 #239）" {
                                            if has_sig { format!(" · {}", jstr(&sig,"confirm_type")) } else { " · 暂无形态".to_string() }
                                        }</summary>
                                        {if has_sig {
                                            view! { <div>
                                                <p><strong>"信号日期: "</strong>{jstr(&sig,"date")}"  风格: " {jstr(&lq,"style")}
                                                    "  评分: " {jfmt(&sc,"total")}"（" {jstr(&sc,"grade")} "级）"
                                                    "  盈亏比 RR: " {jfmt(&sig,"risk_reward")}</p>
                                                <p><strong>"形态链路: "</strong>{jstr(&sig,"detail")}</p>
                                                <div class="table-wrap"><table class="grid">
                                                    <tr><th>"清扫低点"</th><th>"前摆动低"</th><th>"结构高点"</th><th>"需求区"</th><th>"入场价"</th><th>"止损"</th><th>"目标"</th><th>"确认"</th></tr>
                                                    <tr>
                                                        <td class="num">{jfmt(&sig,"sweep_low")}</td>
                                                        <td class="num">{jfmt(&sig,"prior_low")}</td>
                                                        <td class="num">{jfmt(&sig,"structure_high")}</td>
                                                        <td>{format!("{} ~ {}", jfmt(&sig,"demand_zone_low"), jfmt(&sig,"demand_zone_high"))}</td>
                                                        <td class="num">{jfmt(&sig,"entry_price")}</td>
                                                        <td class="num">{jfmt(&sig,"stop")}" (" {jstr(&sig,"stop_type")} ")"</td>
                                                        <td class="num">{if sig.get("target").is_some() { jfmt(&sig,"target") } else { "—".into() }}</td>
                                                        <td>{jstr(&sig,"confirm_type")}</td>
                                                    </tr>
                                                </table></div>
                                                <p><strong>"评分明细: "</strong>
                                                    "清扫深度 " {jfmt(&jobject(&sc,"breakdown"),"sweep_depth")}
                                                    " · 突破强度 " {jfmt(&jobject(&sc,"breakdown"),"breakout_strength")}
                                                    " · 确认质量 " {jfmt(&jobject(&sc,"breakdown"),"confirm_quality")}
                                                    " · 量能 " {jfmt(&jobject(&sc,"breakdown"),"volume")}
                                                    " · 盈亏比 " {jfmt(&jobject(&sc,"breakdown"),"risk_reward")}</p>
                                                <p class="muted">"可视化标记: " {jstr(&jobject(&markers,"sweep"),"label")}
                                                    "@" {jfmt(&jobject(&markers,"sweep"),"price")}
                                                    " → " {jstr(&jobject(&markers,"structure_break"),"label")}
                                                    "@" {jfmt(&jobject(&markers,"structure_break"),"price")}
                                                    " → " {jstr(&jobject(&markers,"entry"),"label")}</p>
                                                {if cb.get("bi_count").is_some() {
                                                    view! { <p class="muted">"缠论笔融合: " {format!("{} 笔 · 末笔 {}", jfmt(&cb,"bi_count"), jstr(&cb,"last_bi_dir"))}</p> }.into_any()
                                                } else { view! { <span></span> }.into_any() }}
                                                <p class={if strict {"ok"} else {"bad"}}>{note}</p>
                                            </div> }.into_any()
                                        } else {
                                            view! { <p class="muted">{if empty_note.is_empty() { "近端未形成完整的「清扫→突破→回踩确认」形态，继续观察。".to_string() } else { empty_note }}</p> }.into_any()
                                        }}
                                    </details> }.into_any()
                                },
                                None => view! { <span></span> }.into_any(),
                            }}
                            <details>
                                <summary>"高级形态（强势反包阳 / 缺口 / 低位地量）"</summary>
                                <p><strong>"强势反包阳: "</strong>{if jbool(&eng,"hit") {"✅ 命中"} else {"仅基础吞没"}}"  " {jstr(&jobject(&eng,"detail"),"原因")}</p>
                                <p><strong>"缺口: "</strong>{if jbool(&gap,"gap_up") {
                                    format!("向上跳空[{}] 幅度 {}%{}", jstr(&gap,"gap_type"), jfmt(&gap,"gap_magnitude_pct"),
                                        if jstr(&gap,"gap_type")=="衰竭" {" ⚠️卖/减仓"} else {""})
                                } else {"无有效跳空".to_string()}}</p>
                                <p class="muted">"  缺口位 " {jstr(&jobject(&gap,"detail"),"缺口位")}"  " {jstr(&jobject(&gap,"detail"),"原因")}</p>
                                <p><strong>"低位地量: "</strong>{if jbool(&lowvol,"hit") {"✅ 命中"} else {"未命中"}}"  " {if jbool(&lowvol,"低位") {"低位"} else {"非低位"}}" · " {if jbool(&lowvol,"量能压缩") {"量能压缩"} else {"量能未压缩"}}</p>
                                <p class="muted">"  回撤 " {jstr(&jobject(&lowvol,"detail"),"回撤%")}"% · 量/60日均量 " {jstr(&jobject(&lowvol,"detail"),"量/60日均量")}</p>
                            </details>

                            <details>
                                <summary>"典型K线组合形态（日K / 周K 独立分析，仅展示）"</summary>
                                <p class="muted">"回溯 " {jf64(&jobject(&candle,"config"),"lookback") as i64}" 根 · 启用 " {jarr(&jobject(&candle,"config"),"patterns").len()}" 个形态 · 仅展示不进综合分"</p>
                                <p><strong>"日 K 重点观察: "</strong>{jstr(&cs_daily,"focus")}</p>
                                <table class="grid">
                                    <tr><th>"周期"</th><th>"形态"</th><th>"日期"</th><th>"方向"</th><th>"明细"</th></tr>
                                    {cs_daily_hits.into_iter().map(|h| ("日K", h))
                                        .chain(cs_weekly_hits.into_iter().map(|h| ("周K", h)))
                                        .take(10).map(|(per, h)| {
                                        let dir = jstr(&h,"direction");
                                        let icon = if dir=="看涨" {"🔴"} else if dir=="看跌" {"🟢"} else {"⚪"};
                                        let det = jobject(&h,"detail");
                                        let det_txt = jstr(&det,"重点观察");
                                        view! { <tr>
                                            <td>{per}</td>
                                            <td>{jstr(&h,"name")}</td><td>{jstr(&h,"date")}</td>
                                            <td>{icon}" "{dir}</td>
                                            <td class="muted">{det_txt}</td>
                                        </tr> }
                                    }).collect::<Vec<_>>()}
                                </table>
                            </details>

                            <details>
                                <summary>"30 / 60 分钟 MACD 状态"</summary>
                                {if macd.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
                                    view! { <div class="table-wrap"><table class="grid">
                                        <tr><th>"周期"</th><th>"状态"</th><th>"DIF"</th><th>"DEA"</th><th>"柱"</th><th>"时间"</th></tr>
                                        {["30m","60m"].iter().filter(|k| jobject(&macd, k).get("state").is_some()).map(|k| {
                                            let m = jobject(&macd, k);
                                            view! { <tr>
                                                <td>{*k}</td><td>{jstr(&m,"state")}</td>
                                                <td class="num">{jfmt(&m,"dif")}</td><td class="num">{jfmt(&m,"dea")}</td>
                                                <td class="num">{jfmt(&m,"hist")}</td><td>{jstr(&m,"ts")}</td>
                                            </tr> }
                                        }).collect::<Vec<_>>()}
                                    </table></div> }.into_any()
                                } else {
                                    view! { <p class="muted">"该标的暂无 30/60 分钟 MACD 数据（分钟K线未覆盖该标的，可先在数据维护页同步分钟K线后再查）。"</p> }.into_any()
                                }}
                            </details>

                            <details>
                                <summary>"30 / 60 分钟 MA5/MA10 金叉死叉状态（W574）"</summary>
                                {if ma_cross.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
                                    view! { <div class="table-wrap"><table class="grid">
                                        <tr><th>"周期"</th><th>"状态"</th><th>"快线"</th><th>"慢线"</th><th>"差值"</th><th>"交叉"</th><th>"时间"</th></tr>
                                        {["30m","60m"].iter().filter(|k| jobject(&ma_cross, k).get("state").is_some()).map(|k| {
                                            let m = jobject(&ma_cross, k);
                                            let fast = jf64(&m,"fast") as i64;
                                            let slow = jf64(&m,"slow") as i64;
                                            let cross_txt = match jstr(&m,"cross").as_str() {
                                                "golden" => "金叉", "death" => "死叉", _ => "—",
                                            };
                                            view! { <tr>
                                                <td>{*k}</td><td>{jstr(&m,"state")}</td>
                                                <td>{format!("MA{}", if fast>0 {fast} else {5})}={jfmt(&m,"dif")}</td>
                                                <td>{format!("MA{}", if slow>0 {slow} else {10})}={jfmt(&m,"dea")}</td>
                                                <td class="num">{jfmt(&m,"hist")}</td>
                                                <td>{cross_txt}</td>
                                                <td>{jstr(&m,"ts")}</td>
                                            </tr> }
                                        }).collect::<Vec<_>>()}
                                    </table></div> }.into_any()
                                } else {
                                    view! { <p class="muted">"该标的暂无 30/60 分钟 MA5/MA10 数据（分钟K线未覆盖该标的，可先在数据维护页同步分钟K线后再查）。"</p> }.into_any()
                                }}
                            </details>

                            <details open=if ["strong","medium"].contains(&jstr(&acc,"level").as_str()) { true } else { false }>
                                <summary>"主力建仓 / 吸筹研判：" {jstr(&acc,"level_cn")}</summary>
                                <p class="muted">"阶段 " {jstr(&acc,"stage")}" · 四层证据链（位置/量能/筹码/阶段），仅展示不进综合分"</p>
                                <table class="grid">
                                    <tr><th>"回撤%"</th><th>"量能"</th><th>"20日涨跌%"</th><th>"年线"</th><th>"换手20日"</th></tr>
                                    <tr>
                                        <td>{jfmt(&acc,"retrace_pct")}</td><td>{jstr(&acc,"vol_state")}</td>
                                        <td>{jfmt(&acc,"chg_20d")}</td>
                                        <td>{match jtri(&acc,"above_year") { Some(true)=>"站上".to_string(), Some(false)=>"跌破".to_string(), None=>"未知".to_string() }}</td>
                                        <td>{jfmt(&acc,"turnover_20")}</td>
                                    </tr>
                                </table>
                                <ul>{acc_ev.into_iter().map(|e| view! { <li>{vstr(&e)}</li> }).collect::<Vec<_>>()}</ul>
                                <p><strong>"结论: "</strong>{jstr(&acc,"conclusion")}</p>
                                <p class="muted">"自适应平台(VAP-ATR): " {if jbool(&vap,"突破信号") {"✅ 实体突破上轨"} else {"未突破上轨"}}
                                    "  方式 " {if jstr(&vap,"平台方式").is_empty() {"—".to_string()} else {jstr(&vap,"平台方式")}}
                                    "  周期 " {jfmt(&jobject(&vap,"自适应周期"),"adaptive_n")}
                                    " · " {jstr(&jobject(&vap,"平台范围"),"上沿")}"~"{jstr(&jobject(&vap,"平台范围"),"下沿")}</p>
                                <ul>{jarr(&vap,"详情").into_iter().take(6).map(|d| view! { <li>{vstr(&d)}</li> }).collect::<Vec<_>>()}</ul>
                            </details>

                            <details>
                                <summary>"板块分析（所属主板块： " {jstr(&jobject(&p,"sector"),"行业名称")} "）"</summary>
                                <p><strong>"行业趋势: "</strong>{if jbool(&jobject(&p,"sector"),"行业趋势") {"📈 行业走强"} else {"行业趋势—"}}
                                    "  板块: " {jstr(&jobject(&p,"sector"),"行业名称")}
                                    "  板块源: " {match jstr(&jobject(&p,"sector"),"板块源").as_str() {
                                        "tdx_classic_56" => "通达信经典56行业".to_string(),
                                        "ths_881" | "ths_881_fallback" => "同花顺一级行业(回退)".to_string(),
                                        "" => "—".to_string(),
                                        other => other.to_string(),
                                    }}</p>
                                {move || match sector_analysis.get() {
                                    Some(v) => view! { <AnalysisView data=v/> }.into_any(),
                                    None => view! { <p class="muted">"该行业板块暂无技术分析数据。"</p> }.into_any(),
                                }}
                            </details>
                        </div>
                    }.into_any()
                }
                None => {
                    // W254：指数/板块无个股快照，已有技术分析/研判详情时不再显示空态提示。
                    if kind.get() != "stock" && (analysis.get().is_some() || detail.get().is_some()) {
                        view! { <span></span> }.into_any()
                    } else {
                        view! { <p class="muted">"输入名称 / 代码 / 首字母或从扫描表点名称打开个股，查看完整明细。"</p> }.into_any()
                    }
                }
            }}
            {move || if code.get().trim().is_empty() {
                view! { <span></span> }.into_any()
            } else {
                view! { <div class="cmt-section">
                    <hr/>
                    <h3>"📝 个股评论（" {code.get()} "）"</h3>
                    <p class="muted">{move || cmt_msg.get()}</p>
                    <div class="filter-bar">
                        <textarea rows="2" placeholder="新增评论内容" prop:value=move || cmt_text.get()
                            on:input=move |ev| set_cmt_text.set(event_target_value(&ev))></textarea>
                        <button class="primary" on:click=on_cmt_add>"保存评论"</button>
                    </div>
                    <div class="table-wrap"><table class="grid">
                        <tr><th>"ID"</th><th>"内容"</th><th>"时间"</th><th>"操作"</th></tr>
                        {move || comments.get().into_iter().map(|c| {
                            let id = c.get("id").and_then(|v| v.as_f64()).unwrap_or(0.0) as i64;
                            let content = jstr(&c, "content");
                            let created = jstr(&c, "created_at");
                            let updated = jstr(&c, "updated_at");
                            let ts = if updated == created { created } else { format!("{} · 更新 {}", created, updated) };
                            let save = on_cmt_save;
                            let del = on_cmt_del;
                            let eid = id;
                            let content2 = content.clone();
                            view! { <tr>
                                <td>{id}</td>
                                <td>{move || match cmt_edit.get() {
                                    Some((edit_id, ref txt)) if edit_id == eid => view! {
                                        <input type="text" prop:value=txt.clone()
                                            on:input=move |ev| {
                                                let v = event_target_value(&ev);
                                                set_cmt_edit.set(Some((eid, v)));
                                            } />
                                    }.into_any(),
                                    _ => view! { <span>{content2.clone()}</span> }.into_any(),
                                }}</td>
                                <td>{ts}</td>
                                <td>
                                    <button on:click=move |_| set_cmt_edit.set(Some((eid, content.clone())))>"编辑"</button>
                                    <button class="danger" on:click=move |_| del(eid)>"删除"</button>
                                    {move || if cmt_edit.get().map(|(x, _)| x == eid).unwrap_or(false) {
                                        view! { <button class="primary" on:click=move |_| save(eid)>"保存修改"</button>
                                            <button on:click=move |_| set_cmt_edit.set(None)>"取消"</button> }.into_any()
                                    } else { view! { <span></span> }.into_any() }}
                                </td>
                            </tr> }
                        }).collect::<Vec<_>>()}
                    </table></div>
                </div> }.into_any()
            }}
        </section>
    }
}

// ===========================================================================
// 板块（M3b）
// ===========================================================================
#[component]
fn SectorView() -> impl IntoView {
    let (sectors, set_sectors) = signal::<Vec<Value>>(Vec::new());
    let (selected, set_selected) = signal::<String>(String::new());
    let (stats, set_stats) = signal::<Value>(Value::Null);
    let (stocks, set_stocks) = signal::<Vec<Value>>(Vec::new());
    // W263：通达信网络板块信息层（injoyai/tdx，非 tdx_local）
    let (tdx_net_sectors, set_tdx_net_sectors) = signal::<Vec<Value>>(Vec::new());
    let (tdx_net_kind, set_tdx_net_kind) = signal(String::from("industry"));
    let (tdx_net_members, set_tdx_net_members) = signal::<Vec<Value>>(Vec::new());
    let (tdx_net_pick, set_tdx_net_pick) = signal(String::new());

    let (analysis, set_analysis) = signal::<Option<Value>>(None);
    let (err, set_err) = signal::<Option<String>>(None);
    // W222：板块首字母联想（对齐原版 selectbox 的「名称（代码） · PY」）
    let (sec_q, set_sec_q) = signal(String::new());
    let (sec_items, set_sec_items) = signal::<Vec<Value>>(Vec::new());
    let (show_sec, set_show_sec) = signal(false);
    // W223：板块成分股扫描快捷入口（对齐原版板块页两个按钮）
    let (scan_msg, set_scan_msg) = signal(String::new());
    let (scan_busy, set_scan_busy) = signal(false);
    let (top10_rows, set_top10_rows) = signal::<Vec<Value>>(Vec::new());
    let (show_top10, set_show_top10) = signal(false);

    // W539：板块钻取页主清单切通达信经典 56 行业（口径同日报/强度表），
    // 不再用同花顺 /api/sectors?kind=industry。
    let load_sectors = move || {
        set_err.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_json("/api/sector/tdx/list").await {
                Ok(v) => set_sectors.set(arr_of(&v, "items")),
                Err(e) => set_err.set(Some(e)),
            }
        });
    };
    // 初始化即加载（原版需手点"刷新板块"，体验不佳）。
    load_sectors();

    // P1-b：板块强度表点板块跳转过来时自动钻取
    {
        let goto = use_context::<AppCtx>().map(|x| x.goto_sector);
        create_effect(move |_| {
            let c = goto.map(|g| g.get()).unwrap_or_default();
            if c.is_empty() { return; }
            set_selected.set(c.clone());
            set_analysis.set(None);
            wasm_bindgen_futures::spawn_local(async move {
                let sc = format!("/api/sector/stats?code={}", urlencode(&c));
                let ss = format!("/api/sector/stocks?code={}", urlencode(&c));
                let sa = format!("/api/sector/analysis?code={}&n=300", urlencode(&c));
                if let Ok(v) = fetch_json(&sc).await { set_stats.set(v.get("stats").cloned().unwrap_or(Value::Null)); }
                if let Ok(v) = fetch_json(&ss).await { set_stocks.set(arr_of(&v, "items")); }
                match fetch_json(&sa).await {
                    Ok(v) => set_analysis.set(v.get("data").cloned()),
                    Err(e) => set_err.set(Some(e)),
                }
            });
        });
    }
    let on_select = move |code: String| {
        let c = code.clone();
        set_selected.set(code);
        set_analysis.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let sc = format!("/api/sector/stats?code={}", urlencode(&c));
            let ss = format!("/api/sector/stocks?code={}", urlencode(&c));
            let sa = format!("/api/sector/analysis?code={}&n=300", urlencode(&c));
            if let Ok(v) = fetch_json(&sc).await { set_stats.set(v.get("stats").cloned().unwrap_or(Value::Null)); }
            if let Ok(v) = fetch_json(&ss).await { set_stocks.set(arr_of(&v, "items")); }
            match fetch_json(&sa).await {
                Ok(v) => set_analysis.set(v.get("data").cloned()),
                Err(e) => set_err.set(Some(e)),
            }
        });
    };

    let on_sec_input = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        set_sec_q.set(v.clone());
        if v.trim().is_empty() {
            set_sec_items.set(Vec::new());
            set_show_sec.set(false);
            return;
        }
        set_show_sec.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/sector/search?kind=tdx&limit=12&q={}", urlencode(v.trim()));
            if let Ok(res) = fetch_json(&url).await {
                set_sec_items.set(arr_of(&res, "items"));
            }
        });
    };

    // W223：Top10 同步扫描（对齐原版「分析板块成分股 Top10」）
    let on_top10 = {
        move |_| {
            let code = selected.get();
            if code.is_empty() { return; }
            if scan_busy.get() { return; }
            set_scan_busy.set(true);
            set_scan_msg.set("正在扫描前 10 只成分股…".to_string());
            // 板块名称：优先从已加载列表按 code 找，回退到 code 本身。
            let name = sectors.get().into_iter()
                .find(|s| jstr(s, "sector_code") == code)
                .map(|s| jstr(&s, "sector_name"))
                .unwrap_or_else(|| code.clone());
            let code2 = code.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let body = serde_json::json!({"code": code2, "name": name});
                match fetch_post("/api/sector/scan/top10", &body).await {
                    Ok(v) => {
                        let n = (v.get("n").and_then(|x| x.as_f64()).unwrap_or(0.0)) as usize;
                        if v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false) {
                            set_top10_rows.set(arr_of(&v, "rows"));
                            set_show_top10.set(true);
                            set_scan_msg.set(format!("扫描完成：{} 只成分股", n));
                        } else {
                            let e = jstr(&v, "error");
                            set_scan_msg.set(format!("扫描未出结果：{}", if e.is_empty() { "无成分股".into() } else { e }));
                        }
                    }
                    Err(e) => set_scan_msg.set(format!("扫描失败: {}", e)),
                }
                set_scan_busy.set(false);
            });
        }
    };
    // W223：后台扫描全部成分股（对齐原版「🚀 后台扫描全部成分股」）
    let on_bg = {
        move |_| {
            let code = selected.get();
            if code.is_empty() { return; }
            if scan_busy.get() { return; }
            set_scan_busy.set(true);
            set_scan_msg.set("正在启动后台扫描…".to_string());
            let name = sectors.get().into_iter()
                .find(|s| jstr(s, "sector_code") == code)
                .map(|s| jstr(&s, "sector_name"))
                .unwrap_or_else(|| code.clone());
            let code2 = code.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let body = serde_json::json!({"code": code2, "name": name});
                match fetch_post("/api/sector/scan/bg", &body).await {
                    Ok(v) => {
                        let tid = jstr(&v, "task_id");
                        set_scan_msg.set(format!("已启动后台扫描 {}（进度见扫描页任务台账）", tid));
                    }
                    Err(e) => set_scan_msg.set(format!("启动失败: {}", e)),
                }
                set_scan_busy.set(false);
            });
        }
    };

    // W263：加载网络板块清单 + 点选成分股
    let load_tdx_net = {
        let kind_sig = tdx_net_kind;
        move || {
            let k = kind_sig.get();
            wasm_bindgen_futures::spawn_local(async move {
                let url = format!("/api/tdx/sectors?kind={}", urlencode(&k));
                if let Ok(v) = fetch_json(&url).await {
                    set_tdx_net_sectors.set(arr_of(&v, "items"));
                }
            });
        }
    };
    let pick_tdx_net = move |code: String| {
        set_tdx_net_pick.set(code.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/tdx/sector/stocks?sector={}", urlencode(&code));
            if let Ok(v) = fetch_json(&url).await {
                set_tdx_net_members.set(arr_of(&v, "items"));
            }
        });
    };
    load_tdx_net();

    view! {
        <section class="card">
            <details open>
                <summary data-w263="tdx_net_view_marker"><strong>"通达信网络板块（injoyai/tdx 网络直取，非 tdx_local）"</strong></summary>
                <p class="muted">"来源: 通达信服务器协议 · " {move || tdx_net_sectors.get().len()} " 个板块 · 点击板块看成分股（880 指数码，代码体系不跨用）"</p>
                <div>
                    <button on:click=move |_| { set_tdx_net_kind.set("industry".into()); load_tdx_net(); }>"行业板块"</button>
                    <button on:click=move |_| { set_tdx_net_kind.set("concept".into()); load_tdx_net(); }>"概念板块"</button>
                </div>
                <div class="chip-list">
                    {move || tdx_net_sectors.get().into_iter().map(|x| {
                        let code = jstr(&x, "sector_code");
                        let label = format!("{}（{}）· {}只", jstr(&x, "sector_name"), code, jf64(&x, "n_stocks") as i64);
                        let c = code.clone();
                        view! { <button class="chip" on:click=move |_| pick_tdx_net(c.clone())>{label}</button> }
                    }).collect::<Vec<_>>()}
                </div>
                {move || if tdx_net_pick.get().is_empty() {
                    view! { <p class="muted">"点击上方通达信板块查看网络成分股。"</p> }.into_any()
                } else {
                    let pick = tdx_net_pick.get();
                    view! { <div>
                        <p>"成分股（来源 injoyai_tdx）: " {pick.clone()} " · " {tdx_net_members.get().len()} " 只"</p>
                        <div class="chip-list">
                            {tdx_net_members.get().into_iter().map(|m| {
                                let label = format!("{} {}", jstr(&m, "stock_code"), jstr(&m, "tdx_hy"));
                                view! { <span class="chip">{label}</span> }
                            }).collect::<Vec<_>>()}
                        </div>
                    </div> }.into_any()
                }}
            </details>
        </section>

        <section class="card">
            <h2>"行业板块清单（通达信经典行业 56 个，口径同日报「行业板块」）"</h2>
            <button on:click=move |_| load_sectors()>"刷新板块"</button>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            <p class="muted">"共 " {move || sectors.get().len()} " 个通达信行业（tdx_880xxx；点击看成分股与研判，支持首字母，如 ny/ls）"</p>
            <div class="search-box">
                <input type="text" placeholder="板块名称 / 代码 / 首字母，如 yd、bd、881" prop:value=sec_q
                    on:input=on_sec_input />
                {move || if show_sec.get() && !sec_items.get().is_empty() {
                    Some(view! { <div class="suggest-list">
                        {sec_items.get().into_iter().map(|s| {
                            let name = jstr(&s, "sector_name");
                            let code = jstr(&s, "sector_code");
                            let py = jstr(&s, "initials");
                            let label = format!("{}（{}） · {}", name, code, py);
                            let pick = on_select;
                            view! { <button class="suggest-item" on:click=move |_| {
                                set_show_sec.set(false);
                                pick(code.clone());
                            }>{label}</button> }
                        }).collect::<Vec<_>>()}
                    </div> })
                } else { None }}
            </div>
            <div class="sector-list">
                {move || sectors.get().into_iter().map(|s| {
                    let code = jstr(&s, "sector_code");
                    let sel = selected.get() == code;
                    let label = format!("{} · {}", jstr(&s, "sector_name"), jstr(&s, "parent_type"));
                    let c = code.clone();
                    view! { <button class=if sel { "chip sel" } else { "chip" }
                        on:click=move |_| on_select(c.clone())>{label}</button> }
                }).collect::<Vec<_>>()}
            </div>
            {move || if selected.get().is_empty() {
                view! { <p class="muted">"点击上方板块查看成分股与实时分析。"</p> }.into_any()
            } else {
                view! {
                    <div>
                        <p>"当前: " {selected.get()} "  成分股 " {jf64(&stats.get(), "n_stocks") as i64}
                           "  最新K线 " {jstr(&stats.get(), "last_date")}</p>
                        <div class="chip-list">
                            <button prop:disabled=scan_busy
                                on:click=on_top10>"📊 分析板块成分股 Top10"</button>
                            <button prop:disabled=scan_busy
                                on:click=on_bg>"🚀 后台扫描全部成分股"</button>
                        </div>
                        {move || if scan_msg.get().is_empty() { None }
                            else { Some(view! { <p class="muted">{scan_msg.get()}</p> })}}
                        {move || if show_top10.get() && !top10_rows.get().is_empty() {
                            Some(view! { <div class="table-wrap">
                                <h3>"板块成分股 Top10 扫描结果（按分降序，点名称进个股完整明细）"</h3>
                                <table class="grid">
                                    <tr><th>代码</th><th>名称</th><th>得分</th><th>建议</th></tr>
                                    {top10_rows.get().into_iter().map(|r| {
                                        let sc = market_code(&jstr(&r, "symbol"));
                                        let sc2 = sc.clone();
                                        let nm = jstr(&r, "name");
                                        let score = jf64(&r, "score");
                                        let sugg = jstr(&r, "advice");
                                        view! { <tr>
                                            <td>{sc}</td>
                                            <td><button class="name-link" on:click=move |_| {
                                                if let Some(cx) = use_context::<AppCtx>() {
                                                    cx.goto_stock.set(sc2.clone());
                                                    cx.set_tab.set(Tab::StockDetail);
                                                }
                                            }>{nm}</button></td>
                                            <td>{format!("{:.1}", score)}</td>
                                            <td>{sugg}</td>
                                        </tr> }
                                    }).collect::<Vec<_>>()}
                                </table>
                            </div> })
                        } else { None }}
                        {move || match analysis.get() {
                            Some(v) => view! { <AnalysisView data=v/> }.into_any(),
                            None => view! { <p class="muted">"分析中…"</p> }.into_any(),
                        }}
                        <h3>"成分股（" {move || stocks.get().len()} " 只，点名称进个股完整明细）"</h3>
                        <div class="table-wrap">
                        <table class="grid">
                            <tr><th>代码</th><th>名称</th></tr>
                        {move || stocks.get().into_iter().map(|s| {
                            let sc = jstr(&s, "stock_code");
                            let sc2 = sc.clone();
                            let nm = jstr(&s, "code_name");
                            view! { <tr>
                                <td>{sc}</td>
                                <td><button class="name-link" on:click=move |_| {
                                    if let Some(cx) = use_context::<AppCtx>() {
                                        cx.goto_stock.set(sc2.clone());
                                        cx.set_tab.set(Tab::StockDetail);
                                    }
                                }>{nm}</button></td>
                            </tr> }
                        }).collect::<Vec<_>>()}
                        </table>
                        </div>
                    </div>
                }.into_any()
            }}
        </section>
    }
}

// ===========================================================================
// W219：自选股管理（导出/导入/板块同步/持仓/增删）—— 对齐原版网页 stock.py
// 写入口 + W204 CLI watchlist 子命令。导出走 Blob 下载；导入走文本框粘贴
// （覆盖 CLI import 全部格式，入口从文件上传改为粘贴，能力无损）。
// ===========================================================================

/// 用 Blob + <a download> 触发浏览器下载。
fn download_text(filename: &str, text: &str, mime: &str) {
    use wasm_bindgen::JsValue;
    let arr = js_sys::Array::new();
    arr.push(&JsValue::from_str(text));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type(mime);
    if let Ok(blob) = web_sys::Blob::new_with_str_sequence_and_options(&arr, &opts) {
        if let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) {
            if let Some(doc) = web_sys::window().and_then(|w| w.document()) {
                if let Ok(a) = doc.create_element("a") {
                    let _ = a.set_attribute("href", &url);
                    let _ = a.set_attribute("download", filename);
                    if let Some(el) = a.dyn_into::<web_sys::HtmlAnchorElement>().ok() {
                        el.click();
                    }
                }
            }
            let _ = web_sys::Url::revoke_object_url(&url);
        }
    }
}

/// W558：读取 <input type=file> 选中的本地文件文本，回调 (filename, content)。
/// FileReader 异步 onload 通过 Closure 转成 Rust 闭包；只取第一个文件。
fn read_local_file(file: web_sys::File, on_done: impl FnOnce(String, String) + 'static) {
    use wasm_bindgen::closure::Closure;
    let reader = match web_sys::FileReader::new() { Ok(r) => r, Err(_) => return };
    let name = file.name();
    let reader2 = reader.clone();
    let on_load = Closure::once(move |_: web_sys::ProgressEvent| {
        let text = reader2.result().ok().and_then(|v| v.as_string()).unwrap_or_default();
        on_done(name, text);
    });
    reader.set_onload(Some(on_load.as_ref().unchecked_ref()));
    // 用 read_as_text 读 UTF-8 文本（通达信 zxg.blk / CSV / JSON 均为文本）。
    let _ = reader.read_as_text(&file);
    on_load.forget(); // 一次性读取，回调持有 reader 引用；forget 后由 GC 回收，避免悬垂。
}

#[component]
fn WatchlistOpsView() -> impl IntoView {
    let (ov, set_ov) = signal::<Value>(Value::Null);
    let (msg, set_msg) = signal::<String>(String::new());
    let (busy, set_busy) = signal::<bool>(false);
    // 导入表单
    let (imp_fmt, set_imp_fmt) = signal::<String>("auto".to_string());
    let (imp_mode, set_imp_mode) = signal::<String>("merge".to_string());
    let (imp_text, set_imp_text) = signal::<String>(String::new());
    // 新增/移除
    let (add_code, set_add_code) = signal::<String>(String::new());
    let (add_name, set_add_name) = signal::<String>(String::new());
    let (del_code, set_del_code) = signal::<String>(String::new());
    // W222：添加自选支持首字母联想（对齐原版「添加自选股」输入框）
    let (pick_q, set_pick_q) = signal(String::new());
    let (pick_items, set_pick_items) = signal::<Vec<Value>>(Vec::new());
    let (show_pick, set_show_pick) = signal(false);
    // 板块选择
    let (sel_boards, set_sel_boards) = signal::<Vec<String>>(Vec::new());

    let reload = move || {
        let s = set_msg.clone();
        let b = set_busy.clone();
        let o = set_ov.clone();
        wasm_bindgen_futures::spawn_local(async move {
            b.set(true);
            match fetch_json("/api/watchlist/overview").await {
                // W569：overview() 外层为 {ok,data:{...}}，下游按平铺字段读取，
                // 这里先解包 data（兼容旧版平铺），否则板块/自选数恒为 0、勾选列表为空。
                Ok(v) => {
                    let d = v.get("data").cloned().unwrap_or_else(|| v.clone());
                    o.set(d); s.set("已加载".into());
                },
                Err(e) => s.set(format!("加载失败: {}", e)),
            }
            b.set(false);
        });
    };
    reload();

    let on_export = move |fmt: &'static str| {
        let s = set_msg.clone();
        let b = set_busy.clone();
        wasm_bindgen_futures::spawn_local(async move {
            b.set(true);
            let url = format!("/api/watchlist/export?fmt={}", fmt);
            match fetch_json(&url).await {
                Ok(v) => {
                    let text = v.get("data").and_then(|d| d.get("text")).and_then(|x| x.as_str()).unwrap_or("").to_string();
                    let ext = if fmt == "tdx" { "blk" } else if fmt == "ths" { "txt" } else { fmt };
                    let mime = if fmt == "json" { "application/json" } else if fmt == "csv" { "text/csv" } else { "text/plain" };
                    download_text(&format!("watchlist.{}", ext), &text, mime);
                    s.set(format!("已导出 {}（{} 字符）", fmt, text.len()));
                },
                Err(e) => s.set(format!("导出失败: {}", e)),
            }
            b.set(false);
        });
    };

    let do_post = move |url: &'static str, body: Value, okmsg: String| {
        let s = set_msg.clone();
        let b = set_busy.clone();
        let r = reload.clone();
        wasm_bindgen_futures::spawn_local(async move {
            b.set(true);
            match fetch_post(url, &body).await {
                Ok(v) => {
                    if v.get("ok").and_then(|x| x.as_bool()) == Some(false) {
                        let e = v.get("error").and_then(|x| x.as_str()).unwrap_or("业务失败");
                        s.set(format!("失败: {}", e));
                    } else {
                        s.set(okmsg);
                        r();
                    }
                },
                Err(e) => s.set(format!("失败: {}", e)),
            }
            b.set(false);
        });
    };

    // W558：<input type=file> 选中本地文件 → FileReader 读文本填入 imp_text，
    // 同时按扩展名自动设置格式（.json/.csv/.txt/.blk），用户仍可手动改格式与方式。
    let on_file_selected = move |ev: leptos::ev::Event| {
        let input = event_target::<web_sys::HtmlInputElement>(&ev);
        let file = match input.files().and_then(|fl| fl.get(0)) {
            Some(f) => f,
            None => return,
        };
        let sfmt = set_imp_fmt.clone();
        let stext = set_imp_text.clone();
        let smsg = set_msg.clone();
        read_local_file(file, move |name, text| {
            if text.is_empty() {
                smsg.set(format!("文件 {} 读取为空或编码不支持", name));
                return;
            }
            let low = name.to_ascii_lowercase();
            let guessed = if low.ends_with(".json") { "json" }
                else if low.ends_with(".csv") { "csv" }
                else if low.ends_with(".blk") || low.ends_with(".ebk") { "tdx" }
                else { "txt" };
            sfmt.set(guessed.to_string());
            stext.set(text);
            smsg.set(format!("已读取本地文件 {}（格式自动设为 {}），点「确认导入」执行", name, guessed));
        });
    };

    let on_import = move |_| {
        let fmt = imp_fmt.get(); let mode = imp_mode.get(); let text = imp_text.get();
        if text.trim().is_empty() { set_msg.set("请先粘贴导入内容或选择本地文件".into()); return; }
        do_post("/api/watchlist/import",
            serde_json::json!({"fmt": fmt, "mode": mode, "text": text}),
            "导入完成".into());
    };
    let on_import_tdx = move |_| {
        do_post("/api/watchlist/import-tdx", serde_json::json!({}), "已从通达信 zxg.blk 导入".into());
    };
    let on_sync = move |_| {
        let boards = sel_boards.get();
        // W569：未勾选任何板块时不再默认全量同步（误把全部成分股加入自选），前端先拦截提示。
        if boards.is_empty() {
            set_msg.set("请先在下方勾选要同步的板块（可多选）。若确需同步全部，请勾选「同步全部板块」。未做改动。".into());
            return;
        }
        let bj = serde_json::to_value(&boards).unwrap_or(Value::Null);
        do_post("/api/watchlist/sync-boards",
            serde_json::json!({"boards": bj, "force_full": false, "dry_run": false}),
            "板块同步完成".into());
    };
    // W569：显式「同步全部」入口，带确认才走 force_full（后端仅在 force_full=true 时允许全量）。
    let on_sync_all = move |_| {
        do_post("/api/watchlist/sync-boards",
            serde_json::json!({"boards": Value::Null, "force_full": true, "dry_run": false}),
            "已同步全部板块".into());
    };
    // W569：勾选/取消勾选板块。
    let on_toggle_board = move |name: String| {
        set_sel_boards.update(|v| {
            if let Some(i) = v.iter().position(|x| x == &name) { v.remove(i); }
            else { v.push(name); }
        });
    };
    let on_clear_boards = move |_| { set_sel_boards.set(Vec::new()); };
    let on_refresh = move |_| {
        do_post("/api/watchlist/refresh-board-names", serde_json::json!({}), "板块名已刷新".into());
    };
    let on_add = move |_| {
        let code = add_code.get(); let name = add_name.get();
        if code.trim().is_empty() { set_msg.set("请填代码".into()); return; }
        do_post("/api/watchlist/add",
            serde_json::json!({"code": code, "name": name, "source": "manual"}),
            "已加入自选".into());
    };
    let on_remove = move |_| {
        let code = del_code.get();
        if code.trim().is_empty() { set_msg.set("请填代码".into()); return; }
        do_post("/api/watchlist/remove", serde_json::json!({"code": code}), "已移出自选".into());
    };
    let on_pick_input = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        set_pick_q.set(v.clone());
        if v.trim().is_empty() {
            set_pick_items.set(Vec::new());
            set_show_pick.set(false);
            return;
        }
        set_show_pick.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/stock/search?q={}&limit=8", urlencode(v.trim()));
            if let Ok(res) = fetch_json(&url).await {
                set_pick_items.set(arr_of(&res, "items"));
            }
        });
    };

    view! {
        <section class="card wl-ops">
            <h2>"🗂️ 自选股管理（通达信同步 / 导入导出）"</h2>
            <p class="muted">{move || msg.get()}</p>
            <div class="wl-ops-grid">
                <div class="wl-op-block">
                    <h3>"⬇ 导出"</h3>
                    <div class="cfg-actions">
                        <button on:click=move |_| on_export("json")>"JSON"</button>
                        <button on:click=move |_| on_export("csv")>"CSV"</button>
                        <button on:click=move |_| on_export("txt")>"TXT"</button>
                        <button on:click=move |_| on_export("ths")>"同花顺"</button>
                        <button on:click=move |_| on_export("tdx")>"通达信"</button>
                    </div>
                </div>
                <div class="wl-op-block">
                    <h3>"⬆ 导入（粘贴内容 / 选择本地文件）"</h3>
                    <div class="cfg-actions">
                        <label class="file-pick">"本地文件 " <input type="file" accept=".json,.csv,.txt,.blk,.ebk,text/*" on:change=on_file_selected /></label>
                    </div>
                    <div class="cfg-actions">
                        <label>"格式 " <select on:change=move |ev| set_imp_fmt.set(event_target_value(&ev))>
                            <option value="auto">"自动识别"</option>
                            <option value="json">"JSON"</option>
                            <option value="csv">"CSV"</option>
                            <option value="txt">"TXT 代码"</option>
                            <option value="ths">"同花顺"</option>
                            <option value="tdx">"通达信"</option>
                        </select></label>
                        <label>"方式 " <select on:change=move |ev| set_imp_mode.set(event_target_value(&ev))>
                            <option value="merge">"合并去重"</option>
                            <option value="replace">"覆盖全部"</option>
                        </select></label>
                    </div>
                    <textarea rows="4" placeholder="粘贴代码/JSON/CSV 内容…，或点上方选择本地文件自动填入…" prop:value=move || imp_text.get()
                        on:input=move |ev| set_imp_text.set(event_target_value(&ev))></textarea>
                    <div class="cfg-actions">
                        <button class="primary" on:click=on_import>"确认导入"</button>
                        <button on:click=on_import_tdx>"从通达信 zxg.blk 导入"</button>
                    </div>
                </div>
                <div class="wl-op-block">
                    <h3>"🔄 通达信板块同步"</h3>
                    <p class="muted">"先勾选下方要同步的板块，再点「同步所选板块」。未勾选时不会改动自选股。"</p>
                    <div class="cfg-actions">
                        <button class="primary" on:click=on_sync>"同步所选板块"</button>
                        <button on:click=on_sync_all>"同步全部板块（谨慎）"</button>
                        <button on:click=on_refresh>"刷新板块名"</button>
                        <button on:click=on_clear_boards>"清空勾选"</button>
                    </div>
                    <p class="muted">
                        {move || {
                            let o = ov.get();
                            let avail = arr_of(&o, "available_tdx_boards");
                            let synced = arr_of(&o, "synced_boards");
                            let picked = sel_boards.get().len();
                            format!("可用板块 {} 个 / 已同步 {} 个 / 已勾选 {} 个 / 自选 {} 只 / 持仓 {} 只",
                                avail.len(), synced.len(), picked,
                                jf64(&o, "watchlist_total") as i64, jf64(&o, "held_total") as i64)
                        }}
                    </p>
                    <div class="board-pick-list" style="max-height:220px;overflow:auto;border:1px solid #ddd;border-radius:6px;padding:6px;display:flex;flex-wrap:wrap;gap:4px 10px;">
                        {move || {
                            let o = ov.get();
                            let avail = arr_of(&o, "available_tdx_boards");
                            avail.into_iter().map(|b| {
                                let name = b.as_str().unwrap_or("").to_string();
                                let label = name.clone();
                                let label_for_change = name.clone();
                                let toggle = on_toggle_board.clone();
                                let sel = sel_boards.get();
                                view! { <label style="display:inline-flex;align-items:center;gap:3px;white-space:nowrap;">
                                    <input type="checkbox" prop:checked=sel.contains(&name)
                                        on:change=move |_| toggle(label_for_change.clone()) />
                                    {label}
                                </label> }
                            }).collect::<Vec<_>>()
                        }}
                    </div>
                </div>
                <div class="wl-op-block">
                    <h3>"✏️ 增删自选"</h3>
                    <div class="search-box">
                        <input type="text" placeholder="代码 / 名称 / 首字母，如 gzmt" prop:value=pick_q
                            on:input=on_pick_input />
                        {move || if show_pick.get() && !pick_items.get().is_empty() {
                            Some(view! { <div class="suggest-list">
                                {pick_items.get().into_iter().map(|s| {
                                    let nm = jstr(&s, "name");
                                    let cd = jstr(&s, "code");
                                    let py = jstr(&s, "initials");
                                    let label = format!("{}（{}） · {}", nm, cd, py);
                                    view! { <button class="suggest-item" on:click=move |_| {
                                        set_show_pick.set(false);
                                        set_add_code.set(market_code(&cd));
                                        set_add_name.set(nm.clone());
                                    }>{label}</button> }
                                }).collect::<Vec<_>>()}
                            </div> })
                        } else { None }}
                    </div>
                    <div class="cfg-actions">
                        <input type="text" placeholder="代码 如 600519.SH" prop:value=move || add_code.get()
                            on:input=move |ev| set_add_code.set(event_target_value(&ev)) />
                        <input type="text" placeholder="名称(可选)" prop:value=move || add_name.get()
                            on:input=move |ev| set_add_name.set(event_target_value(&ev)) />
                        <button on:click=on_add>"加入"</button>
                    </div>
                    <div class="cfg-actions">
                        <input type="text" placeholder="移出的代码" prop:value=move || del_code.get()
                            on:input=move |ev| set_del_code.set(event_target_value(&ev)) />
                        <button class="danger" on:click=on_remove>"移出"</button>
                    </div>
                </div>
            </div>
            <button on:click=move |_| reload()>"🔄 刷新概览"</button>
        </section>
    }
}

// ===========================================================================
// 自选（M3b）
// ===========================================================================
#[component]
fn WatchView() -> impl IntoView {
    let (rules, set_rules) = signal::<Vec<Value>>(Vec::new());
    let (detail, set_detail) = signal::<Value>(Value::Null);
    let (active, set_active) = signal::<i64>(0);
    let (err, set_err) = signal::<Option<String>>(None);

    let load_rules = move || {
        set_err.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_json("/api/watch/rules").await {
                Ok(v) => set_rules.set(arr_of(&v, "items")),
                Err(e) => set_err.set(Some(e)),
            }
        });
    };
    let on_rule = move |id: i64| {
        set_active.set(id);
        wasm_bindgen_futures::spawn_local(async move {
            let url = format!("/api/watch/detail?id={}", id);
            match fetch_json(&url).await {
                Ok(v) => set_detail.set(v),
                Err(e) => set_err.set(Some(e)),
            }
        });
    };
    load_rules();

    view! {
        <section class="card">
            <h2>"自选规则"</h2>
            <button on:click=move |_| load_rules()>"刷新规则"</button>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            <div class="table-wrap">
            <table class="grid">
                <tr><th>ID</th><th>标的</th><th>名称</th><th>逻辑</th><th>理由</th><th>命中</th><th>条件</th><th>目标</th></tr>
                {move || rules.get().into_iter().map(|r| {
                    let id = jf64(&r, "id") as i64;
                    view! { <tr on:click=move |_| on_rule(id)>
                        <td>{id.to_string()}</td>
                        <td>{jstr(&r, "symbol")}</td>
                        <td>{jstr(&r, "name")}</td>
                        <td>{jstr(&r, "logic")}</td>
                        <td>{jstr(&r, "reason")}</td>
                        <td>{jf64(&r, "hit_count") as i64}</td>
                        <td>{jf64(&r, "n_cond") as i64}</td>
                        <td>{jf64(&r, "n_target") as i64}</td>
                    </tr> }
                }).collect::<Vec<_>>()}
            </table>
            </div>
            {move || if active.get() > 0 {
                let d = detail.get();
                let conds = arr_of(&d, "conditions");
                let targets = arr_of(&d, "targets");
                view! {
                    <div class="detail">
                        <h3>"规则 #" {active.get()} " 详情"</h3>
                        <p><strong>"条件 (" {conds.len()} "):"</strong></p>
                        <div class="table-wrap"><table class="grid">
                            <tr><th>指标</th><th>周期</th><th>N</th><th>算子</th><th>阈值</th><th>备注</th></tr>
                            {conds.into_iter().map(|c| view! { <tr>
                                <td>{jstr(&c, "metric")}</td><td>{jstr(&c, "period")}</td>
                                <td>{jf64(&c, "n") as i64}</td><td>{jstr(&c, "op")}</td>
                                <td>{jf64(&c, "threshold")}</td><td>{jstr(&c, "note")}</td>
                            </tr> }).collect::<Vec<_>>()}
                        </table></div>
                        <p><strong>"标的 (" {targets.len()} "):"</strong></p>
                        <div class="table-wrap"><table class="grid">
                            <tr><th>代码</th><th>名称</th><th>类型</th></tr>
                            {targets.into_iter().take(60).map(|t| {
                                let sym = jstr(&t, "symbol");
                                let sym2 = sym.clone();
                                view! { <tr>
                                <td>{sym}</td>
                                <td><button class="name-link" on:click=move |_| {
                                    if let Some(cx) = use_context::<AppCtx>() {
                                        cx.goto_stock.set(sym2.clone());
                                        cx.set_tab.set(Tab::StockDetail);
                                    }
                                }>{jstr(&t, "name")}</button></td>
                                <td>{jstr(&t, "sec_type")}</td>
                            </tr> } }).collect::<Vec<_>>()}
                        </table></div>
                    </div>
                }.into_any()
            } else {
                view! { <p class="muted">"点击表格中的规则查看详情。"</p> }.into_any()
            }}
        </section>
    }
}

// ===========================================================================
// 个股详情（M3b）
// ===========================================================================
#[component]
fn StockView() -> impl IntoView {
    let (code, set_code) = signal::<String>(String::new());
    let (detail, set_detail) = signal::<Option<Value>>(None);
    let (err, set_err) = signal::<Option<String>>(None);
    // P0-1 首字母联想：输入即搜，下拉候选，点选填入并查询
    let (suggests, set_suggests) = signal::<Vec<Value>>(Vec::new());
    let (show_suggest, set_show_suggest) = signal(false);
    // W227：标的类型 + 实时技术分析（个股/指数/板块统一分析入口）
    let (kind, set_kind) = signal(String::from("stock"));
    let (analysis, set_analysis) = signal::<Option<Value>>(None);
    let (ana_loading, set_ana_loading) = signal(false);

    // W227：代码类型识别。板块=6位数字(可带.TI后缀)；指数=sh./sz. + 0/3/9 开头指数段；
    // 其余按个股。与后端 indices/sectors 口径对齐。
    // W227：统一查询——按类型抓技术分析（板块走 /api/sector/analysis，其余走 /api/analysis）
    let fetch_analysis = move |c: String, k: String| {
        set_analysis.set(None);
        set_ana_loading.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            let url = if k == "sector" {
                format!("/api/sector/analysis?code={}&n=300", urlencode(&c))
            } else {
                format!("/api/analysis?code={}&bars=300", urlencode(&c))
            };
            match fetch_json(&url).await {
                Ok(v) => set_analysis.set(v.get("data").cloned()),
                Err(_) => set_analysis.set(None),
            }
            set_ana_loading.set(false);
        });
    };

    let do_query = move |c: String| {
        if c.is_empty() { return; }
        set_err.set(None);
        set_detail.set(None);
        set_code.set(c.clone());
        set_show_suggest.set(false);
        let k = detect_kind(&c).to_string();
        set_kind.set(k.clone());
        let fa = fetch_analysis.clone();
        fa(c.clone(), k.clone());
        wasm_bindgen_futures::spawn_local(async move {
            // 个股走财务详情；指数/板块无财务表，仅技术分析
            if k == "stock" {
                let url = format!("/api/stock/detail?code={}", urlencode(&c));
                match fetch_json(&url).await {
                    Ok(v) => set_detail.set(Some(v)),
                    Err(e) => set_err.set(Some(e)),
                }
            }
        });
    };
    // P0-2：从扫描表点名称跳转过来时，goto_stock 变化 → 自动查询
    let on_query = {
        let f = do_query;
        move |_| f(code.get())
    };
    {
        let goto = use_context::<AppCtx>().map(|x| x.goto_stock);
        let fa = fetch_analysis.clone();
        create_effect(move |_| {
            let c = goto.map(|g| g.get()).unwrap_or_default();
            if c.is_empty() { return; }
            set_err.set(None);
            set_detail.set(None);
            set_code.set(c.clone());
            set_show_suggest.set(false);
            let k = detect_kind(&c).to_string();
            set_kind.set(k.clone());
            fa(c.clone(), k.clone());
            let cc = c.clone();
            wasm_bindgen_futures::spawn_local(async move {
                // W568：指数/ETF 也拉 detail 以展示 30/60 分钟 MACD（同个股处理）。
                // 财务/行业表对指数无数据，后端返回空对象，展示区已做空值兜底。
                if k == "stock" || k == "index" || k == "etf" {
                    let url = format!("/api/stock/detail?code={}", urlencode(&cc));
                    match fetch_json(&url).await {
                        Ok(v) => set_detail.set(Some(v)),
                        Err(e) => set_err.set(Some(e)),
                    }
                }
            });
        });
    }
    let on_input = move |ev: leptos::ev::Event| {
        let v = event_target_value(&ev);
        set_code.set(v.clone());
        if v.trim().is_empty() {
            set_suggests.set(Vec::new());
            set_show_suggest.set(false);
            return;
        }
        set_show_suggest.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            // W227：统一搜索（个股+指数+板块），对齐原版全标的联想
            let url = format!("/api/search/all?q={}&limit=10", urlencode(v.trim()));
            if let Ok(res) = fetch_json(&url).await {
                set_suggests.set(arr_of(&res, "items"));
            }
        });
    };
    view! {
        <section class="card">
            <h2>"标的分析（个股 / 大盘指数 / 板块）"</h2>
            <p class="muted">"支持个股、大盘指数、行业板块统一分析；拼音首字母联想：gzmt 找贵州茅台、hs300 找沪深300、yx 找银行板块"</p>
            <div class="search-box">
                <input type="text" placeholder="代码 / 名称 / 首字母，如 600519、sh.000001、881155.TI、gzmt"
                    prop:value=code on:input=on_input />
                <button on:click=on_query>"查询"</button>
                {move || if show_suggest.get() && !suggests.get().is_empty() {
                    let pick = do_query;
                    Some(view! { <div class="suggest-list">
                        {suggests.get().into_iter().map(|s| {
                            let nm = jstr(&s, "name");
                            let cd = jstr(&s, "code");
                            let kd = jstr(&s, "kind");
                            let tag = match kd.as_str() {
                                "index" => "指数", "sector" => "板块", "etf" => "ETF", _ => "股票",
                            };
                            let label = format!("[{}] {}（{}） · {}", tag, nm, cd, jstr(&s, "initials"));
                            let f = pick;
                            view! { <button class="suggest-item" on:click=move |_| f(cd.clone())>{label}</button> }
                        }).collect_view()}
                    </div> })
                } else { None }}
            </div>
            {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
            // W227：三类标的统一技术分析展示（个股/指数/板块同源 analyze_daily 口径）
            {move || if !code.get().is_empty() {
                let kd = kind.get();
                let tag = match kd.as_str() { "index" => "大盘指数", "sector" => "行业板块", "etf" => "ETF", _ => "个股" };
                Some(view! { <div class="analysis-box">
                    <h3>{format!("实时技术分析（{}）", tag)}</h3>
                    {move || if ana_loading.get() {
                        view! { <p class="muted">"计算中…"</p> }.into_any()
                    } else {
                        match analysis.get() {
                            Some(v) => view! { <AnalysisView data=v/> }.into_any(),
                            None => view! { <p class="muted">"该标的暂无技术分析数据（K 线不足或代码未识别）。"</p> }.into_any(),
                        }
                    }}
                </div> })
            } else { None }}
            {move || match detail.get() {
                Some(v) => {
                    let fin = v.get("financial").cloned().unwrap_or(Value::Null);
                    let ind = v.get("industry").cloned().unwrap_or(Value::Null);
                    let secs = arr_of(&v, "sectors");
                    // W225：主行业取 is_primary=1 的板块（一级行业板块），不用 industry.industry（地域/概念口径）
                    let primary_sector = secs.iter().find(|s| jf64(s, "is_primary") >= 1.0).cloned().unwrap_or(Value::Null);
                    let primary_name = if jstr(&primary_sector, "sector_name").is_empty() {
                        jstr(&ind, "industry")  // 兜底：无板块关系时沿用原行业字段
                    } else { jstr(&primary_sector, "sector_name") };
                    let macds = arr_of(&v, "macd");
                    view! {
                        <div class="detail">
                            <p><strong>"代码: "</strong>{jstr(&v, "code")}"  库内: " {jstr(&v, "db_code")}</p>
                            <h3>"行业与财务"</h3>
                            <table class="grid">
                                <tr><th>名称</th><th>一级行业板块</th><th>PE</th><th>PB</th><th>ROE</th><th>净利率</th><th>毛利率</th><th>报告期</th></tr>
                                <tr>
                                    <td>{jstr(&ind, "code_name")}</td><td><strong>{primary_name.clone()}</strong></td>
                                    <td class="num">{format!("{:.2}", jf64(&fin, "PE"))}</td>
                                    <td class="num">{format!("{:.2}", jf64(&fin, "PB"))}</td>
                                    <td class="num">{format!("{:.2}", jf64(&fin, "roe"))}</td>
                                    <td class="num">{format!("{:.2}", jf64(&fin, "np_margin"))}</td>
                                    <td class="num">{format!("{:.2}", jf64(&fin, "gp_margin"))}</td>
                                    <td>{jstr(&fin, "report_date")}</td>
                                </tr>
                            </table>
                            <h3>"所属板块（一级行业优先）"</h3>
                            <p>
                              {if !jstr(&primary_sector,"sector_name").is_empty() {
                                let sc = jstr(&primary_sector,"sector_code");
                                let nm = jstr(&primary_sector,"sector_name");
                                let sc2 = sc.clone();
                                view! { <button class="name-link" on:click=move |_| {
                                    if let Some(cx) = use_context::<AppCtx>() {
                                        cx.goto_sector.set(sc2.clone());
                                        cx.set_tab.set(Tab::Sector);
                                    }
                                }>{format!("{}（一级行业）", nm)}</button> }.into_any()
                              } else { view! { <span>"—"</span> }.into_any() }}
                              {secs.iter().filter(|s| jf64(s,"is_primary") < 1.0)
                                .map(|s| jstr(s,"sector_name")).collect::<Vec<_>>().join(" · ")}
                            </p>
                            <h3>"分钟 MACD 状态"</h3>
                            <div class="table-wrap"><table class="grid">
                                <tr><th>周期</th><th>状态</th><th>交叉</th><th>DIF</th><th>DEA</th><th>柱</th><th>时间</th></tr>
                                {macds.into_iter().map(|m| view! { <tr>
                                    <td>{jstr(&m, "freq")}</td><td>{jstr(&m, "state")}</td>
                                    <td>{jstr(&m, "cross")}</td>
                                    <td class="num">{format!("{:.4}", jf64(&m, "dif"))}</td>
                                    <td class="num">{format!("{:.4}", jf64(&m, "dea"))}</td>
                                    <td class="num">{format!("{:.4}", jf64(&m, "hist"))}</td>
                                    <td>{jstr(&m, "ts")}</td>
                                </tr> }).collect::<Vec<_>>()}
                            </table></div>
                        </div>
                    }.into_any()
                }
                None => view! { <p class="muted">"输入代码查询；个股展示财务 / 行业 / 分钟MACD，指数与ETF同时展示30/60分钟MACD，板块展示实时技术分析。"</p> }.into_any(),
            }}
        </section>
    }
}

// ===========================================================================
// 工具函数
// ===========================================================================
fn jstr(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("—").to_string()
}
/// W227：任务进度条（done/total → 百分比 + 可视化条）。
/// total<=0 时显示等待态（启动初期 total 可能为 0）。
fn task_progress(done: f64, total: f64) -> impl IntoView {
    let d = done.max(0.0) as i64;
    let t = total.max(0.0) as i64;
    if t <= 0 {
        view! { <span class="task-prog"><span class="task-prog-txt">"等待中…"</span></span> }.into_any()
    } else {
        let pct = ((done / total) * 100.0).clamp(0.0, 100.0);
        view! { <span class="task-prog">
            <span class="task-prog-bar"><span class="task-prog-fill" style=format!("width:{:.1}%", pct)></span></span>
            <span class="task-prog-txt">{format!("{}/{} ({:.0}%)", d, t, pct)}</span>
        </span> }.into_any()
    }
}

/// W225：字符串数组元素直接取值（jstr 读空 key 会返回「—」）。
fn vstr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}
fn jf64(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0)
}
/// W496：三态布尔（有 bool/0-1 数字返回真值，缺失返回 None），用于"站上/跌破/未知"。
fn jtri(v: &Value, k: &str) -> Option<bool> {
    match v.get(k) {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Number(n)) => Some(n.as_f64().unwrap_or(0.0) != 0.0),
        _ => None,
    }
}

fn jbool(v: &Value, k: &str) -> bool {
    match v.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        _ => false,
    }
}
fn arr_of(v: &Value, k: &str) -> Vec<Value> {
    v.get(k).and_then(|x| x.as_array()).cloned().unwrap_or_default()
}

/// W496：从 ISO 时间串取交易日（前 10 位 YYYY-MM-DD）。
fn iso_date(s: &str) -> String {
    if s.len() >= 10 { s[..10].to_string() } else { s.to_string() }
}

/// W496：两个 ISO 时间串的秒差（b - a），供台账「耗时」列展示。
fn iso_duration_sec(a: &str, b: &str) -> Option<i64> {
    let ta = js_sys::Date::parse(a);
    let tb = js_sys::Date::parse(b);
    if ta.is_nan() || tb.is_nan() { return None; }
    let d = (tb - ta) / 1000.0;
    if d < 0.0 { None } else { Some(d.round() as i64) }
}

/// W496：删除确认弹窗（原生 confirm，避免引入额外依赖）。
fn confirm_delete(what: &str) -> bool {
    web_sys::window()
        .and_then(|w| w.confirm_with_message(&format!("确认删除{}？此操作不可恢复。", what)).ok())
        .unwrap_or(false)
}

/// W265：按 job_id 匹配下载报告。优先 job 专属报告（扫描报告_job{id}_*.xlsx）；
/// 无专属报告时回退到后端返回的最新正式日报（fallback=true，含行业板块 sheet）。
/// 对齐 Python W162 `_daily_report_path()`：台账/详情任何 job 都能拿到含板块分析的 Excel。
fn match_report_links(reports: &[Value], job_id: i64) -> Vec<Value> {
    let exact: Vec<Value> = reports.iter()
        .filter(|r| jf64(r, "job_id") as i64 == job_id && job_id > 0)
        .cloned().collect();
    if !exact.is_empty() { return exact; }
    reports.iter()
        .filter(|r| r.get("fallback").and_then(|x| x.as_bool()).unwrap_or(false))
        .cloned().collect()
}
// W226：board 字段（数组或字符串）统一为逗号分隔文本，用于子目录展示与筛选。
fn board_text(v: &Value) -> String {
    if let Some(arr) = v.get("board").and_then(|x| x.as_array()) {
        arr.iter().map(|x| vstr(x)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("、")
    } else {
        jstr(v, "board")
    }
}
fn yn(b: bool) -> String { if b { "✅".to_string() } else { "—".to_string() } }

async fn fetch_json(url: &str) -> Result<Value, String> {
    let window = web_sys::window().ok_or_else(|| "no window".to_string())?;
    let opts = web_sys::RequestInit::new();
    opts.set_method("GET");
    // W540：显式同源携带 cookie（登录态 HttpOnly cookie 随每次请求发送）
    opts.set_credentials(web_sys::RequestCredentials::SameOrigin);
    let request = web_sys::Request::new_with_str_and_init(url, &opts)
        .map_err(|_| "build request failed".to_string())?;
    let resp_value = wasm_bindgen_futures::JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| "fetch failed".to_string())?;
    let resp: web_sys::Response = resp_value.dyn_into().map_err(|_| "cast response failed".to_string())?;
    if !resp.ok() {
        return Err(format!("http status {}", resp.status()));
    }
    let text = wasm_bindgen_futures::JsFuture::from(resp.text().map_err(|_| "read text failed".to_string())?)
        .await
        .map_err(|_| "await text failed".to_string())?
        .as_string()
        .ok_or_else(|| "text to string failed".to_string())?;
    serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())
}

async fn fetch_post(url: &str, body: &Value) -> Result<Value, String> {
    let window = web_sys::window().ok_or_else(|| "no window".to_string())?;
    let headers = web_sys::Headers::new().map_err(|_| "headers failed".to_string())?;
    headers.set("Content-Type", "application/json").map_err(|_| "header set failed".to_string())?;
    let opts = web_sys::RequestInit::new();
    opts.set_method("POST");
    opts.set_headers(&headers);
    opts.set_credentials(web_sys::RequestCredentials::SameOrigin);
    opts.set_body(&wasm_bindgen::JsValue::from_str(&body.to_string()));
    let request = web_sys::Request::new_with_str_and_init(url, &opts)
        .map_err(|_| "build request failed".to_string())?;
    let resp_value = wasm_bindgen_futures::JsFuture::from(window.fetch_with_request(&request))
        .await.map_err(|_| "fetch failed".to_string())?;
    let resp: web_sys::Response = resp_value.dyn_into().map_err(|_| "cast response failed".to_string())?;
    let text = wasm_bindgen_futures::JsFuture::from(resp.text().map_err(|_| "read text failed".to_string())?)
        .await.map_err(|_| "await text failed".to_string())?
        .as_string().ok_or_else(|| "text to string failed".to_string())?;
    // W257：先判 HTTP 状态再解析 JSON。Axum 的 StatusCode 错误响应通常无 body，
    // 旧逻辑先解析空串会报 "EOF while parsing a value at line 1 column 0"，掩盖真实原因。
    if !resp.ok() {
        let status = resp.status();
        let detail = serde_json::from_str::<Value>(&text).ok()
            .and_then(|v| v.get("error").and_then(|x| x.as_str())
                .or_else(|| v.get("message").and_then(|x| x.as_str()))
                .map(|s| s.to_string()))
            .unwrap_or_else(|| text.trim().chars().take(200).collect::<String>());
        return Err(if detail.is_empty() { format!("http {}", status) }
            else { format!("http {}: {}", status, detail) });
    }
    serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())
}

/// 把库内代码 sh.600519 转成展示/业务常用代码 600519.SH。
fn market_code(s: &str) -> String {
    if let Some((ex, code)) = s.split_once('.') {
        let e = ex.to_ascii_lowercase();
        if matches!(e.as_str(), "sh" | "sz" | "bj") && !code.is_empty() {
            return format!("{}.{}", code, e.to_ascii_uppercase());
        }
    }
    s.to_string()
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_' {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

// W543-3：从列表打开个股详情时的「上一个/下一个」导航上下文。
// 点击列表项时把当前筛选结果的代码序列 + 位置写入 localStorage；
// 新页签的个股详情页读取该上下文，提供前后翻页按钮。
const NAV_CODES_KEY: &str = "czsc_nav_codes";
const NAV_POS_KEY: &str = "czsc_nav_pos";

/// 把当前列表的代码序列与点击位置写入 localStorage，并新页签打开个股详情。
fn open_stock_with_nav(codes: &[String], pos: usize, code: &str) {
    if let Some(w) = web_sys::window() {
        if let Ok(Some(ls)) = w.local_storage() {
            let json = serde_json::to_string(codes).unwrap_or_else(|_| "[]".to_string());
            let _ = ls.set_item(NAV_CODES_KEY, &json);
            let _ = ls.set_item(NAV_POS_KEY, &pos.to_string());
        }
        let url = format!("/?stock={}&nav=1", urlencode(code));
        let _ = w.open_with_url_and_target(&url, "_blank");
    }
}

/// 读取导航上下文（代码序列 + 当前位置）。无上下文返回空。
fn read_nav_context() -> (Vec<String>, usize) {
    let w = match web_sys::window() { Some(w) => w, None => return (Vec::new(), 0) };
    let ls = match w.local_storage().ok().flatten() { Some(ls) => ls, None => return (Vec::new(), 0) };
    let codes: Vec<String> = ls.get_item(NAV_CODES_KEY).ok().flatten()
        .and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let pos: usize = ls.get_item(NAV_POS_KEY).ok().flatten()
        .and_then(|s| s.parse().ok()).unwrap_or(0);
    (codes, pos)
}

// ===========================================================================
// W257：观测条件结构化编辑器的纯逻辑单测（字段映射对齐原版 _cond_editor）。
// ===========================================================================
#[cfg(test)]
mod wr_tests {
    use super::*;

    fn fields(m: &str, p: &str, op: &str, n: &str, n2: &str, sig: &str, thr: &str, note: &str) -> WrCondFields {
        WrCondFields {
            metric: RwSignal::new(m.to_string()), period: RwSignal::new(p.to_string()),
            op: RwSignal::new(op.to_string()), n: RwSignal::new(n.to_string()),
            n2: RwSignal::new(n2.to_string()), signal: RwSignal::new(sig.to_string()),
            threshold: RwSignal::new(thr.to_string()), note: RwSignal::new(note.to_string()),
        }
    }

    #[test]
    fn wr_ops_and_labels_match_legacy() {
        assert_eq!(wr_ops("ma").len(), 4);
        assert_eq!(wr_ops("macd").len(), 4);
        assert_eq!(wr_ops("bias").len(), 2);
        assert_eq!(wr_op_label("ma", "golden"), "金叉");
        assert_eq!(wr_metric_label("bias"), "乖离率 BIAS");
        assert_eq!(wr_period_label("30m"), "30分钟");
    }

    #[test]
    fn wr_build_cond_maps_fields_by_metric() {
        // ma 金叉：n + n2，无 signal/threshold
        let c = wr_build_cond(&fields("ma", "daily", "golden", "233", "20", "9", "5", "站上年线")).unwrap();
        assert_eq!(c["metric"], "ma"); assert_eq!(c["period"], "daily"); assert_eq!(c["op"], "golden");
        assert_eq!(c["n"], 233); assert_eq!(c["n2"], 20);
        assert!(c.get("signal").is_none()); assert!(c.get("threshold").is_none());
        // ma 站上：只有 n
        let c = wr_build_cond(&fields("ma", "weekly", "above", "60", "20", "9", "5", "")).unwrap();
        assert_eq!(c["n"], 60); assert!(c.get("n2").is_none());
        // macd：n/n2/signal 全部
        let c = wr_build_cond(&fields("macd", "60m", "golden", "12", "26", "9", "5", "MACD金叉")).unwrap();
        assert_eq!(c["n"], 12); assert_eq!(c["n2"], 26); assert_eq!(c["signal"], 9);
        assert_eq!(c["note"], "MACD金叉");
        // bias：n + threshold（数值，非字符串）
        let c = wr_build_cond(&fields("bias", "daily", "gt", "20", "20", "9", "5.5", "乖离过大")).unwrap();
        assert_eq!(c["n"], 20); assert_eq!(c["threshold"], 5.5);
    }

    #[test]
    fn wr_build_cond_rejects_invalid_fields() {
        assert!(wr_build_cond(&fields("ma", "daily", "above", "1", "20", "9", "5", "")).is_err());   // n<2
        assert!(wr_build_cond(&fields("macd", "daily", "above", "12", "26", "9", "5", "")).is_err()); // 非法算子
        assert!(wr_build_cond(&fields("macd", "daily", "golden", "12", "26", "201", "5", "")).is_err()); // signal 超范围
        assert!(wr_build_cond(&fields("bias", "daily", "gt", "20", "20", "9", "1001", "")).is_err()); // 阈值超范围
        assert!(wr_build_cond(&fields("bias", "daily", "gt", "abc", "20", "9", "5", "")).is_err());  // 非数字
    }
}
