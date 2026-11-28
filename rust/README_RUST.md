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

开发阵地为 **O3 隔离目录** `/home/ubuntu/czsc_rust_dev`（不在 O2 开发、不影响 O3 现有 Streamlit）。
每次修改从 O3 提交并推送到 `git@github.com:zengjuly/czsc_mi.git` 的 `rust_main` 分支。

## M3d 灰度切流（部署配置见 `deploy/`）

- **里程碑状态**：M1 骨架 → M2a 指标 → M2b 评分 → M2c 展示 → M3 真实数据看板 → M3b 只读展示迁移 → M3c 后台任务编排 → **M3d 灰度切流配置**，均已完成。
- **切流配置**（`deploy/` 目录，面向 O2 生产）：
  - `deploy/systemd/mystery-rust.service`：Rust Web 独立 unit（端口 18620，写操作默认关闭，复用 `czsc-sql.service` 通道与 token）。
  - `deploy/nginx/gray-independent.conf`：方案 A 独立入口灰度（18621，完全不碰现有 18601）。
  - `deploy/nginx/gray-weighted.conf`：方案 B upstream 权重灰度（Streamlit:Rust 逐步 100:1 → 0:100）。
  - `deploy/CUTOVER.md`：切流操作手册（前置核对 / 4 阶段灰度 / 决策门 / 秒级回滚）。
- **铁律**：Streamlit 全程存活；灰度期只读（`MYSTERY_WRITE_ENABLED=0`）；`/sql`、`/reports/` 两个 location 保留给 nginx/Python 不动；不删任何 Python 文件，Rust 与 Python 长期共存。
- **O3 隔离验证结果**：health 绿、6 个只读 API 返回真实数据、前端 wasm 668K、写操作 403 保护、生产库指纹零变化、nginx 配置 `nginx -t` 通过、现有 Streamlit HTTPS 200。
- **未做**：真正切流/下线 Streamlit（需按 `deploy/CUTOVER.md` 在 O2 人工分阶段执行）；数据同步/日报/通知等 cron services 保持 Python 现状。
