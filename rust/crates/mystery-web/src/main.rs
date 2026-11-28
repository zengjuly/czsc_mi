//! mystery-web：Leptos CSR / WASM 前端（M1 骨架）。
//! 由 trunk 构建为 wasm32-unknown-unknown，产物由 mystery-server 托管。

use leptos::prelude::*;
use leptos_meta::{provide_meta_context, Meta, Stylesheet, Title};
use serde::{Deserialize, Serialize};

fn main() {
    provide_meta_context();
    mount_to_body(|| view! { <App/> });
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Health {
    status: String,
    service: String,
    engine: String,
    #[serde(default)]
    started_at: String,
}

#[component]
fn App() -> impl IntoView {
    let (health, set_health) = signal::<Option<Health>>(None);
    let (err, set_err) = signal::<Option<String>>(None);

    let on_ping = move |_| {
        set_err.set(None);
        wasm_bindgen_futures::spawn_local(async move {
            let result = request_health().await;
            match result {
                Ok(h) => set_health.set(Some(h)),
                Err(e) => set_err.set(Some(e)),
            }
        });
    };

    view! {
        <Title text="czsc_mi · Rust Web"/>
        <Meta name="description" content="czsc_mi 全栈 Rust 重构 M1 (Leptos WASM + Axum)"/>
        <Stylesheet id="leptos" href="/assets/style.css"/>

        <main class="container">
            <header>
                <h1>"czsc_mi · Rust Web"</h1>
                <p class="sub">"全栈 Rust 重构 M1 — Leptos WASM 前端 + Axum 后端"</p>
            </header>

            <section class="card">
                <h2>"后端连通性"</h2>
                <button on:click=on_ping>"Ping /api/health"</button>
                <div class="result">
                    {move || match health.get() {
                        Some(h) => view! {
                            <p><span class="ok">"● 已连接"</span></p>
                            <ul>
                                <li>"service: " {h.service.clone()}</li>
                                <li>"engine: " {h.engine.clone()}</li>
                                <li>"started_at: " {h.started_at.clone()}</li>
                            </ul>
                        }.into_view(),
                        None => view! { <p class="muted">"尚未连接，点击按钮测试。"</p> }.into_view(),
                    }}
                    {move || err.get().map(|e| view! { <p class="bad">"错误: " {e}</p> })}
                </div>
            </section>

            <section class="card">
                <h2>"重构路线"</h2>
                <ol>
                    <li>"M1：Rust workspace + CI + Axum 最小服务 + Leptos 前端骨架（本次）"</li>
                    <li>"M2：迁入 core 计算模块（MA/VAP-ATR/三振/三浪），金标测试保 0 分差"</li>
                    <li>"M3：迁 services（扫描/同步/日报）+ Web 全功能，下线 Streamlit"</li>
                </ol>
            </section>

            <footer>"czsc_mi rust_main branch · 2026-11-28"</footer>
        </main>
    }
}

async fn request_health(navigator: &web_sys::Navigator) -> Result<Health, String> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| "no window".to_string())?;
    let opts = web_sys::RequestInit::new();
    opts.set_method("GET");
    let request = web_sys::Request::new_with_str_and_init("/api/health", &opts)
        .map_err(|_| "build request failed".to_string())?;
    let resp_value = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| "fetch failed".to_string())?;
    let resp: web_sys::Response = resp_value
        .dyn_into()
        .map_err(|_| "cast response failed".to_string())?;
    if !resp.ok() {
        return Err(format!("http status {}", resp.status()));
    }
    let text = JsFuture::from(resp.text().map_err(|_| "read text failed".to_string())?)
        .await
        .map_err(|_| "await text failed".to_string())?
        .as_string()
        .ok_or_else(|| "text to string failed".to_string())?;
    serde_json::from_str::<Health>(&text).map_err(|e| e.to_string())
}
