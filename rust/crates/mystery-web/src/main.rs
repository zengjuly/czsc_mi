//! mystery-web：Leptos CSR / WASM 前端。
//! M1：骨架 + Ping；M3：真实数据看板（指数列表 + 实时分析）。
//! 由 trunk 构建为 wasm32-unknown-unknown，产物由 mystery-server 托管。

use leptos::prelude::*;
use serde_json::Value;
use wasm_bindgen::JsCast;

fn main() {
    mount_to_body(|| view! { <App/> });
}

#[derive(Clone, Debug)]
struct IndexItem {
    code: String,
    date: String,
    close: f64,
}

#[component]
fn App() -> impl IntoView {
    let (indices, set_indices) = signal::<Vec<IndexItem>>(Vec::new());
    let (selected, set_selected) = signal::<Option<String>>(None);
    let (analysis, set_analysis) = signal::<Option<Value>>(None);
    let (err, set_err) = signal::<Option<String>>(None);
    let (loading, set_loading) = signal(false);

    // 加载指数列表
    let load_indices = move || {
        set_err.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_json("/api/indices").await {
                Ok(v) => {
                    let mut items = Vec::new();
                    if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
                        for it in arr {
                            items.push(IndexItem {
                                code: it.get("code").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                                date: it.get("date").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                                close: it.get("close").and_then(|x| x.as_f64()).unwrap_or(0.0),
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

    // 选中指数 → 拉分析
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

    // 初次进入自动加载指数
    load_indices();

    view! {
        <main class="container">
            <header>
                <h1>"czsc_mi · Rust Web"</h1>
                <p class="sub">"全栈 Rust 重构 M3 — 真实数据看板（Leptos WASM + Axum + mystery-core）"</p>
            </header>

            <section class="card">
                <h2>"大盘指数（真实数据）"</h2>
                <button on:click=move |_| load_indices()>"刷新指数列表"</button>
                {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
                <div class="index-list">
                    {move || indices.get().into_iter().map(|it| {
                        let code = it.code.clone();
                        let is_sel = selected.get().as_deref() == Some(code.as_str());
                        view! {
                            <button
                                class=if is_sel { "idx sel" } else { "idx" }
                                on:click=move |_| on_select(code.clone())
                            >
                                <span class="code">{it.code.clone()}</span>
                                <span class="close">{format!("{:.2}", it.close)}</span>
                                <span class="date">{it.date.clone()}</span>
                            </button>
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

            <footer>"czsc_mi rust_main branch · M3 真实数据看板"</footer>
        </main>
    }
}

#[component]
fn AnalysisView(data: Value) -> impl IntoView {
    let s = |k: &str| -> String {
        data.get(k).and_then(|x| x.as_str()).unwrap_or("—").to_string()
    };
    let f = |k: &str| -> String {
        match data.get(k).and_then(|x| x.as_f64()) {
            Some(x) => format!("{:.2}", x), None => "—".to_string(),
        }
    };
    let ind = data.get("indicators").cloned().unwrap_or(Value::Null);
    let plat = data.get("platform").cloned().unwrap_or(Value::Null);
    let stage = data.get("stage").cloned().unwrap_or(Value::Null);
    let iv = |k: &str| -> String {
        match ind.get(k).and_then(|x| x.as_f64()) { Some(x) => format!("{:.2}", x), None => "—".into() }
    };
    let pv = |k: &str| -> String {
        match plat.get(k).and_then(|x| x.as_f64()) { Some(x) => format!("{:.2}", x), None => "—".into() }
    };
    let sv = |k: &str| -> String {
        match stage.get(k).and_then(|x| x.as_f64()) { Some(x) => format!("{:.4}", x), None => "—".into() }
    };
    let macd = ind.get("MACD").cloned().unwrap_or(Value::Null);
    let macd_v = |k: &str| -> String {
        match macd.get(k).and_then(|x| x.as_f64()) { Some(x) => format!("{:.2}", x), None => "—".into() }
    };
    let stage_name = stage.get("阶段").and_then(|x| x.as_str()).unwrap_or("—").to_string();
    let stage_conf = sv("置信度");
    let stage_near_low = stage.get("近低位").and_then(|x| x.as_bool()).map(|b| b.to_string()).unwrap_or_default();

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
            <p>"阶段=" {stage_name}
               "  置信度=" {stage_conf}
               "  近低位=" {stage_near_low}</p>
        </div>
    }
}

async fn fetch_json(url: &str) -> Result<Value, String> {
    let window = web_sys::window().ok_or_else(|| "no window".to_string())?;
    let opts = web_sys::RequestInit::new();
    opts.set_method("GET");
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
