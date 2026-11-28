# czsc_mi 全栈 Rust 重构（方案 C · 严格 Leptos WASM）

> 分支：`rust_main`（基线 main @ 541104b，创建于 2026-11-28）

## 架构

```
crates/
  mystery-core     纯计算核心（SMA/EMA/MACD 骨架），native + wasm 双端复用
  mystery-server   Axum 后端：REST API + 静态托管 Leptos 前端，单二进制
  mystery-web      Leptos CSR 前端，trunk 构建为 wasm32
```

技术栈：Leptos 0.8.23（csr/WASM）· Axum 0.8.9 · Trunk 0.22.2 · tokio · tower-http。
目标环境实测：**O2 为 x86_64 / 951Mi**（非 gemmi 假设的 ARM），故构建走 x86_64-unknown-linux-gnu；
本地与 O2 均不编译（内存不足），由 GitHub Actions 或 O3（隔离、低优先级）构建。

## 里程碑

- **M1（本分支）**：workspace + CI + Axum 最小服务 + Leptos 前端骨架
- **M2**：迁 core 计算模块（MA/VAP-ATR/三振/三浪），金标测试保 0 分差
- **M3**：迁 services（扫描/同步/日报）+ Web 全功能，下线 Streamlit

## 构建

```bash
cargo test -p mystery-core --release
cargo build -p mystery-server --release
cd crates/mystery-web && trunk build --release --dist dist
```

## 运行（O2 部署）

```bash
export MYSTERY_RUST_PORT=18620
export MYSTERY_WEB_DIR=/home/ubuntu/stock/czsc_mi_rust/web-dist
./mystery-server
# 健康检查
curl http://127.0.0.1:18620/api/health
```

## 推送约定

每次修改从 O2 提交并推送到 `git@github.com:zengjuly/czsc_mi.git` 的 `rust_main` 分支。
